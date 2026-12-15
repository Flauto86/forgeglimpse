use super::{RESOURCE, bounded, check_scope, client, field, status_code};
use anyhow::{Context, Result, bail, ensure};
use chrono::Utc;
use serde_json::{Value, json};
use std::time::Duration;

fn bearer(session: &Value) -> Result<&str> {
    ensure!(
        session["expires_at"]
            .as_i64()
            .is_some_and(|exp| exp > Utc::now().timestamp()),
        "unauthorized"
    );
    check_scope(field(session, "scope")?)?;
    field(session, "access_token")
}

pub async fn models(session: &Value) -> Result<Vec<(String, String)>> {
    let reply = client()?
        .get(format!("{RESOURCE}/models"))
        .bearer_auth(bearer(session)?)
        .send()
        .await?;
    status_code(reply.status())?;
    let catalog = bounded(reply, 4 * 1024 * 1024).await?;
    let list = catalog["models"]
        .as_array()
        .context("Missing ChatGPT catalog")?;
    Ok(list
        .iter()
        .filter(|m| m["visibility"] == "list")
        .filter_map(|m| {
            let slug = m["slug"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 200 && !s.contains(char::is_control))?;
            let display = m["display_name"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 200 && !s.contains(char::is_control))
                .unwrap_or(slug);
            Some((slug.to_owned(), display.to_owned()))
        })
        .collect())
}

fn request(model: &str, messages: &Value, schema: &Value) -> Result<Value> {
    let mut instructions = Vec::new();
    let mut input = Vec::new();
    for item in messages.as_array().context("Invalid messages")? {
        let content = field(item, "content")?;
        match field(item, "role")? {
            "system" | "developer" => instructions.push(content),
            "user" => input.push(json!({"role":"user","content":content})),
            _ => bail!("Unsupported message role"),
        }
    }
    ensure!(
        !input.is_empty() && !model.is_empty() && schema["type"] == "object",
        "Invalid ChatGPT request"
    );
    // Keep the portable structured-output subset on the wire. The caller also
    // validates the original business rules before accepting any generated data.
    let mut schema = schema.clone();
    if let Some(properties) = schema["properties"].as_object_mut() {
        for property in properties.values_mut().filter_map(Value::as_object_mut) {
            for keyword in ["minLength", "maxLength", "maxItems"] {
                property.remove(keyword);
            }
        }
    }
    Ok(json!({
        "model":model,"stream":true,"store":false,"instructions":instructions.join("\n"),
        "input":input,
        "text":{"format":{"type":"json_schema","name":"forgeglimpse_result","strict":true,"schema":schema}}
    }))
}

// Decode complete SSE events only. Chunk boundaries may split a UTF-8 scalar,
// a CRLF line ending, an event, or multiple events at once.
#[derive(Default)]
struct Stream {
    partial: Vec<u8>,
    data: Vec<u8>,
    text: String,
    total: usize,
}

impl Stream {
    fn push(&mut self, bytes: &[u8]) -> Result<Option<Value>> {
        self.total += bytes.len();
        ensure!(self.total <= 4 * 1024 * 1024, "ChatGPT stream too large");
        for line in bytes.split_inclusive(|byte| *byte == b'\n') {
            self.partial.extend_from_slice(line);
            if line.last() != Some(&b'\n') {
                continue;
            }
            let buf = std::mem::take(&mut self.partial);
            let line = &buf[..buf.len() - 1];
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if let Some(data) = line.strip_prefix(b"data:") {
                if !self.data.is_empty() {
                    self.data.push(b'\n')
                }
                self.data
                    .extend_from_slice(data.strip_prefix(b" ").unwrap_or(data));
            } else if line.is_empty() && !self.data.is_empty() {
                let bytes = std::mem::take(&mut self.data);
                let event: Value =
                    serde_json::from_slice(&bytes).context("Invalid ChatGPT stream")?;
                if let Some(result) = self.event(event)? {
                    return Ok(Some(result));
                }
            }
        }
        Ok(None)
    }

    fn event(&mut self, event: Value) -> Result<Option<Value>> {
        match field(&event, "type")? {
            "response.output_text.delta" => {
                self.text
                    .push_str(event["delta"].as_str().context("Invalid text fragment")?);
                ensure!(self.text.len() <= 256 * 1024, "ChatGPT output too large");
            }
            "response.completed" => {
                let result = &event["response"];
                ensure!(
                    result["error"].is_null()
                        && result.get("status").is_none_or(|s| s == "completed"),
                    "Incomplete ChatGPT result"
                );
                if self.text.is_empty() {
                    for item in result["output"].as_array().into_iter().flatten() {
                        for part in item["content"].as_array().into_iter().flatten() {
                            if part["type"] == "output_text" {
                                self.text.push_str(field(part, "text")?)
                            }
                            ensure!(part["type"] != "refusal", "ChatGPT refusal");
                        }
                    }
                }
                ensure!(self.text.len() <= 256 * 1024, "ChatGPT output too large");
                let response: Value =
                    serde_json::from_str(&self.text).context("Expected JSON from ChatGPT")?;
                ensure!(response.is_object(), "Expected object from ChatGPT");
                return Ok(Some(response));
            }
            "error" | "response.failed" | "response.incomplete" => {
                for cause in [&event, &event["error"], &event["response"]["error"]] {
                    match cause["code"].as_str() {
                        Some(
                            "subscription_sharing_usage_limit_exceeded"
                            | "rate_limit_exceeded"
                            | "rate_limit",
                        ) => bail!("rate_limit"),
                        Some(
                            "subscription_sharing_invalid_user" | "invalid_token" | "unauthorized",
                        ) => bail!("unauthorized"),
                        _ => {}
                    }
                }
                bail!("ChatGPT stream failed")
            }
            "response.refusal.delta" | "response.refusal.done" => bail!("ChatGPT refusal"),
            _ => {}
        }
        Ok(None)
    }
}

pub async fn generate(
    session: &Value,
    model: &str,
    messages: &Value,
    schema: &Value,
) -> Result<Value> {
    let body = request(model, messages, schema)?;
    let mut reply = client()?
        .post(format!("{RESOURCE}/responses"))
        .timeout(Duration::from_secs(120))
        .bearer_auth(bearer(session)?)
        .header("Accept", "text/event-stream")
        .json(&body)
        .send()
        .await?;
    status_code(reply.status())?;
    let mut stream = Stream::default();
    while let Some(buf) = reply.chunk().await? {
        if let Some(result) = stream.push(&buf)? {
            return Ok(result);
        }
    }
    bail!("ChatGPT stream ended without completion")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instructions_stay_out_of_input() -> Result<()> {
        let messages =
            json!([{"role":"system","content":"test"},{"role":"user","content":"question"}]);
        let body = request("example", &messages, &json!({"type":"object"}))?;
        assert_eq!(body["instructions"], "test");
        assert_eq!(body["input"], json!([{"role":"user","content":"question"}]));
        assert_eq!(body["stream"], true);
        assert_eq!(body["store"], false);
        assert_eq!(body["text"]["format"]["strict"], true);
        Ok(())
    }

    #[test]
    fn completion_required_even_for_valid_json() -> Result<()> {
        let mut s = Stream::default();
        let delta =
            json!({"type":"response.output_text.delta","delta":json!({"x":"сигнал"}).to_string()});
        for byte in
            format!(": ping\r\n\r\nevent: response.output_text.delta\r\ndata: {delta}\r\n\r\n")
                .as_bytes()
        {
            assert!(s.push(&[*byte])?.is_none())
        }
        let done = json!({"type":"response.completed","response":{"status":"completed"}});
        let result = s.push(format!("data:{done}\n\ndata: [DONE]\n\n").as_bytes())?;
        assert_eq!(result, Some(json!({"x":"сигнал"})));
        Ok(())
    }

    #[test]
    fn keeps_size_constraints_local() -> Result<()> {
        let messages = json!([{"role":"user","content":"example"}]);
        let schema = json!({"type":"object","properties":{"text":{"type":"string","maxLength":1000,"minLength":1},"list":{"type":"array","maxItems":8,"items":{"type":"string"}}}});
        let body = request("example", &messages, &schema)?;
        let props = &body["text"]["format"]["schema"]["properties"];
        assert_eq!(props["text"], json!({"type":"string"}));
        assert_eq!(
            props["list"],
            json!({"type":"array","items":{"type":"string"}})
        );
        assert_eq!(schema["properties"]["text"]["maxLength"], 1000);
        Ok(())
    }

    #[test]
    fn stream_errors_are_safe() {
        let mut s = Stream::default();
        let event = json!({"type":"response.failed","response":{"error":{"code":"subscription_sharing_usage_limit_exceeded","message":"private data"}}});
        assert_eq!(s.event(event).unwrap_err().to_string(), "rate_limit");
        for reason in ["response.incomplete", "response.refusal.delta", "error"] {
            assert!(s.event(json!({"type":reason})).is_err());
        }
    }
}
