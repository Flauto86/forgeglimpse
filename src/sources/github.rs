//! Collect public repositories only. Optional endpoint failures leave holes, never invented zeroes.
mod activity;
mod files;
pub(crate) use files::{clean, sensitive};
mod packages;

use crate::{
    http::Http,
    model::{Query, RawProject, SourceCollector},
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Duration, Utc};
use reqwest::header::{HeaderMap, LINK};
use serde_json::{Value, json};
use std::collections::HashSet;
use url::Url;

#[derive(Clone)]
pub struct Github {
    http: Http,
    base: String,
}

fn valid_name(name: &str) -> bool {
    let Some((owner, repo)) = name.split_once('/') else {
        return false;
    };
    [owner, repo].iter().all(|s| {
        !matches!(*s, "" | "." | "..")
            && s.len() <= 100
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    })
}

fn project(repo: &Value, evidence: &str) -> Result<RawProject> {
    let name = repo["full_name"]
        .as_str()
        .filter(|s| valid_name(s))
        .context("invalid GitHub name")?;
    ensure!(
        (repo["private"] == false && repo.get("visibility").is_none())
            || (repo["private"] != true && repo["visibility"] == "public"),
        "repository not public"
    );
    let mut p = RawProject::new(
        "github",
        name,
        &format!("https://github.com/{name}"),
        evidence,
    );
    for (key, src) in [
        ("github_id", "id"),
        ("stars", "stargazers_count"),
        ("forks", "forks_count"),
        ("watchers", "subscribers_count"),
        ("open_issues_and_prs", "open_issues_count"),
        ("language", "language"),
        ("topics", "topics"),
        ("default_branch", "default_branch"),
        ("fork", "fork"),
        ("archived", "archived"),
        ("created_at", "created_at"),
        ("pushed_at", "pushed_at"),
    ] {
        if !repo[src].is_null() {
            p.data[key] = repo[src].clone();
        }
    }
    if let Some(desc) = repo["description"].as_str() {
        p.data["description"] = json!(files::clean(desc, 800));
    }
    if let Some(id) = repo["license"]["spdx_id"].as_str() {
        p.data["license"] = json!(id);
    }
    if let Some(parent) = repo["parent"]["full_name"]
        .as_str()
        .filter(|s| valid_name(s))
    {
        p.data["parent"] = json!(parent);
    }
    Ok(p)
}

fn partial(data: &mut Value, stage: &str) {
    tracing::warn!(source = "github", stage, "incomplete GitHub evidence");
    if !data["partial_errors"].is_array() {
        data["partial_errors"] = json!([]);
    }
    if let Some(list) = data["partial_errors"].as_array_mut() {
        list.push(json!(stage));
    }
}

// Only valid with per_page=1. A next page without a last link means an unknown total.
fn total(headers: &HeaderMap, rows: &[Value]) -> Option<u64> {
    if let Some(link) = headers.get(LINK) {
        for part in link.to_str().ok()?.split(',') {
            if part.contains("rel=\"last\"") {
                let last = Url::parse(part.split_once('<')?.1.split_once('>')?.0).ok()?;
                return last
                    .query_pairs()
                    .find(|(key, _)| key == "page")?
                    .1
                    .parse()
                    .ok();
            }
        }
        None
    } else {
        Some(rows.len() as u64)
    }
}

fn time(v: &Value) -> Option<DateTime<Utc>> {
    v.as_str()?.parse().ok()
}

impl Github {
    pub fn new(http: Http, base: &str) -> Self {
        Self {
            http,
            base: base.trim_end_matches('/').into(),
        }
    }
    pub async fn metadata(&self, name: &str) -> Result<RawProject> {
        ensure!(valid_name(name), "invalid owner/repo");
        let url = format!("{}/repos/{name}", self.base);
        project(&self.http.json(&url).await?, &url)
    }
    // A small public event sample supplements search. Never infer a first star
    // solely from a WatchEvent, verify the repository statistics separately.
    pub async fn signals(&self) -> Result<Vec<(String, String, String)>> {
        let url = format!("{}/events?per_page=100", self.base);
        let rows = self.http.json(&url).await?;
        let mut out = vec![];
        for event in rows.as_array().context("event response")? {
            if event["public"] != true {
                continue;
            }
            let kind = match event["type"].as_str() {
                Some("ReleaseEvent") => "release",
                Some("WatchEvent") => "star",
                _ => continue,
            };
            if let Some(name) = event["repo"]["name"].as_str().filter(|s| valid_name(s))
                && let Some(t) = time(&event["created_at"])
            {
                out.push((name.to_owned(), kind.into(), t.to_rfc3339()));
            }
        }
        out.sort_by_key(|(_, k, _)| k != "release");
        out.truncate(3);
        Ok(out)
    }
    pub async fn watch(&self, name: &str) -> Result<RawProject> {
        let mut p = self.metadata(name).await?;
        match self
            .http
            .json_headers(&format!("{}/releases?per_page=1", p.evidence))
            .await
        {
            Ok((Value::Array(rows), h)) => {
                if let Some(n) = total(&h, &rows) {
                    p.data["releases"] = json!(n)
                }
                if let Some(v) = rows.first() {
                    if let Some(tag) = v["tag_name"].as_str() {
                        p.data["release"] = json!(files::clean(tag, 120))
                    }
                    p.data["last_release_at"] = v["published_at"].clone();
                }
            }
            _ => partial(&mut p.data, "releases"),
        }
        Ok(p)
    }
    pub(crate) async fn activity(&self, name: &str) -> Result<RawProject> {
        let mut p = self.metadata(name).await?;
        ensure!(
            p.name.eq_ignore_ascii_case(name),
            "unexpected GitHub repository"
        );
        activity::windows(&self.http, &p.evidence, &mut p.data, p.fetched_at, None).await;
        Ok(p)
    }
    pub async fn detail(&self, name: &str) -> Result<RawProject> {
        let mut p = self.metadata(name).await?;
        let data = &mut p.data;
        let root = &p.evidence;
        for (key, path) in [
            ("releases", "releases?per_page=1"),
            ("contributors", "contributors?per_page=1"),
            ("commits", "commits?per_page=1"),
            ("prs", "pulls?state=open&per_page=1"),
        ] {
            let Ok((rows, headers)) = self.http.json_headers(&format!("{root}/{path}")).await
            else {
                partial(data, key);
                continue;
            };
            let Some(rows) = rows.as_array() else {
                partial(data, key);
                continue;
            };
            if let Some(n) = total(&headers, rows) {
                data[key] = json!(n);
                if key == "prs"
                    && let Some(count) = data["open_issues_and_prs"]
                        .as_u64()
                        .and_then(|n_all| n_all.checked_sub(n))
                {
                    data["issues"] = json!(count);
                }
            } else {
                partial(data, key);
            }
            if let Some(row) = rows.first() {
                if key == "releases" {
                    data["release"] = json!(files::clean(
                        row["tag_name"].as_str().unwrap_or_default(),
                        120
                    ));
                    data["last_release_at"] = row["published_at"].clone();
                    data["prerelease"] = row["prerelease"].clone();
                    if let Some(s) = row["body"].as_str() {
                        data["release_notes"] = json!(files::clean(s, 1000));
                    }
                } else if key == "commits" {
                    data["last_commit_at"] = row["commit"]["committer"]["date"].clone();
                    data["head_sha"] = row["sha"].clone();
                    if let Some(tree) = row["commit"]["tree"]["sha"]
                        .as_str()
                        .filter(|s| files::valid_sha(s))
                    {
                        data["tree_sha"] = json!(tree);
                    }
                }
            }
        }
        for (key, path) in [
            ("active_contributors", "commits?per_page=100"),
            (
                "stale_issues",
                "issues?state=open&sort=updated&direction=asc&per_page=100",
            ),
            (
                "pr_close_hours",
                "pulls?state=closed&sort=updated&direction=desc&per_page=50",
            ),
        ] {
            let Ok((Value::Array(rows), headers)) =
                self.http.json_headers(&format!("{root}/{path}")).await
            else {
                partial(data, key);
                continue;
            };
            sample(data, key, &rows, p.fetched_at);
            if key == "active_contributors" && !headers.contains_key(LINK) {
                activity::complete_history(data, &rows, p.fetched_at);
            }
        }
        if let Some(sha) = data["head_sha"]
            .as_str()
            .filter(|s| files::valid_sha(s))
            .map(str::to_owned)
        {
            let tree = data["tree_sha"].as_str().unwrap_or(&sha).to_owned();
            if self
                .files(root, &tree, data, &mut p.documents)
                .await
                .is_err()
            {
                partial(data, "tree");
            }
            if data["ci"] == true {
                match self
                    .http
                    .json(&format!("{root}/actions/runs?head_sha={sha}&per_page=1"))
                    .await
                {
                    Ok(resp) => {
                        if let Some(s) = resp["workflow_runs"][0]["conclusion"]
                            .as_str()
                            .or_else(|| resp["workflow_runs"][0]["status"].as_str())
                        {
                            data["ci_state"] = json!(s);
                        }
                    }
                    Err(_) => partial(data, "ci_state"),
                }
            }
        } else {
            partial(data, "head_sha");
        }
        activity::collect(&self.http, root, data, p.fetched_at).await;
        Ok(p)
    }
}

fn sample(data: &mut Value, key: &str, rows: &[Value], now: DateTime<Utc>) {
    match key {
        "active_contributors" => {
            let ids: HashSet<_> = rows
                .iter()
                .filter(|r| {
                    time(&r["commit"]["committer"]["date"])
                        .is_some_and(|t| t >= now - Duration::days(30) && t <= now)
                        && r["author"]["type"] != "Bot"
                })
                .filter_map(|r| r["author"]["id"].as_u64())
                .collect();
            data["commit_sample"] = json!(rows.len());
            if !ids.is_empty()
                || rows.iter().all(|r| {
                    time(&r["commit"]["committer"]["date"])
                        .is_some_and(|t| t < now - Duration::days(30))
                })
            {
                data[key] = json!(ids.len());
            }
        }
        "stale_issues" => {
            let issue_dates: Vec<_> = rows
                .iter()
                .filter(|r| r.get("pull_request").is_none())
                .filter_map(|r| time(&r["updated_at"]))
                .collect();
            data["issue_sample"] = json!(issue_dates.len());
            if issue_dates.is_empty() && data["issues"] != 0 {
                return;
            }
            data[key] = json!(
                issue_dates
                    .into_iter()
                    .filter(|d| *d < now - Duration::days(90))
                    .count()
            );
        }
        "pr_close_hours" => {
            let mut hours: Vec<_> = rows
                .iter()
                .filter_map(|r| {
                    let diff = time(&r["closed_at"])? - time(&r["created_at"])?;
                    (diff >= Duration::zero()).then_some(diff.num_seconds() as f64 / 3600.0)
                })
                .collect();
            hours.sort_by(f64::total_cmp);
            let n = hours.len();
            data["closed_pr_sample"] = json!(n);
            if n > 0 {
                data[key] = json!((hours[(n - 1) / 2] + hours[n / 2]) / 2.0);
            }
        }
        _ => {}
    }
}

#[async_trait::async_trait]
impl SourceCollector for Github {
    async fn collect(&self, query: &Query) -> Result<Vec<RawProject>> {
        if query.limit == 0 {
            return Ok(vec![]);
        }
        let now = Utc::now().date_naive();
        let min = query.min_age.clamp(0, 36500);
        let max = if query.max_age > 0 {
            query.max_age.min(36500)
        } else if query.mode == "trending" {
            3650
        } else {
            30
        };
        ensure!(max >= min, "invalid age window");
        // GitHub rejects dates before 1970 with HTTP 422, including the
        // century-wide age range used by profiles without an upper bound.
        let since =
            (now - Duration::days(max)).max(chrono::NaiveDate::from_ymd_opt(1970, 1, 1).unwrap());
        let until = now - Duration::days(min);
        if until < since {
            return Ok(vec![]);
        }
        let window = format!("created:{since}..{until}");
        let (sort, signal) = match query.mode.as_str() {
            "trending" => (
                "updated",
                format!("stars:>=5 pushed:>={}", now - Duration::days(3)),
            ),
            "monitor" => ("updated", String::new()),
            "first" => ("updated", "stars:1..5".into()),
            _ => ("stars", String::new()),
        };
        let term = format!("{} is:public archived:false {window} {signal}", query.term);
        let mut url = Url::parse(&format!("{}/search/repositories", self.base))?;
        url.query_pairs_mut()
            .append_pair("q", term.trim())
            .append_pair("sort", sort)
            .append_pair("order", "desc")
            .append_pair("per_page", &query.limit.min(100).to_string());
        let result = self.http.json(url.as_str()).await?;
        let items = result["items"]
            .as_array()
            .context("invalid GitHub search response")?;
        let mut out = Vec::new();
        for item in items.iter().take(query.limit) {
            let mut p = project(item, url.as_str())?;
            if result["incomplete_results"] == true {
                partial(&mut p.data, "search");
            }
            out.push(p);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path, query_param},
    };
    #[test]
    fn names_and_public_only() {
        for n in ["x", "x/../secret", "x/%2f", "x/..", "/y", "x/y?z"] {
            assert!(!valid_name(n));
        }
        assert!(project(&json!({"private":true,"full_name":"x/y"}), "source").is_err());
    }
    #[test]
    fn last_link_is_total() {
        let mut headers = HeaderMap::new();
        headers.insert(LINK,r#"<https://api.github.com/a?per_page=1&page=2>; rel="next", <https://api.github.com/a?per_page=1&page=17>; rel="last""#.parse().unwrap());
        assert_eq!(total(&headers, &[json!({})]), Some(17));
        headers.insert(
            LINK,
            r#"<https://api.github.com/a?page=2>; rel="next""#.parse().unwrap(),
        );
        assert_eq!(total(&headers, &[json!({})]), None);
    }
    #[tokio::test]
    async fn release_signal() -> Result<()> {
        let m = MockServer::start().await;
        Mock::given(path("/events")).respond_with(ResponseTemplate::new(200).set_body_json(json!([
           {"type":"ReleaseEvent","public":true,"repo":{"name":"a/b"},"created_at":"2026-12-01T00:00:00Z"},
           {"type":"WatchEvent","public":false,"repo":{"name":"x/y"},"created_at":"2026-12-01T00:00:00Z"}]))).mount(&m).await;
        let events = Github::new(Http::new()?, &m.uri()).signals().await?;
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].1, "release");
        Ok(())
    }
    #[tokio::test]
    async fn github_age_window_respects_epoch() -> Result<()> {
        let server = MockServer::start().await;
        Mock::given(path("/search/repositories"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items":[]})))
            .expect(1)
            .mount(&server)
            .await;
        let gh = Github::new(Http::new()?, &server.uri());
        let mut query = Query {
            limit: 5,
            max_age: 36500,
            ..Default::default()
        };
        gh.collect(&query).await?;
        let requests = server.received_requests().await.unwrap();
        assert!(
            requests[0]
                .url
                .query_pairs()
                .any(|(k, v)| k == "q" && v.contains("created:1970-01-01.."))
        );
        query.min_age = 36499;
        assert!(gh.collect(&query).await?.is_empty());
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
        Ok(())
    }
    #[tokio::test]
    async fn public_search_and_partial_detail() -> Result<()> {
        let server = MockServer::start().await;
        let repo = json!({"full_name":"x/y","private":false,"stargazers_count":52,"watchers_count":52,"subscribers_count":2,"open_issues_count":5});
        Mock::given(method("GET"))
            .and(path("/search/repositories"))
            .and(query_param("per_page", "3"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items":[repo]})))
            .mount(&server)
            .await;
        Mock::given(path("/repos/x/y"))
            .respond_with(ResponseTemplate::new(200).set_body_json(repo))
            .mount(&server)
            .await;
        Mock::given(path("/repos/x/y/pulls"))
            .and(query_param("state", "open"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([{}])))
            .mount(&server)
            .await;
        let gh = Github::new(Http::new()?, &server.uri());
        let list = gh
            .collect(&Query {
                limit: 3,
                ..Default::default()
            })
            .await?;
        assert_eq!(list[0].data["watchers"], 2);
        let d = gh.detail("x/y").await?.data;
        assert_eq!(d["issues"], 4);
        assert_eq!(d["prs"], 1);
        assert!(d.get("releases").is_none());
        assert!(d["partial_errors"].is_array());
        Ok(())
    }
}
