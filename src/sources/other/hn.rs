use super::*;
pub(super) async fn collect(a: &Adapter, q: &Query) -> Result<Vec<RawProject>> {
    let term = if q.term.is_empty() {
        "github.com"
    } else {
        &q.term
    };
    let filter = if q.term.is_empty() { "url" } else { "" };
    let url = a.url(&[
        ("query", term),
        ("restrictSearchableAttributes", filter),
        ("tags", "story"),
        ("hitsPerPage", &q.limit.to_string()),
    ])?;
    match a.http.json(url.as_str()).await {
        Ok(v) => {
            let rows = v["hits"].as_array().context("invalid HN search response")?;
            Ok(rows.iter().filter_map(|x| parse(x, url.as_str())).collect())
        }
        Err(e) => {
            tracing::warn!(source="hn",error=%e,"HN search unavailable, checking Show HN");
            let ids = a
                .http
                .json("https://hacker-news.firebaseio.com/v0/showstories.json")
                .await?;
            let mut entries = vec![];
            for id in ids
                .as_array()
                .context("invalid Show HN listing")?
                .iter()
                .filter_map(Value::as_u64)
                .take(20)
            {
                let api = format!("https://hacker-news.firebaseio.com/v0/item/{id}.json");
                let item = a.http.json(&api).await?;
                if let Some(mut p) = parse(&item, &api)
                    && matches_term(
                        q,
                        &p.name,
                        p.data["description"].as_str().unwrap_or_default(),
                    )
                {
                    p.data["partial_errors"] = json!(["search"]);
                    entries.push(p);
                    if entries.len() >= q.limit {
                        break;
                    }
                }
            }
            Ok(entries)
        }
    }
}
fn parse(v: &Value, evidence: &str) -> Option<RawProject> {
    if v["deleted"] == true || v["dead"] == true {
        return None;
    }
    let mut p = discussion("hn", v["url"].as_str()?, v["title"].as_str()?, evidence)?;
    copy(
        &mut p,
        v,
        &[
            ("points", "points"),
            ("points", "score"),
            ("comments", "num_comments"),
            ("comments", "descendants"),
            ("discussion_time_unix", "created_at_i"),
            ("discussion_time_unix", "time"),
        ],
    );
    if let Some(id) = v["story_id"].as_u64().or_else(|| v["id"].as_u64()) {
        p.data["discussion_url"] = json!(format!("https://news.ycombinator.com/item?id={id}"))
    }
    Some(p)
}
#[test]
fn story_date_is_not_creation_date() {
    let p = parse(
        &json!({"title":"x","url":"https://github.com/a/b","created_at_i":123,"points":2}),
        "api",
    )
    .unwrap();
    assert!(p.data["created_at"].is_null());
    assert_eq!(p.data["discussion_time_unix"], 123)
}
