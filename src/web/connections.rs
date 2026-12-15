use super::{App, Error, Output};
use crate::llm::{
    siwc, tasks,
    vault::{self, Connection, Routes},
};
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};

pub(super) fn router() -> Router<App> {
    Router::new()
        .route("/api/ai", get(list))
        .route("/api/ai/connect", post(connect))
        .route("/api/ai/disconnect", post(disconnect))
        .route("/api/ai/forget", post(forget))
        .route("/api/ai/refresh", post(refresh))
        .route("/api/ai/routes", post(assign))
        .route("/api/ai/login", post(super::login::begin))
        .route("/api/ai/login/{state}", get(super::login::poll))
        .route("/auth/start/{ticket}", get(super::login::start))
        .route("/auth/callback", get(super::login::callback))
        .route("/auth/openrouter", get(super::login::callback))
        .route("/auth/complete/{result}", get(super::login::complete))
}
pub(super) fn failure(e: anyhow::Error) -> Error {
    match e.to_string().as_str() {
        "rate_limit" => Error(StatusCode::TOO_MANY_REQUESTS, "Usage limit reached"),
        "unauthorized" => Error(StatusCode::UNAUTHORIZED, "Reconnect provider"),
        _ => Error(
            StatusCode::BAD_GATEWAY,
            "Unable to complete provider request",
        ),
    }
}
pub(super) fn storage(_: anyhow::Error) -> Error {
    Error(
        StatusCode::SERVICE_UNAVAILABLE,
        "Check the private state directory and database",
    )
}
fn invalid() -> Error {
    Error(
        StatusCode::BAD_REQUEST,
        "Check the selected connection, task and model",
    )
}
async fn list(State(app): State<App>) -> Output {
    Ok(Json(vault::load(&app.db).await.map_err(storage)?.public()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Provider {
    pub provider: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Connect {
    provider: String,
    #[serde(default)]
    endpoint: String,
}
async fn connect(State(app): State<App>, headers: HeaderMap, Json(req): Json<Connect>) -> Output {
    let name = req.provider;
    let auth = headers.get(header::AUTHORIZATION);
    if (name == "compatible") == req.endpoint.is_empty() || req.endpoint.len() > 512 {
        return Err(invalid());
    }
    let credential = match name.as_str() {
        "openai" | "openrouter" | "anthropic" | "compatible" => {
            let key = auth
                .and_then(|s| s.to_str().ok())
                .and_then(|s| s.strip_prefix("Bearer "))
                .filter(|s| {
                    !s.is_empty() && s.len() <= 1024 && s.bytes().all(|b| b.is_ascii_graphic())
                })
                .ok_or(Error(StatusCode::UNAUTHORIZED, "API key required"))?;
            json!(key)
        }
        "ollama" if auth.is_none() => Value::Null,
        _ => return Err(invalid()),
    };
    let mut entry = Connection {
        labels: Default::default(),
        endpoint: req.endpoint,
        models: vec![],
        credential,
    };
    entry.models = tasks::catalog(&app.c.llm, &name, &mut entry)
        .await
        .map_err(failure)?;
    let (tx, mut data) = vault::locked(&app.db).await.map_err(storage)?;
    if data.connections.contains_key(&name) {
        return Err(Error(
            StatusCode::CONFLICT,
            "Disconnect before replacing an account",
        ));
    }
    data.connections.insert(name, entry);
    vault::save(tx, &data).await.map_err(storage)?;
    Ok(Json(json!({"ok":true})))
}

async fn refresh(State(app): State<App>, Json(p): Json<Provider>) -> Output {
    let mut entry = tasks::connection(&app.db, &p.provider)
        .await
        .map_err(failure)?;
    let models = tasks::catalog(&app.c.llm, &p.provider, &mut entry)
        .await
        .map_err(failure)?;
    let (tx, mut data) = vault::locked(&app.db).await.map_err(storage)?;
    let conn = data
        .connections
        .get_mut(&p.provider)
        .filter(|c| c.credential == entry.credential && c.endpoint == entry.endpoint)
        .ok_or_else(invalid)?;
    conn.labels = entry.labels;
    conn.models = models;
    // Do not silently send a task to another provider if a model disappears.
    vault::save(tx, &data).await.map_err(storage)?;
    Ok(Json(json!({"ok":true})))
}
async fn disconnect(State(app): State<App>, Json(p): Json<Provider>) -> Output {
    let (tx, mut data) = vault::locked(&app.db).await.map_err(storage)?;
    let entry = data.connections.get(&p.provider).ok_or_else(invalid)?;
    let revoke = if p.provider == "chatgpt" {
        data.registration = Some(siwc::signed_out(&entry.credential));
        Some(entry.credential.clone())
    } else {
        None
    };
    data.remove(&p.provider);
    vault::save(tx, &data).await.map_err(storage)?;
    let remote_revoked = if let Some(session) = revoke {
        Some(matches!(
            tokio::time::timeout(std::time::Duration::from_secs(20), siwc::revoke(&session)).await,
            Ok(Ok(()))
        ))
    } else {
        None
    };
    Ok(Json(json!({"ok":true,"remote_revoked":remote_revoked})))
}
async fn forget(State(app): State<App>, Json(p): Json<Provider>) -> Output {
    let (tx, mut data) = vault::locked(&app.db).await.map_err(storage)?;
    if p.provider != "chatgpt" || data.connections.contains_key("chatgpt") {
        return Err(invalid());
    }
    data.registration = None;
    vault::save(tx, &data).await.map_err(storage)?;
    Ok(Json(json!({"ok":true})))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Assign {
    routes: Routes,
    #[serde(default)]
    confirm_cloud: bool,
}
async fn assign(State(app): State<App>, Json(req): Json<Assign>) -> Output {
    let (tx, mut data) = vault::locked(&app.db).await.map_err(storage)?;
    data.set_routes(req.routes, req.confirm_cloud)
        .map_err(|_| invalid())?;
    vault::save(tx, &data).await.map_err(storage)?;
    Ok(Json(json!({"ok":true})))
}
