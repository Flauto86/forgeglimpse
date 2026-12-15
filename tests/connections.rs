use anyhow::Result;
use forgeglimpse::{
    config::Config,
    llm::{self, tasks, vault},
    model::RawProject,
    store, web,
};
use reqwest::{Client, header};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::collections::HashMap;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_partial_json, path},
};

async fn server(db: &PgPool, c: &Config) -> Result<(String, Client, tokio::task::JoinHandle<()>)> {
    let tcp = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", tcp.local_addr()?);
    let router = web::router(db.clone(), c.clone());
    let task = tokio::spawn(async move { axum::serve(tcp, router).await.unwrap() });
    let mut headers = header::HeaderMap::new();
    headers.insert("x-forgeglimpse", header::HeaderValue::from_static("1"));
    let client = Client::builder()
        .no_proxy()
        .default_headers(headers)
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    Ok((base, client, task))
}

#[sqlx::test]
async fn oauth_is_bound_to_attempt_browser_and_provider(db: PgPool) -> Result<()> {
    let (base, http, task) = server(&db, &Config::load()?).await?;
    let mut challenge = String::new();
    for (name, host, callback) in [
        ("chatgpt", "auth.openai.com", "/auth/callback"),
        ("openrouter", "openrouter.ai", "/auth/openrouter"),
    ] {
        let begin = http
            .post(format!("{base}/api/ai/login"))
            .json(&json!({"provider":name}))
            .send()
            .await?
            .error_for_status()?
            .json::<Value>()
            .await?;
        let url = begin["url"].as_str().unwrap();
        assert!(url.starts_with(&format!("{base}/auth/start/")));
        let redirect = http.get(url).send().await?;
        assert_eq!(redirect.status(), 303);
        assert_eq!(http.get(url).send().await?.status(), 400);
        let target = url::Url::parse(redirect.headers()[header::LOCATION].to_str()?)?;
        assert_eq!(target.host_str(), Some(host));
        let fields: HashMap<_, _> = target.query_pairs().into_owned().collect();
        assert_eq!(fields["code_challenge_method"], "S256");
        assert_eq!(fields["code_challenge"].len(), 43);
        assert_ne!(challenge, fields["code_challenge"]);
        challenge = fields["code_challenge"].clone();
        assert_eq!(
            fields[if name == "chatgpt" {
                "redirect_uri"
            } else {
                "callback_url"
            }],
            format!("{base}{callback}")
        );
        assert_ne!(begin["state"], fields["state"]);
        assert!(!fields.contains_key("code_verifier"));
        let cookie = redirect.headers()[header::SET_COOKIE]
            .to_str()?
            .split(';')
            .next()
            .unwrap();
        let callback_url = format!(
            "{base}{callback}?error=access_denied&state={}",
            fields["state"]
        );
        assert_eq!(http.get(&callback_url).send().await?.status(), 400);
        let wrong = callback_url.replace(
            callback,
            if name == "chatgpt" {
                "/auth/openrouter"
            } else {
                "/auth/callback"
            },
        );
        assert_eq!(
            http.get(wrong)
                .header("cookie", cookie)
                .send()
                .await?
                .status(),
            400
        );
        let poll = format!("{base}/api/ai/login/{}", begin["state"].as_str().unwrap());
        assert_eq!(
            http.get(&poll).send().await?.json::<Value>().await?["status"],
            "pending"
        );
        assert_eq!(
            http.get(&callback_url)
                .header("cookie", cookie)
                .send()
                .await?
                .status(),
            303
        );
        assert_eq!(
            http.get(&callback_url)
                .header("cookie", cookie)
                .send()
                .await?
                .status(),
            400
        );
        assert_eq!(
            http.get(&poll).send().await?.json::<Value>().await?["status"],
            "failed"
        );
    }
    assert!(vault::load(&db).await?.connections.is_empty());
    task.abort();
    Ok(())
}

#[sqlx::test]
async fn task_routes_survive_restart_and_do_not_leak(db: PgPool) -> Result<()> {
    let mock = MockServer::start().await;
    let mut c = Config::load()?;
    c.llm.base_url = mock.uri();
    let mut catalog = vec![];
    for model in ["draft", "utility", "commercial", "digest"] {
        catalog.push(json!({"name":model,"digest":"fixture"}));
        let data = match model {
            "draft" => {
                json!({"id":"notation","title":"Notation","keywords":["musicxml"],"synonyms":[],"exclude":[],"languages":[],"topics":[]})
            }
            "digest" => json!({"summary":"Two projects"}),
            _ => {
                json!({"inference":model,"unknown":"unknown","checks":"check","hypothesis":"hypothesis"})
            }
        };
        Mock::given(path("/api/chat"))
            .and(body_partial_json(json!({"model":model,"stream":false})))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"message":{"content":data.to_string()}})),
            )
            .expect(1)
            .mount(&mock)
            .await;
    }
    Mock::given(path("/api/tags"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"models":catalog})))
        .mount(&mock)
        .await;
    let (base, http, task) = server(&db, &c).await?;
    let url = format!("{base}/api/ai");
    http.post(format!("{url}/connect"))
        .json(&json!({"provider":"ollama"}))
        .send()
        .await?
        .error_for_status()?;
    let mut routes = json!({});
    for name in ["draft", "commercial", "utility", "digest"] {
        routes[name] = json!({"model":name,"provider":"ollama"})
    }
    let set = http
        .post(format!("{url}/routes"))
        .json(&json!({"routes":routes}))
        .send()
        .await?;
    assert_eq!(set.status(), 200);
    let invalid = http
        .post(format!("{url}/routes"))
        .json(&json!({"routes":{"utility":{"provider":"ollama","model":"unknown"}}}))
        .send()
        .await?;
    assert_eq!(invalid.status(), 400);
    let stored: String =
        sqlx::query_scalar("SELECT value::text FROM settings WHERE key='ai-connections/v1'")
            .fetch_one(&db)
            .await?;
    assert!(!stored.contains("ollama") && !stored.contains("utility"));
    task.abort();
    let (base, http, task) = server(&db, &c).await?;
    let url = format!("{base}/api/ai");
    let reply = http.get(&url).send().await?.json::<Value>().await?;
    assert_eq!(reply["routes"], routes);
    assert!(!reply.to_string().contains("credential"));
    let draft = http
        .post(format!("{base}/api/profile-draft"))
        .json(&json!({"connection":"ollama","model":"draft","description":"music"}))
        .send()
        .await?
        .error_for_status()?
        .json::<Value>()
        .await?;
    assert_eq!(draft["id"], "notation");
    assert!(!c.effective(&db).await?.setup_complete);
    let run = sqlx::query_scalar("INSERT INTO scan_runs(run_key) VALUES ('routes') RETURNING id")
        .fetch_one(&db)
        .await?;
    let raw = RawProject::new(
        "github",
        "fixture/notation",
        "https://github.com/fixture/notation",
        "fixture",
    );
    let (id, _, r) = store::record(&db, &c, run, &[raw], &[]).await?;
    let v = vault::load(&db).await?;
    for _ in 0..2 {
        llm::routed_analysis(&db, &c.llm, id, &r, &v.routes).await?;
    }
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM project_analyses WHERE model=task AND provider='ollama'",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(count, 2);
    assert_eq!(
        tasks::daily(&db, &c.llm, "example").await?.as_deref(),
        Some("Two projects")
    );
    http.post(format!("{url}/disconnect"))
        .json(&json!({"provider":"ollama"}))
        .send()
        .await?
        .error_for_status()?;
    let v = vault::load(&db).await?;
    assert!(v.connections.is_empty() && v.routes.is_empty());
    assert!(tasks::daily(&db, &c.llm, "example").await?.is_none());
    task.abort();
    Ok(())
}
