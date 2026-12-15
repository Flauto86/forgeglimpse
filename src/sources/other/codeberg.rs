use super::*;
pub(super) async fn collect(a: &Adapter, q: &Query) -> Result<Vec<RawProject>> {
    a.list(
        q,
        &[
            ("sort", "created"),
            ("order", "desc"),
            ("limit", &q.limit.min(50).to_string()),
            ("q", &q.term),
        ],
        "/data",
        parse,
    )
    .await
}
pub(super) fn parse(v: &Value, evidence: &str) -> Option<RawProject> {
    let name = v["full_name"].as_str()?;
    if v["private"] != false || !valid_path(name) || !name.contains('/') {
        return None;
    }
    let mut p = RawProject::new(
        "codeberg",
        name,
        &format!("https://codeberg.org/{name}"),
        evidence,
    );
    copy(
        &mut p,
        v,
        &[
            ("stars", "stars_count"),
            ("forks", "forks_count"),
            ("watchers", "watchers_count"),
            ("language", "language"),
            ("issues", "open_issues_count"),
            ("prs", "open_pr_counter"),
            ("releases", "release_counter"),
            ("description", "description"),
            ("created_at", "created_at"),
            ("updated_at", "updated_at"),
            ("archived", "archived"),
            ("fork", "fork"),
            ("topics", "topics"),
        ],
    );
    Some(p)
}
#[test]
fn public_only() {
    let row = json!({"private":false,"full_name":"o/r","stars_count":2});
    assert_eq!(parse(&row, "api").unwrap().data["stars"], 2);
    assert!(parse(&json!({"private":true,"full_name":"o/r"}), "api").is_none())
}
