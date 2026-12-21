use super::*;
use sqlx::Connection;
use std::collections::HashMap;

pub(super) enum Event {
    Claim,
    Tick,
    Finished {
        failure: Option<String>,
        seconds: f64,
    },
}

impl Queue {
    pub(super) fn retry_failed(&mut self) {
        for mut job in self.failed.drain(..) {
            job.attempts = 0;
            self.pending.push_back(job);
        }
    }

    // The web app can request changes but never writes a checkpoint. Apply and
    // acknowledge commands together so a crash cannot lose a priority/retry.
    pub(super) async fn sync(
        &mut self,
        db: &mut PgConnection,
        key: &str,
        event: Event,
    ) -> Result<Option<Job>> {
        let name = key
            .strip_prefix("ollama-batch/")
            .context("missing batch name")?;
        let mut tx = db.begin().await?;
        let (paused, priority, retry, active) = sqlx::query_as::<_,(bool,Vec<i64>,bool,Option<i64>)>(
            "SELECT paused, priority, retry, current_id FROM batch_control WHERE name=$1 FOR UPDATE"
        ).bind(name).fetch_one(&mut *tx).await?;
        let finished = matches!(event, Event::Finished { .. });
        if retry {
            self.retry_failed();
        }
        if !priority.is_empty() {
            let ranks: HashMap<_, _> = priority
                .iter()
                .enumerate()
                .map(|(i, id)| (*id, i))
                .collect();
            let skip = usize::from(!finished && active.is_some());
            self.pending.make_contiguous()[skip..]
                .sort_by_key(|j| ranks.get(&j.id).copied().unwrap_or(usize::MAX));
        }
        if finished || retry || !priority.is_empty() {
            self.updated = chrono::Utc::now();
            self.save(&mut tx, key).await?;
        }
        let job = if matches!(event, Event::Claim) && !paused {
            self.pending.front().cloned()
        } else {
            None
        };
        let (sample, error) = if let Event::Finished {
            ref failure,
            seconds,
        } = event
        {
            let msg = failure
                .as_ref()
                .zip(active)
                .map(|(stage, id)| format!("#{id} · {stage}"));
            (
                Some(seconds.max(0.001) * if failure.is_none() { 1.0 } else { -1.0 }),
                msg,
            )
        } else {
            (None, None)
        };
        sqlx::query("UPDATE batch_control SET heartbeat=clock_timestamp(),priority='{}',retry=false,
            current_id=CASE WHEN $2 THEN current_id ELSE $3 END,
            current_started=CASE WHEN $2 THEN current_started WHEN $3::bigint IS NOT NULL THEN clock_timestamp() END,
            durations=CASE WHEN $4::float8 IS NULL THEN durations ELSE array_prepend($4,durations[1:19]) END,
            last_error=CASE WHEN $4::float8 IS NULL THEN last_error WHEN $4<0 THEN $5 ELSE NULL END
            WHERE name=$1")
            .bind(name).bind(matches!(event,Event::Tick)).bind(job.as_ref().map(|j|j.id)).bind(sample)
            .bind(error).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(job)
    }
}

pub(super) async fn register(db: &mut PgConnection, name: &str) -> Result<()> {
    sqlx::query("INSERT INTO batch_control(name,heartbeat,worker_pid) VALUES($1,clock_timestamp(),pg_backend_pid())
        ON CONFLICT(name) DO UPDATE SET heartbeat=excluded.heartbeat,worker_pid=excluded.worker_pid,
        current_id=NULL,current_started=NULL")
        .bind(name).execute(db).await?;
    Ok(())
}
