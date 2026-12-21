use chrono::{DateTime, Utc};
use forgeglimpse::{config::Config, web};
use serde_json::{Value, json};
use sqlx::PgPool;

#[sqlx::test]
async fn diagnostics_separate_inspection_and_schedule(db: PgPool) -> anyhow::Result<()> {
    let mut c = Config::load()?;
    c.setup_complete = false;
    c.scanner.interval_minutes = 360;
    c.scanner.sources = ["github", "gitlab", "reddit", "codeberg"]
        .into_iter()
        .map(String::from)
        .collect();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/api/diagnostics", listener.local_addr()?);
    let app = web::router(db.clone(), c);
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let get = async || -> anyhow::Result<Value> {
        Ok(reqwest::get(&url).await?.error_for_status()?.json().await?)
    };
    let initial = get().await?;
    assert!(initial["next_at"].is_null());
    assert_eq!(initial["checks"], json!([]));

    sqlx::query("INSERT INTO settings(key,value) VALUES('setup_complete','true')")
        .execute(&db)
        .await?;
    sqlx::query("INSERT INTO scan_runs(id,run_key,status,started_at,finished_at,processed) VALUES
        (11,'periodic-old','partial',now()-interval '8 hours',now()-interval '7 hours',60),
        (12,'periodic-latest','partial',now()-interval '3 hours',now()-interval '170 minutes',71),
        (13,'manual-sensitive','ok',now()-interval '1 hour',now()-interval '30 minutes',1),
        (14,'profile-sensitive','partial',now()-interval '20 minutes',now()-interval '10 minutes',50)")
        .execute(&db).await?;
    sqlx::query(
        "INSERT INTO source_errors(run_id,source,message) VALUES
        (11,'github','api.github.com HTTP 401 Unauthorized'),
        (12,'github','api.github.com HTTP 422 Unprocessable Entity'),
        (12,'github','api.github.com HTTP 422 Unprocessable Entity'),
        (12,'github','sensitive/repo: [String(\"blob_size\")]'),
        (12,'codeberg','codeberg.org HTTP 429 Too Many Requests'),
        (12,'gitlab','gitlab.com temporarily rate limited'),
        (12,'gitlab','sensitive URL and error'),
        (12,'reddit','REDDIT_TOKEN missing'),
        (12,'npm','disabled source'),
        (12,'sensitive','sensitive message'),
        (14,'github','api.github.com HTTP 403 Forbidden')",
    )
    .execute(&db)
    .await?;
    sqlx::query(
        "INSERT INTO source_status(source,checked_at,status,count) VALUES
        ('github',now()-interval '45 minutes','ok',1),
        ('codeberg',now()-interval '175 minutes','unavailable',0)",
    )
    .execute(&db)
    .await?;
    let expected: DateTime<Utc> =
        sqlx::query_scalar("SELECT started_at+interval '6 hours' FROM scan_runs WHERE id=12")
            .fetch_one(&db)
            .await?;
    let data = get().await?;
    assert_eq!(data["next_at"], json!(expected));
    assert!(!data.to_string().contains("sensitive"));
    let checks = data["checks"].as_array().unwrap();
    assert_eq!(checks.len(), 5);
    let reasons = |source: &str, scope: &str| {
        &checks
            .iter()
            .find(|c| c["source"] == source && c["scope"] == scope)
            .unwrap()["reasons"]
    };
    assert_eq!(reasons("github", "manual"), &json!({}));
    assert_eq!(
        reasons("github", "periodic"),
        &json!({"http_422":2,"size":1})
    );
    assert_eq!(reasons("codeberg", "periodic"), &json!({"http_429":1}));
    assert_eq!(
        reasons("gitlab", "periodic"),
        &json!({"rate_limit":1,"unknown":1})
    );
    assert_eq!(reasons("reddit", "periodic"), &json!({"reddit_token":1}));

    sqlx::query("INSERT INTO scan_runs(id,run_key) VALUES(15,'periodic-next')")
        .execute(&db)
        .await?;
    let running = get().await?;
    assert_eq!(running["running"], true);
    assert!(running["next_at"].is_null());
    sqlx::query("UPDATE scan_runs SET status='ok',processed=12,finished_at=now() WHERE id=15")
        .execute(&db)
        .await?;
    assert_eq!(get().await?["checks"], json!([]));
    server.abort();
    Ok(())
}
