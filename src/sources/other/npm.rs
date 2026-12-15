use super::*;

pub(super) async fn collect(a: &Adapter, q: &Query) -> Result<Vec<RawProject>> {
    // Registry search requires a keyword. Use the public replication feed for discovery without a topic.
    if q.term.is_empty() {
        let evidence = format!(
            "https://replicate.npmjs.com/_changes?descending=true&limit={}",
            q.limit
        );
        let response = a.http.json(&evidence).await?;
        let rows = response["results"].as_array().context("npm changes")?;
        let mut entries = vec![];
        for row in rows {
            if row["deleted"] == true {
                continue;
            }
            let Some(name) = row["id"].as_str().filter(|s| valid_name(s)) else {
                continue;
            };
            let mut p = RawProject::new(
                "npm",
                name,
                &format!("https://www.npmjs.com/package/{name}"),
                &evidence,
            );
            p.data["sequence"] = row["seq"].clone();
            // Limit metadata requests. A change is not proof of a release.
            if entries.len() < 8 {
                let api = format!("{}/{}/latest", a.base, name.replace('/', "%2F"));
                match a.http.json(&api).await {
                    Ok(v) if v["name"] == name => {
                        enrich(&mut p, &v);
                        p.data["metadata_url"] = json!(api);
                    }
                    _ => {
                        tracing::warn!(source = "npm", "package metadata unavailable");
                        p.data["partial_errors"] = json!(["metadata"]);
                    }
                }
            }
            entries.push(p);
        }
        return Ok(entries);
    }
    ensure!(
        (2..=64).contains(&q.term.chars().count()),
        "npm search needs 2 to 64 characters"
    );
    let mut url = Url::parse(&format!("{}/-/v1/search", a.base))?;
    url.query_pairs_mut()
        .append_pair("text", &q.term)
        .append_pair("size", &q.limit.to_string());
    let response = a.http.json(url.as_str()).await?;
    let rows = response["objects"].as_array().context("npm search")?;
    let results: Vec<_> = rows.iter().filter_map(|r| parse(r, url.as_str())).collect();
    ensure!(
        rows.is_empty() || !results.is_empty(),
        "npm invalid search rows"
    );
    Ok(results)
}
pub(super) fn valid_name(name: &str) -> bool {
    if let Some(scoped) = name.strip_prefix('@') {
        return scoped
            .split_once('/')
            .is_some_and(|(owner, pkg)| valid_part(owner) && valid_part(pkg));
    }
    valid_part(name)
}
pub(super) fn parse(v: &Value, evidence: &str) -> Option<RawProject> {
    let pkg = &v["package"];
    let name = pkg["name"].as_str().filter(|s| valid_name(s))?;
    let mut p = RawProject::new(
        "npm",
        name,
        &format!("https://www.npmjs.com/package/{name}"),
        evidence,
    );
    enrich(&mut p, pkg);
    copy(
        &mut p,
        &v["downloads"],
        &[("downloads", "monthly"), ("weekly_downloads", "weekly")],
    );
    p.data["download_window"] = json!("month");
    Some(p)
}
pub(super) fn enrich(p: &mut RawProject, v: &Value) {
    p.data["package_url"] = json!(p.url);
    if let Some(link) = [
        &v["repository"]["url"],
        &v["repository"],
        &v["links"]["repository"],
    ]
    .into_iter()
    .filter_map(Value::as_str)
    .find_map(repository)
    {
        p.url = link
    }
    copy(
        p,
        v,
        &[
            ("description", "description"),
            ("license", "license"),
            ("release", "version"),
            ("last_release_at", "date"),
            ("topics", "keywords"),
        ],
    );
}
#[test]
fn scoped() {
    let p=parse(&json!({"package":{"name":"@org/pkg","links":{"repository":"git+https://github.com/o/r.git"}},"downloads":{"monthly":9}}),"api").unwrap();
    assert_eq!(p.data["downloads"], 9);
    assert_eq!(p.url, "https://github.com/o/r");
    assert!(!valid_name("@org/../../etc"));
}
