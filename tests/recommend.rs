use forgeglimpse::{config::Config, web};
use serde_json::{Value, json};
use sqlx::PgPool;

fn ids(data: &Value) -> Vec<i64> {
    data["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["id"].as_i64().unwrap())
        .collect()
}

#[sqlx::test]
async fn local_recommendations(db: PgPool) -> anyhow::Result<()> {
    sqlx::query("INSERT INTO profiles(id,settings,active)
        VALUES('notes','{\"priority\":7}',true),('instruments','{\"priority\":3}',true),('old','{}',false)")
        .execute(&db).await?;
    sqlx::query("INSERT INTO projects(id,canonical,name,url,last_seen,matches,current_data,score)
        SELECT n, 'project-'||n,'project-'||n,'https://example.org/'||n,now(),
            CASE WHEN n=20 THEN ARRAY['old'] WHEN n=19 THEN ARRAY[]::text[]
              WHEN n=17 THEN ARRAY['instruments'] WHEN n=1 THEN ARRAY['notes','instruments']
              ELSE ARRAY['notes'] END,
            '{\"source\":\"github\",\"data\":{\"description\":\"test\",\"embedding\":[9]}}',
            jsonb_build_object('total',100-n,'category',CASE n WHEN 2 THEN 'небезопасный'
              WHEN 3 THEN 'дубликат' WHEN 4 THEN 'заброшенный' WHEN 5 THEN 'не подходит' ELSE 'наблюдать' END)
        FROM generate_series(1,30) n").execute(&db).await?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/api/recommend", listener.local_addr()?);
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
    let post = |path: &str, data: Value| {
        client
            .post(format!("{url}{path}"))
            .header("X-ForgeGlimpse", "1")
            .json(&data)
            .send()
    };
    let day = async |profile: &str| -> anyhow::Result<Value> {
        Ok(post("/day", json!({"profile":profile}))
            .await?
            .error_for_status()?
            .json()
            .await?)
    };
    let marks = async |mark: Value| -> anyhow::Result<()> {
        let r = post("", json!({"project_id":1,"mark":mark}))
            .await?
            .error_for_status()?
            .json::<Value>()
            .await?;
        assert_eq!(r["mark"], mark);
        Ok(())
    };
    let preview = get("").await?;
    let first = ids(&preview);
    assert_eq!(first, vec![1, 17, 6, 7, 8, 9, 10, 11, 12, 13]);
    assert!(!preview.to_string().contains("embedding"));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM recommendation_days")
            .fetch_one(&db)
            .await?,
        0
    );
    assert_eq!(
        client
            .post(format!("{url}/day"))
            .json(&json!({}))
            .send()
            .await?
            .status(),
        403
    );
    assert_eq!(post("/day", json!({"profile":"old"})).await?.status(), 404);
    let (r1, r2) = tokio::try_join!(day(""), day(""))?;
    assert_eq!(ids(&r1), first);
    assert_eq!(ids(&r2), first);
    assert_eq!(
        r1["today"],
        sqlx::query_scalar::<_, String>(
            "SELECT ((now() AT TIME ZONE 'Europe/Moscow')::date)::text"
        )
        .fetch_one(&db)
        .await?
    );
    assert_eq!(ids(&day("instruments").await?), vec![1, 17]);

    // Live answers may replace insufficient evidence without changing the snapshot date.
    for (fp, version) in [("old", "catalog/2-insufficient"), ("current", "catalog/2")] {
        sqlx::query("INSERT INTO project_analyses(project_id,task,provider,model,version,input,result,fingerprint)
            VALUES(1,'utility','ollama','local',$1,'{\"observations\":{\"fetched_at\":\"test\"},\"prompt\":\"hidden\"}',$2,$3)")
            .bind(version).bind(json!({"hypothesis":fp})).bind(fp).execute(&db).await?;
        let card = &get("").await?["projects"][0];
        assert_eq!(card["answers"]["utility"]["version"], version);
        assert!(!card.to_string().contains("hidden"));
        if fp == "current" {
            assert_eq!(card["answers"]["utility"]["hypothesis"], fp);
        } else {
            assert!(card["answers"]["utility"]["hypothesis"].is_null());
        }
    }
    assert_eq!(
        post("", json!({"project_id":300,"mark":"later"}))
            .await?
            .status(),
        404
    );
    assert_eq!(
        post("", json!({"project_id":1,"mark":"other"}))
            .await?
            .status(),
        400
    );
    for mark in ["interesting", "later", "using", "skip"] {
        marks(json!(mark)).await?;
        marks(json!(mark)).await?;
        let view = get(&format!("?mark={mark}&profile=notes")).await?;
        assert_eq!(ids(&view), vec![1]);
        assert_eq!(view["projects"][0]["history"][0]["mark"], mark);
    }
    assert_eq!(post("", json!({"project_id":1})).await?.status(), 422);
    assert_eq!(
        get("?mark=skip").await?["projects"][0]["history"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    assert_eq!(ids(&day("").await?), first);
    // Profile and combined feeds share exposure history. Leave four projects
    // unseen even after the ten additional profile-specific picks.
    let notes = ids(&day("notes").await?);
    assert!(!notes.contains(&1));
    assert_eq!(notes, vec![14, 15, 16, 18, 21, 22, 23, 24, 25, 26]);
    sqlx::query("UPDATE recommendation_days SET day=day-1")
        .execute(&db)
        .await?;
    let next = day("").await?;
    let next_ids = ids(&next);
    assert_eq!(next_ids.len(), 10);
    assert!(!next_ids.contains(&1));
    assert_eq!(next_ids, vec![27, 28, 29, 30, 6, 17, 7, 8, 9, 10]);
    let previous = get(&format!("?day={}", next["days"][0].as_str().unwrap())).await?;
    assert_eq!(ids(&previous), first);
    marks(Value::Null).await?;
    assert!(ids(&get("?mark=skip").await?).is_empty());
    assert_eq!(ids(&get("?mark=history").await?), vec![1]);
    assert!(ids(&day("instruments").await?).contains(&1));
    server.abort();
    Ok(())
}
