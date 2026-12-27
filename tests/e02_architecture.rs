//! E02 audit characterization, not acceptance criteria for a future fix.
//! These tests intentionally expose current revision/availability limitations.
use forgeglimpse::{config::Config, web};
use serde_json::{Value, json};
use sqlx::PgPool;

async fn project(db: &PgPool) -> anyhow::Result<()> {
    sqlx::query("INSERT INTO projects(id,canonical,name,url,last_seen,current_data,score) VALUES(1,'https://github.com/example/e02','e02','https://github.com/example/e02',now(),$1,'{}')")
        .bind(json!({"source":"github","data":{"language":"Python","head_sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","structure":["app/new.py"]}}))
        .execute(db).await?;
    sqlx::query("INSERT INTO readme_hosts(site) VALUES('api.github.com') ON CONFLICT DO NOTHING")
        .execute(db)
        .await?;
    sqlx::query("INSERT INTO library_jobs(project_id,site,path,kind,priority,revision,state,due,inventory) VALUES(1,'api.github.com','','tree',0,'new','done',NULL,$1)")
        .bind(json!({"paths":["app/new.py","app/missing.py"],"incomplete":false,"paths_limited":false,"skipped":0}))
        .execute(db).await?;
    Ok(())
}

async fn endpoint(db: &PgPool) -> anyhow::Result<(String, tokio::task::JoinHandle<()>)> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/api/architecture/1", listener.local_addr()?);
    let app = web::router(db.clone(), Config::load()?);
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Ok((url, server))
}

#[sqlx::test]
async fn e02_characterizes_mixed_revision_evidence(db: PgPool) -> anyhow::Result<()> {
    project(&db).await?;
    // Synthetic old path removed from the replacement tree, and a new path.
    // Distinct, known blob IDs represent the two fixture revisions.
    sqlx::query("INSERT INTO project_documents(project_id,path,kind,quality,body,digest,blob,captured_at) VALUES (1,'app/old.py','source','full','import fastapi','old','aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',now()-interval '1 day'),(1,'app/new.py','source','full','import flask','new','bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',now())").execute(&db).await?;
    let (url, server) = endpoint(&db).await?;
    let result: Value = reqwest::get(&url).await?.error_for_status()?.json().await?;
    server.abort();
    let signals = result["signals"].as_array().unwrap();
    assert!(signals.iter().any(|s| s["layer"] == "api"
        && s["name"] == "FastAPI"
        && s["proof"][0]["path"] == "app/old.py"));
    assert!(signals.iter().any(|s| s["layer"] == "api"
        && s["name"] == "Flask"
        && s["proof"][0]["path"] == "app/new.py"));
    assert_eq!(result["reviewed"], 2);
    assert_eq!(result["tree_complete"], true);
    // Characterize the present gap: removed old evidence is still included and
    // the proof has no revision identifier. A corrected contract must replace
    // these assertions rather than treating the observed defect as desired.
    assert!(result.get("revision").is_none());
    Ok(())
}

#[sqlx::test]
async fn e02_characterizes_unavailable_file_coverage(db: PgPool) -> anyhow::Result<()> {
    project(&db).await?;
    sqlx::query("INSERT INTO project_documents(project_id,path,kind,quality,body,digest,blob) VALUES(1,'app/new.py','source','full','import flask','new','bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb')").execute(&db).await?;
    sqlx::query("INSERT INTO library_jobs(project_id,site,path,kind,priority,revision,state,due,http_status) VALUES(1,'api.github.com','app/missing.py','source',1,'new','unavailable',NULL,404)").execute(&db).await?;
    let (url, server) = endpoint(&db).await?;
    let result: Value = reqwest::get(&url).await?.error_for_status()?.json().await?;
    server.abort();
    assert_eq!(result["tree_complete"], true); // tree listing only, not source completeness
    assert_eq!(result["paths"], 2);
    assert_eq!(result["reviewed"], 1);
    assert_eq!(result["total"], 1); // archived paths, not requested or indexed paths
    assert_eq!(result["pending"], 0); // unavailable terminal job omitted
    assert!(result.get("unavailable").is_none());
    assert!(
        !result["edges"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e[3]["path"] == "app/missing.py")
    );
    Ok(())
}
