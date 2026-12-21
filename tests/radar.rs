use forgeglimpse::{model::RawProject, radar};
use serde_json::{Value, json};
use sqlx::PgPool;

#[test]
fn precise_multilingual_candidates() {
    let mut p = RawProject::new("npm", "sample", "https://example.org/a", "");
    for description in [
        "Open-source discovery",
        "Repository tracker",
        "GitHub trend analysis",
        "Star history",
        "repository recommendations",
        "Поиск перспективных репозиториев",
        "мониторинг проектов",
        "发现开源项目",
        "Discover trending GitHub repositories",
    ] {
        p.data = json!({"description":description});
        assert!(radar::candidate(&p), "{description}");
    }
    for description in [
        "Server monitoring for open source projects",
        "Task tracker with GitHub integration",
        "GitHub issue tracker",
        "Мониторинг серверов и трекер задач",
    ] {
        p.data = json!({"description":description,"readme":"## Star History\n[![Star History Chart](https://api.star-history.com/)](https://star-history.com/)"});
        assert!(!radar::candidate(&p), "{description}");
    }
    for text in [
        "We took the #1 spot on GitHub Trending this week.",
        "Our repo health summary",
        "Try our demo and open my GitHub notifications",
        "## 📈 Star History\nIf this tool helped, please leave a star",
        "Ask the assistant to explore the repository",
        "Open source explorer for logs",
    ] {
        p.data = json!({"readme":text});
        assert!(!radar::candidate(&p), "{text}");
    }
    p.data = json!({"readme":"Daily digest of GitHub Trending with email notifications."});
    assert!(radar::candidate(&p));
    p.url = "https://github.com/Flauto86/ForgeGlimpse.git".into();
    p.data = json!({"description":"repository tracker"});
    assert!(!radar::candidate(&p));
}

#[sqlx::test]
async fn whole_catalog_then_only_dirty(db: PgPool) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO projects(id,canonical,name,url,last_seen,current_data,score)
        SELECT n,'test/'||n,'test/'||n,'https://github.com/test/'||n,now(),
            jsonb_build_object('source','github','data',jsonb_build_object(
                'topics',CASE n WHEN 1 THEN ARRAY['star-history'] ELSE ARRAY[]::text[] END,
                'created_at','2011-09-02T00:00:00Z','stars',0,'parent','owner/original')),'{}'
        FROM generate_series(1,101) n",
    )
    .execute(&db)
    .await?;
    sqlx::query("INSERT INTO project_documents(project_id,path,kind,quality,body,digest)
        VALUES (101,'docs/help.md','guide','full','Open source discovery across GitHub and GitLab. Semantic search and notifications. Self-hosted.','a'),
               (100,'README','readme','full','Поиск перспективных репозиториев','b'),
               (99,'sample.rs','source','full','repository tracker','c')")
        .execute(&db).await?;
    let (a, b) = tokio::try_join!(radar::refresh(&db), radar::refresh(&db))?;
    assert_eq!(a + b, 101);
    assert_eq!(radar::refresh(&db).await?, 0);
    let rows = sqlx::query_as::<_, (i64, String)>(
        "SELECT project_id,kind FROM radar_projects ORDER BY project_id",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(
        rows,
        vec![
            (1, "component".into()),
            (100, "direct".into()),
            (101, "direct".into())
        ]
    );
    let result: Value =
        sqlx::query_scalar("SELECT to_jsonb(r) FROM radar_projects r WHERE project_id=101")
            .fetch_one(&db)
            .await?;
    assert_eq!(result["parent_url"], "https://github.com/owner/original");
    assert_eq!(result["reasons"][0]["path"], "docs/help.md");
    for feature in ["semantic", "alerts", "local", "multi_source"] {
        assert!(result["features"][feature]["doc_id"].is_i64(), "{feature}");
    }
    assert!(
        sqlx::query_scalar::<_, bool>(
            "SELECT first_seen>now()-interval '5 minutes' FROM radar_projects WHERE project_id=101"
        )
        .fetch_one(&db)
        .await?
    );
    sqlx::query("UPDATE project_documents SET captured_at=clock_timestamp()")
        .execute(&db)
        .await?;
    assert_eq!(radar::refresh(&db).await?, 0);
    sqlx::query(
        "UPDATE projects SET current_data=jsonb_set(current_data,'{data,embedding}','[1]')",
    )
    .execute(&db)
    .await?;
    assert_eq!(radar::refresh(&db).await?, 0);
    sqlx::query(
        "UPDATE projects SET current_data=jsonb_set(current_data,'{data,stars}','1') WHERE id=101",
    )
    .execute(&db)
    .await?;
    assert!(
        !sqlx::query_scalar::<_, bool>("SELECT classify FROM radar_dirty")
            .fetch_one(&db)
            .await?
    );
    assert_eq!(radar::refresh(&db).await?, 1);
    sqlx::query(
        "INSERT INTO project_documents(project_id,path,kind,quality,body,digest)
        VALUES (101,'docs/help.md','guide','full','Repository tracker on GitHub.','d')",
    )
    .execute(&db)
    .await?;
    assert_eq!(radar::refresh(&db).await?, 1);
    let kinds: Vec<String> =
        sqlx::query_scalar("SELECT kind FROM radar_events WHERE project_id=101 ORDER BY kind")
            .fetch_all(&db)
            .await?;
    assert_eq!(kinds, ["activity", "features", "found", "sources"]);
    Ok(())
}

#[sqlx::test]
async fn transitions_survive_missing_values_and_repeated_tags(db: PgPool) -> anyhow::Result<()> {
    sqlx::query("INSERT INTO projects(id,canonical,name,url,last_seen,current_data,score)
        VALUES(1,'demo/repo','demo/repo','https://github.com/demo/repo',now(),
        '{\"source\":\"github\",\"data\":{\"description\":\"Repository tracker\",\"license\":\"MIT\",\"archived\":false}}','{}')")
        .execute(&db).await?;
    sqlx::query(
        "INSERT INTO project_documents(project_id,path,kind,quality,body,digest)
        VALUES (1,'README','readme','full','v1','digest1')",
    )
    .execute(&db)
    .await?;
    radar::refresh(&db).await?;
    sqlx::query("INSERT INTO project_releases VALUES (1,'v1',now()-interval '10 days','demo',now()),(1,'v2',now(),'demo',now())")
        .execute(&db).await?;
    sqlx::query(
        "INSERT INTO project_documents(project_id,path,kind,quality,body,digest)
        VALUES (1,'README','readme','full','v2','digest2')",
    )
    .execute(&db)
    .await?;
    for data in [
        json!({"archived":true,"release":"v2"}),
        json!({"archived":false,"release":"v1","license":"Apache-2.0"}),
        json!({"description":"unrelated","release":"v2","license":"Apache-2.0"}),
    ] {
        sqlx::query(
            "UPDATE projects SET current_data=jsonb_set(current_data,'{data}',$1) WHERE id=1",
        )
        .bind(data)
        .execute(&db)
        .await?;
        radar::refresh(&db).await?;
    }
    assert!(
        !sqlx::query_scalar::<_, bool>("SELECT active FROM radar_projects")
            .fetch_one(&db)
            .await?
    );
    let kinds: Vec<String> = sqlx::query_scalar("SELECT kind FROM radar_events ORDER BY kind")
        .fetch_all(&db)
        .await?;
    assert_eq!(
        kinds,
        [
            "archived", "found", "license", "readme", "release", "release", "resumed"
        ]
    );
    assert!(sqlx::query_scalar::<_,bool>(
        "SELECT old_value='\"MIT\"' AND new_value='\"Apache-2.0\"' FROM radar_events WHERE kind='license'")
        .fetch_one(&db).await?);
    let urls: Vec<String> = sqlx::query_scalar(
        "SELECT url FROM radar_events WHERE kind='release' AND at>now()-interval '7 days'",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(urls, ["https://github.com/demo/repo/releases/tag/v2"]);
    Ok(())
}

#[sqlx::test]
async fn replay_offline_scans_once(db: PgPool) -> anyhow::Result<()> {
    sqlx::query("INSERT INTO projects(id,canonical,name,url,last_seen,current_data,score)
        VALUES (1,'x/s','x/s','https://github.com/x/s',now(),
            '{\"source\":\"github\",\"data\":{\"description\":\"Repository recommendations\",\"license\":\"MIT\"}}','{}')")
        .execute(&db).await?;
    sqlx::query("INSERT INTO scan_runs(id,run_key) SELECT n,'scan'||n FROM generate_series(1,3) n")
        .execute(&db)
        .await?;
    sqlx::query(
        "INSERT INTO project_snapshots(project_id,run_id,fetched_at,raw_data)
        SELECT 1,id,now()-make_interval(days=>(ARRAY[45,9,3])[id::int]),
            jsonb_build_object('data',jsonb_build_object('license',
                (ARRAY['MIT','Apache-2.0','MIT'])[id::int],'stars',id))
        FROM scan_runs",
    )
    .execute(&db)
    .await?;
    radar::refresh(&db).await?;
    sqlx::query(
        "UPDATE projects SET current_data=jsonb_set(current_data,'{data,description}',
        '\"GitHub repository tracker\"')",
    )
    .execute(&db)
    .await?;
    radar::refresh(&db).await?;
    let counts = sqlx::query_as::<_, (i64, i64)>(
        "SELECT count(*) FILTER(WHERE at>=now()-interval '7 days'),count(*)
        FROM radar_events WHERE kind='license' AND at>=now()-interval '30 days'",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(counts, (1, 2));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM radar_events WHERE kind='activity'")
            .fetch_one(&db)
            .await?,
        2
    );
    Ok(())
}
