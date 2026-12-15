use chrono::Duration;
use forgeglimpse::{config::Config, model::RawProject, store};
use serde_json::json;
use sqlx::PgPool;
#[sqlx::test]
async fn repeat_and_cross_source(db: PgPool) -> anyhow::Result<()> {
    let c = Config::load()?;
    c.sync(&db).await?;
    let mut a = RawProject::new(
        "github",
        "Org/Tool",
        "https://github.com/Org/Tool",
        "https://api.github.com/repos/Org/Tool",
    );
    a.fetched_at -= Duration::days(7);
    a.data = json!({"stars":10,"license":"MIT","dependencies":[{"name":"dep"}],"findings":[{"severity":"medium"}],"topics":["a"]});
    let b = RawProject::new(
        "hn",
        "story",
        "https://github.com/org/tool.git#readme",
        "https://news.ycombinator.com/item?id=1",
    );
    let run = sqlx::query_scalar("INSERT INTO scan_runs(run_key) VALUES('first') RETURNING id")
        .fetch_one(&db)
        .await?;
    for _ in 0..2 {
        let (_, score, r) = store::record(&db, &c, run, &[a.clone(), b.clone()], &[]).await?;
        assert_eq!(r.data["mentions"], 2);
        assert!(score["metrics"]["growth_7d"].is_null());
    }
    for table in [
        "project_scores",
        "project_snapshots",
        "projects",
        "project_dependencies",
        "project_security_findings",
    ] {
        assert_eq!(
            sqlx::query_scalar::<_, i64>(&format!("SELECT count(*) FROM {table}"))
                .fetch_one(&db)
                .await?,
            1
        );
    }
    let next = sqlx::query_scalar("INSERT INTO scan_runs(run_key) VALUES('second') RETURNING id")
        .fetch_one(&db)
        .await?;
    a.fetched_at += Duration::days(7);
    a.data["stars"] = json!(8);
    a.data["license"] = json!("Apache-2.0");
    let (_, s, _) = store::record(&db, &c, next, &[a], &[]).await?;
    assert_eq!(s["metrics"]["growth_7d"], -2);
    assert_eq!(s["metrics"]["license_changed"], true);
    assert!(s["metrics"]["growth_1d"].is_null());
    Ok(())
}
