use super::{Job, Outcome};
use crate::sources::{
    github,
    other::{npm, valid_part, valid_path},
};
use chrono::{DateTime, Utc};
use reqwest::{Client, Response, header::HeaderMap};
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

const NAMES: [&str; 4] = ["README.md", "README.rst", "README", "README.txt"];
const MAX: usize = 4 * 1024 * 1024;

// Never follow repository-supplied links or forward credentials.
fn endpoint(j: &Job) -> Option<String> {
    let path = j
        .canonical
        .strip_prefix("https://")?
        .strip_prefix(&j.site)?
        .strip_prefix('/')?;
    let file = NAMES.get(j.variant as usize)?;
    let pair = valid_path(path) && path.split('/').count() == 2;
    Some(match j.site.as_str() {
        "github.com" if pair => format!("https://raw.githubusercontent.com/{path}/HEAD/{file}"),
        "gitlab.com" if valid_path(path) && path.contains('/') => format!(
            "https://gitlab.com/api/v4/projects/{}/repository/files/{file}/raw?ref=HEAD",
            path.replace('/', "%2F")
        ),
        "codeberg.org" if pair => format!("https://codeberg.org/api/v1/repos/{path}/raw/{file}"),
        "huggingface.co" if valid_path(path) => {
            format!("https://huggingface.co/{path}/raw/main/README.md")
        }
        "www.npmjs.com" => {
            let name = path.strip_prefix("package/")?;
            if !npm::valid_name(name) {
                return None;
            }
            format!("https://registry.npmjs.org/{}", name.replace('/', "%2f"))
        }
        "pypi.org" => {
            let name = path.strip_prefix("project/")?;
            if !valid_part(name) {
                return None;
            }
            format!("https://pypi.org/pypi/{name}/json")
        }
        "crates.io" => {
            let name = path.strip_prefix("crates/")?;
            let version = j.release.as_deref()?;
            if !valid_part(name) || !valid_part(&version.replace('+', "-")) {
                return None;
            }
            format!("https://static.crates.io/readmes/{name}/{name}-{version}.html")
        }
        "hub.docker.com" if valid_path(path) => {
            let repo = if let Some(name) = path.strip_prefix("_/") {
                format!("library/{name}")
            } else {
                path.strip_prefix("r/")?.to_owned()
            };
            format!("https://hub.docker.com/v2/repositories/{repo}/")
        }
        _ => return None,
    })
}

fn header<'a>(h: &'a HeaderMap, key: &str) -> Option<&'a str> {
    h.get(key)?
        .to_str()
        .ok()
        .filter(|s| !s.is_empty() && s.len() <= 512)
}

// Hugging Face weakens the same object tag on gzip GET but not on HEAD.
fn tag_value(tag: &str) -> &str {
    tag.strip_prefix("W/").unwrap_or(tag)
}

pub(super) fn cooldown(h: &HeaderMap, code: u16, now: i64) -> i64 {
    let mut wait = header(h, "retry-after")
        .and_then(|v| {
            v.parse::<i64>().ok().or_else(|| {
                DateTime::parse_from_rfc2822(v)
                    .ok()
                    .map(|t| t.timestamp() - now)
            })
        })
        .unwrap_or(0);
    for prefix in ["x-ratelimit-", "ratelimit-"] {
        let num = |field: &str| {
            header(h, &format!("{prefix}{field}")).and_then(|s| s.parse::<i64>().ok())
        };
        if num("remaining").is_some_and(|left| left <= 5) || code == 429 {
            let reset = num("reset").map(|t| {
                if t > 1_000_000_000 {
                    t.saturating_sub(now)
                } else {
                    t
                }
            });
            wait = wait.max(reset.unwrap_or(0));
            if wait <= 0 && num("remaining").is_some() {
                wait = 60;
            }
        }
    }
    if let Some(rate) = header(h, "ratelimit") {
        let field = |key: &str| {
            rate.split(';')
                .find_map(|s| s.trim().strip_prefix(key)?.parse::<i64>().ok())
        };
        if field("r=").is_some_and(|r| r <= 5) || code == 429 {
            wait = wait.max(field("t=").unwrap_or(60));
        }
    }
    if code == 429 && wait <= 0 {
        wait = 300;
    }
    if code == 403 && wait <= 0 {
        wait = 60;
    }
    wait.clamp(0, 31536000)
}

fn parse(site: &str, bytes: &[u8]) -> Option<String> {
    let field = match site {
        "www.npmjs.com" => "/readme",
        "pypi.org" => "/info/description",
        "hub.docker.com" => "/full_description",
        _ => return std::str::from_utf8(bytes).ok().map(str::to_owned),
    };
    let doc: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    Some(
        doc.pointer(field)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned(),
    )
}

async fn content(
    mut r: Response,
    j: &Job,
    url: &str,
    out: &mut Outcome,
) -> Result<(), reqwest::Error> {
    let mut bytes = Vec::new();
    while let Some(chunk) = r.chunk().await? {
        if bytes.len() + chunk.len() > MAX {
            out.state = "oversize";
            return Ok(());
        }
        bytes.extend_from_slice(&chunk);
    }
    let Some(text) = parse(&j.site, &bytes) else {
        out.state = "invalid";
        return Ok(());
    };
    if text.trim().is_empty() || text.starts_with("ERROR: No README data found") {
        out.state = "empty";
        return Ok(());
    }
    if text.len() > 512 * 1024 {
        out.state = "oversize";
        return Ok(());
    }
    // Registry-rendered HTML is reduced to text; retain the existing secret filter.
    static TAGS: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"<[^>]{1,2048}>").unwrap());
    let clean = if j.site == "crates.io" {
        github::clean(&TAGS.replace_all(&text, " "), 3500)
    } else {
        github::clean(&text, 3500)
    };
    if clean == "[скрыто из-за возможных секретов]" {
        out.state = "redacted";
        return Ok(());
    }
    if clean.trim().is_empty() {
        out.state = "empty";
        return Ok(());
    }
    out.state = "ready";
    out.url = Some(url.to_owned());
    out.etag = header(r.headers(), "etag").map(str::to_owned);
    out.modified = header(r.headers(), "last-modified").map(str::to_owned);
    out.blob = header(r.headers(), "x-gitlab-blob-id").map(str::to_owned);
    out.digest = Some(format!("{:x}", Sha256::digest(text.as_bytes())));
    // Only the public text field, never a registry response or authentication data.
    out.full = Some(
        text.chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\t' | '\r'))
            .collect(),
    );
    out.excerpt = Some(clean);
    Ok(())
}

pub(super) async fn request(
    client: &Client,
    j: &Job,
    url: &str,
) -> Result<Outcome, reqwest::Error> {
    let cached = !j.expanding
        && j.validator_url.as_deref() == Some(url)
        && j.excerpt.is_some()
        && j.digest.is_some();
    if cached
        && ((j.site == "gitlab.com" && j.blob.is_some())
            || (j.site == "huggingface.co" && j.etag.is_some()))
    {
        let r = client
            .head(url.replace("/raw?ref=HEAD", "?ref=HEAD"))
            .send()
            .await?;
        let code = r.status().as_u16();
        let wait = cooldown(r.headers(), code, Utc::now().timestamp());
        let same = match j.site.as_str() {
            "gitlab.com" => header(r.headers(), "x-gitlab-blob-id") == j.blob.as_deref(),
            _ => header(r.headers(), "etag").map(tag_value) == j.etag.as_deref().map(tag_value),
        };
        if r.status().is_success() && same {
            return Ok(Outcome {
                http: Some(code.into()),
                wait,
                ..Outcome::status("unchanged")
            });
        }
        if !r.status().is_success() || wait > 0 {
            let state = match code {
                429 => "limited",
                403 => "unavailable",
                404 => "missing",
                _ => "error",
            };
            return Ok(Outcome {
                http: Some(code.into()),
                wait,
                ..Outcome::status(state)
            });
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
    let get = |target: &str| {
        let mut req = client.get(target);
        if cached {
            if let Some(tag) = &j.etag {
                req = req.header("if-none-match", tag);
            } else if let Some(date) = &j.modified {
                req = req.header("if-modified-since", date);
            }
        }
        req
    };
    let mut r = get(url).send().await?;
    // Codeberg returns a relative URL for renamed repositories. Follow one
    // rename only, using the same fixed origin and the exact same filename.
    if r.status().as_u16() == 301
        && j.site == "codeberg.org"
        && cooldown(r.headers(), 301, Utc::now().timestamp()) == 0
        && let Some(location) = header(r.headers(), "location")
        && let Some(path) = location.strip_prefix("/api/v1/repos/")
        && let Some((repo, file)) = path.split_once("/raw/")
        && valid_path(repo)
        && repo.split('/').count() == 2
        && Some(file) == url.rsplit('/').next()
    {
        tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
        r = get(&format!("https://codeberg.org{location}"))
            .send()
            .await?;
    }
    let code = r.status().as_u16();
    let wait = cooldown(r.headers(), code, Utc::now().timestamp());
    let mut out = Outcome {
        http: Some(code.into()),
        wait,
        ..Outcome::status("error")
    };
    match code {
        200 if j.site != "crates.io"
            && header(r.headers(), "content-type").is_some_and(|t| t.starts_with("text/html")) =>
        {
            out.state = "invalid"
        }
        200 => {
            if content(r, j, url, &mut out).await.is_err() {
                out.state = "error";
            }
        }
        304 if cached => out.state = "unchanged",
        404 if matches!(
            j.site.as_str(),
            "github.com" | "gitlab.com" | "codeberg.org"
        ) && (j.variant as usize) + 1 < NAMES.len() =>
        {
            out.state = "alternate"
        }
        404 | 410 => out.state = "missing",
        429 => out.state = "limited",
        403 if header(r.headers(), "retry-after").is_some()
            || header(r.headers(), "ratelimit-remaining") == Some("0")
            || header(r.headers(), "x-ratelimit-remaining") == Some("0") =>
        {
            out.state = "limited"
        }
        408 | 500..=599 => {}
        _ => out.state = "unavailable",
    }
    Ok(out)
}

pub(super) async fn document(client: &Client, j: &Job) -> Outcome {
    let Some(url) = endpoint(j) else {
        return Outcome::status("unsupported");
    };
    request(client, j, &url)
        .await
        .unwrap_or_else(|_| Outcome::status("error"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn respects_all_reported_deadlines() {
        let mut h = HeaderMap::new();
        h.insert("retry-after", "120".parse().unwrap());
        h.insert("x-ratelimit-remaining", "0".parse().unwrap());
        h.insert("x-ratelimit-reset", "1700000300".parse().unwrap());
        assert_eq!(cooldown(&h, 429, 1700000000), 300);
        let mut h = HeaderMap::new();
        h.insert("ratelimit", "resolvers;r=2;t=150".parse().unwrap());
        assert_eq!(cooldown(&h, 200, 1700000000), 150);
        assert_eq!(tag_value("W/\"abc\""), tag_value("\"abc\""));
    }
}
