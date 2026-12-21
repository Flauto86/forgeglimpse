use forgeglimpse::{config::Config, web};
use serde_json::{Value, json};
use sqlx::PgPool;

#[sqlx::test]
async fn radar_history_filters_and_decisions(db: PgPool) -> anyhow::Result<()> {
    sqlx::query("INSERT INTO projects(id,canonical,name,url,last_seen,current_data,score)
        SELECT n,'match-'||n,'match-'||n,'https://example.org/'||n,now(),
            '{\"source\":\"github\",\"data\":{\"stars\":0,\"embedding\":[9],\"created_at\":\"2015-02-01T00:00:00Z\"}}',
            jsonb_build_object('total',100-n)
        FROM generate_series(1,14) n").execute(&db).await?;
    sqlx::query("INSERT INTO radar_projects(project_id,kind,reasons,features,first_seen,active)
        SELECT id,CASE WHEN id=1 THEN 'direct' ELSE 'component' END,'[]',
            jsonb_build_object((ARRAY['growth','tracking','alerts','api','analysis','semantic'])[least(id::int,6)],
                jsonb_build_object('excerpt',CASE WHEN id=1 THEN 'Star history' ELSE 'matching' END,'path','README.md')),
            CASE WHEN id=1 THEN now() ELSE now()-interval '10 days' END,id<14 FROM projects")
        .execute(&db).await?;
    sqlx::query(
        "INSERT INTO radar_events(project_id,at,kind,new_value,url)
        VALUES (1,now()-interval '9 days','release','\"v1\"','https://example.org/v1'),
               (1,now(),'release','\"v2\"','https://example.org/v2'),
               (2,now()-interval '8 days','license','\"MIT\"','https://example.org/2')",
    )
    .execute(&db)
    .await?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/api/radar", listener.local_addr()?);
    let app = web::router(db.clone(), Config::load()?);
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = reqwest::Client::new();
    let get = async |args: &str| -> anyhow::Result<Value> {
        Ok(client
            .get(format!("{url}{args}"))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    };
    let post = |feature: &str, decision: &str, reason: &str| {
        client
            .post(format!("{url}/decision"))
            .header("X-ForgeGlimpse", "1")
            .json(&json!({"project_id":1,"decision":decision,"reason":reason,"feature":feature}))
            .send()
    };
    let board = get("").await?;
    assert_eq!(board["total"], 14);
    assert_eq!(board["fresh"], 1);
    assert_eq!(board["changed"], 1);
    assert_eq!(board["important_week"], 1);
    assert_eq!(get("?event=important").await?["total"], 1);
    assert_eq!(get("?days=30").await?["important_week"], 1);
    assert_eq!(board["weekly"].as_array().unwrap().len(), 5);
    assert_eq!(board["projects"][0]["stars"], 0);
    assert_eq!(board["projects"][0]["created_at"], "2015-02-01T00:00:00Z");
    assert!(!board.to_string().contains("embedding"));
    assert_eq!(
        get("?page=1").await?["projects"].as_array().unwrap().len(),
        2
    );
    assert_eq!(
        get("?kind=direct&q=star%20HISTORY&event=new").await?["total"],
        1
    );
    assert_eq!(get("?kind=inactive").await?["total"], 1);
    assert_eq!(get("?days=30&event=license").await?["total"], 1);
    assert_eq!(get("?event=license").await?["total"], 0);
    assert_eq!(
        get("/1/history").await?["events"].as_array().unwrap().len(),
        1
    );
    assert_eq!(
        get("/1/history?days=30").await?["events"][1]["url"],
        "https://example.org/v1"
    );
    assert_eq!(
        client.get(format!("{url}?days=8")).send().await?.status(),
        400
    );
    assert_eq!(post("growth", "use", "  ").await?.status(), 400);
    assert_eq!(
        post("privacy", "adapt", "wrong feature").await?.status(),
        400
    );
    assert_eq!(
        post("growth", "invalid", "wrong decision").await?.status(),
        400
    );
    let (a, b) = tokio::try_join!(
        post("growth", "adapt", "trial"),
        post("growth", "adapt", "trial")
    )?;
    a.error_for_status()?;
    b.error_for_status()?;
    assert_eq!(get("?feature=growth&decision=adapt").await?["total"], 1);
    assert_eq!(
        get("/1/history").await?["decisions"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    post("", "watch", "track next release")
        .await?
        .error_for_status()?;
    post("growth", "reject", "missing data")
        .await?
        .error_for_status()?;
    let history = get("/1/history").await?;
    assert_eq!(history["decisions"][0]["reason"], "missing data");
    assert_eq!(history["decisions"][2]["decision"], "adapt");
    let filtered = get("?decision=reject").await?;
    assert_eq!(filtered["total"], 1);
    assert_eq!(get("?feature=growth&decision=watch").await?["total"], 0);
    assert!(
        filtered["weekly"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["feature"] != "growth")
    );
    server.abort();
    Ok(())
}
