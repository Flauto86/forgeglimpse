//! Local-only revisions for the continuous worker. The checkpoint owns the IDs;
//! the database owns the latest request, so a second edit during inference survives.
use super::*;
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Review {
    pub revision: i64,
    pub reason: String,
    pub tasks: Vec<String>,
}
impl Queue {
    pub(super) async fn reviews(&mut self, db: &mut PgConnection, key: &str) -> Result<usize> {
        if self.completed.is_empty() {
            return Ok(0);
        }
        let rows = sqlx::query_as::<_, (i64, i64, i64, String, Vec<String>)>(
            "SELECT r.project_id,s.run_id,r.revision,r.reason,r.tasks
             FROM local_reviews r JOIN projects p ON p.id=r.project_id
             LEFT JOIN watchlist w USING(canonical)
             JOIN LATERAL (SELECT run_id FROM project_snapshots WHERE project_id=p.id
                         ORDER BY fetched_at DESC,run_id DESC LIMIT 1) s ON true
             WHERE r.completed_at IS NULL AND r.project_id=ANY($1)
             ORDER BY w.canonical IS NOT NULL DESC, cardinality(p.matches)>0 DESC,
                      (p.score->>'total')::int DESC NULLS LAST,r.requested_at,p.id",
        )
        .bind(&self.completed)
        .fetch_all(&mut *db)
        .await?;
        if rows.is_empty() {
            return Ok(0);
        }
        let ids = rows.iter().map(|x| x.0).collect::<HashSet<_>>();
        self.completed.retain(|id| !ids.contains(id));
        self.done = self.completed.len();
        self.pending.extend(
            rows.into_iter()
                .map(|(id, run, revision, reason, tasks)| Job {
                    id,
                    run,
                    attempts: 0,
                    review: Some(Review {
                        revision,
                        reason,
                        tasks,
                    }),
                }),
        );
        ensure!(
            self.total == self.done + self.failed.len() + self.pending.len(),
            "invalid review checkpoint"
        );
        self.updated = chrono::Utc::now();
        self.save(db, key).await?;
        tracing::info!(added = ids.len(), "local reviews queued");
        Ok(ids.len())
    }
}

pub(super) async fn process(db: &PgPool, c: &Llm, j: &Job) -> Result<()> {
    // Take the newest evidence and revision together. Later edits must not be
    // acknowledged by this job. A crash after saving the result is replay-safe.
    let row = sqlx::query_as::<_, (i64, String, Vec<String>, Json<RawProject>)>(
        "SELECT r.revision,r.reason,r.tasks,p.current_data FROM local_reviews r
         JOIN projects p ON p.id=r.project_id WHERE r.project_id=$1 AND r.completed_at IS NULL",
    )
    .bind(j.id)
    .fetch_optional(db)
    .await?;
    let Some((revision, reason, tasks, Json(raw))) = row else {
        return Ok(());
    };
    let review = Review {
        revision,
        reason,
        tasks,
    };
    tracing::info!(
        project = j.id,
        revision,
        reason = review.reason,
        attempt = j.attempts + 1,
        "local review"
    );
    llm::quality::analyze(db, c, j.id, &raw, j.attempts, Some(&review))
        .await
        .context("Ollama / chat")?;
    sqlx::query("UPDATE local_reviews SET completed_at=clock_timestamp() WHERE project_id=$1 AND revision=$2")
        .bind(j.id).bind(revision).execute(db).await?;
    Ok(())
}
