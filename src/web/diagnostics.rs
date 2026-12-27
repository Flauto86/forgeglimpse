//! Only allowlisted reasons cross the API boundary. Source errors may include
//! third-party text, search terms, URLs and connection details.
use super::{App, Output, SOURCES};
use axum::{Json, Router, extract::State, routing::get};
use chrono::{DateTime, Utc};
use serde_json::json;
use std::collections::BTreeMap;

pub(super) fn router() -> Router<App> {
    Router::new().route("/api/diagnostics", get(read))
}

fn reason(source: &str, text: &str) -> &'static str {
    let text = text.to_ascii_lowercase();
    match text.as_str() {
        "reddit_token missing" if source == "reddit" => "reddit_token",
        "no rss feeds configured" if source == "rss" => "rss_config",
        "rss unavailable" if source == "rss" => "rss_unavailable",
        "invalid age window" => "age_window",
        "partial response" | "incomplete search results" | "incomplete profile results" => {
            "incomplete"
        }
        _ if text.contains("http 429") => "http_429",
        _ if text.contains("rate limited") => "rate_limit",
        _ if text.contains("http 422") => "http_422",
        _ if text.contains("http 401") => "http_401",
        _ if text.contains("http 403") => "http_403",
        _ if text.contains("http 404") => "http_404",
        _ if text.contains("http 5") => "upstream",
        _ if text.contains("timeout") || text.contains("timed out") => "timeout",
        _ if text.contains("error sending request") || text.contains("connect error") => "network",
        _ if text.contains("response limit") || text.contains("\"blob_size\"") => "size",
        _ if source == "github" && text.contains("\"releases\"") => "releases",
        _ if source == "github" && text.contains(": [string(") => "details",
        _ => "unknown",
    }
}

type Time = DateTime<Utc>;

async fn read(State(a): State<App>) -> Output {
    let config = a.c.effective(&a.db).await?;
    let mut tx = a.db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;

    // Mirror web::schedule. A one-project inspection never delays the full
    // scan. A completed periodic key is reused until the next UTC slot.
    let (next, periodic, started, running): (Time, Option<i64>, Option<Time>, bool) =
        sqlx::query_as(
            "WITH settings AS (
                SELECT make_interval(secs => $1::float8) AS span,
                       floor(extract(epoch FROM now())/$1)::bigint AS slot
             ), periodic AS (
                SELECT id, started_at FROM scan_runs
                WHERE run_key LIKE 'periodic-%' AND status <> 'running'
                ORDER BY started_at DESC,id DESC LIMIT 1
             )
             SELECT greatest(
                 now(),
                 (SELECT max(started_at) FROM scan_runs
                  WHERE status IN ('ok','partial') AND processed>1
                  AND run_key NOT LIKE 'inspect-%' AND run_key NOT LIKE 'profile-%') + span,
                 CASE WHEN EXISTS(
                     SELECT 1 FROM scan_runs WHERE status IN ('ok','partial')
                     AND run_key='periodic-'||$1::bigint||'-'||slot
                 ) THEN to_timestamp((slot+1)*$1) END
             ), id, started_at,
             EXISTS(SELECT 1 FROM scan_runs WHERE run_key LIKE 'periodic-%' AND status='running')
             FROM settings LEFT JOIN periodic ON true",
        )
        .bind((config.scanner.interval_minutes * 60) as f64)
        .fetch_one(&mut *tx)
        .await?;

    // source_status stores a single check per source. Manual inspections
    // overwrite that status, so keep scheduled errors separately. Associate
    // other checks only with their enclosing scan (scans share a lock).
    let rows = sqlx::query_as::<_, (String, String, Time, bool, Option<String>)>(
        "SELECT e.source,'periodic',r.started_at,true,left(e.message,512)
         FROM source_errors e JOIN scan_runs r ON r.id=e.run_id WHERE e.run_id=$1 AND e.id>r.attempt_error_floor
         UNION ALL
         SELECT s.source,coalesce(r.scope,'latest'),s.checked_at,s.status<>'ok',left(e.message,512)
         FROM source_status s
         LEFT JOIN LATERAL (
             SELECT id, attempt_error_floor, attempt_started_at, CASE WHEN run_key LIKE 'manual-%' OR run_key LIKE 'inspect-%'
                         THEN 'manual' ELSE 'latest' END AS scope
             FROM scan_runs
             WHERE started_at<=s.checked_at AND (finished_at IS NULL OR finished_at>=s.checked_at)
             AND run_key NOT LIKE 'profile-%'
             ORDER BY started_at DESC,id DESC LIMIT 1
         ) r ON true
         LEFT JOIN source_errors e ON e.run_id=r.id AND e.source=s.source AND e.id>r.attempt_error_floor
         WHERE (r.id IS NULL OR r.id <> $1 OR $1 IS NULL)
         AND (r.attempt_started_at IS NULL OR s.checked_at>=r.attempt_started_at)
         AND (s.status<>'ok' OR s.source='github')
         AND ($2::timestamptz IS NULL OR s.checked_at>=$2)",
    )
    .bind(periodic)
    .bind(started)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let mut groups = BTreeMap::new();
    for (source, scope, at, failed, message) in rows {
        if !SOURCES.contains(&source.as_str()) || !config.scanner.sources.contains(&source) {
            continue;
        }
        let reasons = groups
            .entry((source.clone(), scope, at))
            .or_insert_with(BTreeMap::new);
        if failed {
            *reasons
                .entry(reason(&source, message.as_deref().unwrap_or_default()))
                .or_insert(0_u64) += 1;
        }
    }
    let checks: Vec<_> = groups
        .into_iter()
        .map(|((source, scope, at), reasons)| {
            json!({"source":source,"scope":scope,"at":at,"reasons":reasons})
        })
        .collect();
    Ok(Json(json!({
        "next_at": (config.setup_complete && !running).then_some(next),
        "periodic_at":started, "running":running, "checks":checks
    })))
}
