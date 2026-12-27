//! A targeted search shares the scanner's transaction lock, never its periodic slot.
use super::*;
use chrono::{DateTime, Duration, Utc};
use serde_json::{Value, json};
use sqlx::PgConnection;
use uuid::Uuid;

fn enabled(c: &Config, p: &Profile) -> bool {
    c.scanner.sources.iter().any(|s| p.accepts(s))
}

async fn enqueue(tx: &mut PgConnection, id: &str, replace: bool) -> Result<()> {
    let key = format!("profile-{}", Uuid::new_v4());
    sqlx::query("INSERT INTO profile_search(profile_id,run_key) VALUES($1,$2)
        ON CONFLICT(profile_id) DO UPDATE SET run_key=$2,requested_at=now(),state='queued',errors=0,finished_at=NULL
        WHERE $3 OR profile_search.state NOT IN ('queued','running')")
        .bind(id).bind(key).bind(replace).execute(tx).await?;
    Ok(())
}

pub async fn request(db: &PgPool, c: &Config, id: &str) -> Result<bool> {
    let mut tx = db.begin().await?;
    // Settings saves use this same lock, so a removed profile cannot be revived.
    sqlx::query("SELECT pg_advisory_xact_lock(190110347)")
        .execute(&mut *tx)
        .await?;
    let c = c.effective(db).await?;
    if !c.profiles.iter().any(|p| p.id == id && enabled(&c, p)) {
        return Ok(false);
    }
    enqueue(&mut tx, id, false).await?;
    tx.commit().await?;
    Ok(true)
}

// Called in the settings transaction, before the old profile definitions are replaced.
pub async fn save(tx: &mut PgConnection, next: &Config) -> Result<()> {
    let previous: BTreeMap<String, Value> =
        sqlx::query_as("SELECT id,settings FROM profiles WHERE active")
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .collect();
    next.sync_in(tx).await?;
    sqlx::query(
        "DELETE FROM profile_search WHERE profile_id IN (SELECT id FROM profiles WHERE NOT active)",
    )
    .execute(&mut *tx)
    .await?;
    let mut changed = previous.len() != next.profiles.len();
    for p in &next.profiles {
        let updated = previous.get(&p.id) != Some(&json!(p));
        if updated {
            changed = true;
            sqlx::query("DELETE FROM profile_runs WHERE profile_id=$1")
                .bind(&p.id)
                .execute(&mut *tx)
                .await?;
            sqlx::query("UPDATE profiles SET last_scan=NULL WHERE id=$1")
                .bind(&p.id)
                .execute(&mut *tx)
                .await?;
        }
        if !enabled(next, p) {
            sqlx::query("DELETE FROM profile_search WHERE profile_id=$1")
                .bind(&p.id)
                .execute(&mut *tx)
                .await?;
        } else if updated {
            enqueue(tx, &p.id, true).await?;
        }
    }
    if changed {
        store::rematch(tx, next).await?;
    }
    Ok(())
}

pub async fn overview(db: &PgPool, c: &Config) -> Result<Value> {
    let next:DateTime<Utc>=sqlx::query_scalar("SELECT greatest(now(),max(started_at)+make_interval(mins=>$1)) FROM scan_runs
        WHERE status IN ('ok','partial') AND processed>1 AND run_key NOT LIKE 'inspect-%' AND run_key NOT LIKE 'profile-%'")
        .bind(c.scanner.interval_minutes as i32).fetch_one(db).await?;
    let rows = sqlx::query_as::<
        _,
        (
            String,
            i64,
            Option<DateTime<Utc>>,
            String,
            i32,
            Option<DateTime<Utc>>,
            Vec<String>,
        ),
    >(
        "SELECT p.id, (SELECT count(*) FROM projects WHERE matches @> ARRAY[p.id]),p.last_scan,
         coalesce(q.state,'idle'),coalesce(q.errors,0),q.finished_at,
         ARRAY(SELECT DISTINCT e.source FROM source_errors e JOIN scan_runs r ON r.id=e.run_id
               WHERE r.run_key=q.run_key AND e.id>r.attempt_error_floor ORDER BY e.source)
         FROM profiles p LEFT JOIN profile_search q ON q.profile_id=p.id WHERE p.active",
    )
    .fetch_all(db)
    .await?;
    let mut result = json!({});
    for (id, count, stamp, mut status, mut errors, finished, mut failed_sources) in rows {
        let Some(p) = c.profiles.iter().find(|p| p.id == id) else {
            continue;
        };
        if finished.is_some() && stamp > finished {
            status = "idle".into();
            failed_sources.clear();
            errors = 0;
        }
        let last = stamp.max(finished);
        // A due profile is considered on the next full scan, never between scan slots.
        let due = stamp.map_or(next, |s| {
            let delay = (s + Duration::minutes(p.interval_minutes) - next)
                .num_milliseconds()
                .max(0);
            let step = c.scanner.interval_minutes * 60_000;
            next + Duration::milliseconds(((delay + step - 1) / step) * step)
        });
        let planned = if !enabled(c, p) {
            status = "disabled".into();
            None
        } else {
            Some(due)
        };
        result[&id] = json!({"count":count,"status":status,"errors":errors,"failed_sources":failed_sources,"last_scan":last,"next_scan":planned});
    }
    Ok(result)
}

pub async fn worker(db: PgPool, c: Config) {
    loop {
        match process_next(&db, &c).await {
            Ok(true) => continue,
            Ok(false) => {}
            Err(e) => tracing::error!(error=%e,"profile search interrupted"),
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
}

pub async fn process_next(db: &PgPool, c: &Config) -> Result<bool> {
    let pending = "SELECT profile_id,run_key FROM profile_search WHERE state IN ('queued','running') ORDER BY requested_at,profile_id LIMIT 1";
    if sqlx::query(pending).fetch_optional(db).await?.is_none() {
        return Ok(false);
    }
    let mut lock = db.begin().await?;
    if !sqlx::query_scalar::<_, bool>("SELECT pg_try_advisory_xact_lock(190110345)")
        .fetch_one(&mut *lock)
        .await?
    {
        return Ok(false);
    }
    let Some((id, key)) = sqlx::query_as::<_, (String, String)>(pending)
        .fetch_optional(db)
        .await?
    else {
        return Ok(false);
    };
    let c = c.effective(db).await?;
    let Some(p) = c.profiles.iter().find(|p| p.id == id && enabled(&c, p)) else {
        sqlx::query("DELETE FROM profile_search WHERE run_key=$1")
            .bind(&key)
            .execute(db)
            .await?;
        return Ok(true);
    };
    if sqlx::query("UPDATE profile_search SET state='running' WHERE run_key=$1")
        .bind(&key)
        .execute(db)
        .await?
        .rows_affected()
        == 0
    {
        return Ok(true);
    }
    // If the process died, reuse the same run_key and its committed snapshots.
    let result = run_locked(db, &c, &key, None, Some(p)).await;
    let state:Option<(String,i64)>=sqlx::query_as("SELECT status,(SELECT count(*) FROM source_errors e WHERE e.run_id=r.id AND e.id>r.attempt_error_floor) FROM scan_runs r WHERE run_key=$1")
        .bind(&key).fetch_optional(db).await?;
    let (mut status, mut errors) = state.unwrap_or(("failed".into(), 0));
    if let Err(e) = result {
        tracing::warn!(error=%e,"profile search failed");
        status = "failed".into();
        errors = errors.max(1);
    }
    sqlx::query("UPDATE profile_search SET state=$2,finished_at=now(),errors=$3 WHERE run_key=$1")
        .bind(&key)
        .bind(status)
        .bind(errors as i32)
        .execute(db)
        .await?;
    lock.commit().await?;
    Ok(true)
}

fn queries(p: &Profile, src: &str, budget: usize) -> Vec<Query> {
    let mut terms = p.search_terms();
    if src == "github" {
        terms = terms.into_iter().map(|s| format!("\"{s}\"")).collect();
        terms.extend(p.topics.iter().map(|s| format!("topic:{s}")));
        terms.extend(p.languages.iter().map(|s| format!("language:{s}")));
    }
    let count = budget
        .min(terms.len())
        .min(if src == "github" { 6 } else { 3 });
    terms
        .into_iter()
        .take(count)
        .enumerate()
        .map(|(i, term)| Query {
            limit: (budget / count + usize::from(i < budget % count)).min(20),
            term,
            min_age: p.min_age,
            max_age: p.max_age,
            mode: "profile".into(),
        })
        .collect()
}

async fn source(
    db: &PgPool,
    c: &Config,
    run: i64,
    p: &Profile,
    src: &str,
    http: Http,
    build: CollectorFactory,
) -> Result<(Vec<RawProject>, bool)> {
    let adapter: Box<dyn SourceCollector> = if src == "github" {
        Box::new(Github::new(http, "https://api.github.com"))
    } else {
        match build(src, http, &c.scanner.rss) {
            Ok(adapter) => adapter,
            Err(_) => {
                // Do not expose potentially private adapter configuration in diagnostics.
                error(db, run, src, "cannot initialize profile source").await?;
                return Ok((Vec::new(), false));
            }
        }
    };
    let mut success = false;
    let mut rows = Vec::new();
    for q in queries(p, src, c.scanner.max_projects_per_source) {
        match adapter.collect(&q).await {
            Ok(got) => {
                success = true;
                if got.iter().any(|r| r.data["partial_errors"].is_array()) {
                    error(db, run, src, "incomplete profile results").await?;
                }
                rows.extend(got.into_iter().filter(|r| p.matches(r)));
            }
            Err(e) => {
                error(db, run, src, &e.to_string()).await?;
                // Http has already retried a failed connection three times.
                if e.downcast_ref::<reqwest::Error>()
                    .is_some_and(|e| e.is_connect() || e.is_timeout())
                    || e.to_string().contains("rate limited")
                {
                    break;
                }
            }
        }
    }
    Ok((rows, success))
}

pub(super) async fn collect(
    db: &PgPool,
    c: &Config,
    run: i64,
    p: &Profile,
    key: &str,
) -> Result<()> {
    collect_with(db, c, run, p, key, crate::sources::other::build).await
}

pub(super) async fn collect_with(
    db: &PgPool,
    c: &Config,
    run: i64,
    p: &Profile,
    key: &str,
    build: CollectorFactory,
) -> Result<()> {
    use futures_util::{StreamExt, TryStreamExt, stream};
    let http = Http::new()?;
    let sources = c
        .scanner
        .sources
        .iter()
        .filter(|s| p.accepts(s))
        .cloned()
        .collect::<Vec<_>>();
    let tasks = stream::iter(sources)
        .map(|src| {
            let http = http.clone();
            async move {
                let (rows, ok) = source(db, c, run, p, &src, http, build).await?;
                Ok::<_, anyhow::Error>((src, rows, ok))
            }
        })
        .buffer_unordered(4);
    let mut raw = vec![];
    let mut checked = Vec::new();
    let mut any_success = false;
    futures_util::pin_mut!(tasks);
    while let Some((src, mut rows, ok)) = tasks.try_next().await? {
        if ok {
            any_success = true;
            if let Some(candidate) = Checkpoint::new(p, &src, &rows) {
                checked.push(candidate);
            }
        }
        raw.append(&mut rows);
    }
    if !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM profile_search WHERE run_key=$1)",
    )
    .bind(key)
    .fetch_one(db)
    .await?
    {
        return Ok(());
    }
    persist(db, c, run, raw, None, true).await?;
    // A partial response is useful, but not a completed checkpoint. The common
    // commit path verifies persisted timestamps, current-attempt errors, settings
    // and the targeted queue key under the same settings lock.
    ensure!(any_success, "no profile source completed");
    commit_checkpoints_for(db, run, checked, Some(key)).await
}
