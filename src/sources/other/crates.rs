use super::*;
pub(super) async fn collect(a: &Adapter, q: &Query) -> Result<Vec<RawProject>> {
    a.list(
        q,
        &[
            ("sort", "new"),
            ("per_page", &q.limit.to_string()),
            ("q", &q.term),
        ],
        "/crates",
        parse,
    )
    .await
}
pub(super) fn parse(v: &Value, evidence: &str) -> Option<RawProject> {
    let name = v["name"].as_str()?;
    if !valid_part(name) || v["yanked"] == true {
        return None;
    }
    let package = format!("https://crates.io/crates/{name}");
    let url = v["repository"].as_str().and_then(repository);
    let mut p = RawProject::new("crates", name, url.as_deref().unwrap_or(&package), evidence);
    copy(
        &mut p,
        v,
        &[
            ("downloads", "downloads"),
            ("description", "description"),
            ("created_at", "created_at"),
            ("updated_at", "updated_at"),
            ("release", "newest_version"),
            ("releases", "num_versions"),
            ("topics", "keywords"),
        ],
    );
    p.data["language"] = json!("Rust");
    p.data["package_url"] = json!(package);
    p.data["download_window"] = json!("all");
    Some(p)
}
#[test]
fn keeps_package_identity() {
    let p = parse(
        &json!({"name":"x","repository":"https://github.com/o/r","downloads":0}),
        "api",
    )
    .unwrap();
    assert_eq!(p.data["package_url"], "https://crates.io/crates/x");
    assert_eq!(p.url, "https://github.com/o/r");
    assert_eq!(p.data["downloads"], 0);
}
