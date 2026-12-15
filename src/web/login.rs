//! OAuth attempts live in memory for at most ten minutes. The poll handle is
//! independent of both the single-use start ticket and the authorization state.
use super::{
    App, Error, Output,
    connections::{Provider, storage},
};
use crate::llm::{
    siwc, tasks,
    vault::{self, Connection},
};
use anyhow::{Context, Result, ensure};
use axum::{
    Json,
    extract::{OriginalUri, Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use rand::{RngCore, rngs::OsRng};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;
use url::Url;
const TTL: Duration = Duration::from_secs(600);

#[derive(Default)]
pub(super) struct Attempts(Mutex<HashMap<String, Attempt>>);
struct Attempt {
    created: Instant,
    ticket: String,
    state: String,
    status: &'static str,
    welcome: bool,
    flow: Option<Flow>,
}
struct Flow {
    provider: String,
    origin: String,
    path: &'static str,
    url: String,
    verifier: String,
    nonce: String,
    cookie: String,
    previous: Option<Value>,
}

fn random() -> String {
    let mut bytes = [0; 32];
    OsRng.fill_bytes(&mut bytes);
    B64.encode(bytes)
}
fn invalid() -> Error {
    Error(
        StatusCode::BAD_REQUEST,
        "Invalid or expired login. Start again.",
    )
}
fn authority(headers: &HeaderMap) -> Option<axum::http::uri::Authority> {
    headers.get(header::HOST)?.to_str().ok()?.parse().ok()
}
fn correct_origin(headers: &HeaderMap, flow: &Flow) -> bool {
    authority(headers).is_some_and(|h| format!("http://{h}") == flow.origin)
}
fn cookie_name(state: &str) -> String {
    format!("fg_login_{state}")
}

pub(super) async fn begin(
    State(app): State<App>,
    headers: HeaderMap,
    Json(p): Json<Provider>,
) -> Output {
    let host = authority(&headers).ok_or_else(invalid)?;
    let port = host.port_u16().unwrap_or(80);
    if port == 0 || !matches!(p.provider.as_str(), "chatgpt" | "openrouter") {
        return Err(invalid());
    }
    let origin = if port == 80 {
        "http://127.0.0.1".to_string()
    } else {
        format!("http://127.0.0.1:{port}")
    };
    let data = vault::load(&app.db).await.map_err(storage)?;
    if data.connections.contains_key(&p.provider) {
        return Err(Error(StatusCode::CONFLICT, "Already connected"));
    }
    let ticket = random();
    let poll = random();
    let state = random();
    let nonce = random();
    let verifier = random();
    let challenge = B64.encode(Sha256::digest(verifier.as_bytes()));
    let chat = p.provider == "chatgpt";
    let path = if chat {
        "/auth/callback"
    } else {
        "/auth/openrouter"
    };
    let redirect = format!("{origin}{path}");
    let previous = if chat { data.registration } else { None };
    let id = vault::host_id().map_err(storage)?;
    let url = if chat {
        siwc::authorize(
            &redirect,
            &state,
            &nonce,
            &challenge,
            &id,
            previous.as_ref(),
        )
        .map_err(|_| invalid())?
    } else {
        let mut url = Url::parse("https://openrouter.ai/auth").expect("fixed URL");
        url.query_pairs_mut().extend_pairs([
            ("callback_url", redirect.as_str()),
            ("state", &state),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("key_label", "ForgeGlimpse"),
        ]);
        url.into()
    };
    let start_url = format!("{origin}/auth/start/{ticket}");
    let flow = Flow {
        provider: p.provider,
        origin,
        path,
        url,
        verifier,
        nonce,
        cookie: random(),
        previous,
    };
    let mut pending = app.logins.0.lock().await;
    pending.retain(|_, a| a.created.elapsed() < TTL);
    if pending.len() >= 32 {
        return Err(Error(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many pending sign-ins",
        ));
    }
    pending.insert(
        poll.clone(),
        Attempt {
            created: Instant::now(),
            ticket,
            state,
            status: "pending",
            welcome: false,
            flow: Some(flow),
        },
    );
    Ok(Json(json!({"state":poll,"url":start_url})))
}
pub(super) async fn start(
    State(app): State<App>,
    headers: HeaderMap,
    Path(ticket): Path<String>,
) -> Result<Response, Error> {
    let mut pending = app.logins.0.lock().await;
    let attempt = pending
        .values_mut()
        .find(|a| a.ticket == ticket && !ticket.is_empty() && a.created.elapsed() < TTL)
        .ok_or_else(invalid)?;
    let f = attempt.flow.as_ref().ok_or_else(invalid)?;
    if !correct_origin(&headers, f) {
        return Err(invalid());
    }
    attempt.ticket.clear();
    let cookie = format!(
        "{}={}; HttpOnly; SameSite=Lax; Path=/auth/; Max-Age=600",
        cookie_name(&attempt.state),
        f.cookie
    );
    Ok(([(header::SET_COOKIE, cookie)], Redirect::to(&f.url)).into_response())
}
pub(super) async fn poll(State(app): State<App>, Path(key): Path<String>) -> Output {
    let mut pending = app.logins.0.lock().await;
    pending.retain(|_, a| a.created.elapsed() < TTL);
    let a = pending.get_mut(&key).ok_or_else(invalid)?;
    Ok(Json(
        json!({"status":a.status,"welcome":std::mem::take(&mut a.welcome)}),
    ))
}
#[derive(Deserialize)]
pub(super) struct Callback {
    code: Option<String>,
    state: String,
    client_id: Option<String>,
    error: Option<String>,
}
pub(super) async fn callback(
    State(app): State<App>,
    headers: HeaderMap,
    OriginalUri(uri): OriginalUri,
    Query(q): Query<Callback>,
) -> Result<Response, Error> {
    let name = cookie_name(&q.state);
    let flow = {
        let mut pending = app.logins.0.lock().await;
        let a = pending
            .values_mut()
            .find(|a| a.state == q.state && a.ticket.is_empty() && a.created.elapsed() < TTL)
            .ok_or_else(invalid)?;
        let f = a.flow.as_ref().ok_or_else(invalid)?;
        let cookie = headers
            .get(header::COOKIE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if f.path != uri.path()
            || !correct_origin(&headers, f)
            || !cookie
                .split(';')
                .any(|kv| kv.trim().split_once('=') == Some((&name, &f.cookie)))
        {
            return Err(invalid());
        }
        a.flow.take().ok_or_else(invalid)?
    };
    let outcome = finish(&app, &flow, &q).await;
    let (status, first) = match outcome {
        Ok(first) => ("connected", first),
        Err(_) => ("failed", false),
    };
    let mut pending = app.logins.0.lock().await;
    if let Some(a) = pending.values_mut().find(|a| a.state == q.state) {
        a.status = status;
        a.welcome = first;
    }
    let clear = format!("{name}=; HttpOnly; SameSite=Lax; Path=/auth/; Max-Age=0");
    Ok((
        [(header::SET_COOKIE, clear)],
        Redirect::to(&format!("/auth/complete/{status}")),
    )
        .into_response())
}
pub(super) async fn complete(Path(status): Path<String>) -> &'static str {
    if status == "connected" {
        "Connected. Return to ForgeGlimpse.\nПодключение готово. Вернитесь в ForgeGlimpse."
    } else {
        "Sign-in cancelled or failed. Return to ForgeGlimpse to retry.\nВход отменён или не удался. Повторите попытку в ForgeGlimpse."
    }
}

async fn finish(app: &App, flow: &Flow, q: &Callback) -> Result<bool> {
    ensure!(q.error.is_none(), "sign-in declined");
    let code = q
        .code
        .as_deref()
        .filter(|s| !s.is_empty() && s.len() <= 8192)
        .context("no code")?;
    let chat = flow.provider == "chatgpt";
    let credential = if chat {
        let redirect = format!("{}{}", flow.origin, flow.path);
        siwc::exchange(
            &redirect,
            code,
            &flow.verifier,
            &flow.nonce,
            q.client_id.as_deref(),
            flow.previous.as_ref(),
        )
        .await?
    } else {
        router_key(code, &flow.verifier).await?
    };
    let mut conn = Connection {
        labels: Default::default(),
        credential,
        endpoint: String::new(),
        models: vec![],
    };
    // The grant is usable even if the model catalog is temporarily offline.
    // Persist it to allow retrying the catalog or revoking this exact session.
    match tasks::catalog(&app.c.llm, &flow.provider, &mut conn).await {
        Ok(models) => conn.models = models,
        Err(_) => tracing::warn!("Connected but unable to list models; refresh the catalog"),
    }
    let (tx, mut data) = vault::locked(&app.db).await?;
    ensure!(
        !data.connections.contains_key(&flow.provider),
        "already connected"
    );
    let welcome = chat && !data.welcomed;
    if chat {
        ensure!(data.registration == flow.previous, "registration changed");
        data.registration = None;
        data.welcomed = true;
    }
    data.connections.insert(flow.provider.clone(), conn);
    vault::save(tx, &data).await?;
    Ok(welcome)
}
async fn router_key(code: &str, verifier: &str) -> Result<Value> {
    let client = reqwest::Client::builder()
        .https_only(true)
        .no_proxy()
        .retry(reqwest::retry::never())
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(25))
        .build()?;
    let mut resp = client
        .post("https://openrouter.ai/api/v1/auth/keys")
        .json(&json!({"code":code,"code_verifier":verifier,"code_challenge_method":"S256"}))
        .send()
        .await?;
    ensure!(resp.status().is_success(), "exchange failed");
    let mut bytes = Vec::new();
    while let Some(b) = resp.chunk().await? {
        ensure!(bytes.len() + b.len() <= 65536, "key response too large");
        bytes.extend_from_slice(&b)
    }
    let data: Value = serde_json::from_slice(&bytes)?;
    let key = data["key"]
        .as_str()
        .filter(|k| !k.is_empty() && k.len() <= 1024 && k.bytes().all(|b| b.is_ascii_graphic()))
        .context("missing key")?;
    Ok(json!(key))
}
