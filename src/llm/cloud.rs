//! Interactive profile drafts only. Credentials live for one request.
use super::{draft_payload, parse_profile};
use crate::config::Profile;
use anyhow::{Result, ensure};
use reqwest::{
    Client, RequestBuilder,
    header::{AUTHORIZATION, HeaderValue},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    OpenAI,
    OpenRouter,
}

impl Provider {
    fn base(self) -> &'static str {
        match self {
            Self::OpenAI => "https://api.openai.com/v1",
            Self::OpenRouter => "https://openrouter.ai/api/v1",
        }
    }
    fn candidate(self, model: &Value, id: &str) -> bool {
        if id.is_empty() || id.len() > 200 || !id.is_ascii() {
            return false;
        }
        match self {
            Self::OpenAI => {
                ["gpt-4o", "gpt-4.1", "gpt-5", "gpt-6", "o3", "o4"]
                    .iter()
                    .any(|s| id.starts_with(s))
                    && ![
                        "audio",
                        "realtime",
                        "transcribe",
                        "search",
                        "tts",
                        "codex",
                        "image",
                        "deep-research",
                        "-pro",
                        "computer-use",
                    ]
                    .iter()
                    .any(|s| id.contains(s))
            }
            Self::OpenRouter => model["supported_parameters"]
                .as_array()
                .is_some_and(|p| p.iter().any(|v| v == "structured_outputs")),
        }
    }
}

pub struct Cloud {
    provider: Provider,
    base: String,
    authorization: HeaderValue,
    client: Client,
}

impl Cloud {
    pub fn new(provider: Provider, key: &str) -> Result<Self> {
        ensure!(
            !key.is_empty() && key.len() <= 1024 && key.bytes().all(|b| b.is_ascii_graphic()),
            "invalid key"
        );
        let mut authorization = HeaderValue::from_str(&format!("Bearer {key}"))?;
        authorization.set_sensitive(true);
        let client = Client::builder()
            .no_proxy()
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(100))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self {
            provider,
            base: provider.base().to_string(),
            authorization,
            client,
        })
    }
    async fn send(&self, request: RequestBuilder, limit: usize) -> Result<Value> {
        let mut reply = request
            .header(AUTHORIZATION, self.authorization.clone())
            .send()
            .await?;
        ensure!(reply.status().is_success(), "provider rejected request");
        let mut buf = Vec::new();
        while let Some(chunk) = reply.chunk().await? {
            ensure!(buf.len() + chunk.len() <= limit, "response too large");
            buf.extend_from_slice(&chunk);
        }
        Ok(serde_json::from_slice(&buf)?)
    }
    pub async fn models(&self) -> Result<Vec<String>> {
        if matches!(self.provider, Provider::OpenRouter) {
            let key = self
                .send(
                    self.client
                        .get(format!("{}/key", self.base))
                        .timeout(Duration::from_secs(10)),
                    65536,
                )
                .await?;
            ensure!(key["data"].is_object(), "could not verify key");
        }
        let reply = self
            .send(
                self.client
                    .get(format!("{}/models", self.base))
                    .timeout(Duration::from_secs(15)),
                8 * 1024 * 1024,
            )
            .await?;
        let mut models = Vec::new();
        for m in reply["data"].as_array().into_iter().flatten() {
            if let Some(id) = m["id"].as_str()
                && self.provider.candidate(m, id)
            {
                models.push(id.to_string())
            }
        }
        models.sort();
        models.dedup();
        Ok(models)
    }
    pub async fn draft(&self, model: &str, description: &str) -> Result<Profile> {
        let (messages, mut schema) = draft_payload(description);
        // Some providers only accept the portable subset. Validate list lengths locally.
        for prop in schema["properties"].as_object_mut().unwrap().values_mut() {
            prop.as_object_mut().unwrap().remove("maxItems");
        }
        let mut body = json!({"model":model,"messages":messages,"stream":false,
      "response_format":{"type":"json_schema","json_schema":{"name":"search_profile","strict":true,"schema":schema}}});
        match self.provider {
            Provider::OpenAI => body["max_completion_tokens"] = json!(2048),
            Provider::OpenRouter => {
                body["max_tokens"] = json!(2048);
                body["provider"] = json!({"require_parameters":true});
            }
        }
        let reply = self
            .send(
                self.client
                    .post(format!("{}/chat/completions", self.base))
                    .json(&body),
                256 * 1024,
            )
            .await?;
        let choice = &reply["choices"][0];
        ensure!(
            choice["finish_reason"] == "stop" && choice["message"]["refusal"].is_null(),
            "incomplete draft"
        );
        parse_profile(&choice["message"]["content"])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{body_partial_json, header, method, path},
    };
    #[tokio::test]
    async fn draft_providers() -> Result<()> {
        for provider in [Provider::OpenAI, Provider::OpenRouter] {
            let server = MockServer::start().await;
            let mut api = Cloud::new(provider, "synthetic")?;
            assert!(api.base.starts_with("https://"));
            api.base = server.uri();
            if matches!(provider, Provider::OpenRouter) {
                Mock::given(path("/key"))
                    .and(header("authorization", "Bearer synthetic"))
                    .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data":{}})))
                    .expect(1)
                    .mount(&server)
                    .await;
            }
            let models = json!({"data":[{"id":"gpt-4o-mini","supported_parameters":["structured_outputs"]},{"id":"gpt-4o-audio"},{"id":"embed"}]});
            Mock::given(path("/models"))
                .and(method("GET"))
                .and(header("authorization", "Bearer synthetic"))
                .respond_with(ResponseTemplate::new(200).set_body_json(models))
                .expect(1)
                .mount(&server)
                .await;
            assert_eq!(api.models().await?, ["gpt-4o-mini"]);
            let profile = json!({"id":"notation","title":"Notation","keywords":["sheet music"],"synonyms":[],"topics":[],"languages":[],"exclude":[]});
            let answer = json!({"choices":[{"finish_reason":"stop","message":{"content":profile.to_string()}}]});
            Mock::given(path("/chat/completions")).and(method("POST")).and(header("authorization","Bearer synthetic")).and(body_partial_json(json!({"stream":false,"model":"gpt-4o-mini","response_format":{"type":"json_schema"}}))).respond_with(ResponseTemplate::new(200).set_body_json(answer)).expect(1).mount(&server).await;
            let p = api.draft("gpt-4o-mini", "find notation editors").await?;
            assert_eq!(p.id, "notation");
            assert_eq!(p.sources, ["*"]);
            let reqs = server.received_requests().await.unwrap();
            let body: Value = serde_json::from_slice(&reqs.last().unwrap().body)?;
            assert_eq!(body["messages"][1]["content"], "find notation editors");
            assert!(!body.to_string().contains("synthetic"));
        }
        Ok(())
    }
    #[tokio::test]
    async fn rejects_redirects_and_refusals() -> Result<()> {
        let server = MockServer::start().await;
        let mut api = Cloud::new(Provider::OpenAI, "synthetic")?;
        api.base = server.uri();
        Mock::given(path("/models"))
            .respond_with(ResponseTemplate::new(302).insert_header("location", "/other"))
            .mount(&server)
            .await;
        Mock::given(path("/other"))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&server)
            .await;
        assert!(api.models().await.is_err());
        Mock::given(path("/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                json!({"choices":[{"finish_reason":"stop","message":{"refusal":"refused"}}]}),
            ))
            .mount(&server)
            .await;
        assert!(api.draft("model", "music").await.is_err());
        Ok(())
    }
}
