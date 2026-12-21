use forgeglimpse::{config::Config, model::RawProject, scan::profiles, store, web};
use serde_json::{Value, json};
use sqlx::PgPool;

#[sqlx::test]
async fn save_rematches_catalog_and_queues_once(db: PgPool) -> anyhow::Result<()> {
    let c = Config::load()?;
    c.sync(&db).await?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/api", listener.local_addr()?);
    let app = web::router(db.clone(), c.clone());
    let handle = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let http = reqwest::Client::new();
    let post = |path: &str| {
        http.post(format!("{url}/{path}"))
            .header("X-ForgeGlimpse", "1")
    };
    let save =
        |items: Value| post("settings").json(&json!({"profiles":items,"sources":["github"]}));
    let run = sqlx::query_scalar(
        "INSERT INTO scan_runs(run_key,status) VALUES ('test','ok') RETURNING id",
    )
    .fetch_one(&db)
    .await?;
    let r = RawProject::new(
        "github",
        "demo/scorewriter",
        "https://github.com/demo/scorewriter",
        "qa",
    );
    let (id, before, _) = store::record(&db, &c, run, &[r], &[]).await?;
    let p = json!({"id":"sample","title":"Demo","keywords":["scorewriter"],"synonyms":[],"exclude":[],"languages":[],"topics":[],"min_age":0,"max_age":365,"priority":8,"interval_minutes":30,"sources":["*"]});
    save(json!([p])).send().await?.error_for_status()?;
    let s = http
        .get(format!("{url}/state"))
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    assert_eq!(s["profile_search"]["sample"]["count"], 1);
    assert_eq!(s["profile_search"]["sample"]["status"], "queued");
    assert_eq!(s["projects"][0]["matches"], json!(["sample"]));
    assert_eq!(s["projects"][0]["score"]["points"]["profile"], 8);
    let key = || {
        sqlx::query_scalar::<_, String>(
            "SELECT run_key FROM profile_search WHERE profile_id='sample'",
        )
        .fetch_one(&db)
    };
    let first = key().await?;
    save(json!([p])).send().await?.error_for_status()?;
    assert!(
        post("profile-search/missing")
            .send()
            .await?
            .status()
            .is_client_error()
    );
    assert_eq!(
        http.post(format!("{url}/profile-search/sample"))
            .send()
            .await?
            .status(),
        403
    );
    post("profile-search/sample")
        .send()
        .await?
        .error_for_status()?;
    assert_eq!(key().await?, first);

    // Simulate a shutdown after saving the run but before acknowledging the request.
    sqlx::query("UPDATE profile_search SET state='running'")
        .execute(&db)
        .await?;
    sqlx::query(
        "INSERT INTO scan_runs(run_key,status,finished_at,processed) VALUES ($1,'ok',now(),10)",
    )
    .bind(&first)
    .execute(&db)
    .await?;
    let mut lock = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(190110345)")
        .execute(&mut *lock)
        .await?;
    assert!(!profiles::process_next(&db, &c).await?);
    lock.rollback().await?;
    assert!(profiles::process_next(&db, &c).await?);
    assert!(!profiles::process_next(&db, &c).await?);
    let info = http
        .get(format!("{url}/profile-search"))
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    assert_eq!(info["sample"]["status"], "ok");
    assert!(info["sample"]["last_scan"].is_string());
    assert!(info["sample"]["next_scan"].is_string());
    post("profile-search/sample")
        .send()
        .await?
        .error_for_status()?;
    let manual = key().await?;
    assert_ne!(manual, first);
    let mut edited = p.clone();
    edited["exclude"] = json!(["scorewriter"]);
    save(json!([edited])).send().await?.error_for_status()?;
    assert_ne!(key().await?, manual);
    let effective = c.effective(&db).await?;
    assert_eq!(
        profiles::overview(&db, &effective).await?["sample"]["count"],
        0
    );
    save(json!([p])).send().await?.error_for_status()?;
    assert_eq!(
        profiles::overview(&db, &effective).await?["sample"]["count"],
        1
    );
    save(json!([])).send().await?.error_for_status()?;
    assert!(!profiles::process_next(&db, &c).await?);
    assert_eq!(
        sqlx::query_scalar::<_, Vec<String>>("SELECT matches FROM projects WHERE id=$1")
            .bind(id)
            .fetch_one(&db)
            .await?,
        Vec::<String>::new()
    );
    assert_eq!(
        sqlx::query_scalar::<_, Value>("SELECT score FROM project_scores WHERE project_id=$1")
            .bind(id)
            .fetch_one(&db)
            .await?,
        before
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM project_snapshots")
            .fetch_one(&db)
            .await?,
        1
    );
    handle.abort();
    Ok(())
}

#[sqlx::test]
async fn older_profile_results_remain_visible(db: PgPool) -> anyhow::Result<()> {
    let c = Config::load()?;
    c.sync(&db).await?;
    let id = &c.profiles[0].id;
    sqlx::query("INSERT INTO projects(canonical,name,url,last_seen,current_data,matches,score)
    SELECT 'item-'||i,'item-'||i,'https://example.org/'||i,now()-i*interval '1 second',
    '{\"source\":\"github\",\"data\":{}}'::jsonb,
    CASE WHEN i=3001 THEN ARRAY[$1::text] ELSE '{}'::text[] END, '{}'::jsonb FROM generate_series(1,3001) i").bind(id).execute(&db).await?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/api/state", listener.local_addr()?);
    let app = web::router(db.clone(), c.clone());
    let handle = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let s = reqwest::get(&url)
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    assert_eq!(s["projects"].as_array().unwrap().len(), 3001);
    assert_eq!(s["profile_search"][id]["count"], 1);
    let full = reqwest::get(format!("{url}?profile={id}"))
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    assert_eq!(full["projects"][3000]["name"], "item-3001");
    handle.abort();
    Ok(())
}
