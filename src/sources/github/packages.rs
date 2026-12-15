//! Static manifest extraction. Ranges are recorded but never treated as installed versions.
use super::{
    Github,
    files::{clean, finding},
};
use anyhow::{Context, Result, ensure};
use chrono::Utc;
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

const LIMIT: usize = 400;
const BATCH: usize = 100;
const OSV: &str = "https://api.osv.dev/v1/querybatch";
static PYTHON: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*([a-zA-Z0-9_.-]+)(?:\[[^]]+\])?\s*([<>=!~][a-zA-Z0-9,._*<>=!~+-]*)?").unwrap()
});
static VERSION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9]+(?:\.[0-9]+)+(?:[-+a-zA-Z][0-9A-Za-z._+-]*)?$").unwrap());

fn dependency(data: &mut Value, eco: &str, name: &str, req: &str, locked: bool, license: &Value) {
    if name.is_empty()
        || name.len() > 180
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"@/._-".contains(&b))
        || clean(name, 180) != name
    {
        return;
    }
    let req = req.trim();
    if req.contains("://")
        || req.starts_with("git+")
        || req.starts_with("file:")
        || req.starts_with("github:")
    {
        finding(
            data,
            "external_dependency",
            "medium",
            &format!("Внешняя ссылка для {name}, проверить происхождение"),
        );
        return;
    }
    let val = if locked {
        Some(req)
    } else {
        match eco {
            "PyPI" => req.strip_prefix("=="),
            "crates.io" => req.strip_prefix('='),
            "npm" => Some(req.trim_start_matches('=')),
            _ => None,
        }
    }
    .filter(|s| s.len() <= 80 && VERSION.is_match(s));
    let lic = license.as_str().map(|s| clean(s, 120));
    if !data["dependencies"].is_array() {
        data["dependencies"] = json!([]);
    }
    if data["dependencies"]
        .as_array()
        .is_some_and(|v| v.len() >= LIMIT)
    {
        data["dependencies_truncated"] = json!(true);
        return;
    }
    if let Some(list) = data["dependencies"].as_array_mut() {
        list.push(json!({"name":name,"ecosystem":eco,"version":val,"requirement":clean(req,120),"license":lic,"locked":locked}));
    }
}

fn python(line: &str, data: &mut Value) {
    if let Some(m) = PYTHON.captures(line) {
        let req = if let Some((_, remote)) = line.split_once(" @ ") {
            remote
        } else {
            m.get(2).map_or("", |s| s.as_str())
        };
        dependency(data, "PyPI", &m[1], req, false, &Value::Null);
    }
}

pub(super) fn manifest(path: &str, text: &str, data: &mut Value) -> Result<()> {
    match path {
        "package.json" => {
            let value: Value = serde_json::from_str(text)?;
            for key in ["install", "preinstall", "postinstall", "prepare"] {
                if let Some(script) = value["scripts"][key].as_str() {
                    let risk = if ["curl", "wget", "powershell", "eval(", "base64"]
                        .iter()
                        .any(|s| script.to_lowercase().contains(s))
                    {
                        "high"
                    } else {
                        "info"
                    };
                    finding(
                        data,
                        "install_script",
                        risk,
                        &format!("Проверить npm {key} перед установкой"),
                    );
                }
            }
            if let Some(entries) = value["dependencies"].as_object() {
                for (name, req) in entries {
                    dependency(
                        data,
                        "npm",
                        name,
                        req.as_str().unwrap_or_default(),
                        false,
                        &Value::Null,
                    );
                }
            }
            if let Some(version) = value["engines"]["node"].as_str() {
                data["node_version"] = json!(clean(version, 80));
            }
        }
        "package-lock.json" => {
            for (p, item) in serde_json::from_str::<Value>(text)?["packages"]
                .as_object()
                .context("unsupported lockfile")?
            {
                let Some((_, name)) = p.rsplit_once("node_modules/") else {
                    continue;
                };
                if let Some(version) = item["version"].as_str() {
                    dependency(
                        data,
                        "npm",
                        item["name"].as_str().unwrap_or(name),
                        version,
                        true,
                        &item["license"],
                    );
                }
            }
        }
        "requirements.txt" => {
            for line in text.lines() {
                python(line, data);
            }
        }
        "pyproject.toml" | "cargo.toml" | "cargo.lock" | "uv.lock" => {
            let value = toml::from_str::<toml::Table>(text)?;
            let value = serde_json::to_value(value)?;
            if path == "pyproject.toml" {
                if let Some(lines) = value["project"]["dependencies"].as_array() {
                    for s in lines.iter().filter_map(Value::as_str) {
                        python(s, data);
                    }
                }
                if let Some(spec) = value["project"]["requires-python"].as_str() {
                    data["python_version"] = json!(clean(spec, 80));
                }
            } else if path == "cargo.toml" {
                for spec in [
                    &value["dependencies"],
                    &value["workspace"]["dependencies"],
                    &value["build-dependencies"],
                ] {
                    if let Some(entries) = spec.as_object() {
                        for (k, v) in entries {
                            let req = v
                                .as_str()
                                .or(v["git"].as_str())
                                .or(v["version"].as_str())
                                .unwrap_or_default();
                            dependency(
                                data,
                                "crates.io",
                                v["package"].as_str().unwrap_or(k),
                                req,
                                false,
                                &Value::Null,
                            );
                        }
                    }
                }
                if let Some(spec) = value["package"]["rust-version"].as_str() {
                    data["rust_version"] = json!(clean(spec, 80));
                }
            } else {
                for item in value["package"].as_array().context("no package list")? {
                    let eco = if path == "uv.lock" {
                        if !item["source"]["registry"]
                            .as_str()
                            .is_some_and(|s| s.starts_with("https://pypi.org/"))
                        {
                            continue;
                        }
                        "PyPI"
                    } else {
                        if !item["source"].as_str().is_some_and(|s| {
                            s.starts_with("registry+https://github.com/rust-lang/crates.io-index")
                        }) {
                            continue;
                        }
                        "crates.io"
                    };
                    if let (Some(name), Some(version)) =
                        (item["name"].as_str(), item["version"].as_str())
                    {
                        dependency(data, eco, name, version, true, &item["license"]);
                    }
                }
            }
        }
        _ => {}
    }
    Ok(())
}

impl Github {
    pub(super) async fn advisories(&self, data: &mut Value) -> Result<()> {
        let Some(deps) = data["dependencies"].as_array() else {
            return Ok(());
        };
        let mut queries = vec![];
        for dep in deps.iter().filter(|d| d["version"].is_string()) {
            let q = json!({"package":{"name":dep["name"],"ecosystem":dep["ecosystem"]},"version":dep["version"]});
            if !queries.contains(&q) {
                queries.push(q);
            }
            if queries.len() == BATCH {
                break;
            }
        }
        if queries.is_empty() {
            return Ok(());
        }
        let response = self.http.post(OSV, &json!({"queries":queries})).await?;
        let results = response["results"]
            .as_array()
            .context("invalid OSV reply")?;
        ensure!(results.len() == queries.len(), "incomplete OSV reply");
        data["osv"] =
            json!({"url":OSV,"fetched_at":Utc::now(),"checked":queries.len(),"limit":BATCH});
        let mut lookups = 0;
        for (q, r) in queries.iter().zip(results) {
            if r["next_page_token"].as_str().is_some_and(|s| !s.is_empty()) {
                data["osv"]["truncated"] = json!(true);
            }
            let Some(vulns) = r["vulns"].as_array() else {
                continue;
            };
            for vuln in vulns {
                let Some(id) = vuln["id"].as_str().filter(|s| {
                    !s.is_empty()
                        && s.len() < 100
                        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                }) else {
                    continue;
                };
                let mut severity = "unknown";
                // Batch results contain identifiers only. Never promote a match to "critical" by default.
                if lookups < 2 {
                    lookups += 1;
                    match self
                        .http
                        .json(&format!("https://api.osv.dev/v1/vulns/{id}"))
                        .await
                    {
                        Ok(record) => {
                            severity = match record["database_specific"]["severity"].as_str() {
                                Some("CRITICAL") => "critical",
                                Some("HIGH") => "high",
                                Some("MODERATE" | "MEDIUM") => "medium",
                                Some("LOW") => "low",
                                _ => "unknown",
                            };
                        }
                        Err(_) => super::partial(data, "osv_severity"),
                    }
                }
                let name = q["package"]["name"].as_str().unwrap_or_default();
                let v = q["version"].as_str().unwrap_or_default();
                finding(
                    data,
                    "osv",
                    severity,
                    &format!("{name} {v} — https://osv.dev/vulnerability/{id}"),
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges_are_not_installed_versions() -> Result<()> {
        let mut d = json!({});
        manifest(
            "cargo.toml",
            "[dependencies]\nserde='1.0.1'\nurl='=2.2.0'",
            &mut d,
        )?;
        manifest("requirements.txt", "somepkg[ext]==3.41\nanother>=4", &mut d)?;
        assert!(d["dependencies"][0]["version"].is_null());
        assert_eq!(d["dependencies"][1]["version"], "2.2.0");
        assert_eq!(d["dependencies"][2]["version"], "3.41");
        assert!(d["dependencies"][3]["version"].is_null());
        Ok(())
    }
    #[test]
    fn lockfile_license_and_hooks() -> Result<()> {
        let mut d = json!({});
        manifest(
            "package-lock.json",
            r#"{"packages":{"node_modules/a":{"version":"1.2.3","license":"MIT"}}}"#,
            &mut d,
        )?;
        manifest(
            "package.json",
            r#"{"scripts":{"postinstall":"curl example.invalid"}}"#,
            &mut d,
        )?;
        assert_eq!(d["dependencies"][0]["license"], "MIT");
        assert_eq!(d["findings"][0]["severity"], "high");
        assert!(!d.to_string().contains("example.invalid"));
        Ok(())
    }
}
