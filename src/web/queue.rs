//! Web commands only edit the worker's mailbox. The worker owns its checkpoint.
use super::{App, Error, Output};
use anyhow::Result;
use axum::{Json, Router, extract::State, http::StatusCode, routing::get};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::json;
use sqlx::PgConnection;
use std::collections::{HashMap, HashSet};

pub(super) fn router() -> Router<App> {
    Router::new().route("/api/queue", get(status).post(command))
}

#[derive(Default, sqlx::FromRow)]
pub(super) struct Control {
    pub(super) name: String,
    pub(super) online: bool,
    pub(super) paused: bool,
    pub(super) current_id: Option<i64>,
    current_started: Option<DateTime<Utc>>,
    last_error: Option<String>,
    durations: Vec<f64>,
    priority: Vec<i64>,
    retry: bool,
}

// A stale row must never authorize commands, even during a quick worker restart.
pub(super) async fn control(db: &mut PgConnection, lock: bool) -> Result<Control> {
    let suffix = if lock { " FOR UPDATE" } else { "" };
    let sql = format!(
        "SELECT name,paused,current_id,current_started,last_error,durations,priority,retry,
            heartbeat >= clock_timestamp() - interval '20 seconds' AND EXISTS (
                SELECT 1 FROM pg_locks WHERE pid = worker_pid AND locktype = 'advisory'
                AND classid=0 AND objid=190110346 AND objsubid=1 AND granted
                AND database=(SELECT oid FROM pg_database WHERE datname=current_database())
            ) AS online
         FROM batch_control ORDER BY heartbeat DESC LIMIT 1{suffix}"
    );
    Ok(sqlx::query_as(&sql)
        .fetch_optional(db)
        .await?
        .unwrap_or_else(|| Control {
            name: "catalog".into(),
            ..Default::default()
        }))
}

#[derive(Deserialize)]
struct Job {
    id: i64,
    #[serde(default)]
    attempts: u8,
    #[serde(default)]
    review: Option<crate::batch::Review>,
}

#[derive(Default, Deserialize)]
struct Snapshot {
    model: String,
    embedding: String,
    done: usize,
    total: usize,
    updated: Option<DateTime<Utc>>,
    pending: Vec<Job>,
    failed: Vec<Job>,
}

async fn snapshot(db: &mut PgConnection, name: &str) -> Result<Snapshot> {
    let row = sqlx::query_scalar::<_, sqlx::types::Json<Snapshot>>(
        "SELECT value FROM settings WHERE key=$1",
    )
    .bind(format!("ollama-batch/{name}"))
    .fetch_optional(db)
    .await?;
    Ok(row.map(|v| v.0).unwrap_or_default())
}

// Failed attempts cost time but do not count towards successful completions.
fn throughput(durations: &[f64]) -> Option<f64> {
    let seconds = durations.iter().map(|d| d.abs()).sum::<f64>();
    let done = durations.iter().filter(|d| **d > 0.0).count();
    if done > 0 && seconds.is_finite() {
        Some(done as f64 * 3600.0 / seconds)
    } else {
        None
    }
}

async fn status(State(a): State<App>) -> Output {
    let mut tx = a.db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let c = control(&mut tx, false).await?;
    let q = snapshot(&mut tx, &c.name).await?;
    let ids = q
        .pending
        .iter()
        .chain(&q.failed)
        .map(|j| j.id)
        .collect::<Vec<_>>();
    let rows = sqlx::query_as::<_, (i64, String, Vec<String>)>(
        "SELECT id,name,matches FROM projects WHERE id=ANY($1)",
    )
    .bind(ids)
    .fetch_all(&mut *tx)
    .await?;
    let profiles = sqlx::query_as::<_, (String, String)>(
        "SELECT id,settings->>'title' FROM profiles WHERE active ORDER BY settings->>'title',id",
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let projects: HashMap<_, _> = rows
        .into_iter()
        .map(|(id, name, matches)| (id, (name, matches)))
        .collect();
    let job = |j: &Job| {
        let name = projects.get(&j.id).map(|p| p.0.as_str()).unwrap_or("—");
        json!({"id":j.id,"name":name,"attempts":j.attempts,"review":j.review})
    };
    let mut counts = HashMap::new();
    let mut current = None;
    let mut waiting = Vec::new();
    for j in &q.pending {
        if c.current_id == Some(j.id) {
            let mut value = job(j);
            value["started"] = json!(c.current_started);
            current = Some(value);
            continue;
        }
        if let Some((_, matches)) = projects.get(&j.id) {
            for id in matches {
                *counts.entry(id.as_str()).or_insert(0usize) += 1;
            }
        }
        waiting.push(job(j));
    }
    let profiles = profiles.into_iter().map(|(id,title)| {
        json!({"id":id,"title":title,"count":counts.get(id.as_str()).copied().unwrap_or_default()})
    }).collect::<Vec<_>>();
    let failures = q.failed.iter().map(job).collect::<Vec<_>>();
    let rate = throughput(&c.durations);
    let eta = rate
        .filter(|_| c.online && !c.paused && !q.pending.is_empty())
        .map(|r| (3600.0 * q.pending.len() as f64 / r).ceil());
    Ok(Json(json!({
        "name":c.name,"online":c.online,"paused":c.paused,"model":q.model,
        "embedding":q.embedding,"total":q.total,"done":q.done,"pending":q.pending.len(),
        "reviews":q.pending.iter().filter(|j|j.review.is_some()).count(),"failed":q.failed.len(),"updated":q.updated,"current":current,
        "rate_per_hour":rate,"eta_seconds":eta,"last_error":c.last_error,
        "waiting":waiting,"failures":failures,"profiles":profiles,
        "commands":c.priority.len()+usize::from(c.retry)
    })))
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Pause,
    Resume,
    Retry,
    Prioritize { project_id: i64 },
    Profile { profile_id: String },
}

const STALE: Error = Error(StatusCode::CONFLICT, "No matching jobs. Refresh the queue.");

impl Control {
    fn prioritize(&mut self, queue: &Snapshot, targets: &HashSet<i64>) -> Result<usize, Error> {
        let mut ids: Vec<_> = queue
            .pending
            .iter()
            .map(|j| j.id)
            .filter(|id| Some(*id) != self.current_id && targets.contains(id))
            .collect();
        let count = ids.len();
        if count == 0 {
            return Err(STALE);
        }
        // Later commands win; retain the relative order of every other request.
        ids.extend(
            self.priority
                .iter()
                .copied()
                .filter(|id| !targets.contains(id)),
        );
        self.priority = ids;
        Ok(count)
    }
}

async fn command(State(a): State<App>, Json(action): Json<Action>) -> Output {
    let mut tx = a.db.begin().await?;
    let mut c = control(&mut tx, true).await?;
    if !c.online {
        return Err(Error(StatusCode::CONFLICT, "Queue worker offline"));
    }
    let count = match action {
        Action::Pause | Action::Resume => {
            c.paused = matches!(action, Action::Pause);
            0
        }
        Action::Retry => {
            let q = snapshot(&mut tx, &c.name).await?;
            if q.failed.is_empty() {
                return Err(STALE);
            }
            c.retry = true;
            q.failed.len()
        }
        Action::Prioritize { project_id } => {
            let q = snapshot(&mut tx, &c.name).await?;
            c.prioritize(&q, &HashSet::from([project_id]))?
        }
        Action::Profile { profile_id } => {
            let q = snapshot(&mut tx, &c.name).await?;
            let targets = sqlx::query_scalar::<_, i64>(
                "SELECT id FROM projects WHERE matches @> ARRAY[$1::text]
                 AND EXISTS (SELECT 1 FROM profiles WHERE id=$1 AND active)",
            )
            .bind(profile_id)
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .collect();
            c.prioritize(&q, &targets)?
        }
    };
    sqlx::query("UPDATE batch_control SET paused=$2, priority=$3, retry=$4 WHERE name=$1")
        .bind(c.name)
        .bind(c.paused)
        .bind(c.priority)
        .bind(c.retry)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(json!({"ok":true,"count":count})))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use sqlx::PgPool;

    #[test]
    fn rates_ignore_incomplete_attempts_but_include_the_time_spent() {
        assert_eq!(throughput(&[]), None);
        assert_eq!(throughput(&[-30.0]), None);
        assert_eq!(throughput(&[40.0, -20.0]), Some(60.0));
    }

    #[sqlx::test]
    async fn queue_api(db: PgPool) -> Result<()> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/api/queue", listener.local_addr()?);
        let app = crate::web::router(db.clone(), crate::config::Config::load()?);
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let http = reqwest::Client::new();
        let get = || async {
            http.get(&url)
                .send()
                .await?
                .error_for_status()?
                .json::<Value>()
                .await
        };
        let send = |body: Value| {
            http.post(&url)
                .header("X-ForgeGlimpse", "1")
                .json(&body)
                .send()
        };
        let pause = json!({"action":"pause"});
        assert_eq!(http.post(&url).json(&pause).send().await?.status(), 403);
        assert_eq!(get().await?["online"], false);
        assert_eq!(send(pause.clone()).await?.status(), 409);

        let checkpoint = json!({
            "model":"local","embedding":"test","done":1,"total":6,"completed":[6],
            "pending":[{"id":1},{"id":3},{"id":2},{"id":4}],"failed":[{"id":5,"attempts":3}]
        });
        sqlx::query("INSERT INTO settings(key,value) VALUES ('ollama-batch/test',$1)")
            .bind(&checkpoint)
            .execute(&db)
            .await?;
        sqlx::query("INSERT INTO profiles(id,settings) VALUES ('music','{\"title\":\"Music\"}')")
            .execute(&db)
            .await?;
        sqlx::query(
            "INSERT INTO projects(id,canonical,name,url,last_seen,current_data,score,matches)
            SELECT i,i::text,'test-'||i,'url',now(),'{}','{}',
                CASE WHEN i=4 THEN '{}'::text[] ELSE ARRAY['music'] END
            FROM generate_series(1,6) i",
        )
        .execute(&db)
        .await?;

        // Hold the lock on another connection just like a live worker.
        let mut worker = db.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock(190110346)")
            .execute(&mut *worker)
            .await?;
        let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&mut *worker)
            .await?;
        sqlx::query("INSERT INTO batch_control(name,heartbeat,worker_pid,current_id,current_started,durations)
            VALUES('test',now(),$1,1,now(),ARRAY[40,-20]::float8[])").bind(pid).execute(&db).await?;
        let d = get().await?;
        assert_eq!(d["name"], "test");
        assert_eq!(d["online"], true);
        assert_eq!(d["current"]["name"], "test-1");
        assert_eq!(d["pending"], 4);
        assert_eq!(d["waiting"][0]["id"], 3);
        assert_eq!(d["profiles"][0]["count"], 2);
        assert_eq!(d["failures"][0]["attempts"], 3);
        assert_eq!(d["eta_seconds"].as_f64(), Some(240.0));
        for id in [1, 5, 6, 42] {
            assert_eq!(
                send(json!({"action":"prioritize","project_id":id}))
                    .await?
                    .status(),
                409
            );
        }
        send(pause.clone()).await?.error_for_status()?;
        assert!(get().await?["eta_seconds"].is_null());
        for body in [
            json!({"action":"prioritize","project_id":4}),
            json!({"action":"profile","profile_id":"music"}),
            json!({"action":"profile","profile_id":"music"}),
            json!({"action":"retry"}),
            json!({"action":"resume"}),
        ] {
            send(body).await?.error_for_status()?;
        }
        let c = control(&mut worker, false).await?;
        assert!(!c.paused && c.retry);
        assert_eq!(c.priority, vec![3, 2, 4]);
        let saved: Value =
            sqlx::query_scalar("SELECT value FROM settings WHERE key='ollama-batch/test'")
                .fetch_one(&db)
                .await?;
        assert_eq!(saved, checkpoint);
        worker.rollback().await?;
        assert_eq!(get().await?["online"], false);
        assert_eq!(send(pause).await?.status(), 409);
        server.abort();
        Ok(())
    }
}
