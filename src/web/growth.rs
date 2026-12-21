use super::{App, Error, Output, queue};
use crate::growth;
use axum::{Json, Router, extract::State, http::StatusCode, routing::get};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;

pub(super) fn router() -> Router<App> {
    Router::new().route("/api/growth", get(read).post(save))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Limit {
    limit: u16,
}

async fn save(State(a): State<App>, Json(v): Json<Limit>) -> Output {
    if !matches!(v.limit, 50 | 100) {
        return Err(Error(StatusCode::BAD_REQUEST, "Expected 50 or 100"));
    }
    sqlx::query("INSERT INTO settings(key,value) VALUES($1,$2) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
        .bind(growth::LIMIT_KEY).bind(json!(v.limit)).execute(&a.db).await?;
    Ok(Json(json!({"ok":true,"limit":v.limit})))
}

async fn read(State(a): State<App>) -> Output {
    let active = crate::scan::activity::enabled(&a.c.effective(&a.db).await?);
    let mut tx = a.db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let c = queue::control(&mut tx, false).await?;
    let mut ranks = growth::rankings(&mut tx).await?;
    let snapshot = sqlx::query_scalar::<_, Value>("SELECT value FROM settings WHERE key=$1")
        .bind(format!("ollama-batch/{}", c.name))
        .fetch_optional(&mut *tx)
        .await?;
    let metrics=sqlx::query_scalar::<_,Value>(
        "SELECT jsonb_build_object('enabled',$1::boolean,'total',q.total,'due',q.due,
          'state',c.state,'next_at',CASE WHEN q.total>0 THEN greatest(c.next_at,h.available_at,q.first_due,now()) END,
          'remaining',CASE WHEN c.reset_at>now() THEN c.remaining END,'reset_at',c.reset_at)
        FROM github_activity_clock c JOIN readme_hosts h ON h.site='api.github.com'
        CROSS JOIN (SELECT count(*) AS total,count(*) FILTER(WHERE due<=now()) AS due,
            min(due) AS first_due FROM github_activity_queue) q")
        .bind(active).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    if let Some(q) = snapshot {
        let mut statuses = HashMap::new();
        for (key, status) in [
            ("completed", "done"),
            ("failed", "failed"),
            ("pending", "pending"),
        ] {
            if let Some(ids) = q[key].as_array() {
                for job in ids {
                    if let Some(id) = job.as_i64().or_else(|| job["id"].as_i64()) {
                        statuses.insert(id, status);
                    }
                }
            }
        }
        if c.online
            && let Some(id) = c.current_id
        {
            statuses.insert(id, "current");
        }
        for p in &mut ranks.picks {
            if let Some(status) = statuses.get(&p.id) {
                p.status = status;
            }
        }
    }
    let mut out = json!(ranks);
    out["activity_queue"] = metrics;
    out["online"] = json!(c.online);
    out["paused"] = json!(c.paused);
    Ok(Json(out))
}
