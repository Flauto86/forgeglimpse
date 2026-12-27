use super::*;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{header, method},
};

pub(super) async fn seed(db: &PgPool, url: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO projects(canonical,name,url,last_seen,current_data,score)
      VALUES($1,'test',$1,now(),'{\"data\":{\"stars\":50}}','{}')",
    )
    .bind(url)
    .execute(db)
    .await?;
    Ok(())
}

async fn due(db: &PgPool, site: &str) -> Result<Job> {
    sqlx::query("UPDATE readme_hosts SET available_at=now()")
        .execute(db)
        .await?;
    sqlx::query("UPDATE readme_jobs SET due=now()")
        .execute(db)
        .await?;
    Ok(claim(db, site).await?.unwrap())
}

#[sqlx::test]
async fn conditional_readme_preserves_data_and_budget(db: PgPool) -> Result<()> {
    seed(&db, "https://github.com/a/b").await?;
    seed(&db, "https://github.com/b/c").await?;
    seed(&db, "https://gitlab.com/org/group/project").await?;
    assert_eq!(enqueue(&db).await?, 3);
    let http = Client::new();
    let server = MockServer::start().await;
    let url = server.uri();
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("etag", "\"v1\"")
                .set_body_string("Example documentation"),
        )
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(header("if-none-match", "\"v1\""))
        .respond_with(ResponseTemplate::new(304))
        .expect(1)
        .mount(&server)
        .await;
    let first = claim(&db, "github.com").await?.unwrap();
    assert!(claim(&db, "github.com").await?.is_none());
    let response = fetch::request(&http, &first, &url).await?;
    save(&db, &Config::load()?, &first, response).await?;
    assert_eq!(enqueue(&db).await?, 2);
    let next = due(&db, "github.com").await?;
    assert_eq!(first.project_id, next.project_id);
    let response = fetch::request(&http, &next, &url).await?;
    assert_eq!(response.state, "unchanged");
    save(&db, &Config::load()?, &next, response).await?;
    let limited = due(&db, "github.com").await?;
    let rate = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "120"))
        .mount(&rate)
        .await;
    let response = fetch::request(&http, &limited, &rate.uri()).await?;
    let pause = save(&db, &Config::load()?, &limited, response).await?;
    assert!(pause >= Duration::from_secs(120));
    assert!(claim(&db, "github.com").await?.is_none());
    assert!(claim(&db, "gitlab.com").await?.is_some());
    let d: serde_json::Value =
        sqlx::query_scalar("SELECT current_data->'data' FROM projects WHERE id=$1")
            .bind(first.project_id)
            .fetch_one(&db)
            .await?;
    assert_eq!(d["readme"], "Example documentation");
    assert_eq!(d["stars"], 50);
    Ok(())
}

#[sqlx::test]
async fn failed_or_private_content_is_not_saved(db: PgPool) -> Result<()> {
    seed(&db, "https://gitlab.com/group/name").await?;
    enqueue(&db).await?;
    let j = claim(&db, "gitlab.com").await?.unwrap();
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string("token=synthetic_example_12345"))
        .mount(&server)
        .await;
    let out = fetch::request(&Client::new(), &j, &server.uri()).await?;
    assert_eq!(out.state, "redacted");
    save(&db, &Config::load()?, &j, out).await?;
    let absent:bool=sqlx::query_scalar("SELECT excerpt IS NULL AND NOT(current_data->'data'?'readme') FROM projects JOIN readme_jobs ON id=project_id")
        .fetch_one(&db).await?;
    assert!(absent);
    let j = due(&db, "gitlab.com").await?;
    save(&db, &Config::load()?, &j, Outcome::status("error")).await?;
    let retry: bool = sqlx::query_scalar("SELECT failures=1 AND due>now() FROM readme_jobs")
        .fetch_one(&db)
        .await?;
    assert!(retry);
    Ok(())
}

#[sqlx::test]
async fn gitlab_head_prevents_duplicate_body(db: PgPool) -> Result<()> {
    seed(&db, "https://gitlab.com/org/group/test").await?;
    enqueue(&db).await?;
    let mut j = claim(&db, "gitlab.com").await?.unwrap();
    let server = MockServer::start().await;
    Mock::given(method("HEAD"))
        .respond_with(ResponseTemplate::new(200).insert_header("x-gitlab-blob-id", "blob1"))
        .expect(1)
        .mount(&server)
        .await;
    j.blob = Some("blob1".into());
    j.digest = Some("digest".into());
    j.excerpt = Some("old".into());
    j.validator_url = Some(server.uri());
    let response = fetch::request(&Client::new(), &j, &server.uri()).await?;
    assert_eq!(response.state, "unchanged");
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    Ok(())
}

#[sqlx::test]
async fn repeated_enqueue_and_newer_observation(db: PgPool) -> Result<()> {
    seed(&db, "https://github.com/org/tool").await?;
    assert_eq!(enqueue(&db).await?, 1);
    let j = claim(&db, "github.com").await?.unwrap();
    assert_eq!(enqueue(&db).await?, 1);
    assert!(claim(&db, "github.com").await?.is_none());
    sqlx::query("UPDATE projects SET last_seen=clock_timestamp(), current_data=jsonb_set(current_data,'{data,readme}',to_jsonb('new scan'::text))")
        .execute(&db).await?;
    save(
        &db,
        &Config::load()?,
        &j,
        Outcome {
            state: "ready",
            excerpt: Some("old fetch".into()),
            digest: Some("digest".into()),
            ..Outcome::default()
        },
    )
    .await?;
    assert_eq!(enqueue(&db).await?, 0);
    let text: String = sqlx::query_scalar("SELECT current_data->'data'->>'readme' FROM projects")
        .fetch_one(&db)
        .await?;
    assert_eq!(text, "new scan");
    Ok(())
}

#[sqlx::test]
async fn b02_readme_refresh_recalculates_score_without_profile_change(db: PgPool) -> Result<()> {
    let mut c = Config::load()?;
    c.profiles.clear();
    let raw = crate::model::RawProject::new(
        "github",
        "fixture/b02-readme",
        "https://github.com/fixture/b02-readme",
        "synthetic",
    );
    let run: i64 =
        sqlx::query_scalar("INSERT INTO scan_runs(run_key) VALUES('b02-readme') RETURNING id")
            .fetch_one(&db)
            .await?;
    let (id, before, _) = crate::store::record(&db, &c, run, &[raw], &[]).await?;
    assert_eq!(before["points"]["docs"], 0);
    enqueue(&db).await?;
    let job = claim(&db, "github.com").await?.unwrap();
    let text = "Synthetic documentation for verification. ".repeat(40);
    save(
        &db,
        &c,
        &job,
        Outcome {
            state: "ready",
            excerpt: Some(text.clone()),
            digest: Some("synthetic-digest".into()),
            ..Outcome::default()
        },
    )
    .await?;
    let (current, score): (serde_json::Value, serde_json::Value) =
        sqlx::query_as("SELECT current_data,score FROM projects WHERE id=$1")
            .bind(id)
            .fetch_one(&db)
            .await?;
    assert_eq!(current["data"]["readme"], text);
    assert_eq!(
        score["points"]["docs"], 3,
        "README evidence and current docs score diverge"
    );
    assert_eq!(score["evidence_as_of"], before["evidence_as_of"]);
    let initial: chrono::DateTime<chrono::Utc> =
        serde_json::from_value(before["score_as_of"].clone())?;
    let refreshed: chrono::DateTime<chrono::Utc> =
        serde_json::from_value(score["score_as_of"].clone())?;
    assert!(refreshed >= initial);
    assert!(current["data"]["readme_as_of"].is_string());
    let historical: serde_json::Value =
        sqlx::query_scalar("SELECT score FROM project_scores WHERE project_id=$1 AND run_id=$2")
            .bind(id)
            .bind(run)
            .fetch_one(&db)
            .await?;
    assert_eq!(
        historical, before,
        "README refresh changed historical score"
    );
    Ok(())
}

#[sqlx::test]
async fn arriving_document_reclassifies_only_its_card(db: PgPool) -> Result<()> {
    use serde_json::json;
    let c = Config::load()?;
    let mut p = c.profiles[0].clone();
    p.sources = vec!["*".into()];
    p.exclude.clear();
    p.min_age = 0;
    p.id = "new-profile".into();
    p.rules =
        serde_json::from_value(json!([{"label":"Camera","all":[["webcam"],["eye tracking"]]}]))?;
    sqlx::query("INSERT INTO settings(key,value) VALUES('profiles',$1)")
        .bind(json!([p]))
        .execute(&db)
        .await?;
    for name in ["org/demo", "org/unrelated"] {
        let raw = crate::model::RawProject::new(
            "github",
            name,
            &format!("https://github.com/{name}"),
            "test",
        );
        seed(&db, &raw.url).await?;
        sqlx::query("UPDATE projects SET current_data=$1 WHERE canonical=$2")
            .bind(json!(raw))
            .bind(&raw.url)
            .execute(&db)
            .await?;
    }
    enqueue(&db).await?;
    let j = claim(&db, "github.com").await?.unwrap();
    for (text, expected) in [("Eye tracking using webcam", true), ("Webcam video", false)] {
        save(
            &db,
            &c,
            &j,
            Outcome {
                state: "ready",
                excerpt: Some(text.into()),
                digest: Some(text.into()),
                ..Outcome::default()
            },
        )
        .await?;
        let (hit, score): (bool, serde_json::Value) =
            sqlx::query_as("SELECT 'new-profile'=ANY(matches),score FROM projects WHERE id=$1")
                .bind(j.project_id)
                .fetch_one(&db)
                .await?;
        assert_eq!(hit, expected);
        if expected {
            assert_eq!(score["profile_matches"]["new-profile"]["source"], "readme");
        } else {
            assert!(score.get("profile_matches").is_none());
        }
    }
    let untouched: bool = sqlx::query_scalar("SELECT score='{}' FROM projects WHERE id<>$1")
        .bind(j.project_id)
        .fetch_one(&db)
        .await?;
    assert!(untouched);
    Ok(())
}

#[sqlx::test]
async fn expand_once_without_replacing_a_good_copy(db: PgPool) -> Result<()> {
    seed(&db, "https://github.com/org/repo").await?;
    let c = Config::load()?;
    let old = "a".repeat(3500);
    sqlx::query("UPDATE projects SET current_data=jsonb_set(current_data,'{data,readme}',to_jsonb($1::text))").bind(&old).execute(&db).await?;
    enqueue(&db).await?;
    let server = MockServer::start().await;
    let url = server.uri();
    sqlx::query("UPDATE readme_jobs SET state='limited',due=now()+interval '1 hour',excerpt=$1,etag='original',validator_url=$2,digest='original'").bind(&old).bind(&url).execute(&db).await?;
    for _ in 0..2 {
        assert_eq!(enqueue_library(&db).await?, (1, 1));
    }
    let held: bool = sqlx::query_scalar(
        "SELECT expanding AND due>now()+interval '50 minutes' AND state='limited' FROM readme_jobs",
    )
    .fetch_one(&db)
    .await?;
    assert!(held);
    let text = format!("{old}\n## End\nLast paragraph");
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("etag", "original")
                .set_body_string(&text),
        )
        .mount(&server)
        .await;
    let j = due(&db, "github.com").await?;
    assert!(j.expanding);
    let out = fetch::request(&Client::new(), &j, &url).await?;
    assert!(
        !server.received_requests().await.unwrap()[0]
            .headers
            .contains_key("if-none-match")
    );
    save(&db, &c, &j, out).await?;
    assert_eq!(enqueue_library(&db).await?, (0, 1));
    let newer = due(&db, "github.com").await?;
    assert!(!newer.expanding);
    save(&db, &c, &newer, Outcome::status("missing")).await?;
    let docs: Vec<String> = sqlx::query_scalar("SELECT body FROM project_documents ORDER BY id")
        .fetch_all(&db)
        .await?;
    assert_eq!(docs, vec![old, text]);
    Ok(())
}
