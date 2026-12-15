use super::*;
pub(super) async fn collect(a: &Adapter, q: &Query) -> Result<Vec<RawProject>> {
    let body = a.http.text(&a.base).await?;
    let feed = feed_rs::parser::parse(body.as_bytes())?;
    let mut out = vec![];
    for entry in feed.entries {
        let Some(name) = entry.links.iter().find_map(|l| package_name(&l.href)) else {
            continue;
        };
        let desc = entry
            .summary
            .as_ref()
            .map(|s| s.content.as_str())
            .unwrap_or("");
        if !matches_term(q, name, desc) {
            continue;
        }
        let mut p = RawProject::new(
            "pypi",
            name,
            &format!("https://pypi.org/project/{name}/"),
            &a.base,
        );
        p.data = json!({"language":"Python","description":desc.chars().take(800).collect::<String>(),"package_url":p.url});
        if let Some(t) = entry.published {
            p.data["created_at"] = json!(t)
        }
        if out.len() < 8 {
            let api = format!("https://pypi.org/pypi/{name}/json");
            match a.http.json(&api).await {
                Ok(v) if v["info"].is_object() => {
                    let info = &v["info"];
                    copy(
                        &mut p,
                        info,
                        &[
                            ("license", "license_expression"),
                            ("description", "summary"),
                            ("release", "version"),
                            ("requires_python", "requires_python"),
                        ],
                    );
                    p.data["metadata_url"] = json!(api);
                    if let Some(url) = info["project_urls"].as_object().and_then(|links| {
                        [
                            "Source",
                            "Source Code",
                            "Repository",
                            "Code",
                            "GitHub",
                            "Homepage",
                        ]
                        .iter()
                        .filter_map(|k| links.get(*k))
                        .chain(links.values())
                        .filter_map(Value::as_str)
                        .find_map(repository)
                    }) {
                        p.url = url
                    }
                }
                _ => {
                    tracing::warn!(source = "pypi", "package metadata unavailable");
                    p.data["partial_errors"] = json!(["metadata"]);
                }
            }
        }
        out.push(p);
        if out.len() >= q.limit {
            break;
        }
    }
    Ok(out)
}

fn package_name(url: &str) -> Option<&str> {
    let name = url
        .strip_prefix("https://pypi.org/project/")?
        .trim_end_matches('/');
    valid_part(name).then_some(name)
}

#[test]
fn only_pypi_package_roots() {
    assert_eq!(
        package_name("https://pypi.org/project/data-parser/"),
        Some("data-parser")
    );
    for invalid in [
        "https://pypi.org/project/..",
        "https://pypi.org/project/data-parser/1.3.0/",
        "https://example.com/project/name/",
        "https://pypi.org/project/name?api=foo",
    ] {
        assert!(package_name(invalid).is_none())
    }
}
