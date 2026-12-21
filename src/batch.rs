//! Local snapshot analysis with an optional continuous queue for newly discovered projects.
mod control;
mod repair;
mod review;
use crate::{config::Llm, llm, model::RawProject};
use anyhow::{Context, Result, ensure};
use control::Event;
pub use repair::repair;
pub(crate) use review::Review;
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    review: Option<Review>,
}
#[derive(Serialize, Deserialize)]
struct Queue {
    total: usize,
    done: usize,
    #[serde(default)]
    completed: Vec<i64>,
    pending: VecDeque<Job>,
    failed: Vec<Job>,
    // Explicit user choices survive both refreshes and restarts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    manual: Vec<i64>,
    #[serde(skip)]
    growth: Vec<i64>,
    #[serde(skip)]
    reorder: bool,
    started: chrono::DateTime<chrono::Utc>,
    model: String,
    embedding: String,
    updated: chrono::DateTime<chrono::Utc>,
}
impl Queue {
    fn finish(&mut self, ok: bool) {
        let mut j = self.pending.pop_front().expect("pending job");
        self.manual.retain(|id| *id != j.id);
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
                review: None,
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

    async fn refresh_growth(&mut self, db: &mut PgConnection) -> Result<()> {
        if self.pending.len() < 2 {
            self.growth.clear();
            return Ok(());
        }
        self.growth = crate::growth::rankings(db)
            .await?
            .picks
            .into_iter()
            .map(|p| p.id)
            .collect();
        let alternatives: Vec<i64> = sqlx::query_scalar(
            "SELECT project_id FROM radar_projects
            WHERE active AND NOT (project_id=ANY($1)) AND NOT EXISTS (SELECT FROM radar_latest l
            WHERE l.project_id=radar_projects.project_id AND l.feature='' AND l.decision='reject')
            ORDER BY kind='direct' DESC,first_seen DESC,project_id",
        )
        .bind(&self.growth)
        .fetch_all(&mut *db)
        .await?;
        self.growth.extend(alternatives);
        self.reorder = true;
        Ok(())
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
        let mut beat = tokio::time::interval(Duration::from_secs(3));
        beat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        beat.tick().await;
        tokio::pin!(task);
        loop {
            tokio::select! {
                value=&mut task => return Ok(value),
                _=timer.tick()=>{
                    self.discover(db,key).await?;
                    self.reviews(db,key).await?;
                    self.refresh_growth(db).await?;
                    self.sync(db,key,Event::Tick).await?;
                }
                _=beat.tick()=>{ self.sync(db,key,Event::Tick).await?; }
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
        manual: vec![],
        growth: vec![],
        reorder: false,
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
async fn process(db: &PgPool, c: &Llm, j: &Job, upcoming: Vec<Job>) -> Result<()> {
    if j.review.is_some() {
        return review::process(db, c, j).await;
    }
    let Json(r) = sqlx::query_scalar::<_, Json<RawProject>>(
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
    llm::quality::analyze(db, c, j.id, &r, j.attempts, None)
        .await
        .context("Ollama / chat")?;
    if c.embedding_model.is_empty() {
        return Ok(());
    }
    let fp = format!("snapshot:{}:{}", j.run, c.embedding_model);
    if sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM project_analyses WHERE project_id=$1 AND task='embedding' AND fingerprint=$2)")
        .bind(j.id).bind(&fp).fetch_one(db).await? { return Ok(()); }
    // Vectorize a small window of pinned snapshots in one call. Lookahead
    // never marks jobs done or changes their order/attempt counters.
    let mut jobs = vec![j.clone()];
    let mut projects = vec![r];
    for next in upcoming.into_iter().filter(|n| n.review.is_none()) {
        if let Some(Json(raw)) = sqlx::query_scalar::<_,Json<RawProject>>(
            "SELECT raw_data FROM project_snapshots WHERE project_id=$1 AND run_id=$2
            AND NOT EXISTS (SELECT 1 FROM project_analyses WHERE project_id=$1 AND task='embedding' AND fingerprint=$3)")
            .bind(next.id).bind(next.run).bind(format!("snapshot:{}:{}",next.run,c.embedding_model))
            .fetch_optional(db).await? {
            jobs.push(next);
            projects.push(raw);
        }
    }
    tracing::info!(
        project = j.id,
        stage = "embedding",
        count = jobs.len(),
        "local vector"
    );
    if let Err(e) = llm::embeddings(c, &mut projects).await {
        if projects.len() == 1 {
            return Err(e.context("Ollama / embed"));
        }
        tracing::warn!("vector batch unavailable, retrying current snapshot alone");
        projects.truncate(1);
        llm::embeddings(c, &mut projects)
            .await
            .context("Ollama / embed")?;
    }
    let mut tx = db.begin().await?;
    for (j, r) in jobs.iter().zip(projects) {
        let version = r.data["embedding_model"]
            .as_str()
            .context("no embedding model")?;
        let vector = &r.data["embedding"];
        let fp = format!("snapshot:{}:{}", j.run, c.embedding_model);
        sqlx::query("INSERT INTO project_analyses(project_id,task,provider,model,version,input,result,fingerprint)
            VALUES($1,'embedding','ollama',$2,'embedding/1',$3,$4,$5) ON CONFLICT DO NOTHING")
            .bind(j.id).bind(version).bind(json!({"url":r.url,"source":r.source,"fetched_at":r.fetched_at,"run_id":j.run,"vector":vector}))
            .bind(json!({"dimensions":vector.as_array().map(Vec::len)})).bind(&fp).execute(&mut *tx).await?;
        // Preserve the historical facts and any fresher observation from the periodic scanner.
        sqlx::query("UPDATE projects SET current_data=jsonb_set(current_data,'{data}',(current_data->'data') || $2::jsonb)
            WHERE id=$1 AND current_data->>'fetched_at'=$3")
            .bind(j.id).bind(json!({"embedding":vector,"embedding_model":version})).bind(serde_json::to_value(r.fetched_at)?.as_str()).execute(&mut *tx).await?;
    }
    tx.commit().await?;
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
    if poll.is_some() {
        control::register(&mut lock, name).await?;
        q.reviews(&mut lock, &key).await?;
    }
    if retry {
        q.retry_failed();
        q.save(&mut lock, &key).await?;
    }
    q.refresh_growth(&mut lock).await?;
    if poll.is_none() && q.prioritize(false, &[]) {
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
        let next = if timer.is_some() {
            q.sync(&mut lock, &key, Event::Claim).await?
        } else {
            q.pending.front().cloned()
        };
        let Some(j) = next else {
            let Some(t) = &mut timer else { break };
            tokio::select! {
                _=t.tick()=>{ q.discover(&mut lock,&key).await?; q.reviews(&mut lock,&key).await?; q.refresh_growth(&mut lock).await?; }
                _=tokio::time::sleep(Duration::from_secs(2))=>{}
            }
            continue;
        };
        let started = std::time::Instant::now();
        let upcoming = q.pending.iter().skip(1).take(7).cloned().collect();
        let result = q
            .wait(&mut lock, &key, &mut timer, process(db, &c, &j, upcoming))
            .await?;
        if let Err(e) = &result {
            tracing::warn!(project=j.id,error=%format!("{e:#}"),"analysis incomplete");
            streak = streak.saturating_add(1)
        } else {
            streak = 0
        }
        q.finish(result.is_ok());
        let seconds = started.elapsed().as_secs_f64();
        let delay = if streak > 0 && !q.pending.is_empty() {
            (5u64 << streak.min(7)).min(600)
        } else {
            0
        };
        if timer.is_some() {
            q.sync(
                &mut lock,
                &key,
                Event::Finished {
                    failure: result.as_ref().err().map(|e| match e.to_string().as_str() {
                        "Ollama / chat" => format!("{e:#}").chars().take(256).collect(),
                        "Ollama / embed" => "Ollama / embed".to_string(),
                        _ => "PostgreSQL / snapshot".to_string(),
                    }),
                    seconds: seconds + delay as f64,
                },
            )
            .await?;
        } else {
            q.save(&mut lock, &key).await?;
        }
        tracing::info!(
            batch = name,
            done = q.done,
            seconds,
            remaining = q.pending.len(),
            failed = q.failed.len(),
            "saved progress"
        );
        if delay > 0 {
            let pause = tokio::time::sleep(Duration::from_secs(delay));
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
        let mut r = RawProject::new(
            "github",
            name,
            &format!("https://github.com/test/{name}"),
            "test",
        );
        r.data = json!({"description":"Local audio editor for testing."});
        let (id, _, _) = crate::store::record(db, &cfg, run, &[r], &[]).await?;
        Ok((id, run))
    }

    #[sqlx::test]
    async fn review_after_enrichment_is_selective_and_durable(db: PgPool) -> Result<()> {
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};
        let server = MockServer::start().await;
        let mut c = crate::config::Config::load()?.llm;
        c.model = "local".into();
        c.models.clear();
        c.embedding_model.clear();
        c.base_url = server.uri();
        Mock::given(path("/api/tags"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"models":[{"name":"local","digest":"123"}]})),
            )
            .mount(&server)
            .await;
        let answer = json!({"hypothesis":"Учителя могли бы заказать настройку аудиоредактора.","unknown":"Готовы ли преподаватели платить за настройку редактора?"});
        Mock::given(path("/api/chat"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"message":{"content":answer.to_string()}})),
            )
            .expect(3)
            .mount(&server)
            .await;
        let key = "ollama-batch/review";
        let (id, run) = add(&db, "example", "first").await?;
        let mut conn = db.acquire().await?;
        let mut q = load(&mut conn, key, &c, true).await?;
        q.finish(true);
        q.save(&mut conn, key).await?;
        sqlx::query("INSERT INTO project_analyses(project_id,task,provider,model,version,input,result,fingerprint)
         SELECT $1,t,'ollama','local',CASE WHEN t='utility' THEN 'catalog/2' ELSE 'catalog/2-insufficient' END,
         jsonb_build_object('observations',jsonb_build_object('fetched_at',raw_data->>'fetched_at')),$2,t
         FROM project_snapshots CROSS JOIN unnest(ARRAY['utility','commercial']) t WHERE project_id=$1 AND run_id=$3")
            .bind(id).bind(json!({"hypothesis":"hypothesis","unknown":"question","checks":"check","inference":"facts"})).bind(run).execute(&db).await?;
        let change = async |body: &str| -> Result<()> {
            sqlx::query("UPDATE projects SET current_data=jsonb_set(current_data,'{data,readme}',to_jsonb($1::text)) WHERE id=$2")
                .bind(body).bind(id).execute(&db).await?;
            Ok(())
        };
        sqlx::query("UPDATE projects SET current_data=jsonb_set(current_data,'{data}','{}')")
            .execute(&db)
            .await?;
        change("small text").await?;
        assert_eq!(q.reviews(&mut conn, key).await?, 0);
        let first = "This detailed manual explains how to edit a recording and mix audio tracks for music lessons and a school concert.";
        change(first).await?;
        assert_eq!(q.reviews(&mut conn, key).await?, 1);
        let mut q = load(&mut conn, key, &c, true).await?;
        assert_eq!(q.reviews(&mut conn, key).await?, 0);
        let j = q.pending.front().unwrap();
        assert_eq!(j.review.as_ref().unwrap().tasks, ["commercial"]);
        process(&db, &c, j, vec![]).await?;
        // Simulate a worker restarting between a saved reply and its checkpoint.
        sqlx::query("UPDATE local_reviews SET completed_at=NULL")
            .execute(&db)
            .await?;
        process(&db, &c, j, vec![]).await?;
        q.finish(true);
        change(&first.replace(' ', "   ")).await?;
        sqlx::query(
            "UPDATE projects SET current_data=jsonb_set(current_data,'{data,stars}','900')",
        )
        .execute(&db)
        .await?;
        assert_eq!(q.reviews(&mut conn, key).await?, 0);
        let body = "Create and publish a podcast with separate episodes, subtitles, comments and automatically generated show notes.";
        change(body).await?;
        assert_eq!(q.reviews(&mut conn, key).await?, 1);
        let j = q.pending.front().unwrap();
        assert_eq!(j.review.as_ref().unwrap().reason, "readme_changed");
        process(&db, &c, j, vec![]).await?;
        q.finish(true);
        assert_eq!(q.known(), [id]);
        assert_eq!(q.reviews(&mut conn, key).await?, 0);
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM project_analyses WHERE project_id=$1"
            )
            .bind(id)
            .fetch_one(&db)
            .await?,
            5
        );
        assert!(sqlx::query_scalar::<_,bool>("SELECT raw_data#>>'{data,readme}' IS NULL FROM project_snapshots WHERE project_id=$1").bind(id).fetch_one(&db).await?);
        Ok(())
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

    #[sqlx::test]
    async fn live_commands_survive_restart_and_protect_current(db: PgPool) -> Result<()> {
        let c = crate::config::Config::load()?.llm;
        for name in ["alpha", "beta", "gamma", "delta"] {
            add(&db, name, name).await?;
        }
        let mut conn = db.acquire().await?;
        let key = "ollama-batch/live";
        let mut q = load(&mut conn, key, &c, true).await?;
        let [a, b, d, f] = [
            q.pending[0].id,
            q.pending[1].id,
            q.pending[2].id,
            q.pending[3].id,
        ];
        let mut failed = q.pending.pop_back().unwrap();
        failed.attempts = 3;
        q.failed.push(failed);
        q.save(&mut conn, key).await?;
        control::register(&mut conn, "live").await?;
        assert_eq!(q.sync(&mut conn, key, Event::Claim).await?.unwrap().id, a);
        sqlx::query("UPDATE batch_control SET priority=$1,retry=true,paused=true")
            .bind(vec![d])
            .execute(&db)
            .await?;
        q.sync(&mut conn, key, Event::Tick).await?;
        assert_eq!(q.known(), [a, d, b, f]);
        assert_eq!(q.pending[3].attempts, 0);
        q.finish(true);
        q.sync(
            &mut conn,
            key,
            Event::Finished {
                failure: None,
                seconds: 2.0,
            },
        )
        .await?;
        let mut q = load(&mut conn, key, &c, true).await?;
        control::register(&mut conn, "live").await?;
        assert!(q.sync(&mut conn, key, Event::Claim).await?.is_none());
        assert_eq!(q.known(), [a, d, b, f]);
        sqlx::query("UPDATE batch_control SET paused=false")
            .execute(&db)
            .await?;
        assert_eq!(q.sync(&mut conn, key, Event::Claim).await?.unwrap().id, d);
        q.finish(false);
        q.sync(
            &mut conn,
            key,
            Event::Finished {
                failure: Some("Ollama / chat".into()),
                seconds: 5.0,
            },
        )
        .await?;
        let samples: Vec<f64> = sqlx::query_scalar("SELECT durations FROM batch_control")
            .fetch_one(&db)
            .await?;
        assert_eq!(samples, [-5.0, 2.0]);
        assert_eq!(q.known(), [a, b, f, d]);
        Ok(())
    }

    #[sqlx::test]
    async fn growth_respects_manual_pause_active_snapshot_and_background(db: PgPool) -> Result<()> {
        let c = crate::config::Config::load()?.llm;
        let key = "ollama-batch/main";
        let (a, _) = add(&db, "active", "a").await?;
        let (b, _) = add(&db, "ordinary", "b").await?;
        let (m, _) = add(&db, "manual", "m").await?;
        let mut conn = db.acquire().await?;
        let mut q = load(&mut conn, key, &c, true).await?;
        control::register(&mut conn, "main").await?;
        assert_eq!(q.sync(&mut conn, key, Event::Claim).await?.unwrap().id, a);
        let (d, run) = add(&db, "trending", "d").await?;
        sqlx::query("UPDATE project_snapshots SET raw_data=jsonb_set(raw_data,'{data,activity_commits_7d}','12') WHERE project_id=$1")
        .bind(d).execute(&db).await?;
        sqlx::query("UPDATE batch_control SET paused=true,priority=$1")
            .bind(vec![m])
            .execute(&db)
            .await?;
        assert_eq!(q.discover(&mut conn, key).await?, 1);
        q.refresh_growth(&mut conn).await?;
        q.sync(&mut conn, key, Event::Tick).await?;
        assert_eq!(q.known(), [a, m, d, b]);
        q.finish(true);
        q.sync(
            &mut conn,
            key,
            Event::Finished {
                failure: None,
                seconds: 1.,
            },
        )
        .await?;
        let mut q = load(&mut conn, key, &c, true).await?;
        q.refresh_growth(&mut conn).await?;
        assert!(q.sync(&mut conn, key, Event::Claim).await?.is_none());
        sqlx::query("UPDATE batch_control SET paused=false")
            .execute(&db)
            .await?;
        for id in [m, d, b] {
            let j = q.sync(&mut conn, key, Event::Claim).await?.unwrap();
            assert_eq!(j.id, id);
            if id == d {
                assert_eq!(j.run, run);
            }
            q.finish(true);
            q.sync(
                &mut conn,
                key,
                Event::Finished {
                    failure: None,
                    seconds: 1.,
                },
            )
            .await?;
        }
        assert!(q.pending.is_empty());
        assert_eq!(q.discover(&mut conn, key).await?, 0);
        assert_eq!(q.completed, [a, m, d, b]);
        Ok(())
    }

    #[sqlx::test]
    async fn selective_repair_keeps_original_snapshot_and_good_half(db: PgPool) -> Result<()> {
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};
        let server = MockServer::start().await;
        let mut c = crate::config::Config::load()?.llm;
        c.model = "local".into();
        c.models.clear();
        c.embedding_model.clear();
        c.base_url = server.uri();
        let (a, original) = add(&db, "flagged", "one").await?;
        let (b, _) = add(&db, "unaffected", "two").await?;
        let key = "ollama-batch/catalog";
        let mut conn = db.acquire().await?;
        let mut q = load(&mut conn, key, &c, false).await?;
        for id in [a, b] {
            for task in ["utility", "commercial"] {
                let check = if id == a && task == "commercial" {
                    "Проверка данных"
                } else {
                    "Сравнить время обработки файла."
                };
                let result = json!({"checks":check,"inference":"Звуковой редактор.","hypothesis":"Для музыкантов.","unknown":"Поддержка WAV."});
                sqlx::query("INSERT INTO project_analyses(project_id,task,provider,model,version,input,result,fingerprint)
                    SELECT id,$2,'ollama','local@123','analysis/1',jsonb_build_object('observations',current_data),$3,'old' FROM projects WHERE id=$1")
                    .bind(id).bind(task).bind(result).execute(&db).await?;
            }
            q.finish(true);
        }
        q.save(&mut conn, key).await?;
        add(&db, "flagged", "newer").await?;
        repair(&db, &c, "catalog", false).await?;
        assert_eq!(load(&mut conn, key, &c, false).await?.done, 2);
        for _ in 0..2 {
            repair(&db, &c, "catalog", true).await?;
        }
        let q = load(&mut conn, key, &c, false).await?;
        assert_eq!(q.completed, [b]);
        assert_eq!(q.pending.len(), 1);
        assert_eq!((q.pending[0].id, q.pending[0].run), (a, original));
        Mock::given(path("/api/tags"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"models":[{"name":"local","digest":"123"}]})),
            )
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(path("/api/chat"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"done_reason":"length","message":{"content":"{"}})),
            )
            .up_to_n_times(1)
            .expect(1)
            .mount(&server)
            .await;
        let value = json!({"unknown":"Есть ли поддержка WAV?","hypothesis":"Музыканты могут заказать настройку."});
        Mock::given(path("/api/chat"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"message":{"content":value.to_string()}})),
            )
            .expect(1)
            .mount(&server)
            .await;
        for _ in 0..2 {
            process(&db, &c, &q.pending[0], vec![]).await?;
        }
        let added = sqlx::query_as::<_, (i64, String)>(
            "SELECT project_id,task FROM project_analyses WHERE fingerprint<>'old'",
        )
        .fetch_all(&db)
        .await?;
        assert_eq!(added, [(a, "commercial".into())]);
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM project_analyses")
                .fetch_one(&db)
                .await?,
            5
        );
        Ok(())
    }

    #[sqlx::test]
    async fn vector_window_is_pinned_and_reused(db: PgPool) -> Result<()> {
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};
        let server = MockServer::start().await;
        let mut c = crate::config::Config::load()?.llm;
        c.base_url = server.uri();
        c.models.clear();
        c.model = "local".into();
        c.embedding_model = "vectors".into();
        c.enabled = true;
        Mock::given(path("/api/tags")).respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"models":[{"name":"local","digest":"123"},{"name":"vectors","digest":"456"}]}))).mount(&server).await;
        let value = json!({"unknown":"Неизвестны поддерживаемые форматы.","hypothesis":"Музыканты могли бы заказать настройку аудиоредактора."});
        Mock::given(path("/api/chat"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"message":{"content":value.to_string()}})),
            )
            .expect(4)
            .mount(&server)
            .await;
        Mock::given(path("/api/embed"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"embeddings":[[1,2],[3,4]]})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let (a, r1) = add(&db, "first", "one").await?;
        let (b, r2) = add(&db, "second", "two").await?;
        add(&db, "second", "newer").await?;
        let first = Job {
            id: a,
            run: r1,
            review: None,
            attempts: 0,
        };
        let second = Job {
            id: b,
            run: r2,
            review: None,
            attempts: 0,
        };
        process(&db, &c, &first, vec![second.clone()]).await?;
        process(&db, &c, &second, vec![]).await?;
        let rows=sqlx::query_as::<_,(i64,serde_json::Value)>("SELECT project_id,input FROM project_analyses WHERE task='embedding' ORDER BY project_id").fetch_all(&db).await?;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].1["vector"], json!([1, 2]));
        assert_eq!(rows[1].1["vector"], json!([3, 4]));
        assert_eq!(rows[1].1["run_id"], r2);
        let fresh: bool = sqlx::query_scalar(
            "SELECT current_data->'data'->'embedding' IS NULL FROM projects WHERE id=$1",
        )
        .bind(b)
        .fetch_one(&db)
        .await?;
        assert!(fresh);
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
        let value = json!({"unknown":"Неизвестны поддерживаемые форматы.","hypothesis":"Музыканты могли бы заказать настройку аудиоредактора."});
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
