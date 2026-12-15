//! Authenticated requests for the user's explicitly selected provider.
//! Secrets and endpoint URLs must never be included in a returned error.
use super::cloud::{Cloud, Provider};
use anyhow::{Context, Result, anyhow, bail, ensure};
use reqwest::{
    Client, RequestBuilder, Url,
    header::{AUTHORIZATION, HeaderValue},
};
use serde_json::{Value, json};
use std::{net::IpAddr, time::Duration};
use tokio::{net::lookup_host, time::timeout};

pub async fn models(provider: &str, endpoint: &str, key: &str) -> Result<Vec<String>> {
    let fixed = match provider {
        "openai" => Some(Provider::OpenAI),
        "openrouter" => Some(Provider::OpenRouter),
        _ => None,
    };
    if let Some(id) = fixed {
        let api = Cloud::new(id, key).map_err(|_| anyhow!("invalid credentials"))?;
        return api
            .models()
            .await
            .map_err(|_| anyhow!("could not list models"));
    }
    Api::connect(provider, endpoint, key).await?.models().await
}

pub async fn generate(
    provider: &str,
    endpoint: &str,
    key: &str,
    model: &str,
    messages: &Value,
    schema: &Value,
) -> Result<Value> {
    Api::connect(provider, endpoint, key)
        .await?
        .generate(model, messages, schema)
        .await
}

// Accept only global unicast addresses. Exclude special-purpose, mapped,
// transition and documentation ranges, even in mixed DNS responses.
fn public_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v) => {
            let [a, b, c, d] = v.octets();
            !(v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || v.is_documentation()
                || a == 0
                || a >= 224
                || (a == 100 && (64..=127).contains(&b))
                || (a == 198 && (18..=19).contains(&b))
                || (a == 192 && matches!((b, c), (0, 0) | (88, 99)))
                || [a, b, c, d] == [168, 63, 129, 16])
        }
        IpAddr::V6(v) => {
            let [a, b, ..] = v.segments();
            (0x2000..=0x3fff).contains(&a)
                && a != 0x2002
                && !(a == 0x2001 && (b < 0x200 || b == 0xdb8))
                && !(a == 0x3fff && b < 0x1000)
        }
    }
}

fn compatible_url(raw: &str) -> Result<Url> {
    let raw = raw.strip_suffix('/').unwrap_or(raw);
    let url = Url::parse(raw).map_err(|_| anyhow!("invalid provider address"))?;
    let host = url.domain().context("public DNS name required")?;
    ensure!(
        raw.len() <= 512
            && url.as_str() == raw
            && url.scheme() == "https"
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && host.contains('.')
            && !host.ends_with('.')
            && ![".localhost", ".internal", ".local", ".home.arpa"]
                .iter()
                .any(|s| host.ends_with(s))
            && url.path().ends_with("/v1")
            && url.path()[1..].split('/').all(|part| !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))),
        "expected a public HTTPS API base ending in /v1"
    );
    Ok(url)
}

struct Api<'a> {
    provider: &'a str,
    base: String,
    client: Client,
    credential: HeaderValue,
}

impl<'a> Api<'a> {
    async fn connect(provider: &'a str, endpoint: &str, key: &str) -> Result<Self> {
        ensure!(
            !key.is_empty() && key.len() <= 1024 && key.bytes().all(|b| b.is_ascii_graphic()),
            "invalid credentials"
        );
        let mut client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(100));
        let base = match provider {
            "openai" => "https://api.openai.com/v1".into(),
            "openrouter" => "https://openrouter.ai/api/v1".into(),
            "anthropic" => "https://api.anthropic.com/v1".into(),
            "compatible" => {
                ensure!(key.len() < 8 || !endpoint.contains(key), "key in endpoint");
                let url = compatible_url(endpoint)?;
                let host = url.domain().context("public DNS name required")?;
                let addresses = timeout(Duration::from_secs(5), lookup_host((host, 443)))
                    .await
                    .map_err(|_| anyhow!("DNS timeout"))?
                    .map_err(|_| anyhow!("DNS lookup failed"))?
                    .collect::<Vec<_>>();
                ensure!(
                    !addresses.is_empty() && addresses.iter().all(|a| public_address(a.ip())),
                    "nonpublic provider address"
                );
                // Pin only the validated result. Preserve the DNS name for TLS.
                client = client.https_only(true).resolve_to_addrs(host, &addresses);
                url.to_string()
            }
            _ => bail!("unsupported provider"),
        };
        let mut credential = if provider == "anthropic" {
            HeaderValue::from_str(key)
        } else {
            HeaderValue::from_str(&format!("Bearer {key}"))
        }
        .map_err(|_| anyhow!("invalid credentials"))?;
        credential.set_sensitive(true);
        Ok(Self {
            provider,
            base,
            credential,
            client: client
                .build()
                .map_err(|_| anyhow!("provider client unavailable"))?,
        })
    }

    async fn send(&self, request: RequestBuilder, limit: usize) -> Result<Value> {
        let request = if self.provider == "anthropic" {
            request
                .header("anthropic-version", "2023-06-01")
                .header("x-api-key", self.credential.clone())
        } else {
            request.header(AUTHORIZATION, self.credential.clone())
        };
        let mut reply = request
            .send()
            .await
            .map_err(|_| anyhow!("provider transport failed"))?;
        ensure!(
            reply.status().is_success(),
            "provider returned HTTP {}",
            reply.status().as_u16()
        );
        let mut bytes = Vec::new();
        while let Some(chunk) = reply
            .chunk()
            .await
            .map_err(|_| anyhow!("provider response interrupted"))?
        {
            ensure!(
                bytes.len() + chunk.len() <= limit,
                "provider response too large"
            );
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes).map_err(|_| anyhow!("invalid provider JSON"))
    }

    async fn models(&self) -> Result<Vec<String>> {
        let mut request = self
            .client
            .get(format!("{}/models", self.base))
            .timeout(Duration::from_secs(15));
        if self.provider == "anthropic" {
            request = request.query(&[("limit", 1000)]);
        }
        let reply = self.send(request, 8 * 1024 * 1024).await?;
        let mut ids = Vec::new();
        for entry in reply["data"].as_array().context("invalid model list")? {
            if self.provider == "anthropic"
                && entry["capabilities"]["structured_outputs"]["supported"] == false
            {
                continue;
            }
            if let Some(id) = entry["id"].as_str()
                && !id.is_empty()
                && id.len() <= 200
                && id.bytes().all(|b| b.is_ascii_graphic())
            {
                ids.push(id.to_string());
            }
        }
        ids.sort();
        ids.dedup();
        Ok(ids)
    }

    async fn generate(&self, model: &str, messages: &Value, schema: &Value) -> Result<Value> {
        ensure!(
            !model.is_empty() && model.len() <= 200 && model.bytes().all(|b| b.is_ascii_graphic()),
            "invalid model"
        );
        ensure!(schema["type"] == "object", "object schema required");
        let mut format = schema.clone();
        portable_schema(&mut format);
        let (path, body) = if self.provider == "anthropic" {
            let mut system = Vec::new();
            let mut turns = Vec::new();
            for message in messages.as_array().context("invalid messages")? {
                let content = message["content"]
                    .as_str()
                    .context("text content required")?;
                match message["role"].as_str() {
                    Some("system") => system.push(content),
                    Some("user" | "assistant") => turns.push(message),
                    _ => bail!("invalid role"),
                }
            }
            ensure!(!turns.is_empty(), "empty messages");
            let mut body = json!({"model":model,"max_tokens":3072,"messages":turns,
                "output_config":{"format":{"type":"json_schema","schema":format}}});
            if !system.is_empty() {
                body["system"] = json!(system.join("\n\n"))
            }
            ("messages", body)
        } else {
            let mut body = json!({"model":model,"stream":false,"messages":messages,
                "response_format":{"type":"json_schema","json_schema":{"name":"forgeglimpse","strict":true,"schema":format}}});
            if self.provider == "openai" {
                body["max_completion_tokens"] = json!(3072);
            } else {
                body["max_tokens"] = json!(3072);
            }
            if self.provider == "openrouter" {
                body["provider"] = json!({"require_parameters":true,"allow_fallbacks":false});
            }
            ("chat/completions", body)
        };
        let reply = self
            .send(
                self.client
                    .post(format!("{}/{path}", self.base))
                    .json(&body),
                256 * 1024,
            )
            .await?;
        let text = if self.provider == "anthropic" {
            ensure!(
                reply["stop_reason"] == "end_turn",
                "incomplete model response"
            );
            let blocks = reply["content"].as_array().context("missing content")?;
            let mut texts = blocks.iter().filter(|b| b["type"] == "text");
            let block = texts.next().context("missing text")?;
            ensure!(texts.next().is_none(), "ambiguous model response");
            &block["text"]
        } else {
            let choice = &reply["choices"][0];
            ensure!(
                choice["finish_reason"] == "stop" && choice["message"]["refusal"].is_null(),
                "incomplete model response"
            );
            &choice["message"]["content"]
        };
        let value: Value = serde_json::from_str(text.as_str().context("missing model text")?)
            .map_err(|_| anyhow!("invalid model JSON"))?;
        ensure!(value.is_object(), "model response must be an object");
        Ok(value)
    }
}

// Claude and some chat-completions targets support only a subset of JSON Schema.
// Task validators enforce the omitted size constraints on the actual result.
fn portable_schema(schema: &mut Value) {
    if let Some(obj) = schema.as_object_mut() {
        for field in [
            "minLength",
            "maxLength",
            "minimum",
            "maximum",
            "minItems",
            "maxItems",
        ] {
            obj.remove(field);
        }
        for (key, child) in obj {
            match key.as_str() {
                "properties" | "$defs" => {
                    if let Some(fields) = child.as_object_mut() {
                        for field in fields.values_mut() {
                            portable_schema(field)
                        }
                    }
                }
                "items" | "additionalProperties" => portable_schema(child),
                "anyOf" | "oneOf" | "allOf" => {
                    if let Some(alternatives) = child.as_array_mut() {
                        for option in alternatives {
                            portable_schema(option)
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{body_partial_json, header, method, path, query_param},
    };

    fn schema() -> Value {
        json!({"type":"object","properties":{"answer":{"type":"string","maxLength":20}},"required":["answer"],"additionalProperties":false})
    }

    fn prompt() -> Value {
        json!([{"role":"system","content":"Return JSON"},{"role":"user","content":"music"}])
    }

    #[test]
    fn only_public_https() {
        for raw in [
            "http://api.example.org/v1",
            "https://127.0.0.1/v1",
            "https://localhost/v1",
            "https://example.local/v1",
            "https://host.docker.internal/v1",
            "https://user:secret@api.example.org/v1",
            "https://api.example.org/v1?key=secret",
            "https://api.example.org/v1#other",
            "https://api.example.org/v1/../v1",
            "https://api.example.org:1234/v1",
            "https://api.example.org",
            "https://api.example.org/a%2fb/v1",
        ] {
            assert!(compatible_url(raw).is_err());
        }
        assert_eq!(
            compatible_url("https://api.example.org/openai/v1/")
                .unwrap()
                .as_str(),
            "https://api.example.org/openai/v1"
        );
        for address in [
            "0.0.0.0",
            "127.0.0.1",
            "10.0.0.1",
            "192.168.1.1",
            "100.64.3.5",
            "169.254.169.254",
            "168.63.129.16",
            "198.18.0.1",
            "224.1.2.3",
            "::1",
            "fe80::1",
            "fc00::1",
            "::ffff:127.0.0.1",
            "64:ff9b::1",
            "2001:db8::1",
            "3fff::1",
            "2002::1",
        ] {
            assert!(!public_address(address.parse().unwrap()));
        }
        for address in ["8.8.8.8", "2606:4700:4700::1111"] {
            assert!(public_address(address.parse().unwrap()));
        }
    }

    #[tokio::test]
    async fn claude_messages_and_models() -> Result<()> {
        let server = MockServer::start().await;
        let mut api = Api::connect("anthropic", "", "fixture").await?;
        api.base = server.uri();
        Mock::given(method("GET"))
            .and(path("/models"))
            .and(query_param("limit", "1000"))
            .and(header("x-api-key", "fixture"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data":[
                {"id":"a","capabilities":{"structured_outputs":{"supported":true}}},
                {"id":"b","capabilities":{"structured_outputs":{"supported":false}}}]})))
            .expect(1)
            .mount(&server)
            .await;
        assert_eq!(api.models().await?, ["a"]);
        Mock::given(method("POST")).and(path("/messages"))
            .and(header("x-api-key","fixture")).and(header("anthropic-version","2023-06-01"))
            .and(body_partial_json(json!({"system":"Return JSON","messages":[{"role":"user","content":"music"}],"output_config":{"format":{"type":"json_schema"}}})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"stop_reason":"end_turn","content":[{"type":"text","text":"{\"answer\":\"notation\"}"}]})))
            .expect(1).mount(&server).await;
        let s = schema();
        assert_eq!(
            api.generate("a", &prompt(), &s).await?["answer"],
            "notation"
        );
        let requests = server.received_requests().await.unwrap();
        let req = requests
            .iter()
            .find(|req| req.url.path() == "/messages")
            .unwrap();
        assert!(!req.headers.contains_key("authorization"));
        let sent: Value = serde_json::from_slice(&req.body)?;
        assert!(
            sent["output_config"]["format"]["schema"]["properties"]["answer"]["maxLength"]
                .is_null()
        );
        assert_eq!(s["properties"]["answer"]["maxLength"], 20);
        Ok(())
    }

    #[tokio::test]
    async fn chat_completions_contract() -> Result<()> {
        for provider in ["openai", "openrouter", "compatible"] {
            let server = MockServer::start().await;
            let mut api = Api::connect("openai", "", "fixture").await?;
            api.provider = provider;
            api.base = server.uri();
            Mock::given(method("POST")).and(path("/chat/completions"))
                .and(header("authorization","Bearer fixture"))
                .and(body_partial_json(json!({"model":"test","messages":prompt(),"response_format":{"type":"json_schema","json_schema":{"strict":true}}})))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({"choices":[{"finish_reason":"stop","message":{"content":"{\"answer\":\"ok\"}"}}]})))
                .expect(1).mount(&server).await;
            assert_eq!(
                api.generate("test", &prompt(), &schema()).await?["answer"],
                "ok"
            );
            if provider == "openrouter" {
                let calls = server.received_requests().await.unwrap();
                let sent: Value = serde_json::from_slice(&calls[0].body)?;
                assert_eq!(sent["provider"]["allow_fallbacks"], false);
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn rejects_partial_or_refused_claude_output() -> Result<()> {
        let server = MockServer::start().await;
        let mut api = Api::connect("anthropic", "", "fixture").await?;
        api.base = server.uri();
        for reason in ["refusal", "max_tokens"] {
            let reply = json!({"stop_reason":reason,"content":[{"type":"text","text":"{\"answer\":\"ok\"}"}]});
            Mock::given(path("/messages"))
                .and(body_partial_json(json!({"model":reason})))
                .respond_with(ResponseTemplate::new(200).set_body_json(reply))
                .expect(1)
                .mount(&server)
                .await;
            assert!(api.generate(reason, &prompt(), &schema()).await.is_err());
        }
        Ok(())
    }

    #[tokio::test]
    async fn no_redirect_retry_or_error_detail_leak() -> Result<()> {
        let server = MockServer::start().await;
        let mut api = Api::connect("openai", "", "fixture").await?;
        api.base = server.uri();
        Mock::given(path("/models"))
            .respond_with(ResponseTemplate::new(302).insert_header("location", "/other"))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(path("/other"))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&server)
            .await;
        assert!(api.models().await.is_err());
        Mock::given(path("/chat/completions"))
            .respond_with(ResponseTemplate::new(429).set_body_string("fixture"))
            .expect(1)
            .mount(&server)
            .await;
        let err = api
            .generate("test", &prompt(), &schema())
            .await
            .unwrap_err();
        assert_eq!(format!("{err:#}"), "provider returned HTTP 429");
        Ok(())
    }
}
