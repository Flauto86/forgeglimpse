use forgeglimpse::{config::Config, web};
use serde_json::Value;
use sqlx::PgPool;

#[sqlx::test]
async fn architecture_labels_legacy_sources_without_cross_project_leaks(
    db: PgPool,
) -> anyhow::Result<()> {
    sqlx::query(
        r#"INSERT INTO projects(id,canonical,name,url,last_seen,current_data,score)
           VALUES (1,'https://github.com/example/test','test','https://github.com/example/test',
                   now(),'{"source":"github","data":{"language":"Python","structure":["app/db.py"]}}','{}'),
                  (2,'https://example.org','other','https://example.org',now(),'{}','{}')"#
    ).execute(&db).await?;
    sqlx::query(
        r#"INSERT INTO project_documents(project_id,path,kind,quality,body,digest,captured_at)
        VALUES (1,'app/main.py','source','full','import fastapi','old',now()-interval '1 hour'),
               (1,'app/main.py','source','full',E'from .db import query\nimport flask','new',now()),
               (2,'app/main.py','source','full','import redis','other',now())"#,
    )
    .execute(&db)
    .await?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/api", listener.local_addr()?);
    let app = web::router(db.clone(), Config::load()?);
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let result: Value = reqwest::get(format!("{url}/architecture/1"))
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(result["github"], true);
    // The pre-revision legacy archive remains readable but cannot establish
    // current architecture evidence or a coherent graph.
    assert_eq!(result["total"], 0);
    assert_eq!(result["reviewed"], 0);
    assert_eq!(result["revision"], Value::Null);
    assert_eq!(result["unverified_archive"], 2);
    assert_eq!(result["coverage_complete"], false);
    assert!(result["edges"].as_array().unwrap().is_empty());
    assert!(!result.to_string().contains("FastAPI"));
    assert!(!result.to_string().contains("Redis"));
    assert!(!result.to_string().contains("import flask"));
    let doc: i64 =
        sqlx::query_scalar("SELECT id FROM project_documents WHERE project_id=1 AND digest='new'")
            .fetch_one(&db)
            .await?;
    let source: Value = reqwest::get(format!("{url}/project/1/documents/{doc}"))
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(source["body"], "from .db import query\nimport flask");
    assert_eq!(
        reqwest::get(format!("{url}/project/2/documents/{doc}"))
            .await?
            .status(),
        404
    );
    assert_eq!(
        reqwest::get(format!("{url}/architecture/9876"))
            .await?
            .status(),
        404
    );
    let queued: i64 = sqlx::query_scalar("SELECT count(*) FROM library_jobs")
        .fetch_one(&db)
        .await?;
    assert_eq!(queued, 0);
    let client = reqwest::Client::new();
    let collect = |project: i64| client.post(format!("{url}/architecture/{project}/collect"));
    assert_eq!(collect(1).send().await?.status(), 403);
    assert_eq!(
        collect(1)
            .header("X-ForgeGlimpse", "1")
            .header("sec-fetch-site", "cross-site")
            .send()
            .await?
            .status(),
        403
    );
    assert_eq!(
        collect(2)
            .header("X-ForgeGlimpse", "1")
            .send()
            .await?
            .status(),
        400
    );
    for _ in 0..2 {
        let response: Value = collect(1)
            .header("X-ForgeGlimpse", "1")
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(response["ok"], true);
        assert_eq!(response["queued"], true);
    }
    let queue: Vec<(i64, String)> =
        sqlx::query_as("SELECT project_id,path FROM library_jobs WHERE due IS NOT NULL")
            .fetch_all(&db)
            .await?;
    assert_eq!(queue, vec![(1, String::new())]);
    server.abort();
    Ok(())
}
