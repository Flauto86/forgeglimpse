use forgeglimpse::{config::Config, llm, model::RawProject, store};
use serde_json::json;
use sqlx::PgPool;
#[sqlx::test]
#[ignore = "opt-in local Ollama integration, two chat requests"]
async fn ollama(db: PgPool) -> anyhow::Result<()> {
    let mut c = Config::load()?;
    assert_eq!(c.llm.provider, "ollama");
    c.llm.enabled = true;
    c.llm.embedding_model = "nomic-embed-text:latest".into();
    let mut r = RawProject::new(
        "fixture",
        "test/tuner",
        "https://example.org/tuner",
        "https://example.org/tuner",
    );
    r.data = json!({"description":"Synthetic test only. A local piano tuner for teachers.","language":"Rust","license":"MIT","readme":"Example test application, offline, analyses one WAV file."});
    let run = sqlx::query_scalar("INSERT INTO scan_runs(run_key) VALUES('llm') RETURNING id")
        .fetch_one(&db)
        .await?;
    let (id, _, _) = store::record(&db, &c, run, &[r.clone()], &[]).await?;
    llm::embedding(&c.llm, &mut r).await?;
    llm::analyze(&db, &c.llm, id, &r).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM project_analyses")
            .fetch_one(&db)
            .await?,
        2
    );
    Ok(())
}
