//! E02 corrected contract: only one immutable tree's selected blobs are current.
use forgeglimpse::{config::Config, web};
use serde_json::{Value, json};
use sqlx::PgPool;

const TREE: &str = "cccccccccccccccccccccccccccccccccccccccc";
fn blob(body: &str) -> String {
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY);
    ctx.update(format!("blob {}\0", body.len()).as_bytes());
    ctx.update(body.as_bytes());
    ctx.finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

async fn project(db: &PgPool) -> anyhow::Result<()> {
    sqlx::query("INSERT INTO projects(id,canonical,name,url,last_seen,current_data,score) VALUES(1,'https://github.com/example/e02','e02','https://github.com/example/e02',now(),$1,'{}')")
        .bind(json!({"source":"github","data":{"language":"Python","head_sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","structure":["app/new.py"]}}))
        .execute(db).await?;
    sqlx::query("INSERT INTO readme_hosts(site) VALUES('api.github.com') ON CONFLICT DO NOTHING")
        .execute(db)
        .await?;
    sqlx::query("INSERT INTO library_jobs(project_id,site,path,kind,priority,revision,state,due,inventory) VALUES(1,'api.github.com','','tree',0,'new','ready',NULL,$1)")
        .bind(json!({"tree":TREE,"paths":["app/new.py","app/missing.py"],"incomplete":false,"paths_limited":false,"skipped":0,"candidates":2,"selected":2,"selected_files":[{"path":"app/new.py","blob":blob("import flask"),"kind":"source"},{"path":"app/missing.py","blob":blob("import celery"),"kind":"source"}]}))
        .execute(db).await?;
    Ok(())
}
async fn archive(db: &PgPool, path: &str, body: &str, digest: &str) -> anyhow::Result<()> {
    sqlx::query("INSERT INTO project_documents(project_id,path,kind,quality,body,digest,blob) VALUES(1,$1,'source','full',$2,$3,$4)")
        .bind(path).bind(body).bind(digest).bind(blob(body)).execute(db).await?;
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
async fn e02_only_matching_tree_membership_is_current(db: PgPool) -> anyhow::Result<()> {
    project(&db).await?;
    archive(&db, "app/old.py", "import fastapi", "old").await?;
    archive(&db, "app/new.py", "import flask", "new").await?;
    archive(&db, "app/new.py", "import django", "wrong").await?;
    sqlx::query(
        "UPDATE project_documents SET captured_at=now()+interval '1 day' WHERE digest='wrong'",
    )
    .execute(&db)
    .await?;
    let (url, server) = endpoint(&db).await?;
    let result: Value = reqwest::get(&url).await?.error_for_status()?.json().await?;
    server.abort();
    let signals = result["signals"].as_array().unwrap();
    assert!(
        !signals
            .iter()
            .any(|s| s["name"] == "FastAPI" || s["name"] == "Django")
    );
    assert!(signals.iter().any(|s| s["layer"] == "api"
        && s["name"] == "Flask"
        && s["proof"][0]["path"] == "app/new.py"
        && s["proof"][0]["revision"] == TREE
        && s["proof"][0]["blob"] == blob("import flask")));
    assert_eq!(result["revision"], TREE);
    assert_eq!(result["reviewed"], 1);
    assert_eq!(result["historical"], 2);
    assert_eq!(result["unknown"], 1);
    assert_eq!(result["coverage_complete"], false);
    // Proof links remain tied to the exact archived bytes, not latest by path.
    let doc = signals.iter().find(|s| s["name"] == "Flask").unwrap()["proof"][0]["doc"]
        .as_i64()
        .unwrap();
    let source: String =
        sqlx::query_scalar("SELECT body FROM project_documents WHERE id=$1 AND project_id=1")
            .bind(doc)
            .fetch_one(&db)
            .await?;
    assert_eq!(source, "import flask");
    Ok(())
}

#[sqlx::test]
async fn e02_wrong_bytes_pending_and_snapshot_refresh_are_explicit(
    db: PgPool,
) -> anyhow::Result<()> {
    project(&db).await?;
    // The expected blob label alone must never prove these bytes.
    sqlx::query("INSERT INTO project_documents(project_id,path,kind,quality,body,digest,blob) VALUES(1,'app/new.py','source','full','import fastapi','forged',$1)")
        .bind(blob("import flask")).execute(&db).await?;
    sqlx::query("INSERT INTO library_jobs(project_id,site,path,kind,priority,revision,state,due,blob) VALUES(1,'api.github.com','app/missing.py','source',1,$1,'pending',now(),$2)")
        .bind(TREE).bind(blob("import celery")).execute(&db).await?;
    sqlx::query("UPDATE library_jobs SET state='pending',due=now(),revision='newer' WHERE path=''")
        .execute(&db)
        .await?;
    let (url, server) = endpoint(&db).await?;
    let result: Value = reqwest::get(&url).await?.error_for_status()?.json().await?;
    assert_eq!(result["revision"], TREE);
    assert_eq!(result["tree_pending"], true);
    assert_eq!(result["reviewed"], 0);
    assert_eq!(result["changed"], 1);
    assert_eq!(result["pending"], 1);
    assert_eq!(result["unavailable"], 0);
    assert_eq!(result["unknown"], 0);
    assert_eq!(result["total"], 2);
    assert_eq!(result["coverage_complete"], false);
    assert!(
        !result["signals"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "FastAPI")
    );
    // A replacement can reuse a verified identical blob, but not a prior tree's status.
    sqlx::query("DELETE FROM project_documents WHERE digest='forged'")
        .execute(&db)
        .await?;
    archive(&db, "app/new.py", "import flask", "correct").await?;
    archive(&db, "app/missing.py", "import celery", "worker").await?;
    sqlx::query("UPDATE library_jobs SET inventory=jsonb_set(inventory,'{tree}',to_jsonb($1::text)),state='ready',due=NULL WHERE path=''")
        .bind("dddddddddddddddddddddddddddddddddddddddd").execute(&db).await?;
    let result: Value = reqwest::get(&url).await?.error_for_status()?.json().await?;
    server.abort();
    assert_eq!(
        result["revision"],
        "dddddddddddddddddddddddddddddddddddddddd"
    );
    assert_eq!(result["reviewed"], 2);
    assert_eq!(result["pending"], 0);
    assert_eq!(result["changed"], 0);
    assert_eq!(result["unknown"], 0);
    assert_eq!(result["tree_pending"], false);
    assert!(
        result["signals"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "Flask" && s["proof"][0]["revision"] == result["revision"])
    );
    Ok(())
}
#[sqlx::test]
async fn e02_unavailable_file_counts_against_selected_coverage(db: PgPool) -> anyhow::Result<()> {
    project(&db).await?;
    archive(&db, "app/new.py", "import flask", "new").await?;
    sqlx::query("INSERT INTO library_jobs(project_id,site,path,kind,priority,revision,state,due,http_status,blob) VALUES(1,'api.github.com','app/missing.py','source',1,$1,'unavailable',NULL,404,$2)")
        .bind(TREE).bind(blob("import celery")).execute(&db).await?;
    let (url, server) = endpoint(&db).await?;
    let result: Value = reqwest::get(&url).await?.error_for_status()?.json().await?;
    server.abort();
    assert_eq!(result["paths"], 2);
    assert_eq!(result["reviewed"], 1);
    assert_eq!(result["total"], 2);
    assert_eq!(result["unavailable"], 1);
    assert_eq!(result["pending"], 0);
    assert_eq!(result["coverage_complete"], false);
    assert!(
        !result["edges"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e[3]["path"] == "app/missing.py")
    );
    Ok(())
}
