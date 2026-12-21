//! One public phrase per enabled adapter per ordinary scan. A failure in one
//! adapter must neither advance its cursor nor prevent the others from running.
use super::*;
use crate::radar;
use std::time::Duration;
pub(crate) const TERMS: &[&str] = &[
    "GitHub trending",
    "open source discovery",
    "repository tracker",
    "GitHub trend analysis",
    "star history",
    "repository recommendations",
    "поиск перспективных репозиториев",
    "мониторинг проектов",
    "开源项目发现",
    "repository discovery",
];
pub(crate) fn term(cursor: i64) -> &'static str {
    TERMS[cursor as usize % TERMS.len()]
}
fn query(src: &str, cursor: i64, limit: usize) -> Query {
    let phrase = term(cursor);
    Query {
        term: if src == "github" {
            format!("\"{phrase}\" fork:true")
        } else {
            phrase.into()
        },
        limit: limit.min(30),
        mode: "monitor".into(),
        max_age: 36500,
        min_age: 0,
    }
}
async fn search(c: &Config, src: &str, cursor: i64) -> Result<Vec<RawProject>> {
    let http = Http::new()?;
    let adapter: Box<dyn SourceCollector> = if src == "github" {
        Box::new(Github::new(http, "https://api.github.com"))
    } else {
        crate::sources::other::build(src, http, &c.scanner.rss)?
    };
    let mut hits = adapter
        .collect(&query(src, cursor, c.scanner.max_projects_per_source))
        .await?;
    if matches!(src, "npm" | "crates" | "dockerhub" | "hn" | "reddit") {
        hits.retain(radar::candidate);
    }
    Ok(hits)
}
async fn record(db: &PgPool, src: &str, scan: i64, n: usize, problem: Option<&str>) -> Result<()> {
    let mut tx = db.begin().await?;
    let cursor:i64=sqlx::query_scalar("UPDATE radar_sources SET attempted_at=now(),hits=$2,problem=$3,
        cursor=cursor+($3::text IS NULL)::int,
        last_scan=CASE WHEN $3 IS NULL THEN $4 ELSE last_scan END,
        success_at=CASE WHEN $3 IS NULL THEN now() ELSE success_at END,
        gap_since=CASE WHEN $3 IS NOT NULL THEN coalesce(gap_since,now()) END,
        recovered_at=CASE WHEN $3 IS NULL AND gap_since IS NOT NULL THEN now() ELSE recovered_at END,
        retry_at=CASE WHEN $3 IS NOT NULL THEN now()+make_interval(mins=>15*(1<<least(failures,5))) END,
        failures=CASE WHEN $3 IS NULL THEN 0 ELSE failures+1 END WHERE source=$1 RETURNING cursor")
        .bind(src).bind(n as i32).bind(problem).bind(scan).fetch_one(&mut *tx).await?;
    if problem.is_some() {
        sqlx::query("INSERT INTO radar_gaps(source,term) VALUES ($1,$2) ON CONFLICT DO NOTHING")
            .bind(src)
            .bind(term(cursor))
            .execute(&mut *tx)
            .await?;
    } else {
        sqlx::query(
            "UPDATE radar_gaps SET recovered_at=now() WHERE source=$1 AND recovered_at IS NULL",
        )
        .bind(src)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}
pub(crate) async fn enabled(db: &PgPool) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT coalesce((SELECT value='true' FROM settings WHERE key='radar_enabled'),true)",
    )
    .fetch_one(db)
    .await?)
}
async fn step(db: &PgPool, base: &Config) -> Result<bool> {
    let c = base.effective(db).await?;
    if !c.setup_complete || !enabled(db).await? {
        return Ok(false);
    }
    let mut lock = db.begin().await?;
    if !sqlx::query_scalar::<_, bool>("SELECT pg_try_advisory_xact_lock(190110345)")
        .fetch_one(&mut *lock)
        .await?
    {
        return Ok(false);
    }
    let sources = &c.scanner.sources;
    sqlx::query(
        "INSERT INTO radar_sources(source) SELECT unnest($1::text[]) ON CONFLICT DO NOTHING",
    )
    .bind(sources)
    .execute(db)
    .await?;
    let scan:i64=sqlx::query_scalar("SELECT coalesce(max(id),0) FROM scan_runs WHERE status IN ('partial','ok','failed') AND run_key LIKE 'periodic-%'").fetch_one(db).await?;
    let next:Option<(String,i64)>=sqlx::query_as("SELECT source,cursor FROM radar_sources WHERE source=ANY($1) AND last_scan<>$2 AND (retry_at IS NULL OR retry_at<=now()) ORDER BY attempted_at NULLS FIRST,source='github' DESC,source LIMIT 1")
        .bind(sources).bind(scan).fetch_optional(db).await?;
    let Some((src, cursor)) = next else {
        lock.commit().await?;
        if sources.iter().any(|s| s == "github") {
            crate::readmes::library::architecture(db, None).await?;
        }
        return Ok(false);
    };
    let (rows, problem) = match search(&c, &src, cursor).await {
        Ok(rows) => {
            let partial = rows.iter().any(|r| r.data["partial_errors"].is_array());
            (rows, partial.then_some("partial"))
        }
        Err(e) => {
            let s = e.to_string().to_lowercase();
            let code = if s.contains("rate limit") || s.contains("429") {
                "limited"
            } else if s.contains("403") || s.contains("401") {
                "denied"
            } else {
                "unavailable"
            };
            (vec![], Some(code))
        }
    };
    let n = rows.len();
    if n > 0 {
        // Reuse the same snapshot after an interrupted write. The profile prefix
        // excludes these runs from the periodic scheduler and quota clock.
        let key = format!("profile-radar-auto-{src}-{cursor}");
        let run:i64=sqlx::query_scalar("INSERT INTO scan_runs(run_key) VALUES($1) ON CONFLICT(run_key) DO UPDATE SET status='running',finished_at=NULL RETURNING id")
            .bind(key).fetch_one(db).await?;
        let saved = persist(db, &c, run, rows, None, true).await;
        let status = if saved.is_err() {
            "failed"
        } else if problem.is_some() {
            "partial"
        } else {
            "ok"
        };
        sqlx::query("UPDATE scan_runs SET status=$2,finished_at=now(),processed=(SELECT count(*) FROM project_snapshots WHERE run_id=$1) WHERE id=$1")
            .bind(run).bind(status).execute(db).await?;
        if let Err(e) = saved {
            record(db, &src, scan, 0, Some("storage")).await?;
            return Err(e);
        }
    }
    record(db, &src, scan, n, problem).await?;
    lock.commit().await?;
    Ok(true)
}
pub async fn worker(db: PgPool, c: Config) {
    // The first index pass owns the initial catalog. New dirty entries do not
    // delay remote discovery indefinitely.
    let start = Utc::now();
    loop {
        match sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM radar_dirty WHERE queued_at <= $1)",
        )
        .bind(start)
        .fetch_one(&db)
        .await
        {
            Ok(false) => break,
            Ok(true) => {}
            Err(e) => tracing::warn!(error=%e,"waiting for alternatives index"),
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
    loop {
        let pause = match step(&db, &c).await {
            Ok(true) => 1,
            Ok(false) => 60,
            Err(e) => {
                tracing::warn!(error=%e,"alternatives scan delayed");
                60
            }
        };
        tokio::time::sleep(Duration::from_secs(pause)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[sqlx::test]
    async fn no_remote_queries_before_setup_or_while_paused(db: PgPool) -> Result<()> {
        let mut c = Config::load()?;
        c.setup_complete = false;
        assert!(!step(&db, &c).await?);
        sqlx::query("INSERT INTO settings(key,value) VALUES ('radar_enabled','false')")
            .execute(&db)
            .await?;
        c.setup_complete = true;
        assert!(!step(&db, &c).await?);
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM radar_sources")
                .fetch_one(&db)
                .await?,
            0
        );
        Ok(())
    }
    #[sqlx::test]
    async fn cursor_retries_and_recovers(db: PgPool) -> Result<()> {
        sqlx::query("INSERT INTO radar_sources(source) VALUES('github')")
            .execute(&db)
            .await?;
        for problem in ["limited", "partial"] {
            record(&db, "github", 3, 1, Some(problem)).await?;
        }
        let r: (i64, i64, bool) =
            sqlx::query_as("SELECT cursor,last_scan,retry_at>now() FROM radar_sources")
                .fetch_one(&db)
                .await?;
        assert_eq!(r, (0, -1, true));
        record(&db, "github", 4, 0, None).await?;
        let r:(i64,i64,bool)=sqlx::query_as("SELECT cursor,last_scan,retry_at IS NULL AND recovered_at IS NOT NULL FROM radar_sources").fetch_one(&db).await?;
        assert_eq!(r, (1, 4, true));
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM radar_gaps WHERE recovered_at IS NOT NULL"
            )
            .fetch_one(&db)
            .await?,
            1
        );
        assert_ne!(term(0), term(1));
        assert!(!query("github", 0, 50).term.contains("stars:"));
        Ok(())
    }
}
