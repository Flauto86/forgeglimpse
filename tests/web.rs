use forgeglimpse::{config::Config, web};
use serde_json::{Value, json};
use sqlx::PgPool;
#[sqlx::test]
async fn web_settings(db: PgPool) -> anyhow::Result<()> {
    let c = Config::load()?;
    c.sync(&db).await?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    let app = web::router(db.clone(), c.clone());
    let handle = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let http = reqwest::Client::new();
    let state = format!("{base}/api/state");
    let set = format!("{base}/api/settings");
    assert_eq!(
        http.get(&state)
            .header("host", "remote.invalid")
            .send()
            .await?
            .status(),
        403
    );
    assert_eq!(
        http.post(&set)
            .json(&json!({"reset":true}))
            .send()
            .await?
            .status(),
        403
    );
    for (payload, code) in [
        (
            json!({"model":"example","provider":"openai","description":"notation"}),
            400,
        ),
        (
            json!({"model":"example","provider":"openrouter","confirm_cloud":true,"description":"notation"}),
            401,
        ),
        (
            json!({"model":"example","provider":"unknown","confirm_cloud":true,"description":"notation"}),
            422,
        ),
        (
            json!({"model":"example","confirm_cloud":true,"description":"notation"}),
            400,
        ),
    ] {
        let res = http
            .post(format!("{base}/api/profile-draft"))
            .header("X-ForgeGlimpse", "1")
            .json(&payload)
            .send()
            .await?;
        assert_eq!(res.status(), code);
    }
    let first = http
        .get(&state)
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    assert_eq!(first["setup_complete"], false);
    assert_eq!(first["total"], 0);
    let mut prefs = c.preferences();
    prefs.mode = "eco".into();
    let settings = json!({"sources":["github"],"profiles":[c.profiles[0]],"preferences":prefs});
    for key in ["telegram_enabled", "llm_enabled"] {
        let mut bad = settings.clone();
        bad["preferences"][key] = json!(true);
        bad["preferences"]["model"] = json!("cloud");
        assert_eq!(
            http.post(&set)
                .header("X-ForgeGlimpse", "1")
                .json(&bad)
                .send()
                .await?
                .status(),
            400
        );
    }
    assert!(!c.effective(&db).await?.setup_complete);
    http.post(&set)
        .header("X-ForgeGlimpse", "1")
        .json(&settings)
        .send()
        .await?
        .error_for_status()?;
    let v = http
        .get(&state)
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    assert_eq!(v["profiles"], settings["profiles"]);
    assert_eq!(v["sources"], settings["sources"]);
    assert_eq!(v["overridden"], true);
    assert_eq!(v["setup_complete"], true);
    assert_eq!(v["preferences"], settings["preferences"]);
    assert_eq!(
        Config::load()?
            .effective(&db)
            .await?
            .scanner
            .interval_minutes,
        720
    );
    assert_eq!(
        http.post(&set)
            .header("X-ForgeGlimpse", "1")
            .json(&json!({"sources":["fake"]}))
            .send()
            .await?
            .status(),
        400
    );
    http.post(&set)
        .header("X-ForgeGlimpse", "1")
        .json(&json!({"reset":true}))
        .send()
        .await?
        .error_for_status()?;
    assert_eq!(c.effective(&db).await?.profiles.len(), c.profiles.len());
    assert_eq!(c.effective(&db).await?.preferences(), c.preferences());
    handle.abort();
    Ok(())
}
