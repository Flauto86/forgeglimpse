use forgeglimpse::{config::Config, telegram::command};
use sqlx::PgPool;
#[sqlx::test]
async fn offline_commands(db: PgPool) -> anyhow::Result<()> {
    let c = Config::load()?;
    for cmd in [
        "/today",
        "/week",
        "/profile ai",
        "/search rust",
        "/inspect ..",
        "/clusters",
        "/commercial",
        "/security",
        "/stats",
        "/watch test/example",
        "/watch Test/Example",
    ] {
        assert!(!command(&db, &c, cmd).await?.is_empty())
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM watchlist")
            .fetch_one(&db)
            .await?,
        1
    );
    command(&db, &c, "/unwatch test/example").await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM watchlist")
            .fetch_one(&db)
            .await?,
        0
    );
    Ok(())
}
