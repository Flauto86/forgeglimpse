//! Sign in with ChatGPT for locally hosted OSS clients.
//! https://developers.openai.com/siwc/token-sharing-open-source/sign-in
//! The caller owns state, PKCE, the stable host ID and serialized credential storage.
use anyhow::{Context, Result, bail, ensure};
use chrono::Utc;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header, jwk::JwkSet};
use reqwest::{Client, Response, Url};
use serde_json::{Value, json};
use std::time::Duration;

mod response;
pub use response::{generate, models};
#[cfg(test)]
mod tests;

const ISSUER: &str = "https://auth.openai.com";
const RESOURCE: &str = "https://api.openai.com/v1";
const REGISTER: &str = "dynamic_agent_client";
const SCOPE: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
const TOKEN: &str = "https://auth.openai.com/api/accounts/oauth/token";
const DISCOVERY: &str = "https://auth.openai.com/.well-known/openid-configuration";

fn status_code(status: reqwest::StatusCode) -> Result<()> {
    match status.as_u16() {
        200 => Ok(()),
        401 => bail!("unauthorized"),
        429 => bail!("rate_limit"),
        _ => bail!("ChatGPT request rejected"),
    }
}

fn client() -> Result<Client> {
    Ok(Client::builder()
        .https_only(true)
        .no_proxy()
        .retry(reqwest::retry::never())
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(25))
        .build()?)
}

fn field<'a>(obj: &'a Value, key: &str) -> Result<&'a str> {
    obj[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("ChatGPT field missing")
}

fn callback(redirect: &str) -> Result<()> {
    let uri = Url::parse(redirect)?;
    ensure!(
        uri.scheme() == "http"
            && uri.host_str() == Some("127.0.0.1")
            && uri.port_or_known_default().is_some_and(|p| p > 0)
            && uri.username().is_empty()
            && uri.password().is_none()
            && uri.fragment().is_none()
            && uri.query().is_none(),
        "Invalid ChatGPT loopback redirect"
    );
    Ok(())
}

pub fn authorize(
    redirect: &str,
    state: &str,
    nonce: &str,
    challenge: &str,
    host_id: &str,
    previous: Option<&Value>,
) -> Result<String> {
    callback(redirect)?;
    ensure!(
        !state.is_empty() && !nonce.is_empty() && !challenge.is_empty() && !host_id.is_empty(),
        "Missing sign-in parameters"
    );
    let mut url = Url::parse("https://auth.openai.com/api/accounts/authorize")?;
    url.query_pairs_mut().extend_pairs([
        ("response_type", "code"),
        ("redirect_uri", redirect),
        ("scope", SCOPE),
        ("resource", RESOURCE),
        ("state", state),
        ("nonce", nonce),
        ("code_challenge_method", "S256"),
        ("code_challenge", challenge),
        ("ext_agent_host_id", host_id),
    ]);
    if let Some(p) = previous {
        url.query_pairs_mut()
            .append_pair("client_id", registration(None, Some(p))?);
        if let Ok(token) = field(p, "id_token") {
            url.query_pairs_mut().append_pair("id_token_hint", token);
        }
    } else {
        url.query_pairs_mut()
            .append_pair("client_id", REGISTER)
            .append_pair("agent_name_hint", "ForgeGlimpse");
    }
    Ok(url.into())
}

fn registration<'a>(issued: Option<&'a str>, previous: Option<&'a Value>) -> Result<&'a str> {
    let id = if let Some(p) = previous {
        let saved = field(p, "client_id")?;
        ensure!(
            issued.is_none_or(|x| x == saved),
            "ChatGPT registration changed"
        );
        saved
    } else {
        issued.context("Missing ChatGPT registration")?
    };
    ensure!(
        id != REGISTER && (1..=512).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_graphic()),
        "Invalid ChatGPT registration"
    );
    Ok(id)
}

async fn bounded(mut reply: Response, limit: usize) -> Result<Value> {
    let mut bytes = Vec::new();
    while let Some(piece) = reply.chunk().await? {
        ensure!(
            bytes.len() + piece.len() <= limit,
            "ChatGPT response too large"
        );
        bytes.extend_from_slice(&piece)
    }
    serde_json::from_slice(&bytes).context("Invalid ChatGPT response")
}
async fn get_json(http: &Client, url: &str) -> Result<Value> {
    bounded(http.get(url).send().await?.error_for_status()?, 512 * 1024).await
}

async fn discover(http: &Client, key: &str) -> Result<String> {
    let config = get_json(http, DISCOVERY).await?;
    ensure!(config["issuer"] == ISSUER, "Unexpected OpenID issuer");
    let endpoint = field(&config, key)?;
    ensure!(
        endpoint.starts_with("https://auth.openai.com/"),
        "Unexpected OpenID endpoint"
    );
    Ok(endpoint.to_owned())
}

fn identity(id_token: &str, client_id: &str, nonce: &str, keys: &JwkSet) -> Result<Value> {
    ensure!(!nonce.is_empty(), "Missing nonce");
    let header = decode_header(id_token)?;
    ensure!(
        header.alg == Algorithm::RS256,
        "Unexpected ID token algorithm"
    );
    let key = keys
        .find(&header.kid.context("Missing signing key ID")?)
        .context("Unknown signing key")?;
    let mut policy = Validation::new(Algorithm::RS256);
    policy.set_issuer(&[ISSUER]);
    policy.set_audience(&[client_id]);
    policy.set_required_spec_claims(&["iss", "aud", "sub", "exp"]);
    policy.leeway = 0;
    policy.validate_nbf = true;
    let claims = decode::<Value>(id_token, &DecodingKey::from_jwk(key)?, &policy)?.claims;
    ensure!(
        claims["nonce"] == nonce
            && claims["exp"]
                .as_i64()
                .is_some_and(|exp| exp > Utc::now().timestamp()),
        "Invalid or expired ID token"
    );
    if claims.get("azp").is_some() || claims["aud"].as_array().is_some_and(|a| a.len() > 1) {
        ensure!(claims["azp"] == client_id, "Unexpected authorized party");
    }
    Ok(claims)
}

fn check_scope(scope: &str) -> Result<()> {
    ensure!(
        ["chatgpt.tokens.use.direct", "resource.invoke"]
            .iter()
            .all(|required| scope.split_ascii_whitespace().any(|s| s == *required)),
        "ChatGPT plan use not authorized"
    );
    Ok(())
}
fn replace_tokens(mut session: Value, tokens: &Value) -> Result<Value> {
    let scope = tokens
        .get("scope")
        .or_else(|| session.get("scope"))
        .and_then(Value::as_str)
        .context("Missing permission")?;
    check_scope(scope)?;
    let ttl = tokens["expires_in"]
        .as_i64()
        .filter(|s| (1..=86400).contains(s))
        .context("Invalid token lifetime")?;
    ensure!(
        field(tokens, "token_type")?.eq_ignore_ascii_case("bearer"),
        "Invalid token type"
    );
    session["scope"] = json!(scope);
    session["access_token"] = json!(field(tokens, "access_token")?);
    session["refresh_token"] = json!(field(tokens, "refresh_token")?);
    session["expires_at"] = json!(Utc::now().timestamp() + ttl);
    session["earliest_refresh_at"] = tokens["earliest_refresh_at"].clone();
    Ok(session)
}

pub async fn exchange(
    redirect: &str,
    code: &str,
    verifier: &str,
    nonce: &str,
    issued_id: Option<&str>,
    previous: Option<&Value>,
) -> Result<Value> {
    callback(redirect)?;
    ensure!(
        !code.is_empty() && !nonce.is_empty() && (43..=128).contains(&verifier.len()),
        "Invalid pending login"
    );
    let id = registration(issued_id, previous)?;
    let http = client()?;
    let response = http
        .post(TOKEN)
        .form(&[
            ("grant_type", "authorization_code"),
            ("client_id", id),
            ("code", code),
            ("code_verifier", verifier),
            ("redirect_uri", redirect),
            ("resource", RESOURCE),
        ])
        .send()
        .await?;
    status_code(response.status())?;
    let tokens = bounded(response, 128 * 1024).await?;
    let id_token = field(&tokens, "id_token")?;
    let jwks_url = discover(&http, "jwks_uri").await?;
    let keys = serde_json::from_value(get_json(&http, &jwks_url).await?)?;
    let claims = identity(id_token, id, nonce, &keys)?;
    let sub = field(&claims, "sub")?;
    if let Some(p) = previous {
        ensure!(field(p, "sub")? == sub, "ChatGPT account changed")
    }
    replace_tokens(
        json!({"client_id":id,"sub":sub,"email":claims["email"].as_str(),"id_token":id_token}),
        &tokens,
    )
}

/// Preserve registration for a subsequent authorization. No bearer credentials survive.
pub fn signed_out(session: &Value) -> Value {
    json!({"client_id":session["client_id"],"sub":session["sub"],"email":session["email"]})
}

fn terminal_error(error: &Value) -> bool {
    let code = error["error"]
        .as_str()
        .or_else(|| error["error"]["code"].as_str());
    matches!(
        code,
        Some(
            "invalid_grant"
                | "invalid_refresh_token"
                | "token_expired"
                | "refresh_token_expired"
                | "refresh_token_invalidated"
                | "refresh_token_reused"
        )
    )
}

/// Caller must exclusively lock the stored account until Some(new_session) is committed.
/// A terminal refresh error returns the registration with credentials cleared.
pub async fn refresh(session: &Value) -> Result<Option<Value>> {
    let now = Utc::now().timestamp();
    if session["expires_at"]
        .as_i64()
        .is_some_and(|exp| exp > now + 90)
        || session["earliest_refresh_at"]
            .as_i64()
            .is_some_and(|time| time > now)
    {
        return Ok(None);
    }
    let reply = client()?
        .post(TOKEN)
        .form(&[
            ("grant_type", "refresh_token"),
            ("client_id", field(session, "client_id")?),
            ("refresh_token", field(session, "refresh_token")?),
            ("resource", RESOURCE),
        ])
        .send()
        .await?;
    let status = reply.status();
    if status == 429 {
        bail!("rate_limit")
    }
    let tokens = bounded(reply, 128 * 1024).await;
    if status == 401 && tokens.is_err() {
        bail!("unauthorized")
    }
    let tokens = tokens?;
    if status.is_client_error() && terminal_error(&tokens) {
        return Ok(Some(signed_out(session)));
    }
    status_code(status)?;
    // Only use the ID token verified during sign-in as a hint. The access and
    // rotating refresh tokens are replaced together. A revoked grant disables use.
    if tokens["scope"]
        .as_str()
        .is_some_and(|s| check_scope(s).is_err())
    {
        return Ok(Some(signed_out(session)));
    }
    Ok(Some(replace_tokens(session.clone(), &tokens)?))
}

pub async fn revoke(session: &Value) -> Result<()> {
    let Ok(token) = field(session, "refresh_token") else {
        return Ok(());
    };
    let http = client()?;
    let endpoint = discover(&http, "revocation_endpoint").await?;
    for attempt in 0..3 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(250 << attempt)).await
        }
        if let Ok(reply) = http
            .post(&endpoint)
            .form(&[
                ("token", token),
                ("token_type_hint", "refresh_token"),
                ("client_id", field(session, "client_id")?),
            ])
            .send()
            .await
        {
            if reply.status() == 200 {
                return Ok(());
            }
            if !reply.status().is_server_error() {
                break;
            }
        }
    }
    bail!("ChatGPT revocation unconfirmed")
}
