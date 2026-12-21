//! Requeue only flagged catalog projects. A successful half and its vector stay cached.
use super::*;
use crate::llm::quality;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

pub async fn repair(db: &PgPool, c: &Llm, name: &str, apply: bool) -> Result<()> {
    ensure!(c.provider == "ollama", "local Ollama only");
    let key = format!("ollama-batch/{name}");
    let mut tx = db.begin().await?;
    if apply {
        ensure!(
            sqlx::query_scalar::<_, bool>("SELECT pg_try_advisory_xact_lock(190110346)")
                .fetch_one(&mut *tx)
                .await?,
            "stop batch before applying"
        );
    } else {
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
    }
    let Json(mut q) =
        sqlx::query_scalar::<_, Json<Queue>>("SELECT value FROM settings WHERE key=$1")
            .bind(&key)
            .fetch_one(&mut *tx)
            .await?;
    ensure!(
        q.model == c.model && q.embedding == c.embedding_model,
        "wrong batch model"
    );
    ensure!(
        q.done == q.completed.len()
            && q.total == q.known().len()
            && q.total == q.known().into_iter().collect::<HashSet<_>>().len(),
        "inconsistent checkpoint"
    );
    let mut bad = BTreeMap::new();
    let mut reasons = BTreeMap::new();
    for task in quality::TASKS {
        // Inspect only the most recent answer of the configured local model.
        // Recover the pinned observation from its original timestamp, not today's project.
        let rows = sqlx::query_as::<_, (i64, String, Value, Value)>(
            "SELECT DISTINCT ON (project_id) project_id,version,input,result FROM project_analyses
             WHERE project_id=ANY($1) AND task=$2 AND provider='ollama'
             AND split_part(model,'@',1) IN ($3,$3||':latest') ORDER BY project_id,id DESC",
        )
        .bind(&q.completed)
        .bind(task)
        .bind(quality::model(c, task))
        .fetch_all(&mut *tx)
        .await?;
        ensure!(
            rows.len() == q.done,
            "missing local {task} result in completed set; check model and batch"
        );
        for (id, v, i, r) in rows {
            if let Some(reason) = quality::problem(&v, &i, &r) {
                let ts = i["observations"]["fetched_at"]
                    .as_str()
                    .context("missing observation timestamp")?
                    .to_owned();
                if let Some(prev) = bad.insert(id, ts.clone()) {
                    ensure!(prev == ts, "conflicting observations for {id}")
                }
                *reasons.entry(format!("{task}/{reason}")).or_insert(0usize) += 1;
            }
        }
    }
    let ids: Vec<_> = bad.keys().copied().collect();
    let times: Vec<_> = bad.values().cloned().collect();
    let pins=sqlx::query_as::<_,(i64,i64)>("SELECT s.project_id,s.run_id FROM project_snapshots s
        JOIN unnest($1::bigint[],$2::text[]) p(id,ts) ON p.id=s.project_id AND p.ts=s.raw_data->>'fetched_at'
        ORDER BY s.project_id").bind(&ids).bind(&times).fetch_all(&mut *tx).await?;
    ensure!(
        pins.iter().map(|x| x.0).eq(ids.iter().copied()),
        "missing or ambiguous pinned snapshots"
    );
    let failed = q.failed.len();
    let pending = q.pending.len();
    q.retry_failed();
    q.completed.retain(|id| !bad.contains_key(id));
    q.done = q.completed.len();
    q.pending.extend(pins.into_iter().map(|(id, run)| Job {
        id,
        run,
        attempts: 0,
        review: None,
    }));
    ensure!(
        q.total == q.done + q.pending.len(),
        "inconsistent repair plan"
    );
    if apply && (!ids.is_empty() || failed > 0) {
        q.updated = chrono::Utc::now();
        q.save(&mut tx, &key).await?;
    }
    tx.commit().await?;
    println!(
        "{}",
        json!({"apply":apply,"total":q.total,"unchanged":q.done,"existing_pending":pending,"failed":failed,"flagged":ids.len(),"reasons":reasons,"pending":q.pending.len()})
    );
    Ok(())
}
