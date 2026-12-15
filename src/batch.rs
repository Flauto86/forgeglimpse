//! Finite, resumable local pass over snapshots that existed when the batch began.
use crate::{config::Llm, llm, model::RawProject};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgPool, types::Json};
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
    async fn save(&self, db: &PgPool, key: &str) -> Result<()> {
        sqlx::query("INSERT INTO settings(key,value) VALUES($1,$2) ON CONFLICT(key) DO UPDATE SET value=excluded.value").bind(key).bind(Json(self)).execute(db).await?;
        Ok(())
    }
}
async fn load(db: &PgPool, key: &str, c: &Llm) -> Result<Queue> {
    if let Some(Json(q)) =
        sqlx::query_scalar::<_, Json<Queue>>("SELECT value FROM settings WHERE key=$1")
            .bind(key)
            .fetch_optional(db)
            .await?
    {
        ensure!(
            q.model == c.model && q.embedding == c.embedding_model,
            "model changed, restore original settings"
        );
        return Ok(q);
    }
    let jobs=sqlx::query_as::<_,(i64,i64)>(
 "SELECT p.id, (SELECT run_id FROM project_snapshots WHERE project_id=p.id ORDER BY fetched_at DESC,run_id DESC LIMIT 1)
 FROM projects p LEFT JOIN watchlist w USING(canonical)
 ORDER BY w.canonical IS NOT NULL DESC, (p.score->>'total')::int DESC, p.id").fetch_all(db).await?;
    ensure!(!jobs.is_empty(), "empty catalogue");
    let q = Queue {
        total: jobs.len(),
        done: 0,
        pending: jobs
            .into_iter()
            .map(|(id, run)| Job {
                id,
                run,
                attempts: 0,
            })
            .collect(),
        failed: vec![],
        started: chrono::Utc::now(),
        model: c.model.clone(),
        embedding: c.embedding_model.clone(),
        updated: chrono::Utc::now(),
    };
    q.save(db, key).await?;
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
pub async fn run(db: &PgPool, mut c: Llm, name: &str, retry: bool) -> Result<()> {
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
    let mut q = load(db, &key, &c).await?;
    if retry {
        for mut job in q.failed.drain(..) {
            job.attempts = 0;
            q.pending.push_back(job)
        }
        q.save(db, &key).await?;
    }
    tracing::info!(batch=name,total=q.total,done=q.done,model=%q.model,"local batch ready");
    let mut streak = 0u32;
    while let Some(j) = q.pending.front().cloned() {
        sqlx::query("SELECT 1").execute(&mut lock).await?;
        let result = process(db, &c, &j).await;
        if let Err(e) = &result {
            tracing::warn!(project=j.id,error=%e,"analysis incomplete");
            streak = streak.saturating_add(1)
        } else {
            streak = 0
        }
        q.finish(result.is_ok());
        q.save(db, &key).await?;
        tracing::info!(
            batch = name,
            done = q.done,
            remaining = q.pending.len(),
            failed = q.failed.len(),
            "saved progress"
        );
        if streak > 0 && !q.pending.is_empty() {
            tokio::time::sleep(Duration::from_secs((5u64 << streak.min(7)).min(600))).await;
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
        let mut q = load(&db, "test", &c).await?;
        let first = q.pending[0].id;
        q.finish(false);
        q.finish(true);
        q.save(&db, "test").await?;
        let mut q = load(&db, "test", &c).await?;
        assert_eq!(q.done, 1);
        assert_eq!(q.pending[0].id, first);
        q.finish(false);
        q.finish(false);
        assert!(q.pending.is_empty());
        assert_eq!(q.failed.len(), 1);
        Ok(())
    }
}
