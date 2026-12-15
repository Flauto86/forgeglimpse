use super::*;
pub(super) async fn collect(a: &Adapter, q: &Query) -> Result<Vec<RawProject>> {
    let term = if q.term.is_empty() { "*" } else { &q.term };
    a.list(
        q,
        &[("query", term), ("page_size", &q.limit.to_string())],
        "/results",
        parse,
    )
    .await
}
pub(super) fn parse(v: &Value, evidence: &str) -> Option<RawProject> {
    let name = v["repo_name"].as_str()?;
    if !valid_path(name) || v["is_private"] == true {
        return None;
    }
    let link = if v["is_official"] == true {
        format!(
            "https://hub.docker.com/_/{}",
            name.trim_start_matches("library/")
        )
    } else {
        format!("https://hub.docker.com/r/{name}")
    };
    let mut p = RawProject::new("dockerhub", name, &link, evidence);
    copy(
        &mut p,
        v,
        &[
            ("pulls", "pull_count"),
            ("stars", "star_count"),
            ("description", "short_description"),
            ("official", "is_official"),
        ],
    );
    p.data["docker"] = json!(true);
    Some(p)
}
#[test]
fn official() {
    let p = parse(
        &json!({"repo_name":"rust","is_official":true,"pull_count":4100000000_i64}),
        "api",
    )
    .unwrap();
    assert_eq!(p.url, "https://hub.docker.com/_/rust");
    assert_eq!(p.data["pulls"], 4100000000_i64);
}
