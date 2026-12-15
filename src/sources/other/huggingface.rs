use super::*;
pub(super) async fn collect(a: &Adapter, q: &Query) -> Result<Vec<RawProject>> {
    a.list(
        q,
        &[
            ("sort", "createdAt"),
            ("direction", "-1"),
            ("limit", &q.limit.to_string()),
            ("search", &q.term),
        ],
        "",
        parse,
    )
    .await
}
pub(super) fn parse(v: &Value, evidence: &str) -> Option<RawProject> {
    let name = v["id"].as_str()?;
    if v["private"] != false || !valid_path(name) {
        return None;
    }
    let mut p = RawProject::new(
        "huggingface",
        name,
        &format!("https://huggingface.co/{name}"),
        evidence,
    );
    copy(
        &mut p,
        v,
        &[
            ("likes", "likes"),
            ("downloads", "downloads"),
            ("topics", "tags"),
            ("created_at", "createdAt"),
            ("updated_at", "lastModified"),
            ("pipeline", "pipeline_tag"),
        ],
    );
    p.data["download_window"] = json!("30d");
    if let Some(license) = v["tags"]
        .as_array()
        .and_then(|tags| {
            tags.iter()
                .filter_map(Value::as_str)
                .find_map(|s| s.strip_prefix("license:"))
        })
        .filter(|s| s.len() <= 100)
    {
        p.data["license"] = json!(license)
    }
    Some(p)
}
#[test]
fn likes_are_not_stars() {
    let p = parse(
        &json!({"private":false,"id":"o/r","likes":5,"tags":["license:apache-2.0"]}),
        "api",
    )
    .unwrap();
    assert_eq!(p.data["license"], "apache-2.0");
    assert!(p.data["stars"].is_null());
}
