use super::*;
pub(super) async fn collect(a: &Adapter, q: &Query) -> Result<Vec<RawProject>> {
    ensure!(
        std::env::var("REDDIT_TOKEN").is_ok_and(|s| !s.trim().is_empty()),
        "REDDIT_TOKEN missing"
    );
    let term = format!(
        "(site:github.com OR site:gitlab.com OR site:codeberg.org) {}",
        q.term
    );
    let url = a.url(&[
        ("q", &term),
        ("sort", "new"),
        ("type", "link"),
        ("limit", &q.limit.to_string()),
        ("raw_json", "1"),
    ])?;
    let v = a.http.json(url.as_str()).await?;
    let items = v["data"]["children"]
        .as_array()
        .context("invalid Reddit listing")?;
    Ok(items
        .iter()
        .filter_map(|item| parse(&item["data"], url.as_str()))
        .collect())
}
fn parse(v: &Value, evidence: &str) -> Option<RawProject> {
    if v["over_18"] == true || v["is_self"] == true || !v["removed_by_category"].is_null() {
        return None;
    }
    let mut p = discussion("reddit", v["url"].as_str()?, v["title"].as_str()?, evidence)?;
    copy(
        &mut p,
        v,
        &[
            ("points", "score"),
            ("comments", "num_comments"),
            ("discussion_time_unix", "created_utc"),
        ],
    );
    if let Some(id) = v["id"].as_str().filter(|s| valid_part(s)) {
        p.data["discussion_url"] = json!(format!("https://www.reddit.com/comments/{id}/"))
    }
    Some(p)
}
#[test]
fn only_repositories() {
    assert!(parse(&json!({"title":"x","url":"https://example.com/o/r"}), "api").is_none());
    let p = parse(
        &json!({"title":"y","url":"https://github.com/owner/project/issues/10","score":10}),
        "api",
    )
    .unwrap();
    assert_eq!(p.url, "https://github.com/owner/project");
    assert!(p.data["stars"].is_null())
}
