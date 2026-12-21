use forgeglimpse::{config::Config, web};
use serde_json::{Value, json};
use sqlx::PgPool;

#[sqlx::test]
async fn search_all_fields_and_old_projects(db: PgPool) -> anyhow::Result<()> {
    let c = Config::load()?;
    c.sync(&db).await?;
    let id=sqlx::query_scalar::<_,i64>("INSERT INTO projects(canonical,name,url,last_seen,first_seen,current_data,matches,score)
       VALUES('https://example.org/melody','TuneGame','https://example.org/melody',now()-interval '3 years',now()-interval '3 years',$1,ARRAY['woodwind'],$2) RETURNING id")
        .bind(json!({"source":"github","data":{"topics":["solfege"],"description":"Электронный учебник","readme":"Проверка интонации","language":"Rust","sources":["npm"],"license":"MIT","stars":873,"embedding":[0.5],"dependencies":["abcjs"]}}))
        .bind(json!({"category":"полезный","total":88,"metrics":{"growth_7d":13},"profile_matches":{"woodwind":{"adapt":true}}}))
        .fetch_one(&db).await?;
    sqlx::query("INSERT INTO profiles(id,settings) VALUES('woodwind',$1)")
        .bind(json!({"title":"Флейта"}))
        .execute(&db)
        .await?;
    sqlx::query("INSERT INTO projects(canonical,name,url,last_seen,current_data,score)
        SELECT 'row'||n,'row'||n,'https://example.org/'||n,now(),'{\"source\":\"github\",\"data\":{}}','{\"total\":90}'
        FROM generate_series(1,3005) n").execute(&db).await?;
    sqlx::query("INSERT INTO watchlist(canonical) VALUES('https://example.org/melody'),('https://example.org/pending')").execute(&db).await?;
    sqlx::query("INSERT INTO project_documents(project_id,path,kind,quality,body,digest)
       VALUES($1,'guides/manual.md','guide','full','Звуковысотность 100%_fresh','one'),($1,'GUIDE.md','guide','full','Звуковысотность','two')")
       .bind(id).execute(&db).await?;
    sqlx::query("INSERT INTO project_analyses(project_id,task,provider,model,version,input,result,fingerprint)
       VALUES($1,'utility','ollama','local','analysis/1','{\"prompt\":\"notsearchable\"}',$2,'one')")
       .bind(id).bind(json!({"inference":"Музыкальные диктанты"})).execute(&db).await?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}/api", listener.local_addr()?);
    let app = web::router(db.clone(), c);
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = reqwest::Client::new();
    let state = client
        .get(format!("{base}/state?compact=true"))
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    assert_eq!(state["total"], 3006);
    assert_eq!(state["projects"], json!([]));
    assert_eq!(
        state["facets"]["pending"],
        json!(["https://example.org/pending"])
    );
    assert_eq!(state["facets"]["languages"], json!(["Rust"]));
    let query = async |params: &[(&str, &str)]| -> anyhow::Result<Value> {
        Ok(client
            .get(format!("{base}/catalog"))
            .query(params)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    };
    let first = query(&[]).await?;
    assert_eq!(first["total"], 3006);
    assert_eq!(first["projects"].as_array().unwrap().len(), 25);
    let last = query(&[("page", "900"), ("page_size", "100")]).await?;
    assert_eq!(last["page"], 30);
    assert_eq!(last["projects"][5]["id"], id);
    for (q, hit) in [
        ("tuneGAME", "name"),
        ("melody", "url"),
        ("учебник", "description"),
        ("solfege", "topics"),
        ("инТоНаЦИИ", "readme"),
        ("RUST", "language"),
        ("mit", "license"),
        ("ABCJS", "dependencies"),
        ("флейта", "profile"),
        ("ДИКТАНТЫ", "analysis"),
        ("manual.md", "document"),
        ("100%_fresh", "document"),
        ("звуковысотность", "document"),
    ] {
        let result = query(&[("q", q)]).await?;
        assert_eq!(result["total"], 1, "{q}");
        let project = &result["projects"][0];
        assert_eq!(project["id"], id);
        assert!(
            project["search_hits"]
                .as_array()
                .unwrap()
                .contains(&json!(hit)),
            "{q}"
        );
        assert!(project["data"].get("readme").is_none());
        assert!(project["data"].get("embedding").is_none());
    }
    let combined = query(&[
        ("q", "интонации флейта звуковысотность"),
        ("watched", "true"),
        ("source", "npm"),
        ("profile", "woodwind"),
        ("match_kind", "adapt"),
        ("language", "Rust"),
        ("category", "полезный"),
        ("min", "88"),
        ("sort", "growth"),
    ])
    .await?;
    assert_eq!(combined["total"], 1);
    assert_eq!(
        combined["projects"][0]["search_hits"],
        json!(["document", "profile", "readme"])
    );
    for q in [
        "notsearchable",
        "NoSuchText",
        "%' OR true --",
        "100%_no",
        "интонации row",
    ] {
        assert_eq!(query(&[("q", q)]).await?["total"], 0);
    }
    assert_eq!(
        query(&[("profile", "woodwind"), ("match_kind", "direct")]).await?["total"],
        0
    );
    assert_eq!(query(&[("sort", "stars")]).await?["projects"][0]["id"], id);
    for p in ["page_size=999", "sort=bad", "match_kind=abc"] {
        assert_eq!(
            client
                .get(format!("{base}/catalog?{p}"))
                .send()
                .await?
                .status(),
            400
        );
    }
    sqlx::query("DELETE FROM project_documents WHERE project_id=$1")
        .bind(id)
        .execute(&db)
        .await?;
    sqlx::query("UPDATE projects SET name='Retuned', current_data=jsonb_set(current_data,'{data,language}',to_jsonb('Go'::text)) WHERE id=$1").bind(id).execute(&db).await?;
    sqlx::query("UPDATE project_analyses SET version='catalog/2-insufficient' WHERE project_id=$1")
        .bind(id)
        .execute(&db)
        .await?;
    for old in ["звуковысотность", "диктанты", "TuneGame", "rust"] {
        assert_eq!(query(&[("q", old)]).await?["total"], 0, "{old}");
    }
    assert_eq!(
        query(&[("q", "retuned"), ("language", "Go")]).await?["total"],
        1
    );
    server.abort();
    Ok(())
}

#[sqlx::test]
async fn growth_limit_and_queue_status(db: PgPool) -> anyhow::Result<()> {
    let c = Config::load()?;
    c.sync(&db).await?;
    let id = sqlx::query_scalar::<_, i64>(
        "INSERT INTO projects(canonical,name,url,last_seen,current_data,score)
       VALUES('gh/demo','demo','https://github.com/test/demo',now(),'{}','{}') RETURNING id",
    )
    .fetch_one(&db)
    .await?;
    sqlx::query(
        "WITH run AS (INSERT INTO scan_runs(run_key) VALUES('test') RETURNING id)
        INSERT INTO project_snapshots(project_id,run_id,fetched_at,raw_data)
        SELECT $1,run.id,now(),$2 FROM run",
    )
    .bind(id)
    .bind(json!({"source":"github","data":{"activity_prs_7d":9,"activity_prs_30d":13}}))
    .execute(&db)
    .await?;
    sqlx::query("INSERT INTO settings(key,value) VALUES('ollama-batch/catalog',$1)")
        .bind(json!({"completed":[id]}))
        .execute(&db)
        .await?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/api/growth", listener.local_addr()?);
    let app = web::router(db, c);
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = reqwest::Client::new();
    for (limit, guard, code) in [(100, false, 403), (75, true, 400), (100, true, 200)] {
        let mut req = client.post(&url).json(&json!({"limit":limit}));
        if guard {
            req = req.header("X-ForgeGlimpse", "1");
        }
        assert_eq!(req.send().await?.status(), code);
    }
    let data = client
        .get(&url)
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    assert_eq!(data["limit"], 100);
    assert_eq!(data["lists"].as_array().unwrap().len(), 8);
    assert_eq!(data["picks"].as_array().unwrap().len(), 1);
    assert_eq!(data["picks"][0]["status"], "done");
    assert_eq!(data["picks"][0]["reasons"].as_array().unwrap().len(), 2);
    server.abort();
    Ok(())
}
