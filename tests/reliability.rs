use chrono::{DateTime, Duration, Utc};
use forgeglimpse::{config::Config, model::RawProject, store};
use serde_json::{Value, json};
use sqlx::PgPool;

fn synthetic_config() -> anyhow::Result<Config> {
    Ok(serde_json::from_value(json!({
        "database": {"url": ""},
        "scanner": {"interval_minutes": 60, "max_projects_per_source": 10,
            "min_score_for_notification": 100, "detail_limit": 0, "sources": [],
            "rss": [], "denied_licenses": [], "profile_queries": 0},
        "llm": {"enabled": false, "provider": "ollama", "base_url": "",
            "model": "", "embedding_model": "", "models": {}, "max_projects": 0,
            "timeout_seconds": 1},
        "telegram": {"enabled": false, "bot_token": "", "chat_id": "",
            "notifications": [], "profiles": [], "daily_hour": 0, "weekly_hour": 0},
        "security": {"sandbox_enabled": false, "network_enabled": false,
            "timeout_seconds": 1, "max_memory_mb": 128, "cpus": 1.0},
        "profiles": []
    }))?)
}

async fn new_run(db: &PgPool, key: &str) -> anyhow::Result<i64> {
    Ok(
        sqlx::query_scalar("INSERT INTO scan_runs(run_key) VALUES($1) RETURNING id")
            .bind(key)
            .fetch_one(db)
            .await?,
    )
}

#[sqlx::test]
async fn b06_late_snapshot_excludes_unrelated_future_source(db: PgPool) -> anyhow::Result<()> {
    let c = synthetic_config()?;
    let stamp = DateTime::<Utc>::from_timestamp(Utc::now().timestamp(), 0).unwrap();
    let mut current = RawProject::new(
        "github",
        "fixture/b06-mentions",
        "https://github.com/fixture/b06-mentions",
        "repo",
    );
    current.fetched_at = stamp;
    let mut other = RawProject::new("rss", "fixture/b06-mentions", &current.url, "future-rss");
    other.fetched_at = stamp;
    let run = new_run(&db, "b06-future-source").await?;
    let (id, _, _) = store::record(&db, &c, run, &[current.clone(), other], &[]).await?;
    current.fetched_at = stamp - Duration::days(2);
    let run = new_run(&db, "b06-late-source").await?;
    let (_, _, observed) = store::record(&db, &c, run, &[current], &[]).await?;
    assert_eq!(
        observed.data["sources"],
        json!(["github"]),
        "late snapshot included future-only RSS"
    );
    assert_eq!(observed.data["mentions"], 1);
    let current_sources: Value =
        sqlx::query_scalar("SELECT current_data->'data'->'sources' FROM projects WHERE id=$1")
            .bind(id)
            .fetch_one(&db)
            .await?;
    assert_eq!(current_sources, json!(["github", "rss"]));
    Ok(())
}

#[sqlx::test]
async fn b06_merged_counter_uses_freshest_matching_observation(db: PgPool) -> anyhow::Result<()> {
    let c = synthetic_config()?;
    let stamp = DateTime::<Utc>::from_timestamp(Utc::now().timestamp(), 0).unwrap();
    let mut primary = RawProject::new(
        "github",
        "fixture/b06-counter",
        "https://github.com/fixture/b06-counter",
        "repo",
    );
    primary.fetched_at = stamp;
    primary.data = json!({"stars":10});
    let mut old = RawProject::new(
        "crates",
        "fixture-counter",
        &primary.url,
        "https://crates.io/api/v1/crates/fixture-counter",
    );
    old.fetched_at = stamp - Duration::days(2);
    old.data = json!({"downloads":7});
    let mut fresh = old.clone();
    fresh.fetched_at = stamp - Duration::days(1);
    fresh.data["downloads"] = json!(70);
    let run = new_run(&db, "b06-counter").await?;
    let (_, _, observed) = store::record(&db, &c, run, &[primary, old, fresh.clone()], &[]).await?;
    assert_eq!(
        observed.data["downloads"], 70,
        "counter disagrees with newest source evidence"
    );
    assert_eq!(observed.data["downloads_source"], fresh.source);
    assert_eq!(observed.data["downloads_evidence"], fresh.evidence);
    assert_eq!(observed.data["downloads_as_of"], json!(fresh.fetched_at));
    Ok(())
}

#[sqlx::test]
async fn b06_current_batch_keeps_later_aux_counter(db: PgPool) -> anyhow::Result<()> {
    let c = synthetic_config()?;
    let t = DateTime::<Utc>::from_timestamp(Utc::now().timestamp(), 0).unwrap();
    let mut p = RawProject::new(
        "github",
        "fixture/batch",
        "https://github.com/fixture/batch",
        "repo",
    );
    p.fetched_at = t;
    p.data = json!({"stars":10});
    let mut a = RawProject::new(
        "crates",
        "fixture-batch",
        &p.url,
        "https://crates.io/api/v1/crates?q=batch",
    );
    a.fetched_at = t + Duration::seconds(1);
    a.data = json!({"downloads":70,"package_url":"https://crates.io/crates/fixture-batch","download_window":"all"});
    let run = new_run(&db, "b06-batch-first").await?;
    let (_, score, observed) = store::record(&db, &c, run, &[p.clone(), a.clone()], &[]).await?;
    assert_eq!(observed.data["downloads"], 70);
    assert_eq!(observed.data["downloads_as_of"], json!(a.fetched_at));
    assert_eq!(score["evidence_as_of"], json!(p.fetched_at));
    p.fetched_at += Duration::days(7);
    a.fetched_at += Duration::days(7);
    a.data["downloads"] = json!(140);
    let run = new_run(&db, "b06-batch-next").await?;
    let (_, score, _) = store::record(&db, &c, run, &[p, a], &[]).await?;
    assert_eq!(score["metrics"]["downloads_7d"], 70);
    Ok(())
}

#[sqlx::test]
async fn b06_equal_primary_batch_matches_saved_row(db: PgPool) -> anyhow::Result<()> {
    let c = synthetic_config()?;
    let mut p = RawProject::new(
        "github",
        "fixture/tie",
        "https://github.com/fixture/tie",
        "repo",
    );
    p.data = json!({"stars":10});
    let mut other = p.clone();
    other.data["stars"] = json!(99);
    let run = new_run(&db, "b06-tie").await?;
    let (id, _, observed) = store::record(&db, &c, run, &[p, other], &[]).await?;
    let stored: Value = sqlx::query_scalar(
        "SELECT raw_data->'data'->'stars' FROM project_sources WHERE project_id=$1",
    )
    .bind(id)
    .fetch_one(&db)
    .await?;
    assert_eq!(observed.data["stars"], stored);
    Ok(())
}

#[sqlx::test]
async fn b06_search_response_retains_distinct_package_evidence(db: PgPool) -> anyhow::Result<()> {
    let c = synthetic_config()?;
    let mut p = RawProject::new(
        "crates",
        "fixture-a",
        "https://github.com/fixture/packages",
        "https://crates.io/api/v1/crates?q=fixture",
    );
    p.data = json!({"downloads":10,"package_url":"https://crates.io/crates/fixture-a","download_window":"all"});
    let mut other = p.clone();
    other.name = "fixture-b".into();
    other.data = json!({"downloads":20,"package_url":"https://crates.io/crates/fixture-b","download_window":"all"});
    let run = new_run(&db, "b06-distinct-package-evidence").await?;
    let (id, _, _) = store::record(&db, &c, run, &[p, other], &[]).await?;
    let saved: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM project_sources WHERE project_id=$1 AND source='crates'",
    )
    .bind(id)
    .fetch_one(&db)
    .await?;
    assert_eq!(saved, 2, "one search URL is not one package");
    Ok(())
}

#[sqlx::test]
async fn b06_subject_migration_preserves_synthetic_legacy_rows(db: PgPool) -> anyhow::Result<()> {
    let mut tx = db.begin().await?;
    // Old shape, shadowed by a transaction-local temporary table; no migration
    // of production data or already-migrated permanent tables.
    sqlx::query(
        "CREATE TEMP TABLE project_sources (
        project_id bigint NOT NULL, source text NOT NULL, evidence text NOT NULL,
        fetched_at timestamptz NOT NULL, raw_data jsonb NOT NULL,
        PRIMARY KEY(project_id,source,evidence)) ON COMMIT DROP",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO project_sources VALUES
        (1,'crates','search','2026-06-01T12:00:00Z','{\"name\":\"fixture-a\",\"data\":{\"downloads\":10}}'),
        (1,'rss','feed','2026-06-01T12:00:00Z','{\"name\":\"story\"}'),
        (2,'npm','search','2026-06-01T12:00:00Z','{}')")
        .execute(&mut *tx).await?;
    let before: Vec<Value> =
        sqlx::query_scalar("SELECT to_jsonb(s) FROM project_sources s ORDER BY project_id,source")
            .fetch_all(&mut *tx)
            .await?;
    sqlx::raw_sql(include_str!(
        "../migrations/0018_source_evidence_subject.sql"
    ))
    .execute(&mut *tx)
    .await?;
    let after: Vec<Value> = sqlx::query_scalar(
        "SELECT to_jsonb(s)-'subject' FROM project_sources s ORDER BY project_id,source",
    )
    .fetch_all(&mut *tx)
    .await?;
    assert_eq!(before, after);
    let subjects: Vec<String> =
        sqlx::query_scalar("SELECT subject FROM project_sources ORDER BY project_id,source")
            .fetch_all(&mut *tx)
            .await?;
    assert_eq!(subjects, vec!["fixture-a", "", ""]);
    sqlx::query(
        "INSERT INTO project_sources(project_id,source,evidence,fetched_at,raw_data,subject)
        VALUES(1,'crates','search','2026-06-01T12:00:00Z','{\"name\":\"fixture-b\"}','fixture-b')",
    )
    .execute(&mut *tx)
    .await?;
    let n: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM project_sources WHERE project_id=1 AND source='crates'",
    )
    .fetch_one(&mut *tx)
    .await?;
    assert_eq!(n, 2);
    tx.rollback().await?;
    Ok(())
}

#[sqlx::test]
async fn c01_api_keeps_score_evidence_distinct_from_latest_source_rows(
    db: PgPool,
) -> anyhow::Result<()> {
    let c = synthetic_config()?;
    let mut p = RawProject::new(
        "github",
        "fixture/explain",
        "https://github.com/fixture/explain",
        "https://api.github.com/repos/fixture/explain",
    );
    p.data = json!({"stars":10,"archived":true});
    let t = p.fetched_at;
    let mut auxiliary = RawProject::new(
        "crates",
        "fixture-explain",
        &p.url,
        "https://crates.io/api/v1/crates?q=fixture",
    );
    auxiliary.fetched_at = t + Duration::seconds(1);
    auxiliary.data = json!({"downloads":70,"package_url":"https://crates.io/crates/fixture-explain","download_window":"all"});
    let run = new_run(&db, "c01-api").await?;
    let (id, original, _) = store::record(&db, &c, run, &[p.clone(), auxiliary], &[]).await?;
    let mut later = RawProject::new("rss", "story", &p.url, "https://example.invalid/story");
    later.fetched_at = t + Duration::days(1);
    let (_, replay, _) = store::record(&db, &c, run, &[p, later], &[]).await?;
    assert_eq!(replay, original);
    let app = forgeglimpse::web::router(db.clone(), c);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/api/project/{id}", listener.local_addr()?);
    let handle = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let http = reqwest::Client::new();
    let body: Value = http
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(body["project"]["score"], original);
    assert_eq!(body["project"]["score"]["category_reason"], "archived");
    assert_eq!(
        body["project"]["score"]["evidence_details"]["sources"],
        json!(["crates", "github"])
    );
    assert_eq!(
        body["project"]["score"]["evidence_details"]["downloads"]["value"],
        70
    );
    assert!(
        body["sources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["source"] == "rss")
    );
    assert_eq!(body["history"][0]["score"], original);
    // A legacy score must not be embellished on read.
    sqlx::query("UPDATE projects SET score=score-'category_reason'-'evidence_details'-'score_as_of'-'evidence_as_of' WHERE id=$1")
        .bind(id).execute(&db).await?;
    let legacy: Value = http
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert!(legacy["project"]["score"].get("category_reason").is_none());
    assert!(legacy["project"]["score"].get("evidence_details").is_none());
    assert_eq!(legacy["history"][0]["score"], original);
    handle.abort();
    Ok(())
}

#[sqlx::test]
async fn b02_late_snapshot_excludes_future_sandbox_result(db: PgPool) -> anyhow::Result<()> {
    let c = synthetic_config()?;
    let stamp = DateTime::<Utc>::from_timestamp(Utc::now().timestamp(), 0).unwrap();
    let mut raw = RawProject::new(
        "github",
        "fixture/b02-analysis",
        "https://github.com/fixture/b02-analysis",
        "synthetic",
    );
    raw.fetched_at = stamp;
    raw.data = json!({"head_sha": "synthetic-head", "stars": 10});
    let first = new_run(&db, "b02-analysis-first").await?;
    let (id, original, _) = store::record(&db, &c, first, &[raw.clone()], &[]).await?;
    sqlx::query("INSERT INTO project_analyses(project_id,created_at,task,provider,model,version,input,result,fingerprint)
        VALUES($1,$2,'sandbox','synthetic','fixture','test',$3,$4,'fixture')")
        .bind(id).bind(stamp).bind(json!({"head_sha":"synthetic-head"}))
        .bind(json!({"sandbox_ok":false})).execute(&db).await?;
    let mut late = raw.clone();
    late.fetched_at = stamp - Duration::days(1);
    let run = new_run(&db, "b02-analysis-late").await?;
    let (_, score, observed) = store::record(&db, &c, run, &[late], &[]).await?;
    assert!(
        observed.data["sandbox_ok"].is_null(),
        "late snapshot includes future analysis"
    );
    assert!(score["penalties"]["launch_failed"].is_null());
    let current: Value = sqlx::query_scalar("SELECT score FROM projects WHERE id=$1")
        .bind(id)
        .fetch_one(&db)
        .await?;
    assert_eq!(current, original);
    raw.fetched_at = stamp + Duration::seconds(1);
    let next = new_run(&db, "b02-analysis-next").await?;
    let (_, _, observed) = store::record(&db, &c, next, &[raw], &[]).await?;
    assert_eq!(
        observed.data["sandbox_ok"], false,
        "eligible prior analysis lost"
    );
    Ok(())
}

#[sqlx::test]
async fn b02_late_score_excludes_future_readme_cache(db: PgPool) -> anyhow::Result<()> {
    let c = synthetic_config()?;
    let stamp = DateTime::<Utc>::from_timestamp(Utc::now().timestamp(), 0).unwrap();
    let mut current = RawProject::new(
        "github",
        "fixture/b02-future-readme",
        "https://github.com/fixture/b02-future-readme",
        "synthetic",
    );
    current.fetched_at = stamp;
    current.data = json!({"stars": 10, "pushed_at": stamp - Duration::days(5),
        "readme": "Readable documentation. ".repeat(60),
        "readme_digest": "synthetic", "readme_as_of": stamp});
    let first = new_run(&db, "b02-future-readme").await?;
    let (id, original, _) = store::record(&db, &c, first, &[current.clone()], &[]).await?;
    assert_eq!(original["points"]["docs"], 3);
    let mut late = current.clone();
    late.fetched_at = stamp - Duration::days(2);
    late.data = json!({"stars": 10, "pushed_at": stamp - Duration::days(5)});
    let run = new_run(&db, "b02-late-readme").await?;
    let (_, late_score, _) = store::record(&db, &c, run, &[late.clone()], &[]).await?;
    assert_eq!(
        late_score["points"]["docs"], 0,
        "late score borrowed future README"
    );
    let still_current: Value = sqlx::query_scalar("SELECT score FROM projects WHERE id=$1")
        .bind(id)
        .fetch_one(&db)
        .await?;
    assert_eq!(still_current, original);
    late.fetched_at = stamp + Duration::seconds(1);
    let next = new_run(&db, "b02-later-readme").await?;
    let (_, next_score, _) = store::record(&db, &c, next, &[late], &[]).await?;
    assert_eq!(
        next_score["points"]["docs"], 3,
        "eligible same-revision README cache lost"
    );
    Ok(())
}

#[sqlx::test]
async fn b02_rematch_does_not_score_stale_readme(db: PgPool) -> anyhow::Result<()> {
    let c = synthetic_config()?;
    let stamp = DateTime::<Utc>::from_timestamp(Utc::now().timestamp(), 0).unwrap();
    let mut old = RawProject::new(
        "github",
        "fixture/b02-stale-readme",
        "https://github.com/fixture/b02-stale-readme",
        "synthetic",
    );
    old.fetched_at = stamp - Duration::days(2);
    old.data = json!({"stars": 10, "pushed_at": stamp - Duration::days(3),
        "readme": "Readable documentation. ".repeat(60), "readme_sha": "old-sha"});
    let first = new_run(&db, "b02-old-readme").await?;
    let (id, _, _) = store::record(&db, &c, first, &[old.clone()], &[]).await?;
    let mut fresh = old;
    fresh.fetched_at = stamp;
    fresh.data = json!({"stars": 11, "pushed_at": stamp - Duration::days(1)});
    let run = new_run(&db, "b02-new-revision").await?;
    let (_, prior_score, _) = store::record(&db, &c, run, &[fresh], &[]).await?;
    assert_eq!(prior_score["points"]["docs"], 0);
    let data: Value = sqlx::query_scalar("SELECT current_data FROM projects WHERE id=$1")
        .bind(id)
        .fetch_one(&db)
        .await?;
    assert_eq!(data["data"]["readme_stale"], true);
    assert!(data["data"]["readme"].is_string());
    let mut tx = db.begin().await?;
    // A changed stored profile set triggers the same public rematch path as a settings edit.
    sqlx::query("UPDATE projects SET matches=ARRAY['obsolete-profile'] WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    store::rematch(&mut tx, &c).await?;
    tx.commit().await?;
    let score: Value = sqlx::query_scalar("SELECT score FROM projects WHERE id=$1")
        .bind(id)
        .fetch_one(&db)
        .await?;
    assert_eq!(
        score["points"]["docs"], 0,
        "rematch treated stale README as verified"
    );
    let historic: Value =
        sqlx::query_scalar("SELECT score FROM project_scores WHERE project_id=$1 AND run_id=$2")
            .bind(id)
            .bind(run)
            .fetch_one(&db)
            .await?;
    assert_eq!(historic, prior_score);
    Ok(())
}

#[sqlx::test]
async fn b02_score_and_evidence_dates_distinguish_calculation_from_observation(
    db: PgPool,
) -> anyhow::Result<()> {
    let c = synthetic_config()?;
    let now = DateTime::<Utc>::from_timestamp(Utc::now().timestamp(), 0).unwrap();
    let mut raw = RawProject::new(
        "github",
        "fixture/b02-dates",
        "https://github.com/fixture/b02-dates",
        "synthetic",
    );
    raw.fetched_at = now - Duration::days(2);
    raw.data = json!({"stars": 10});
    let run = new_run(&db, "b02-dates").await?;
    let (id, score, _) = store::record(&db, &c, run, &[raw.clone()], &[]).await?;
    assert_eq!(
        score["evidence_as_of"],
        json!(raw.fetched_at),
        "primary evidence date must be explicit"
    );
    let calculated: DateTime<Utc> = serde_json::from_value(score["score_as_of"].clone())?;
    assert!(calculated >= now && calculated > raw.fetched_at);
    let (_, repeated, _) = store::record(&db, &c, run, &[raw], &[]).await?;
    assert_eq!(repeated, score, "replay must preserve calculation date");
    let historical: Value =
        sqlx::query_scalar("SELECT score FROM project_scores WHERE project_id=$1 AND run_id=$2")
            .bind(id)
            .bind(run)
            .fetch_one(&db)
            .await?;
    assert_eq!(historical, score);
    Ok(())
}

#[sqlx::test]
async fn b02_late_observation_uses_relative_history_window(db: PgPool) -> anyhow::Result<()> {
    let c = synthetic_config()?;
    let stamp = DateTime::<Utc>::from_timestamp(Utc::now().timestamp(), 0).unwrap();
    let mut baseline = RawProject::new(
        "github",
        "fixture/b02-window",
        "https://github.com/fixture/b02-window",
        "synthetic",
    );
    baseline.fetched_at = stamp - Duration::days(37);
    baseline.data = json!({"stars": 10});
    let first = new_run(&db, "b02-baseline").await?;
    store::record(&db, &c, first, &[baseline.clone()], &[]).await?;
    let mut current = baseline;
    current.fetched_at = stamp - Duration::days(30);
    current.data["stars"] = json!(15);
    let run = new_run(&db, "b02-late-window").await?;
    let (_, score, _) = store::record(&db, &c, run, &[current], &[]).await?;
    assert_eq!(
        score["metrics"]["growth_7d"],
        json!(5),
        "historical seven-day baseline must be relative to the observed timestamp"
    );
    Ok(())
}

#[sqlx::test]
async fn b02_late_observation_does_not_inherit_future_details(db: PgPool) -> anyhow::Result<()> {
    let c = synthetic_config()?;
    let stamp = DateTime::<Utc>::from_timestamp(Utc::now().timestamp(), 0).unwrap();
    let mut fresh = RawProject::new(
        "github",
        "fixture/b02-future",
        "https://github.com/fixture/b02-future",
        "synthetic",
    );
    fresh.fetched_at = stamp;
    fresh.data = json!({"stars": 20, "pushed_at": stamp - Duration::days(5),
        "head_sha": "synthetic-head", "tests": true, "quickstart": true});
    let run = new_run(&db, "b02-newer-detail").await?;
    let (id, prior_score, _) = store::record(&db, &c, run, &[fresh.clone()], &[]).await?;
    let mut late = fresh;
    late.fetched_at = stamp - Duration::days(2);
    late.data = json!({"stars": 10, "pushed_at": stamp - Duration::days(5)});
    let late_run = new_run(&db, "b02-late-details").await?;
    let (_, _, observed) = store::record(&db, &c, late_run, &[late], &[]).await?;
    assert!(
        observed.data["head_sha"].is_null(),
        "late observation inherited a detailed check not yet performed at its timestamp"
    );
    let current_score: Value = sqlx::query_scalar("SELECT score FROM projects WHERE id=$1")
        .bind(id)
        .fetch_one(&db)
        .await?;
    assert_eq!(current_score, prior_score);
    Ok(())
}

#[sqlx::test]
async fn older_source_observation_cannot_replace_newer(db: PgPool) -> anyhow::Result<()> {
    let c = synthetic_config()?;
    let stamp = DateTime::<Utc>::from_timestamp(Utc::now().timestamp(), 0).unwrap();
    let mut fresh = RawProject::new(
        "github",
        "fixture/tool",
        "https://github.com/fixture/tool",
        "https://api.github.com/repos/fixture/tool",
    );
    fresh.fetched_at = stamp;
    fresh.data = json!({"stars": 10, "marker": "fresh"});
    let mut stale = fresh.clone();
    stale.fetched_at = stamp - Duration::days(32);
    stale.data = json!({"stars": 2, "marker": "stale"});
    let run = new_run(&db, "fresh").await?;
    let (id, _, _) = store::record(&db, &c, run, &[fresh.clone()], &[]).await?;
    let retry = new_run(&db, "stale").await?;
    let (_, _, observed) = store::record(&db, &c, retry, &[stale.clone()], &[]).await?;
    let (at, raw): (DateTime<Utc>, Value) = sqlx::query_as(
        "SELECT fetched_at, raw_data FROM project_sources WHERE project_id=$1 AND source='github' AND evidence=$2")
        .bind(id).bind(&fresh.evidence).fetch_one(&db).await?;
    assert_eq!(at, stamp, "source evidence timestamp regressed");
    assert_eq!(raw["data"]["marker"], "fresh");
    assert_eq!(observed.data["mentions"], 1);
    let (last_seen, current): (DateTime<Utc>, Value) =
        sqlx::query_as("SELECT last_seen, current_data FROM projects WHERE id=$1")
            .bind(id)
            .fetch_one(&db)
            .await?;
    assert_eq!(last_seen, stamp);
    assert_eq!(current["data"]["marker"], "fresh");
    store::record(&db, &c, retry, &[stale], &[]).await?;
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM project_snapshots WHERE project_id=$1 AND run_id=$2",
    )
    .bind(id)
    .bind(retry)
    .fetch_one(&db)
    .await?;
    assert_eq!(count, 1);
    let mut newest = fresh.clone();
    newest.fetched_at += Duration::seconds(1);
    newest.data["marker"] = json!("newest");
    let next = new_run(&db, "newest").await?;
    store::record(&db, &c, next, &[newest.clone()], &[]).await?;
    let (at, raw): (DateTime<Utc>, Value) = sqlx::query_as(
        "SELECT fetched_at, raw_data FROM project_sources WHERE project_id=$1 AND source='github' AND evidence=$2")
        .bind(id).bind(&fresh.evidence).fetch_one(&db).await?;
    assert_eq!(at, newest.fetched_at);
    assert_eq!(raw["data"]["marker"], "newest");
    Ok(())
}

#[sqlx::test]
async fn clean_retry_does_not_inherit_previous_errors(db: PgPool) -> anyhow::Result<()> {
    let c = synthetic_config()?;
    let run = new_run(&db, "retry-clean").await?;
    forgeglimpse::scan::error(&db, run, "rss", "synthetic prior failure").await?;
    sqlx::query("UPDATE scan_runs SET status='failed',finished_at=now() WHERE id=$1")
        .bind(run)
        .execute(&db)
        .await?;
    let retried = forgeglimpse::scan::run(&db, &c, "retry-clean", None).await;
    let status: String = sqlx::query_scalar("SELECT status FROM scan_runs WHERE id=$1")
        .bind(run)
        .fetch_one(&db)
        .await?;
    assert_eq!(
        status, "ok",
        "clean retry inherited old source_errors: {retried:?}"
    );
    assert_eq!(retried?, run);
    let historic: i64 = sqlx::query_scalar("SELECT count(*) FROM source_errors WHERE run_id=$1")
        .bind(run)
        .fetch_one(&db)
        .await?;
    assert_eq!(historic, 1, "old error must remain available historically");
    assert_eq!(
        forgeglimpse::scan::run(&db, &c, "retry-clean", None).await?,
        run
    );
    Ok(())
}

#[sqlx::test]
async fn retry_counts_new_errors_but_preserves_history(db: PgPool) -> anyhow::Result<()> {
    let mut c = synthetic_config()?;
    c.scanner.sources = vec!["rss".into()]; // configured empty feeds fail without network access
    let run = new_run(&db, "retry-partial").await?;
    let row = RawProject::new(
        "rss",
        "fixture/seed",
        "https://github.com/fixture/seed",
        "synthetic",
    );
    store::record(&db, &c, run, &[row], &[]).await?;
    forgeglimpse::scan::error(&db, run, "rss", "synthetic previous failure").await?;
    sqlx::query("UPDATE scan_runs SET status='failed',finished_at=now() WHERE id=$1")
        .bind(run)
        .execute(&db)
        .await?;
    assert_eq!(
        forgeglimpse::scan::run(&db, &c, "retry-partial", None).await?,
        run
    );
    let status: String = sqlx::query_scalar("SELECT status FROM scan_runs WHERE id=$1")
        .bind(run)
        .fetch_one(&db)
        .await?;
    assert_eq!(status, "partial");
    let all: i64 = sqlx::query_scalar("SELECT count(*) FROM source_errors WHERE run_id=$1")
        .bind(run)
        .fetch_one(&db)
        .await?;
    assert_eq!(all, 2);
    let current: i64 = sqlx::query_scalar("SELECT count(*) FROM source_errors e JOIN scan_runs r ON r.id=e.run_id WHERE run_id=$1 AND e.id>r.attempt_error_floor").bind(run).fetch_one(&db).await?;
    assert_eq!(current, 1);
    Ok(())
}

#[sqlx::test]
async fn equal_timestamp_keeps_current_and_evidence_consistent(db: PgPool) -> anyhow::Result<()> {
    let c = synthetic_config()?;
    let mut first = RawProject::new(
        "github",
        "fixture/tie",
        "https://github.com/fixture/tie",
        "synthetic",
    );
    first.fetched_at = DateTime::<Utc>::from_timestamp(Utc::now().timestamp(), 0).unwrap();
    first.data = json!({"marker":"first","stars":10});
    let a = new_run(&db, "tie-first").await?;
    let (id, _, _) = store::record(&db, &c, a, &[first.clone()], &[]).await?;
    let mut second = first;
    second.data["marker"] = json!("second");
    let b = new_run(&db, "tie-second").await?;
    store::record(&db, &c, b, &[second], &[]).await?;
    let (current, source, score): (Value, Value, Value) = sqlx::query_as("SELECT p.current_data,s.raw_data,p.score FROM projects p JOIN project_sources s ON s.project_id=p.id WHERE p.id=$1").bind(id).fetch_one(&db).await?;
    assert_eq!(source["data"]["marker"], "first");
    assert_eq!(
        current["data"]["marker"], source["data"]["marker"],
        "equal-time evidence and current view diverged"
    );
    assert!(
        score["total"].is_number(),
        "first observation must initialize score"
    );
    Ok(())
}

#[sqlx::test]
async fn diagnostics_does_not_show_interrupted_attempt_status(db: PgPool) -> anyhow::Result<()> {
    let mut c = synthetic_config()?;
    let run = new_run(&db, "manual-diagnostics-retry").await?;
    sqlx::query("UPDATE scan_runs SET started_at=now()-interval '10 minutes',finished_at=now()-interval '4 minutes',status='failed' WHERE id=$1").bind(run).execute(&db).await?;
    forgeglimpse::scan::error(&db, run, "rss", "synthetic previous error").await?;
    sqlx::query("INSERT INTO source_status(source,status,count,checked_at) VALUES('rss','unavailable',0,now()-interval '5 minutes')").execute(&db).await?;
    assert_eq!(
        forgeglimpse::scan::run(&db, &c, "manual-diagnostics-retry", None).await?,
        run
    );
    c.scanner.sources = vec!["rss".into()];
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/api/diagnostics", listener.local_addr()?);
    let app = forgeglimpse::web::router(db.clone(), c);
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let output: Value = reqwest::get(&url).await?.error_for_status()?.json().await?;
    server.abort();
    assert_eq!(
        output["checks"],
        json!([]),
        "old source status was misattributed to successful retry"
    );
    Ok(())
}

#[sqlx::test]
async fn replay_keeps_snapshot_but_persists_new_source_evidence(db: PgPool) -> anyhow::Result<()> {
    let c = synthetic_config()?;
    let run = new_run(&db, "replay-evidence").await?;
    let mut first = RawProject::new(
        "github",
        "fixture/replay",
        "https://github.com/fixture/replay",
        "key-a",
    );
    first.fetched_at = DateTime::<Utc>::from_timestamp(Utc::now().timestamp(), 0).unwrap();
    first.data = json!({"marker":"first","stars":1});
    let (id, _, _) = store::record(&db, &c, run, &[first.clone()], &[]).await?;
    let mut updated = first;
    updated.fetched_at += Duration::seconds(5);
    updated.data["marker"] = json!("new");
    let mut additional = updated.clone();
    additional.evidence = "key-b".into();
    store::record(&db, &c, run, &[updated.clone(), additional], &[]).await?;
    let observations: Vec<(String,DateTime<Utc>,Value)> = sqlx::query_as("SELECT evidence,fetched_at,raw_data FROM project_sources WHERE project_id=$1 ORDER BY evidence").bind(id).fetch_all(&db).await?;
    assert_eq!(observations.len(), 2, "replay lost additional evidence");
    assert_eq!(observations[0].1, updated.fetched_at);
    assert_eq!(observations[0].2["data"]["marker"], "new");
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM project_snapshots WHERE project_id=$1 AND run_id=$2",
    )
    .bind(id)
    .bind(run)
    .fetch_one(&db)
    .await?;
    assert_eq!(count, 1);
    let snapshot: Value = sqlx::query_scalar(
        "SELECT raw_data FROM project_snapshots WHERE project_id=$1 AND run_id=$2",
    )
    .bind(id)
    .bind(run)
    .fetch_one(&db)
    .await?;
    assert_eq!(snapshot["data"]["marker"], "first");
    Ok(())
}
