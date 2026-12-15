use super::*;
pub(super) async fn collect(a: &Adapter, q: &Query) -> Result<Vec<RawProject>> {
    a.list(
        q,
        &[
            ("visibility", "public"),
            ("order_by", "created_at"),
            ("sort", "desc"),
            ("per_page", &q.limit.to_string()),
            ("search", &q.term),
        ],
        "",
        parse,
    )
    .await
}
pub(super) fn parse(v: &Value, evidence: &str) -> Option<RawProject> {
    let name = v["path_with_namespace"].as_str()?;
    if v["visibility"] != "public" || !valid_path(name) || !name.contains('/') {
        return None;
    }
    let mut p = RawProject::new(
        "gitlab",
        name,
        &format!("https://gitlab.com/{name}"),
        evidence,
    );
    copy(
        &mut p,
        v,
        &[
            ("stars", "star_count"),
            ("forks", "forks_count"),
            ("issues", "open_issues_count"),
            ("topics", "topics"),
            ("description", "description"),
            ("last_activity_at", "last_activity_at"),
            ("archived", "archived"),
            ("created_at", "created_at"),
            ("default_branch", "default_branch"),
        ],
    );
    if v["forked_from_project"].is_object() {
        p.data["fork"] = json!(true)
    }
    Some(p)
}
