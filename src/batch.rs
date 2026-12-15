//! Local snapshot analysis with an optional continuous queue for newly discovered projects.
use crate::{config::Llm, llm, model::RawProject};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, PgPool, types::Json};
use std::{collections::VecDeque, time::Duration};

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Job {
    id: i64,
    run: i64,
    #[serde(default)]
    attempts: u8,
}
#[derive(Serialize, Deserialize)]
struct Queue {
    total: usize,
    done: usize,
    #[serde(default)]
    completed: Vec<i64>,
    pending: VecDeque<Job>,
    failed: Vec<Job>,
    started: chrono::DateTime<chrono::Utc>,
    model: String,
    embedding: String,
    updated: chrono::DateTime<chrono::Utc>,
}
impl Queue {
    fn finish(&mut self, ok: bool) {
        let mut j = self.pending.pop_front().expect("pending job");
        if ok {
            self.completed.push(j.id);
            self.done += 1
        } else {
            j.attempts += 1;
            if j.attempts >= 3 {
                self.failed.push(j)
            } else {
                self.pending.push_back(j)
            }
        }
        self.updated = chrono::Utc::now();
    }
    async fn save(&self, db: &mut PgConnection, key: &str) -> Result<()> {
        sqlx::query("INSERT INTO settings(key,value) VALUES($1,$2) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
            .bind(key).bind(Json(self)).execute(db).await?;
        Ok(())
    }

    fn known(&self) -> Vec<i64> {
        self.completed
            .iter()
            .copied()
            .chain(self.pending.iter().chain(&self.failed).map(|j| j.id))
            .collect()
    }

    // Older batches only persisted a count of successful jobs. Recover the original
    // membership before appending anything. Existing jobs keep their pinned snapshot.
    async fn upgrade(&mut self, db: &mut PgConnection) -> Result<()> {
        if self.completed.len() == self.done {
            return Ok(());
        }
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT id FROM projects WHERE first_seen <= $1 AND NOT (id=ANY($2)) ORDER BY id",
        )
        .bind(self.started)
        .bind(self.known())
        .fetch_all(&mut *db)
        .await?;
        ensure!(
            self.completed.len() + ids.len() == self.done,
            "cannot identify completed jobs from the previous catalog snapshot"
        );
        self.completed.extend(ids);
        Ok(())
    }

    // This method and finish() always run on the same task. Only the connection
    // holding the session lock writes checkpoints, including while inference runs.
    async fn discover(&mut self, db: &mut PgConnection, key: &str) -> Result<usize> {
        let jobs = sqlx::query_as::<_, (i64, i64)>(
            "SELECT p.id, s.run_id FROM projects p LEFT JOIN watchlist w USING(canonical)
             JOIN LATERAL (SELECT run_id FROM project_snapshots WHERE project_id=p.id
                ORDER BY fetched_at DESC,run_id DESC LIMIT 1) s ON true
             WHERE NOT (p.id=ANY($1::bigint[]))
             ORDER BY w.canonical IS NOT NULL DESC, (p.score->>'total')::int DESC, p.id",
        )
        .bind(self.known())
        .fetch_all(&mut *db)
        .await?;
        let added = jobs.len();
        if added > 0 {
            self.pending.extend(jobs.into_iter().map(|(id, run)| Job {
                id,
                run,
                attempts: 0,
            }));
            self.total += added;
            self.updated = chrono::Utc::now();
            self.save(db, key).await?;
            tracing::info!(
                added,
                total = self.total,
                remaining = self.pending.len(),
                "catalog jobs added"
            );
        }
        Ok(added)
    }

    async fn wait<T>(
        &mut self,
        db: &mut PgConnection,
        key: &str,
        timer: &mut Option<tokio::time::Interval>,
        task: impl std::future::Future<Output = T>,
    ) -> Result<T> {
        let Some(timer) = timer else {
            return Ok(task.await);
        };
        tokio::pin!(task);
        loop {
            tokio::select! {
                value=&mut task => return Ok(value),
                _=timer.tick()=>{self.discover(db,key).await?;}
            }
        }
    }
}
async fn load(db: &mut PgConnection, key: &str, c: &Llm, follow: bool) -> Result<Queue> {
    if let Some(Json(mut q)) =
        sqlx::query_scalar::<_, Json<Queue>>("SELECT value FROM settings WHERE key=$1")
            .bind(key)
            .fetch_optional(&mut *db)
            .await?
    {
        ensure!(
            q.model == c.model && q.embedding == c.embedding_model,
            "model changed, restore original settings"
        );
        if follow {
            q.upgrade(db).await?;
            if q.discover(db, key).await? == 0 {
                q.save(db, key).await?;
            }
        }
        return Ok(q);
    }
    let mut q = Queue {
        total: 0,
        done: 0,
        completed: vec![],
        pending: VecDeque::new(),
        failed: vec![],
        started: chrono::Utc::now(),
        model: c.model.clone(),
        embedding: c.embedding_model.clone(),
        updated: chrono::Utc::now(),
    };
    if q.discover(db, key).await? == 0 {
        ensure!(follow, "empty catalogue");
        q.save(db, key).await?;
    }
    Ok(q)
}
async fn process(db: &PgPool, c: &Llm, j: &Job) -> Result<()> {
    let Json(mut r) = sqlx::query_scalar::<_, Json<RawProject>>(
        "SELECT raw_data FROM project_snapshots WHERE project_id=$1 AND run_id=$2",
    )
    .bind(j.id)
    .bind(j.run)
    .fetch_one(db)
    .await?;
    tracing::info!(
        project = j.id,
        stage = "utility+commercial",
        attempt = j.attempts + 1,
        "local analysis"
    );
    llm::analyze(db, c, j.id, &r).await?;
    if !c.embedding_model.is_empty() {
        let fp = format!("snapshot:{}:{}", j.run, c.embedding_model);
        if !sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM project_analyses WHERE project_id=$1 AND task='embedding' AND fingerprint=$2)").bind(j.id).bind(&fp).fetch_one(db).await?{
 tracing::info!(project=j.id,stage="embedding","local vector");
 llm::embedding(c,&mut r).await?;
 let version=r.data["embedding_model"].as_str().context("no embedding model")?;
 let vector=&r.data["embedding"];
 let mut tx=db.begin().await?;
 sqlx::query("INSERT INTO project_analyses(project_id,task,provider,model,version,input,result,fingerprint)
 VALUES($1,'embedding','ollama',$2,'embedding/1',$3,$4,$5) ON CONFLICT DO NOTHING")
 .bind(j.id).bind(version).bind(json!({"url":r.url,"source":r.source,"fetched_at":r.fetched_at,"run_id":j.run,"vector":vector}))
 .bind(json!({"dimensions":vector.as_array().map(Vec::len)})).bind(&fp).execute(&mut *tx).await?;
 // Preserve the historical facts and any fresher observation from the periodic scanner.
 sqlx::query("UPDATE projects SET current_data=jsonb_set(current_data,'{data}',(current_data->'data') || $2::jsonb)
 WHERE id=$1 AND current_data->>'fetched_at'=$3")
 .bind(j.id).bind(json!({"embedding":vector,"embedding_model":version})).bind(serde_json::to_value(r.fetched_at)?.as_str()).execute(&mut *tx).await?;
 tx.commit().await?;
 }
    }
    Ok(())
}
pub async fn run(db: &PgPool, c: Llm, name: &str, retry: bool) -> Result<()> {
    run_queue(db, c, name, retry, None).await
}

pub async fn follow(db: &PgPool, c: Llm, name: &str, retry: bool) -> Result<()> {
    run_queue(db, c, name, retry, Some(Duration::from_secs(15))).await
}
async fn run_queue(
    db: &PgPool,
    mut c: Llm,
    name: &str,
    retry: bool,
    poll: Option<Duration>,
) -> Result<()> {
    ensure!(c.provider == "ollama", "local Ollama only");
    ensure!(
        !name.is_empty()
            && name.len() <= 64
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)),
        "invalid batch name"
    );
    c.enabled = true;
    c.timeout_seconds = 900;
    let key = format!("ollama-batch/{name}");
    // A dedicated connection owns the session lock. Never return a held lock to the pool.
    let mut lock = db.acquire().await?.detach();
    ensure!(
        sqlx::query_scalar::<_, bool>("SELECT pg_try_advisory_lock(190110346)")
            .fetch_one(&mut lock)
            .await?,
        "another batch is active"
    );
    let mut q = load(&mut lock, &key, &c, poll.is_some()).await?;
    if retry {
        for mut job in q.failed.drain(..) {
            job.attempts = 0;
            q.pending.push_back(job)
        }
        q.save(&mut lock, &key).await?;
    }
    tracing::info!(batch=name,total=q.total,done=q.done,model=%q.model,"local batch ready");
    let mut streak = 0u32;
    let mut timer = poll.map(|period| {
        let mut t = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
        t.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        t
    });
    loop {
        let Some(j) = q.pending.front().cloned() else {
            let Some(t) = &mut timer else { break };
            t.tick().await;
            q.discover(&mut lock, &key).await?;
            continue;
        };
        sqlx::query("SELECT 1").execute(&mut lock).await?;
        let result = q
            .wait(&mut lock, &key, &mut timer, process(db, &c, &j))
            .await?;
        if let Err(e) = &result {
            tracing::warn!(project=j.id,error=%e,"analysis incomplete");
            streak = streak.saturating_add(1)
        } else {
            streak = 0
        }
        q.finish(result.is_ok());
        q.save(&mut lock, &key).await?;
        tracing::info!(
            batch = name,
            done = q.done,
            remaining = q.pending.len(),
            failed = q.failed.len(),
            "saved progress"
        );
        if streak > 0 && !q.pending.is_empty() {
            let pause = tokio::time::sleep(Duration::from_secs((5u64 << streak.min(7)).min(600)));
            q.wait(&mut lock, &key, &mut timer, pause).await?;
        }
    }
    tracing::info!(
        batch = name,
        done = q.done,
        failed = q.failed.len(),
        "batch finished"
    );
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[sqlx::test]
    async fn resume(db: PgPool) -> Result<()> {
        let c = crate::config::Config::load()?.llm;
        let run = sqlx::query_scalar("INSERT INTO scan_runs(run_key) VALUES('a') RETURNING id")
            .fetch_one(&db)
            .await?;
        let cfg = crate::config::Config::load()?;
        for name in ["a", "b"] {
            let r = RawProject::new(
                "github",
                name,
                &format!("https://github.com/test/{name}"),
                "test",
            );
            crate::store::record(&db, &cfg, run, &[r], &[]).await?;
        }
        let mut conn = db.acquire().await?;
        let mut q = load(&mut conn, "test", &c, false).await?;
        let first = q.pending[0].id;
        q.finish(false);
        q.finish(true);
        q.save(&mut conn, "test").await?;
        let mut q = load(&mut conn, "test", &c, false).await?;
        assert_eq!(q.done, 1);
        assert_eq!(q.pending[0].id, first);
        q.finish(false);
        q.finish(false);
        assert!(q.pending.is_empty());
        assert_eq!(q.failed.len(), 1);
        Ok(())
    }

    async fn add(db: &PgPool, name: &str, scan: &str) -> Result<(i64, i64)> {
        let cfg = crate::config::Config::load()?;
        let run = sqlx::query_scalar("INSERT INTO scan_runs(run_key) VALUES($1) RETURNING id")
            .bind(scan)
            .fetch_one(db)
            .await?;
        let r = RawProject::new(
            "github",
            name,
            &format!("https://github.com/test/{name}"),
            "test",
        );
        let (id, _, _) = crate::store::record(db, &cfg, run, &[r], &[]).await?;
        Ok((id, run))
    }

    #[sqlx::test]
    async fn upgrade_preserves_prior_order_attempts_and_snapshots(db: PgPool) -> Result<()> {
        let c = crate::config::Config::load()?.llm;
        for name in ["a", "b", "c"] {
            add(&db, name, name).await?;
        }
        let mut conn = db.acquire().await?;
        let mut q = load(&mut conn, "old", &c, false).await?;
        let first = q.pending[0].clone();
        q.finish(true);
        let mut failed = q.pending.pop_front().unwrap();
        failed.attempts = 3;
        q.failed.push(failed.clone());
        q.pending[0].attempts = 1;
        let pending = q.pending[0].clone();
        q.save(&mut conn, "old").await?;
        sqlx::query("UPDATE settings SET value=value-'completed' WHERE key='old'")
            .execute(&db)
            .await?;
        for name in ["a", "b", "c", "d"] {
            add(&db, name, &format!("repeat-{name}")).await?;
        }
        let (new, latest) = add(&db, "d", "newer").await?;
        let fixed = load(&mut conn, "old", &c, false).await?;
        assert_eq!(fixed.total, 3);
        let mut q = load(&mut conn, "old", &c, true).await?;
        assert_eq!(q.completed, [first.id]);
        assert_eq!(q.done, 1);
        assert_eq!(q.total, 4);
        assert_eq!((q.failed[0].id, q.failed[0].attempts), (failed.id, 3));
        assert_eq!(
            (q.pending[0].id, q.pending[0].run, q.pending[0].attempts),
            (pending.id, pending.run, 1)
        );
        assert_eq!((q.pending[1].id, q.pending[1].run), (new, latest));
        q.finish(true);
        q.finish(true);
        q.save(&mut conn, "old").await?;
        let q = load(&mut conn, "old", &c, true).await?;
        assert_eq!(
            (q.total, q.done, q.pending.len(), q.failed.len()),
            (4, 3, 0, 1)
        );
        Ok(())
    }

    async fn wait_for(db: &PgPool, total: usize, done: usize) -> Result<Queue> {
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                if let Some(Json(q)) = sqlx::query_scalar::<_, Json<Queue>>(
                    "SELECT value FROM settings WHERE key='ollama-batch/live'",
                )
                .fetch_optional(db)
                .await?
                    && q.total == total
                    && q.done == done
                {
                    return Ok(q);
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await?
    }

    #[sqlx::test]
    async fn follows_empty_busy_and_drained_catalog(db: PgPool) -> Result<()> {
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};
        let server = MockServer::start().await;
        let mut c = crate::config::Config::load()?.llm;
        c.model = "local".into();
        c.embedding_model.clear();
        c.models.clear();
        c.base_url = server.uri();
        let value = json!({"inference":"a","unknown":"b","hypothesis":"c","checks":"d"});
        Mock::given(path("/api/tags"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"models":[{"name":"local","digest":"123"}]})),
            )
            .mount(&server)
            .await;
        Mock::given(path("/api/chat"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"message":{"content":value.to_string()}})),
            )
            .expect(6)
            .mount(&server)
            .await;
        let pool = db.clone();
        let cfg = c.clone();
        let worker = tokio::spawn(async move {
            run_queue(&pool, cfg, "live", false, Some(Duration::from_millis(35))).await
        });
        wait_for(&db, 0, 0).await?;
        assert!(run(&db, c.clone(), "other", false).await.is_err());
        // Hold the analysis in flight without relying on the machine's speed.
        let mut block = db.begin().await?;
        sqlx::query("LOCK TABLE project_analyses IN ACCESS EXCLUSIVE MODE")
            .execute(&mut *block)
            .await?;
        let (a, run_id) = add(&db, "first", "one").await?;
        wait_for(&db, 1, 0).await?;
        let (b, _) = add(&db, "second", "two").await?;
        let busy = wait_for(&db, 2, 0).await?;
        assert_eq!(
            (busy.pending[0].id, busy.pending[0].run, busy.pending[1].id),
            (a, run_id, b)
        );
        block.commit().await?;
        wait_for(&db, 2, 2).await?;
        add(&db, "first", "repeat").await?;
        let (third, _) = add(&db, "third", "three").await?;
        let drained = wait_for(&db, 3, 3).await?;
        assert_eq!(drained.completed, [a, b, third]);
        assert!(drained.pending.is_empty() && !worker.is_finished());
        worker.abort();
        let _ = worker.await;
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM project_analyses")
                .fetch_one(&db)
                .await?,
            6
        );
        Ok(())
    }
}
