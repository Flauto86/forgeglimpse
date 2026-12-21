//! Opt-in finite README backfill. A site lease survives process restarts, but
//! no SQL transaction or pooled connection is held during network I/O.
use crate::config::Config;
use anyhow::Result;
use chrono::{DateTime, Utc};
use reqwest::Client;
use sqlx::PgPool;
use std::time::Duration;

mod fetch;
pub(crate) mod library;
pub use library::enqueue_library;
#[cfg(test)]
mod tests;

#[derive(sqlx::FromRow)]
struct Job {
    project_id: i64,
    site: String,
    canonical: String,
    release: Option<String>,
    variant: i32,
    failures: i32,
    validator_url: Option<String>,
    etag: Option<String>,
    modified: Option<String>,
    blob: Option<String>,
    digest: Option<String>,
    excerpt: Option<String>,
    started: DateTime<Utc>,
    expanding: bool,
}

#[derive(Default)]
struct Outcome {
    state: &'static str,
    full: Option<String>,
    http: Option<i32>,
    wait: i64,
    etag: Option<String>,
    modified: Option<String>,
    blob: Option<String>,
    url: Option<String>,
    digest: Option<String>,
    excerpt: Option<String>,
}

impl Outcome {
    fn status(state: &'static str) -> Self {
        Self {
            state,
            ..Self::default()
        }
    }
}

pub async fn enqueue(db: &PgPool) -> Result<u64> {
    let mut tx = db.begin().await?;
    sqlx::query(
        "INSERT INTO readme_hosts(site)
        SELECT DISTINCT split_part(canonical,'/',3) FROM projects ON CONFLICT DO NOTHING",
    )
    .execute(&mut *tx)
    .await?;
    // Known documents from full inspections need no second download. Old
    // excerpts, unlike recently fetched documents, still need verification.
    sqlx::query(
        "WITH catalog AS (
            SELECT p.id,split_part(p.canonical,'/',3) site,p.current_data->'data' d,
                CASE WHEN w.canonical IS NOT NULL THEN 0 WHEN 'music'=ANY(p.matches) THEN 1
                     WHEN cardinality(p.matches)>0 THEN 2 ELSE 3 END priority
            FROM projects p LEFT JOIN watchlist w USING(canonical)
        )
        INSERT INTO readme_jobs(project_id,site,priority,revision,state,due)
        SELECT id,site,priority,revision,
               CASE WHEN known THEN 'existing' ELSE 'pending' END,
               CASE WHEN NOT known THEN now() END
        FROM (SELECT *, coalesce(d->>'pushed_at',d->>'updated_at',d->>'release') revision,
                     coalesce(d->>'readme','')<>'' AND coalesce(d->>'readme_stale','false')<>'true' known
              FROM catalog) c
        ON CONFLICT(project_id) DO UPDATE SET due=now(),state='pending',failures=0,
               priority=excluded.priority,revision=excluded.revision
        WHERE readme_jobs.due IS NULL AND (
            (excluded.revision IS NOT NULL AND excluded.revision IS DISTINCT FROM readme_jobs.revision)
            OR (readme_jobs.checked_at < now()-interval '1 day' AND
                ((readme_jobs.site <> 'crates.io' AND (readme_jobs.etag IS NOT NULL
                  OR readme_jobs.modified IS NOT NULL OR readme_jobs.blob IS NOT NULL))
                  OR readme_jobs.state IN ('missing','error','unavailable'))))"
    ).execute(&mut *tx).await?;
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM readme_jobs WHERE due IS NOT NULL")
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(n as u64)
}

async fn claim(db: &PgPool, site: &str) -> Result<Option<Job>> {
    let mut tx = db.begin().await?;
    let row = sqlx::query_as::<_, Job>(
        "SELECT j.*,p.canonical,p.current_data->'data'->>'release' AS release,clock_timestamp() started
         FROM readme_hosts h JOIN readme_jobs j USING(site) JOIN projects p ON p.id=j.project_id
         WHERE h.site=$1 AND h.available_at<=now() AND j.due<=now()
         ORDER BY j.priority,j.due,j.project_id LIMIT 1 FOR UPDATE OF h SKIP LOCKED"
    ).bind(site).fetch_optional(&mut *tx).await?;
    if row.is_some() {
        sqlx::query("UPDATE readme_hosts SET available_at=clock_timestamp()+interval '60 seconds' WHERE site=$1")
            .bind(site).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(row)
}

async fn save(db: &PgPool, c: &Config, j: &Job, out: Outcome) -> Result<Duration> {
    let mut tx = db.begin().await?;
    if matches!(out.state, "ready" | "unchanged") {
        sqlx::query("SELECT pg_advisory_xact_lock_shared(190110347)")
            .execute(&mut *tx)
            .await?;
    }
    let retry = out.state == "error" && j.failures < 3;
    let limited = out.state == "limited";
    let delay = if retry { 60_i64 << (j.failures * 2) } else { 0 };
    let again = retry || limited || out.state == "alternate";
    let spacing = match j.site.as_str() {
        "crates.io" | "codeberg.org" => 1200,
        "hub.docker.com" | "huggingface.co" | "gitlab.com" => 1000,
        _ => 500,
    };
    let pause = Duration::from_millis(out.wait.max(0) as u64 * 1000 + spacing);
    sqlx::query(
        "UPDATE readme_hosts SET available_at=clock_timestamp()+
        $2 * interval '1 millisecond' WHERE site=$1",
    )
    .bind(&j.site)
    .bind(pause.as_millis() as f64)
    .execute(&mut *tx)
    .await?;
    // Keep the validator and its excerpt together. Never replace a good copy
    // with an HTTP error, a refused document, or an empty response.
    let changed = out.state == "ready";
    let verified = changed || out.state == "unchanged";
    sqlx::query(
        "UPDATE readme_jobs SET checked_at=clock_timestamp(),state=$2,http_status=$3,expanding=expanding AND NOT $6,
         due=CASE WHEN $4 THEN clock_timestamp()+make_interval(secs=>$5) END,
         failures=CASE WHEN $2='error' THEN failures+1 ELSE 0 END,
         variant=CASE WHEN $2='alternate' THEN variant+1 WHEN $2='missing' THEN 0 ELSE variant END,
         validator_url=CASE WHEN $6 THEN $7 ELSE validator_url END,
         etag=CASE WHEN $6 THEN $8 ELSE etag END,
         modified=CASE WHEN $6 THEN $9 ELSE modified END,
         blob=CASE WHEN $6 THEN $10 ELSE blob END,
         digest=CASE WHEN $6 THEN $11 ELSE digest END,
         excerpt=CASE WHEN $6 THEN $12 ELSE excerpt END
         WHERE project_id=$1",
    )
    .bind(j.project_id)
    .bind(out.state)
    .bind(out.http)
    .bind(again)
    .bind(delay as f64)
    .bind(changed)
    .bind(&out.url)
    .bind(&out.etag)
    .bind(&out.modified)
    .bind(&out.blob)
    .bind(&out.digest)
    .bind(&out.excerpt)
    .execute(&mut *tx)
    .await?;
    if let (Some(body), Some(digest)) = (&out.full, &out.digest) {
        library::archive(
            &mut tx,
            j.project_id,
            "README",
            "readme",
            body,
            digest,
            out.blob.as_deref(),
        )
        .await?;
    }
    if verified {
        let (text, digest) = if changed {
            (&out.excerpt, &out.digest)
        } else {
            (&j.excerpt, &j.digest)
        };
        // Only modify README fields in the current card. A newer full scan wins.
        let updated=sqlx::query(
            "UPDATE projects SET current_data=jsonb_set(current_data,'{data}',
              ((current_data->'data') - ARRAY['readme_stale','readme_cached_sha']) ||
              jsonb_build_object('readme',$2::text,'readme_as_of',$3::timestamptz,'readme_digest',$4::text))
             WHERE id=$1 AND last_seen<=$3 AND $2 IS NOT NULL
               AND (current_data->'data'->>'readme' IS NULL OR
                    current_data->'data'->>'readme_stale'='true' OR
                    current_data->'data'->>'readme_digest' IS NOT NULL)"
        ).bind(j.project_id).bind(text).bind(j.started).bind(digest)
          .execute(&mut *tx).await?;
        if updated.rows_affected() > 0 {
            crate::store::rematch_readme(&mut tx, c, j.project_id).await?;
        }
    }
    tx.commit().await?;
    Ok(pause)
}

async fn work_site(db: &PgPool, c: &Config, http: &Client, site: String) -> Result<()> {
    loop {
        let pause = if let Some(delay) = library::step(db, http, &site, &c.path_signals).await? {
            delay
        } else if let Some(j) = claim(db, &site).await? {
            let outcome = fetch::document(http, &j).await;
            save(db, c, &j, outcome).await?
        } else {
            break;
        };
        if pause > Duration::from_secs(2) {
            break;
        }
        tokio::time::sleep(pause).await;
    }
    Ok(())
}

pub async fn worker(db: PgPool, c: Config) {
    let http = Client::builder()
        .user_agent("ForgeGlimpse/0.1 (https://github.com/Flauto86/forgeglimpse)")
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(15))
        .build()
        .expect("HTTP client");
    let mut tasks = tokio::task::JoinSet::new();
    loop {
        while let Some(result) = tasks.try_join_next() {
            if let Err(e) = result {
                tracing::warn!(error=%e,"README worker stopped");
            }
        }
        match sqlx::query_scalar::<_, String>(
            "SELECT site FROM readme_hosts h WHERE available_at<=now()
             AND (EXISTS(SELECT 1 FROM readme_jobs j WHERE j.site=h.site AND j.due<=now())
               OR EXISTS(SELECT 1 FROM library_jobs l WHERE l.site=h.site AND l.due<=now()))",
        )
        .fetch_all(&db)
        .await
        {
            Ok(sites) => {
                for site in sites {
                    let (db, http, c) = (db.clone(), http.clone(), c.clone());
                    tasks.spawn(async move {
                        if let Err(e) = work_site(&db, &c, &http, site).await {
                            tracing::warn!(error=%e,"README queue unavailable");
                        }
                    });
                }
            }
            Err(e) => tracing::warn!(error=%e,"README queue unavailable"),
        }
        tokio::time::sleep(Duration::from_secs(10)).await;
    }
}
