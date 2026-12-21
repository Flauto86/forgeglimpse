use forgeglimpse::{config::Config, radar, web};
use serde_json::{Value, json};
use sqlx::PgPool;

#[sqlx::test]
async fn comparison_snapshot_and_source_controls(db: PgPool) -> anyhow::Result<()> {
    let c = Config::load()?;
    let profile = c.profiles[0].id.clone();
    sqlx::query("INSERT INTO projects(id,canonical,name,url,last_seen,current_data,score,matches)
      SELECT i,'https://github.com/test/'||i,'test/'||i,'https://github.com/test/'||i,now(),
      jsonb_build_object('data',jsonb_build_object('description','Repository tracker','created_at',now()-interval '1 day')),
      '{}',CASE WHEN i<3 THEN ARRAY[$1::text] ELSE ARRAY[]::text[] END FROM generate_series(1,3) i").bind(&profile).execute(&db).await?;
    sqlx::query("INSERT INTO recommendation_events(project_id,mark) VALUES(1,'skip'),(1,'using'),(2,'later'),(3,'interesting')").execute(&db).await?;
    radar::refresh(&db).await?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/api/radar", listener.local_addr()?);
    let app = web::router(db.clone(), c);
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = reqwest::Client::new();
    let post = |path: &str| {
        client
            .post(format!("{url}/{path}"))
            .header("X-ForgeGlimpse", "1")
    };
    let s = post("sources")
        .json(&json!({"enabled":false}))
        .send()
        .await?;
    s.error_for_status()?;
    let sources: Value = client
        .get(format!("{url}/sources"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(sources["enabled"], false);
    let endpoint = format!("{url}/compare/1?days=7&profiles={profile}");
    let read = || client.get(&endpoint).send();
    let preview: Value = read().await?.error_for_status()?.json().await?;
    let base = &preview["baseline"];
    assert_eq!(base["unique"], 2);
    assert_eq!(base["marked"], 2);
    assert_eq!(base["useful"], 1);
    assert_eq!(base["lag"], 24.0);
    assert!(base["hits"].is_null());
    let mut trial = json!({"days":7,"profiles":profile,"until":preview["until"],"baseline":base,
        "candidate":{"unique":4,"marked":2,"useful":1,"hits":3},"evidence":"test report"});
    assert_eq!(post("compare/1").json(&trial).send().await?.status(), 400);
    trial["candidate"]["hits"] = json!(5);
    for saved in [true, false] {
        let r: Value = post("compare/1")
            .json(&trial)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(r["saved"], saved);
    }
    sqlx::query("INSERT INTO recommendation_events(project_id,mark) VALUES(2,'interesting')")
        .execute(&db)
        .await?;
    let after: Value = read().await?.error_for_status()?.json().await?;
    assert_eq!(after["baseline"]["useful"], 2);
    assert_eq!(after["history"][0]["baseline"]["useful"], 1);
    assert_eq!(after["history"].as_array().unwrap().len(), 1);
    server.abort();
    Ok(())
}
