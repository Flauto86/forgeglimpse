use super::*;
use serde_json::json;

fn fixture_config() -> Result<Config> {
    Ok(serde_json::from_value(json!({
        "database":{"url":""},
        "scanner":{"interval_minutes":60,"max_projects_per_source":10,"min_score_for_notification":100,"detail_limit":0,"sources":["rss"],"rss":[],"denied_licenses":[],"profile_queries":1},
        "llm":{"enabled":false,"provider":"ollama","base_url":"","model":"","embedding_model":"","models":{},"max_projects":0,"timeout_seconds":1},
        "telegram":{"enabled":false,"bot_token":"","chat_id":"","notifications":[],"profiles":[],"daily_hour":0,"weekly_hour":0},
        "security":{"sandbox_enabled":false,"network_enabled":false,"timeout_seconds":1,"max_memory_mb":128,"cpus":1.0},
        "profiles":[{"id":"fixture","title":"Fixture","keywords":["fixture"],"synonyms":[],"topics":[],"languages":[],"exclude":[],"min_age":0,"max_age":365,"priority":1,"sources":["rss"],"interval_minutes":60}]
    }))?)
}

#[test]
fn b06_checkpoint_package_identity_is_not_search_url() -> Result<()> {
    let c = fixture_config()?;
    let mut a = RawProject::new(
        "crates",
        "fixture-a",
        "https://github.com/fixture/packages",
        "https://crates.io/api/v1/crates?q=fixture",
    );
    a.data = json!({"package_url":"https://crates.io/crates/fixture-a"});
    let mut b = a.clone();
    b.name = "fixture-b".into();
    b.data["package_url"] = json!("https://crates.io/crates/fixture-b");
    let checkpoint = Checkpoint::new(&c.profiles[0], "crates", &[a.clone(), b.clone()]).unwrap();
    let mut saved = HashSet::from([observation_key(&a).unwrap()]);
    assert!(!checkpoint.retained(&saved));
    saved.insert(observation_key(&b).unwrap());
    assert!(checkpoint.retained(&saved));
    Ok(())
}

struct FixtureCollector;
#[async_trait::async_trait]
impl SourceCollector for FixtureCollector {
    async fn collect(&self, q: &Query) -> Result<Vec<RawProject>> {
        let name = if q.term.is_empty() {
            "fixture/a"
        } else {
            "fixture/b"
        };
        let mut row = RawProject::new(
            "rss",
            name,
            &format!("https://github.com/{name}"),
            "synthetic",
        );
        row.data = json!({"description":"fixture","marker":name});
        Ok(vec![row])
    }
}
fn fixture_build(_: &str, _: Http, _: &[String]) -> Result<Box<dyn SourceCollector>> {
    Ok(Box::new(FixtureCollector))
}

#[sqlx::test]
async fn checkpoint_waits_for_all_observations(db: PgPool) -> Result<()> {
    let c = fixture_config()?;
    c.sync(&db).await?;
    let run: i64 = sqlx::query_scalar(
        "INSERT INTO scan_runs(run_key) VALUES('checkpoint-retry') RETURNING id",
    )
    .fetch_one(&db)
    .await?;
    sqlx::query("ALTER TABLE projects ADD CONSTRAINT fixture_block CHECK (canonical <> 'https://github.com/fixture/b')").execute(&db).await?;
    let failure = collect_with(&db, &c, run, None, fixture_build).await;
    assert!(
        failure.is_err(),
        "injected persistence failure was not reached"
    );
    let saved: i64 = sqlx::query_scalar("SELECT count(*) FROM project_snapshots WHERE run_id=$1")
        .bind(run)
        .fetch_one(&db)
        .await?;
    assert_eq!(
        saved, 1,
        "first observation should have committed before the second failed"
    );
    let checkpoints: i64 =
        sqlx::query_scalar("SELECT count(*) FROM profile_runs WHERE profile_id='fixture'")
            .fetch_one(&db)
            .await?;
    assert_eq!(
        checkpoints, 0,
        "profile checkpoint advanced before all observations persisted"
    );
    let last: Option<chrono::DateTime<Utc>> =
        sqlx::query_scalar("SELECT last_scan FROM profiles WHERE id='fixture'")
            .fetch_one(&db)
            .await?;
    assert!(last.is_none());
    sqlx::query("ALTER TABLE projects DROP CONSTRAINT fixture_block")
        .execute(&db)
        .await?;
    collect_with(&db, &c, run, None, fixture_build).await?;
    let saved: Vec<String> = sqlx::query_scalar("SELECT p.canonical FROM project_snapshots s JOIN projects p ON p.id=s.project_id WHERE run_id=$1 ORDER BY p.canonical").bind(run).fetch_all(&db).await?;
    assert_eq!(
        saved,
        vec![
            "https://github.com/fixture/a",
            "https://github.com/fixture/b"
        ]
    );
    let checkpoints: i64 =
        sqlx::query_scalar("SELECT count(*) FROM profile_runs WHERE profile_id='fixture'")
            .fetch_one(&db)
            .await?;
    assert_eq!(checkpoints, 1);
    let last: Option<chrono::DateTime<Utc>> =
        sqlx::query_scalar("SELECT last_scan FROM profiles WHERE id='fixture'")
            .fetch_one(&db)
            .await?;
    assert!(last.is_some());
    collect_with(&db, &c, run, None, fixture_build).await?;
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM project_snapshots WHERE run_id=$1")
        .bind(run)
        .fetch_one(&db)
        .await?;
    assert_eq!(n, 2);
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM project_sources")
        .fetch_one(&db)
        .await?;
    assert_eq!(n, 2);
    Ok(())
}

struct PartialCollector;
#[async_trait::async_trait]
impl SourceCollector for PartialCollector {
    async fn collect(&self, q: &Query) -> Result<Vec<RawProject>> {
        let mut rows = FixtureCollector.collect(q).await?;
        if !q.term.is_empty() {
            rows[0].data["partial_errors"] = json!(["synthetic"]);
        }
        Ok(rows)
    }
}
fn partial_build(_: &str, _: Http, _: &[String]) -> Result<Box<dyn SourceCollector>> {
    Ok(Box::new(PartialCollector))
}

#[sqlx::test]
async fn partial_response_never_advances_checkpoint(db: PgPool) -> Result<()> {
    let c = fixture_config()?;
    c.sync(&db).await?;
    let run: i64 = sqlx::query_scalar(
        "INSERT INTO scan_runs(run_key) VALUES('checkpoint-partial') RETURNING id",
    )
    .fetch_one(&db)
    .await?;
    collect_with(&db, &c, run, None, partial_build).await?;
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM project_snapshots WHERE run_id=$1")
        .bind(run)
        .fetch_one(&db)
        .await?;
    assert_eq!(n, 2);
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM source_errors WHERE run_id=$1")
        .bind(run)
        .fetch_one(&db)
        .await?;
    assert_eq!(n, 1);
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM profile_runs")
        .fetch_one(&db)
        .await?;
    assert_eq!(n, 0);
    Ok(())
}

#[sqlx::test]
async fn changed_or_disabled_profile_rejects_old_checkpoint(db: PgPool) -> Result<()> {
    let mut c = fixture_config()?;
    c.sync(&db).await?;
    let run: i64 = sqlx::query_scalar(
        "INSERT INTO scan_runs(run_key) VALUES('checkpoint-settings') RETURNING id",
    )
    .fetch_one(&db)
    .await?;
    let candidate = Checkpoint::new(&c.profiles[0], "rss", &[]).unwrap();
    c.profiles[0].title = "Changed".into();
    c.sync(&db).await?;
    commit_checkpoints(&db, run, vec![candidate]).await?;
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM profile_runs")
        .fetch_one(&db)
        .await?;
    assert_eq!(n, 0);
    let candidate = Checkpoint::new(&c.profiles[0], "rss", &[]).unwrap();
    sqlx::query("INSERT INTO settings(key,value) VALUES('sources','[]'::jsonb)")
        .execute(&db)
        .await?;
    commit_checkpoints(&db, run, vec![candidate]).await?;
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM profile_runs")
        .fetch_one(&db)
        .await?;
    assert_eq!(n, 0);
    Ok(())
}

#[sqlx::test]
async fn clean_scan_matches_replayed_fixture(db: PgPool) -> Result<()> {
    let c = fixture_config()?;
    c.sync(&db).await?;
    let run: i64 = sqlx::query_scalar(
        "INSERT INTO scan_runs(run_key) VALUES('checkpoint-clean') RETURNING id",
    )
    .fetch_one(&db)
    .await?;
    collect_with(&db, &c, run, None, fixture_build).await?;
    let saved: Vec<String> = sqlx::query_scalar("SELECT p.canonical FROM project_snapshots s JOIN projects p ON p.id=s.project_id WHERE run_id=$1 ORDER BY p.canonical").bind(run).fetch_all(&db).await?;
    assert_eq!(
        saved,
        vec![
            "https://github.com/fixture/a",
            "https://github.com/fixture/b"
        ]
    );
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM project_sources")
        .fetch_one(&db)
        .await?;
    assert_eq!(n, 2);
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM profile_runs")
        .fetch_one(&db)
        .await?;
    assert_eq!(n, 1);
    Ok(())
}

#[sqlx::test]
async fn targeted_partial_preserves_evidence_without_checkpoint(db: PgPool) -> Result<()> {
    let c = fixture_config()?;
    c.sync(&db).await?;
    assert!(profiles::request(&db, &c, "fixture").await?);
    let key: String =
        sqlx::query_scalar("SELECT run_key FROM profile_search WHERE profile_id='fixture'")
            .fetch_one(&db)
            .await?;
    let run: i64 = sqlx::query_scalar("INSERT INTO scan_runs(run_key) VALUES($1) RETURNING id")
        .bind(&key)
        .fetch_one(&db)
        .await?;
    profiles::collect_with(&db, &c, run, &c.profiles[0], &key, partial_build).await?;
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM project_snapshots WHERE run_id=$1")
        .bind(run)
        .fetch_one(&db)
        .await?;
    assert_eq!(
        n, 1,
        "partial response's valid observation must be persisted"
    );
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM source_errors WHERE run_id=$1")
        .bind(run)
        .fetch_one(&db)
        .await?;
    assert_eq!(n, 1);
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM profile_runs WHERE profile_id='fixture'")
        .fetch_one(&db)
        .await?;
    assert_eq!(n, 0, "targeted partial response advanced the checkpoint");
    let last: Option<chrono::DateTime<Utc>> =
        sqlx::query_scalar("SELECT last_scan FROM profiles WHERE id='fixture'")
            .fetch_one(&db)
            .await?;
    assert!(last.is_none());
    Ok(())
}

async fn targeted_fixture_run(db: &PgPool, c: &Config) -> Result<(String, i64)> {
    assert!(profiles::request(db, c, "fixture").await?);
    let key: String =
        sqlx::query_scalar("SELECT run_key FROM profile_search WHERE profile_id='fixture'")
            .fetch_one(db)
            .await?;
    let run: i64 = sqlx::query_scalar("INSERT INTO scan_runs(run_key) VALUES($1) RETURNING id")
        .bind(&key)
        .fetch_one(db)
        .await?;
    Ok((key, run))
}

#[sqlx::test]
async fn targeted_clean_followup_advances_checkpoint_without_duplicate_project(
    db: PgPool,
) -> Result<()> {
    let c = fixture_config()?;
    c.sync(&db).await?;
    let (first_key, first_run) = targeted_fixture_run(&db, &c).await?;
    profiles::collect_with(
        &db,
        &c,
        first_run,
        &c.profiles[0],
        &first_key,
        partial_build,
    )
    .await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM profile_runs")
            .fetch_one(&db)
            .await?,
        0
    );
    sqlx::query("UPDATE profile_search SET state='partial',finished_at=now() WHERE run_key=$1")
        .bind(&first_key)
        .execute(&db)
        .await?;
    let (key, run) = targeted_fixture_run(&db, &c).await?;
    assert_ne!(key, first_key);
    profiles::collect_with(&db, &c, run, &c.profiles[0], &key, fixture_build).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM projects")
            .fetch_one(&db)
            .await?,
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM project_snapshots WHERE run_id IN ($1,$2)"
        )
        .bind(first_run)
        .bind(run)
        .fetch_one(&db)
        .await?,
        2
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM source_errors WHERE run_id=$1")
            .bind(first_run)
            .fetch_one(&db)
            .await?,
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM profile_runs")
            .fetch_one(&db)
            .await?,
        1
    );
    Ok(())
}

struct InvalidCollector;
#[async_trait::async_trait]
impl SourceCollector for InvalidCollector {
    async fn collect(&self, q: &Query) -> Result<Vec<RawProject>> {
        let mut rows = FixtureCollector.collect(q).await?;
        rows[0].url = "http://github.com/fixture/b".into();
        Ok(rows)
    }
}
fn invalid_build(_: &str, _: Http, _: &[String]) -> Result<Box<dyn SourceCollector>> {
    Ok(Box::new(InvalidCollector))
}

#[sqlx::test]
async fn targeted_invalid_evidence_does_not_stamp(db: PgPool) -> Result<()> {
    let c = fixture_config()?;
    c.sync(&db).await?;
    let (key, run) = targeted_fixture_run(&db, &c).await?;
    profiles::collect_with(&db, &c, run, &c.profiles[0], &key, invalid_build).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM project_snapshots WHERE run_id=$1")
            .bind(run)
            .fetch_one(&db)
            .await?,
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM source_errors WHERE run_id=$1")
            .bind(run)
            .fetch_one(&db)
            .await?,
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM profile_runs")
            .fetch_one(&db)
            .await?,
        0
    );
    Ok(())
}

struct EmptyCollector;
#[async_trait::async_trait]
impl SourceCollector for EmptyCollector {
    async fn collect(&self, _: &Query) -> Result<Vec<RawProject>> {
        Ok(vec![])
    }
}
fn empty_build(_: &str, _: Http, _: &[String]) -> Result<Box<dyn SourceCollector>> {
    Ok(Box::new(EmptyCollector))
}

#[sqlx::test]
async fn targeted_clean_empty_response_is_completed(db: PgPool) -> Result<()> {
    let c = fixture_config()?;
    c.sync(&db).await?;
    let (key, run) = targeted_fixture_run(&db, &c).await?;
    profiles::collect_with(&db, &c, run, &c.profiles[0], &key, empty_build).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM project_snapshots WHERE run_id=$1")
            .bind(run)
            .fetch_one(&db)
            .await?,
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM source_errors WHERE run_id=$1")
            .bind(run)
            .fetch_one(&db)
            .await?,
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM profile_runs")
            .fetch_one(&db)
            .await?,
        1
    );
    Ok(())
}

struct FailedCollector;
#[async_trait::async_trait]
impl SourceCollector for FailedCollector {
    async fn collect(&self, _: &Query) -> Result<Vec<RawProject>> {
        anyhow::bail!("synthetic source failure")
    }
}
fn failed_build(_: &str, _: Http, _: &[String]) -> Result<Box<dyn SourceCollector>> {
    Ok(Box::new(FailedCollector))
}

#[sqlx::test]
async fn targeted_all_failed_sources_returns_failure_without_checkpoint(db: PgPool) -> Result<()> {
    let c = fixture_config()?;
    c.sync(&db).await?;
    let (key, run) = targeted_fixture_run(&db, &c).await?;
    assert!(
        profiles::collect_with(&db, &c, run, &c.profiles[0], &key, failed_build)
            .await
            .is_err()
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM source_errors WHERE run_id=$1")
            .bind(run)
            .fetch_one(&db)
            .await?,
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM profile_runs")
            .fetch_one(&db)
            .await?,
        0
    );
    Ok(())
}

#[sqlx::test]
async fn targeted_replaced_run_key_does_not_stamp(db: PgPool) -> Result<()> {
    let c = fixture_config()?;
    c.sync(&db).await?;
    let (key, run) = targeted_fixture_run(&db, &c).await?;
    let candidate = Checkpoint::new(&c.profiles[0], "rss", &[]).unwrap();
    sqlx::query("UPDATE profile_search SET run_key='replacement-key' WHERE run_key=$1")
        .bind(&key)
        .execute(&db)
        .await?;
    commit_checkpoints_for(&db, run, vec![candidate], Some(&key)).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM profile_runs")
            .fetch_one(&db)
            .await?,
        0
    );
    Ok(())
}

#[sqlx::test]
async fn targeted_persistence_failure_never_stamps(db: PgPool) -> Result<()> {
    let c = fixture_config()?;
    c.sync(&db).await?;
    let (key, run) = targeted_fixture_run(&db, &c).await?;
    sqlx::query("ALTER TABLE projects ADD CONSTRAINT targeted_fixture_block CHECK (canonical <> 'https://github.com/fixture/b')").execute(&db).await?;
    assert!(
        profiles::collect_with(&db, &c, run, &c.profiles[0], &key, fixture_build)
            .await
            .is_err()
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM profile_runs")
            .fetch_one(&db)
            .await?,
        0
    );
    Ok(())
}

struct MixedCollector {
    source: String,
    partial: bool,
}
#[async_trait::async_trait]
impl SourceCollector for MixedCollector {
    async fn collect(&self, _: &Query) -> Result<Vec<RawProject>> {
        let name = format!("fixture/{}", self.source);
        let mut row = RawProject::new(
            &self.source,
            &name,
            &format!("https://github.com/{name}"),
            "synthetic",
        );
        row.data = json!({"description":"fixture","marker":name});
        if self.partial {
            row.data["partial_errors"] = json!(["synthetic"]);
        }
        Ok(vec![row])
    }
}
fn mixed_build(src: &str, _: Http, _: &[String]) -> Result<Box<dyn SourceCollector>> {
    Ok(Box::new(MixedCollector {
        source: src.to_owned(),
        partial: src == "hn",
    }))
}
fn mixed_factory_error(src: &str, _: Http, _: &[String]) -> Result<Box<dyn SourceCollector>> {
    if src == "hn" {
        anyhow::bail!("synthetic adapter build failure");
    }
    Ok(Box::new(MixedCollector {
        source: src.to_owned(),
        partial: false,
    }))
}
fn two_source_config() -> Result<Config> {
    let mut c = fixture_config()?;
    c.scanner.sources.push("hn".into());
    c.profiles[0].sources.push("hn".into());
    Ok(c)
}

#[sqlx::test]
async fn targeted_mixed_complete_partial_stamps_only_complete_source(db: PgPool) -> Result<()> {
    let c = two_source_config()?;
    c.sync(&db).await?;
    let (key, run) = targeted_fixture_run(&db, &c).await?;
    profiles::collect_with(&db, &c, run, &c.profiles[0], &key, mixed_build).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM project_snapshots WHERE run_id=$1")
            .bind(run)
            .fetch_one(&db)
            .await?,
        2
    );
    let sources: Vec<String> =
        sqlx::query_scalar("SELECT source FROM profile_runs ORDER BY source")
            .fetch_all(&db)
            .await?;
    assert_eq!(sources, vec!["rss"]);
    let failed: Vec<String> =
        sqlx::query_scalar("SELECT source FROM source_errors WHERE run_id=$1 ORDER BY source")
            .bind(run)
            .fetch_all(&db)
            .await?;
    assert_eq!(failed, vec!["hn"]);
    Ok(())
}

#[sqlx::test]
async fn targeted_adapter_build_failure_preserves_other_source(db: PgPool) -> Result<()> {
    let c = two_source_config()?;
    c.sync(&db).await?;
    let (key, run) = targeted_fixture_run(&db, &c).await?;
    let result =
        profiles::collect_with(&db, &c, run, &c.profiles[0], &key, mixed_factory_error).await;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM project_snapshots WHERE run_id=$1")
            .bind(run)
            .fetch_one(&db)
            .await?,
        1,
        "healthy source evidence lost on another adapter's construction failure"
    );
    assert!(result.is_ok());
    let sources: Vec<String> =
        sqlx::query_scalar("SELECT source FROM profile_runs ORDER BY source")
            .fetch_all(&db)
            .await?;
    assert_eq!(sources, vec!["rss"]);
    let failed: Vec<String> =
        sqlx::query_scalar("SELECT source FROM source_errors WHERE run_id=$1 ORDER BY source")
            .bind(run)
            .fetch_all(&db)
            .await?;
    assert_eq!(failed, vec!["hn"]);
    Ok(())
}
