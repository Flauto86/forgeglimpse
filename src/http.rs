use anyhow::{Context, Result, bail, ensure};
use reqwest::{Client, Url, header::HeaderMap};
use serde_json::Value;
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::{
    sync::Mutex,
    time::{Instant, sleep, sleep_until},
};

const MAX: usize = 4 * 1024 * 1024;
type Cache = HashMap<String, (Instant, String, HeaderMap)>;
struct HostSlot {
    next: Instant,
    blocked_until: Instant,
}
#[derive(Clone)]
pub struct Http {
    client: Client,
    activity: Option<Arc<Mutex<GitHubQuota>>>,
    cache: Arc<Mutex<Cache>>,
    next: Arc<Mutex<HashMap<String, HostSlot>>>,
}
/// Per-sample budget for the low priority GitHub collector. The normal
/// scanner can still use its reserved core requests.
#[derive(Clone, Copy, Default)]
pub(crate) struct GitHubQuota {
    pub remaining: Option<i64>,
    pub reset: Option<i64>,
    pub retry_at: i64,
    pub status: u16,
}

impl GitHubQuota {
    pub fn observe(&mut self, code: u16, h: &HeaderMap, now: i64) {
        self.status = code;
        let header = |name: &str| h.get(name).and_then(|s| s.to_str().ok());
        let number = |name| header(name).and_then(|s| s.parse::<i64>().ok());
        self.remaining = number("x-ratelimit-remaining").or(self.remaining);
        self.reset = number("x-ratelimit-reset").or(self.reset);
        let retry = header("retry-after").and_then(|s| {
            s.parse::<i64>()
                .ok()
                .map(|secs| now.saturating_add(secs))
                .or_else(|| {
                    chrono::DateTime::parse_from_rfc2822(s)
                        .ok()
                        .map(|dt| dt.timestamp())
                })
        });
        if self.remaining.is_some_and(|r| r <= 20) {
            self.retry_at = self.reset.unwrap_or(now + 3600).max(now + 60);
        }
        if let Some(t) = retry {
            self.retry_at = self.retry_at.max(t.max(now + 1));
        } else if matches!(code, 403 | 429) {
            self.retry_at = self.retry_at.max(now + 300);
        }
        self.retry_at = self.retry_at.min(now + 86400);
    }
}
impl Http {
    pub(crate) fn for_activity(quota: Arc<Mutex<GitHubQuota>>) -> Result<Self> {
        Ok(Self {
            activity: Some(quota),
            ..Self::new()?
        })
    }

    pub fn new() -> Result<Self> {
        let client = Client::builder()
            .user_agent("ForgeGlimpse/0.1 (public open source discovery)")
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(25))
            .connect_timeout(Duration::from_secs(7))
            .build()?;
        Ok(Self {
            client,
            activity: None,
            cache: Default::default(),
            next: Default::default(),
        })
    }
    async fn fetch(&self, raw: &str, body: Option<&Value>) -> Result<(String, HeaderMap)> {
        let url = Url::parse(raw)?;
        let host = url.host_str().context("missing host")?;
        ensure!(
            url.scheme() == "https" || cfg!(test) && host == "127.0.0.1",
            "HTTPS required"
        );
        ensure!(
            url.username().is_empty() && url.password().is_none(),
            "credentials in URL"
        );
        if body.is_none()
            && let Some((at, t, h)) = self.cache.lock().await.get(raw)
            && at.elapsed() < Duration::from_secs(120)
        {
            return Ok((t.clone(), h.clone()));
        }
        let search = host == "api.github.com" && url.path().starts_with("/search/");
        let key = if search { "github-search" } else { host };
        let token = match host {
            "api.github.com" => std::env::var("GITHUB_TOKEN").ok(),
            "oauth.reddit.com" => std::env::var("REDDIT_TOKEN").ok(),
            _ => None,
        }
        .filter(|t| !t.is_empty());
        let delay = if search {
            if token.is_some() { 2100 } else { 6100 }
        } else if host == "crates.io" {
            1100
        } else {
            200
        };
        for n in 0..3 {
            if let Some(q) = &self.activity {
                ensure!(
                    n == 0 && q.lock().await.retry_at == 0,
                    "activity budget paused"
                );
            }
            let at = {
                let mut next = self.next.lock().await;
                let now = Instant::now();
                let slot = next.entry(key.into()).or_insert(HostSlot {
                    next: now,
                    blocked_until: now,
                });
                let at = slot.next.max(now);
                ensure!(
                    at <= Instant::now() + Duration::from_secs(15),
                    "{host} temporarily rate limited"
                );
                slot.next = at + Duration::from_millis(delay);
                at
            };
            sleep_until(at).await;
            // Another request may have received a cooldown after we took a slot.
            ensure!(
                self.next.lock().await[key].blocked_until <= Instant::now(),
                "{host} temporarily rate limited"
            );
            let mut req = if let Some(b) = body {
                self.client.post(url.clone()).json(b)
            } else {
                self.client.get(url.clone())
            };
            if let Some(t) = &token {
                req = req.bearer_auth(t)
            }
            match req.send().await {
                Ok(mut res) => {
                    let status = res.status();
                    let h = res.headers().clone();
                    if let Some(q) = &self.activity {
                        q.lock()
                            .await
                            .observe(status.as_u16(), &h, chrono::Utc::now().timestamp());
                    }
                    let exhausted = h.get("x-ratelimit-remaining").is_some_and(|x| x == "0");
                    let throttled = status.as_u16() == 429;
                    let now = chrono::Utc::now().timestamp();
                    let wait = h.get("retry-after").and_then(|s| {
                        let value = s.to_str().ok()?;
                        value.parse::<u64>().ok().or_else(|| {
                            let date = chrono::DateTime::parse_from_rfc2822(value).ok()?;
                            u64::try_from(date.timestamp().saturating_sub(now)).ok()
                        })
                    });
                    if throttled || exhausted || wait.is_some() {
                        let reset = h
                            .get("x-ratelimit-reset")
                            .and_then(|v| v.to_str().ok()?.parse::<i64>().ok())
                            .and_then(|t| u64::try_from(t.saturating_sub(now)).ok());
                        let seconds = wait
                            .into_iter()
                            .chain(reset.filter(|_| throttled || exhausted))
                            .max()
                            .filter(|&n| n > 0 || !throttled)
                            .unwrap_or(if throttled { 300 } else { 60 });
                        let until = Instant::now() + Duration::from_secs(seconds.min(86400));
                        if let Some(slot) = self.next.lock().await.get_mut(key) {
                            slot.next = slot.next.max(until);
                            slot.blocked_until = slot.blocked_until.max(until);
                        }
                    }
                    if status.is_success() {
                        ensure!(
                            res.content_length().unwrap_or(0) <= MAX as u64,
                            "response limit"
                        );
                        let mut bytes = vec![];
                        while let Some(b) = res.chunk().await.map_err(|e| e.without_url())? {
                            ensure!(bytes.len() + b.len() <= MAX, "response limit");
                            bytes.extend_from_slice(&b)
                        }
                        let text = String::from_utf8(bytes)
                            .map_err(|_| anyhow::anyhow!("non-UTF8 response"))?;
                        if body.is_none() && text.len() < 512 * 1024 {
                            let mut c = self.cache.lock().await;
                            if c.len() >= 64 {
                                c.clear()
                            }
                            c.insert(raw.into(), (Instant::now(), text.clone(), h.clone()));
                        }
                        return Ok((text, h));
                    }
                    if self.activity.is_some() || n == 2 || exhausted || !status.is_server_error() {
                        bail!("{host} HTTP {status}")
                    }
                }
                Err(e) if n == 2 || self.activity.is_some() => return Err(e.without_url().into()),
                Err(_) => {}
            }
            sleep(Duration::from_millis(350 << n)).await;
        }
        bail!("retry limit")
    }
    pub async fn text(&self, url: &str) -> Result<String> {
        Ok(self.fetch(url, None).await?.0)
    }
    pub async fn json_headers(&self, url: &str) -> Result<(Value, HeaderMap)> {
        let (t, h) = self.fetch(url, None).await?;
        Ok((serde_json::from_str(&t)?, h))
    }
    pub async fn json(&self, url: &str) -> Result<Value> {
        Ok(self.json_headers(url).await?.0)
    }
    pub async fn post(&self, url: &str, body: &Value) -> Result<Value> {
        Ok(serde_json::from_str(&self.fetch(url, Some(body)).await?.0)?)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};
    #[tokio::test]
    async fn throttled_host_does_not_receive_immediate_retries() -> Result<()> {
        for header in [None, Some("Wed, 31 Dec 2098 12:00:00 GMT"), Some("120")] {
            let m = MockServer::start().await;
            let mut response = ResponseTemplate::new(429);
            if let Some(value) = header {
                response = response.insert_header("retry-after", value);
            }
            Mock::given(method("GET"))
                .respond_with(response)
                .mount(&m)
                .await;
            let client = Http::new()?;
            let error = client.text(&m.uri()).await.unwrap_err();
            assert!(error.to_string().contains("HTTP 429"));
            let other = format!("{}/other", m.uri());
            assert!(client.clone().text(&other).await.is_err());
            assert_eq!(m.received_requests().await.unwrap().len(), 1, "{header:?}");
            let remaining = client.next.lock().await["127.0.0.1"]
                .blocked_until
                .saturating_duration_since(Instant::now())
                .as_secs();
            let expected = match header {
                None => 300,
                Some("120") => 120,
                _ => 86400,
            };
            assert!((expected - 5..=expected).contains(&remaining));
        }
        Ok(())
    }

    #[tokio::test]
    async fn retry_cache() -> Result<()> {
        let m = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(503))
            .up_to_n_times(1)
            .expect(1)
            .mount(&m)
            .await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_string("42"))
            .expect(1)
            .mount(&m)
            .await;
        let client = Http::new()?;
        for _ in 0..2 {
            assert_eq!(client.json(&m.uri()).await?, 42)
        }
        Ok(())
    }
}
