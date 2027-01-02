use crate::{
    config::{Config, Preferences, Profile, SOURCES},
    scan, store, telegram,
};
use anyhow::Result;
use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{collections::HashSet, sync::Arc, time::Duration};

mod architecture;
mod catalog;
mod connections;
mod diagnostics;
mod growth;
mod login;
mod monitor;
mod queue;
mod radar;
mod recommend;

#[derive(Clone)]
struct App {
    db: PgPool,
    c: Arc<Config>,
    drafts: Arc<tokio::sync::Semaphore>,
    logins: Arc<login::Attempts>,
}
struct Error(StatusCode, &'static str);
impl From<sqlx::Error> for Error {
    fn from(e: sqlx::Error) -> Self {
        Self::from(anyhow::Error::from(e))
    }
}
impl From<anyhow::Error> for Error {
    fn from(e: anyhow::Error) -> Self {
        tracing::error!(error=%e,"web error");
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Ошибка сервиса. Повторите позже.",
        )
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (self.0, self.1).into_response()
    }
}
type Output = std::result::Result<Json<Value>, Error>;
const MISSING: Error = Error(StatusCode::NOT_FOUND, "Проект не найден");
async fn guard(req: axum::extract::Request, next: Next) -> Response {
    let h = req.headers();
    let host = h
        .get(header::HOST)
        .and_then(|x| x.to_str().ok())
        .and_then(|v| v.parse::<axum::http::uri::Authority>().ok());
    if !host.is_some_and(|v| matches!(v.host(), "127.0.0.1" | "localhost" | "[::1]"))
        || (req.method() == Method::POST
            && (!h.get("x-forgeglimpse").is_some_and(|v| v == "1")
                || h.get("sec-fetch-site").is_some_and(|v| v != "same-origin")))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut res = next.run(req).await;
    for (k, v) in [
        (
            "content-security-policy",
            "default-src 'self'; frame-ancestors 'none'; base-uri 'none'; object-src 'none'; form-action 'self'",
        ),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
        ("cache-control", "no-store"),
    ] {
        res.headers_mut().insert(k, HeaderValue::from_static(v));
    }
    res
}
pub fn router(db: PgPool, c: Config) -> Router {
    Router::new()
        .route(
            "/",
            get(|| async { Html(include_str!("../web/index.html")) }),
        )
        .route(
            "/style.css",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
                    concat!(
                        include_str!("../web/style.css"),
                        "\n",
                        include_str!("../web/diagnostics.css"),
                        "\n",
                        include_str!("../web/recommend.css"),
                        "\n",
                        include_str!("../web/architecture.css"),
                        "\n",
                        include_str!("../web/radar.css"),
                        "\n",
                        include_str!("../web/monitor.css")
                    ),
                )
            }),
        )
        .route(
            "/app.js",
            get(|| async {
                (
                    [(
                        header::CONTENT_TYPE,
                        "application/javascript; charset=utf-8",
                    )],
                    concat!(
                        include_str!("../web/app.js"),
                        "\n",
                        include_str!("../web/growth.js"),
                        "\n",
                        include_str!("../web/recommend.js"),
                        "\n",
                        include_str!("../web/diagnostics.js"),
                        "\n",
                        include_str!("../web/architecture.js"),
                        "\n",
                        include_str!("../web/radar.js"),
                        "\n",
                        include_str!("../web/monitor.js")
                    ),
                )
            }),
        )
        .route("/favicon.ico", get(|| async { StatusCode::NO_CONTENT }))
        .route("/health", get(health))
        .route("/metrics", get(metrics))
        .route("/api/state", get(state))
        .route("/api/profile-search", get(profile_overview))
        .route("/api/profile-search/{id}", post(search_now))
        .route("/api/models", get(models))
        .route("/api/profile-draft", post(draft))
        .route("/api/draft-models", post(draft_models))
        .route("/api/project/{id}", get(project))
        .route("/api/project/{id}/documents/{doc}", get(document))
        .route("/api/settings", post(settings))
        .merge(architecture::router())
        .merge(radar::router())
        .merge(monitor::router())
        .merge(catalog::router())
        .merge(diagnostics::router())
        .merge(recommend::router())
        .merge(growth::router())
        .merge(connections::router())
        .merge(queue::router())
        .route("/api/watch", post(watch))
        .layer(middleware::from_fn(guard))
        .with_state(App {
            db,
            c: Arc::new(c),
            drafts: Arc::new(tokio::sync::Semaphore::new(1)),
            logins: Arc::default(),
        })
}
async fn health(State(a): State<App>) -> Output {
    sqlx::query("SELECT 1 FROM projects LIMIT 1")
        .execute(&a.db)
        .await?;
    Ok(Json(json!({"ok":true,"version":env!("CARGO_PKG_VERSION")})))
}
async fn metrics(State(a): State<App>) -> std::result::Result<String, Error> {
    let (p,s,e,n):(i64,i64,i64,i64)=sqlx::query_as("SELECT (SELECT count(*) FROM projects),(SELECT count(*) FROM scan_runs),(SELECT count(*) FROM source_errors),(SELECT count(*) FROM notifications WHERE state IN ('uncertain','sending'))").fetch_one(&a.db).await?;
    Ok(format!(
        "forgeglimpse_projects {p}\nforgeglimpse_scans_total {s}\nforgeglimpse_source_errors_total {e}\nforgeglimpse_delivery_unconfirmed {n}\n"
    ))
}
async fn models(State(a): State<App>) -> Output {
    let models = crate::llm::local_models(&a.c.llm)
        .await
        .map_err(|_| Error(StatusCode::SERVICE_UNAVAILABLE, "Local Ollama unavailable"))?;
    Ok(Json(json!({"models":models})))
}
use crate::llm::cloud::{Cloud, Provider as CloudProvider};

fn cloud_session(
    provider: CloudProvider,
    headers: &HeaderMap,
) -> std::result::Result<Cloud, Error> {
    let key = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or(Error(StatusCode::UNAUTHORIZED, "API key required"))?;
    Cloud::new(provider, key).map_err(|_| Error(StatusCode::BAD_REQUEST, "Invalid credentials"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Connect {
    provider: CloudProvider,
}

async fn draft_models(headers: HeaderMap, Json(req): Json<Connect>) -> Output {
    let models = cloud_session(req.provider, &headers)?
        .models()
        .await
        .map_err(|_| {
            Error(
                StatusCode::BAD_GATEWAY,
                "Provider unavailable or key rejected",
            )
        })?;
    Ok(Json(json!({"models":models})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DraftRequest {
    provider: Option<CloudProvider>,
    connection: Option<String>,
    #[serde(default)]
    confirm_cloud: bool,
    description: String,
    model: String,
}
async fn draft(State(a): State<App>, headers: HeaderMap, Json(req): Json<DraftRequest>) -> Output {
    if req.description.trim().is_empty()
        || req.description.len() > 4096
        || req.model.trim().is_empty()
        || req.model.len() > 200
    {
        return Err(Error(
            StatusCode::BAD_REQUEST,
            "Check description and model",
        ));
    }
    let _permit = a
        .drafts
        .try_acquire()
        .map_err(|_| Error(StatusCode::TOO_MANY_REQUESTS, "A draft is already running"))?;
    if let Some(provider) = req.connection {
        if req.provider.is_some()
            || headers.contains_key(header::AUTHORIZATION)
            || (provider != "ollama" && !req.confirm_cloud)
        {
            return Err(Error(
                StatusCode::BAD_REQUEST,
                "Check saved connection or confirm cloud request",
            ));
        }
        let route = crate::llm::vault::Route {
            provider,
            model: req.model,
        };
        let draft = crate::llm::tasks::profile(&a.db, &a.c.llm, route, &req.description)
            .await
            .map_err(connections::failure)?;
        return Ok(Json(json!(draft)));
    }
    if let Some(provider) = req.provider {
        if !req.confirm_cloud {
            return Err(Error(StatusCode::BAD_REQUEST, "Confirm cloud request"));
        }
        let p = cloud_session(provider, &headers)?
            .draft(&req.model, &req.description)
            .await
            .map_err(|_| {
                Error(
                    StatusCode::BAD_GATEWAY,
                    "Cloud draft unavailable or invalid response",
                )
            })?;
        return Ok(Json(json!(p)));
    }
    if req.confirm_cloud || headers.contains_key(header::AUTHORIZATION) {
        return Err(Error(StatusCode::BAD_REQUEST, "Missing provider"));
    }
    let p = crate::llm::draft(&a.c.llm, &req.model, &req.description)
        .await
        .map_err(|_| {
            Error(
                StatusCode::BAD_GATEWAY,
                "Local model unavailable or invalid response",
            )
        })?;
    Ok(Json(json!(p)))
}
async fn profile_overview(State(a): State<App>) -> Output {
    let c = a.c.effective(&a.db).await?;
    Ok(Json(scan::profiles::overview(&a.db, &c).await?))
}
async fn search_now(State(a): State<App>, Path(id): Path<String>) -> Output {
    if !scan::profiles::request(&a.db, &a.c, &id).await? {
        return Err(Error(
            StatusCode::BAD_REQUEST,
            "Unknown profile or no enabled sources",
        ));
    }
    Ok(Json(json!({"ok":true})))
}
#[derive(Deserialize)]
struct CatalogFilter {
    #[serde(default)]
    compact: bool,
}
async fn state(
    State(a): State<App>,
    axum::extract::Query(filter): axum::extract::Query<CatalogFilter>,
) -> Output {
    let db = &a.db;
    let c = a.c.effective(db).await?;
    let (total,today):(i64,i64)=sqlx::query_as("SELECT count(*),count(*) FILTER(WHERE (first_seen AT TIME ZONE 'Europe/Moscow')::date = (now() AT TIME ZONE 'Europe/Moscow')::date) FROM projects").fetch_one(db).await?;
    // Native clients retain the complete response. The browser pages through
    // /api/catalog and requests only filter choices here.
    let (projects, facets) = if filter.compact {
        (Vec::new(), catalog::facets(db).await?)
    } else {
        (catalog::summaries(db, None).await?, Value::Null)
    };
    let status =
        sqlx::query_scalar::<_, Value>("SELECT to_jsonb(s) FROM source_status s ORDER BY source")
            .fetch_all(db)
            .await?;
    let clusters=sqlx::query_scalar::<_,Value>("SELECT to_jsonb(c) FROM active_clusters c ORDER BY first_seen DESC,cardinality(projects) DESC LIMIT 300").fetch_all(db).await?;
    let runs = sqlx::query_scalar::<_, Value>(
        "SELECT to_jsonb(r)-'run_key' FROM scan_runs r WHERE run_key NOT LIKE 'profile-radar-auto-%' ORDER BY started_at DESC LIMIT 20",
    )
    .fetch_all(db)
    .await?;
    let watchlist = sqlx::query_scalar::<_, String>("SELECT canonical FROM watchlist")
        .fetch_all(db)
        .await?;
    let overridden = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM settings WHERE key IN ('profiles','sources'))",
    )
    .fetch_one(db)
    .await?;
    Ok(Json(
        json!({"version":env!("CARGO_PKG_VERSION"),"setup_complete":c.setup_complete,"preferences":c.preferences(),"telegram_ready":c.telegram_ready(),"profile_search":scan::profiles::overview(db,&c).await?,"projects":projects,"facets":facets,"total":total,"today":today,"profiles":c.profiles,"sources":c.scanner.sources,"available":SOURCES,"status":status,"clusters":clusters,"runs":runs,"overridden":overridden,"watchlist":watchlist}),
    ))
}
async fn document(State(a): State<App>, Path((id, doc)): Path<(i64, i64)>) -> Output {
    let body = sqlx::query_scalar::<_, String>(
        "SELECT body FROM project_documents WHERE project_id=$1 AND id=$2",
    )
    .bind(id)
    .bind(doc)
    .fetch_optional(&a.db)
    .await?
    .ok_or(MISSING)?;
    Ok(Json(json!({"body":body})))
}

async fn project(State(a): State<App>, Path(id): Path<i64>) -> Output {
    let p=sqlx::query_scalar::<_,Value>("SELECT (to_jsonb(p)-'current_data'-'canonical') || (p.current_data-'evidence') || jsonb_build_object('watched',w.canonical IS NOT NULL,'data',(p.current_data->'data')-'embedding') FROM projects p LEFT JOIN watchlist w USING(canonical) WHERE id=$1").bind(id).fetch_optional(&a.db).await?.ok_or(MISSING)?;
    let mut p = p;
    catalog::previews(&a.db, std::slice::from_mut(&mut p)).await?;
    let sources=sqlx::query_scalar::<_,Value>("SELECT to_jsonb(s)-'raw_data'-'project_id' FROM project_sources s WHERE project_id=$1 ORDER BY fetched_at DESC LIMIT 100").bind(id).fetch_all(&a.db).await?;
    let history=sqlx::query_scalar::<_,Value>("SELECT jsonb_build_object('fetched_at',fetched_at,'stars',raw_data->'data'->'stars','score',score) FROM project_snapshots JOIN project_scores USING(project_id,run_id) WHERE project_id=$1 ORDER BY fetched_at").bind(id).fetch_all(&a.db).await?;
    let rows=sqlx::query_as::<_,(Value,Value)>("SELECT to_jsonb(s)-'input'-'fingerprint', CASE WHEN task IN ('utility','commercial') AND provider='ollama' THEN input ELSE '{}'::jsonb END FROM project_analyses s WHERE project_id=$1 ORDER BY (id=$2) DESC NULLS LAST,created_at DESC,id DESC LIMIT 10").bind(id).bind(p["overview_id"].as_i64()).fetch_all(&a.db).await?;
    let docs=sqlx::query_scalar::<_,Value>("SELECT jsonb_build_object('id',id,'path',path,'kind',kind,'quality',quality,'size',length(body),'date',captured_at,'digest',digest)
      FROM project_documents WHERE project_id=$1 ORDER BY (kind='readme') DESC,path,captured_at DESC,id DESC LIMIT 100")
        .bind(id).fetch_all(&a.db).await?;
    let tree=sqlx::query_scalar::<_,Value>("SELECT jsonb_build_object('state',state,'checked',checked_at,'summary',inventory-'paths',
      'pending',(SELECT count(*) FROM library_jobs WHERE project_id=$1 AND due IS NOT NULL AND path<>''),
      'skipped',(SELECT count(*) FROM library_jobs WHERE project_id=$1 AND due IS NULL AND path<>'' AND state NOT IN ('ready','unchanged','not_selected')))
      FROM library_jobs WHERE project_id=$1 AND path=''").bind(id).fetch_optional(&a.db).await?;
    let mut analyses = Vec::new();
    for (mut row, input) in rows {
        if row["provider"] == "ollama"
            && matches!(row["task"].as_str(), Some("utility" | "commercial"))
        {
            let version = row["version"].as_str().unwrap_or_default();
            let label = match version {
                "catalog/2-insufficient" => "insufficient",
                "catalog/2" => "screened",
                _ if crate::llm::quality::problem(version, &input, &row["result"]).is_some() => {
                    "flagged"
                }
                _ => "legacy",
            };
            row["quality"] = json!(label);
            row["review_reason"] = json!(input["review"]["reason"].as_str());
        }
        if row["task"] == "overview_ru" {
            row["quality"] = if row["id"] == p["overview_id"] {
                json!("current")
            } else {
                json!("stale")
            };
        }
        analyses.push(row);
    }
    Ok(Json(
        json!({"project":p,"documents":docs,"tree":tree,"sources":sources,"evidence":p["score"]["evidence"],"history":history,"analyses":analyses}),
    ))
}
#[derive(Deserialize)]
struct Toggle {
    id: i64,
    add: bool,
}
async fn watch(State(a): State<App>, Json(t): Json<Toggle>) -> Output {
    let key = sqlx::query_scalar::<_, String>("SELECT canonical FROM projects WHERE id=$1")
        .bind(t.id)
        .fetch_optional(&a.db)
        .await?
        .ok_or(MISSING)?;
    store::watch(&a.db, &key, t.add).await?;
    Ok(Json(json!({"ok":true})))
}
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
struct Options {
    profiles: Vec<Profile>,
    sources: Vec<String>,
    reset: bool,
    preferences: Option<Preferences>,
}
async fn settings(State(a): State<App>, Json(o): Json<Options>) -> Output {
    let mut next = (*a.c).clone();
    if let Some(ref p) = o.preferences {
        if p.telegram_enabled && !a.c.telegram_ready() {
            return Err(Error(
                StatusCode::BAD_REQUEST,
                "Telegram credentials missing",
            ));
        }
        if p.llm_enabled && a.c.llm.provider != "ollama" && !a.c.llm.enabled {
            return Err(Error(
                StatusCode::BAD_REQUEST,
                "Only local models can be enabled here",
            ));
        }
        next.apply(p)
            .map_err(|_| Error(StatusCode::BAD_REQUEST, "Invalid preferences"))?;
    }
    let mut tx = a.db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(190110347)")
        .execute(&mut *tx)
        .await?;
    if o.reset {
        sqlx::query("DELETE FROM settings WHERE key IN ('sources','profiles','preferences')")
            .execute(&mut *tx)
            .await?;
    } else {
        let mut ids = HashSet::new();
        let mut sources = HashSet::new();
        if o.profiles.len() > 100
            || !o
                .profiles
                .iter()
                .all(|p| p.validate().is_ok() && ids.insert(&p.id))
            || !o
                .sources
                .iter()
                .all(|s| SOURCES.contains(&s.as_str()) && sources.insert(s))
        {
            return Err(Error(
                StatusCode::BAD_REQUEST,
                "Проверьте поля, интервалы и уникальность идентификаторов профилей.",
            ));
        }
        sqlx::query("INSERT INTO settings(key,value) VALUES('profiles',$1),('sources',$2) ON CONFLICT(key) DO UPDATE SET value=excluded.value").bind(json!(o.profiles)).bind(json!(o.sources)).execute(&mut *tx).await?;
    }
    sqlx::query("INSERT INTO settings VALUES('setup_complete','true') ON CONFLICT(key) DO UPDATE SET value='true'").execute(&mut *tx).await?;
    if !o.reset {
        if let Some(p) = &o.preferences {
            sqlx::query("INSERT INTO settings VALUES('preferences',$1) ON CONFLICT(key) DO UPDATE SET value=excluded.value").bind(json!(p)).execute(&mut *tx).await?;
        }
        next.profiles = o.profiles;
        next.scanner.sources = o.sources;
    }
    scan::profiles::save(&mut tx, &next).await?;
    tx.commit().await?;
    Ok(Json(json!({"ok":true})))
}

async fn schedule(db: PgPool, c: Config) {
    loop {
        let effective = match c.effective(&db).await {
            Ok(s) if s.setup_complete => s,
            Ok(_) => {
                tokio::time::sleep(Duration::from_secs(3)).await;
                continue;
            }
            Err(e) => {
                tracing::error!(error=%e,"cannot read configuration");
                tokio::time::sleep(Duration::from_secs(15)).await;
                continue;
            }
        };
        let secs = effective.scanner.interval_minutes * 60;
        let slot = chrono::Utc::now().timestamp() / secs;
        let key = format!("periodic-{secs}-{slot}");
        let recent=sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM scan_runs WHERE started_at>now()-make_interval(secs=>$1) AND status IN ('ok','partial') AND run_key NOT LIKE 'inspect-%' AND run_key NOT LIKE 'profile-%' AND processed>1)").bind(secs as f64).fetch_one(&db).await;
        match recent {
            Ok(false) => {
                if let Err(e) = scan::run(&db, &c, &key, None).await {
                    tracing::error!(error=%e,"scheduled scan failed")
                }
            }
            Err(e) => tracing::error!(error=%e,"schedule query failed"),
            _ => {}
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}
async fn shutdown() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {_=term.recv()=>{},_=tokio::signal::ctrl_c()=>{}}
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
pub async fn serve(db: PgPool, c: Config) -> Result<()> {
    let addr = std::env::var("FORGEGLIMPSE_LISTEN").unwrap_or_else(|_| "127.0.0.1:17862".into());
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(190110347)")
        .execute(&mut *tx)
        .await?;
    store::rematch(&mut tx, &c.effective(&db).await?).await?;
    tx.commit().await?;
    let jobs = tokio::spawn(scan::profiles::worker(db.clone(), c.clone()));
    let indexer = tokio::spawn(crate::radar::worker(db.clone()));
    let monitor = tokio::spawn(scan::monitor::worker(db.clone(), c.clone()));
    let scanner = tokio::spawn(schedule(db.clone(), c.clone()));
    let readmes = tokio::spawn(crate::readmes::worker(db.clone(), c.clone()));
    let activity = tokio::spawn(scan::activity::worker(db.clone(), c.clone()));
    let bot = c
        .telegram_ready()
        .then(|| tokio::spawn(telegram::worker(db.clone(), c.clone())));
    tracing::info!(addr, "ForgeGlimpse listening");
    axum::serve(listener, router(db.clone(), c))
        .with_graceful_shutdown(shutdown())
        .await?;
    monitor.abort();
    let _ = monitor.await;
    indexer.abort();
    let _ = indexer.await;
    activity.abort();
    let _ = activity.await;
    jobs.abort();
    let _ = jobs.await;
    scanner.abort();
    let _ = scanner.await;
    readmes.abort();
    let _ = readmes.await;
    if let Some(bot) = bot {
        bot.abort();
        let _ = bot.await;
    }
    db.close().await;
    Ok(())
}
