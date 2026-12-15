use forgeglimpse::{config::Config, model::RawProject, store, telegram};
use serde_json::json;
use sqlx::PgPool;
#[sqlx::test]
async fn watch_events_deduplicated(db: PgPool) -> anyhow::Result<()> {
    let mut c = Config::load()?;
    let mut p = RawProject::new(
        "github",
        "sample/project",
        "https://github.com/sample/project",
        "https://api.github.com/repos/sample/project",
    );
    p.fetched_at -= chrono::Duration::days(1);
    p.data = json!({"release":"v1","stars":1,"license":"MIT"});
    let a = sqlx::query_scalar("INSERT INTO scan_runs(run_key) VALUES('a') RETURNING id")
        .fetch_one(&db)
        .await?;
    store::record(&db, &c, a, &[p.clone()], &[]).await?;
    p.fetched_at += chrono::Duration::days(1);
    p.data = json!({"release":"v2","stars":80,"license":"Apache-2.0","findings":[{"kind":"osv","severity":"critical","detail":"test"}]});
    let b = sqlx::query_scalar("INSERT INTO scan_runs(run_key) VALUES('b') RETURNING id")
        .fetch_one(&db)
        .await?;
    let (id, score, r) = store::record(&db, &c, b, &[p], &[]).await?;
    c.telegram.enabled = true;
    c.telegram.profiles = vec!["test-unmatched".into()];
    telegram::events(&db, &c, id, &r, &score).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM notifications")
            .fetch_one(&db)
            .await?,
        0
    );
    store::watch(&db, &r.url, true).await?;
    for _ in 0..2 {
        telegram::events(&db, &c, id, &r, &score).await?
    }
    let kinds = sqlx::query_scalar::<_, String>(
        "SELECT kind FROM notifications WHERE state='pending' ORDER BY kind",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(kinds, ["growth", "license", "release", "security"]);
    Ok(())
}
