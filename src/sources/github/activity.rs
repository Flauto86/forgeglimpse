//! Rolling activity on the same snapshot clock as repository metadata.
//! Only publish totals for windows fully covered by the response.
use super::{files, partial, time, total};
use crate::http::Http;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use reqwest::header::{HeaderMap, LINK};
use serde_json::{Value, json};
use std::collections::HashSet;

const PERIODS: [i64; 2] = [7, 30];
const MAX_PR_PAGES: usize = 3;

// The contributor sample sometimes contains the entire default branch. Reuse
// it only if its length agrees with the separate commit count and head SHA.
pub(super) fn complete_history(data: &mut Value, rows: &[Value], now: DateTime<Utc>) {
    if data["commits"].as_u64() != Some(rows.len() as u64)
        || rows.first().is_some_and(|r| r["sha"] != data["head_sha"])
    {
        return;
    }
    let mut seen = HashSet::new();
    let Some(dates) = rows
        .iter()
        .map(|row| {
            let sha = row["sha"].as_str()?;
            if !files::valid_sha(sha) || !seen.insert(sha) {
                return None;
            }
            time(&row["commit"]["committer"]["date"])
        })
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    for days in PERIODS {
        let from = now - Duration::days(days);
        let count = dates.iter().filter(|&&d| d >= from && d <= now).count();
        data[format!("activity_commits_{days}d")] = json!(count);
    }
}

async fn commits(
    http: &Http,
    root: &str,
    head: Option<&str>,
    now: DateTime<Utc>,
    days: i64,
) -> Option<u64> {
    let since = (now - Duration::days(days)).to_rfc3339_opts(SecondsFormat::Secs, true);
    let until = now.to_rfc3339_opts(SecondsFormat::Secs, true);
    let sha = head.map(|sha| format!("sha={sha}&")).unwrap_or_default();
    let url = format!("{root}/commits?{sha}since={since}&until={until}&per_page=1");
    let (body, headers) = http.json_headers(&url).await.ok()?;
    let rows = body.as_array()?;
    match rows.as_slice() {
        [] if !headers.contains_key(LINK) => Some(0),
        [row] if row["sha"].as_str().is_some_and(files::valid_sha) => {
            total(&headers, rows).filter(|&n| n > 0)
        }
        _ => None,
    }
}

// We never follow arbitrary Link URLs. A later request uses the original
// endpoint and the next numeric page, and checks for overlapping results.
fn has_next(headers: &HeaderMap, page: usize) -> Option<bool> {
    let Some(link) = headers.get(LINK) else {
        return Some(false);
    };
    let link = link.to_str().ok()?;
    if link.contains("rel=\"next\"") {
        Some(true)
    } else if page > 1 && link.contains("rel=\"prev\"") && !link.contains("rel=\"last\"") {
        Some(false)
    } else {
        None
    }
}

#[derive(Default)]
struct Pulls {
    seen: HashSet<u64>,
    oldest: Option<DateTime<Utc>>,
    counts: [usize; 2],
}

impl Pulls {
    fn add(&mut self, rows: &[Value], now: DateTime<Utc>) -> Option<()> {
        for row in rows {
            let t = time(&row["created_at"])?;
            if self.oldest.is_some_and(|prev| t > prev)
                || !self.seen.insert(row["number"].as_u64()?)
            {
                return None;
            }
            self.oldest = Some(t);
            for (count, days) in self.counts.iter_mut().zip(PERIODS) {
                if t <= now && t >= now - Duration::days(days) {
                    *count += 1;
                }
            }
        }
        Some(())
    }
}

async fn pulls(http: &Http, root: &str, data: &mut Value, now: DateTime<Utc>) -> Option<()> {
    let mut pulls = Pulls::default();
    for page in 1..=MAX_PR_PAGES {
        let url =
            format!("{root}/pulls?state=all&sort=created&direction=desc&per_page=100&page={page}");
        let (body, headers) = http.json_headers(&url).await.ok()?;
        let rows = body.as_array()?;
        let next = has_next(&headers, page)?;
        if rows.len() > 100 || (next && rows.len() != 100) || (rows.is_empty() && page > 1) {
            return None;
        }
        pulls.add(rows, now)?;
        // Crossing a cutoff proves completeness even when the 30-day window
        // will need another page. Keep that 7-day total if a later call fails.
        for (count, days) in pulls.counts.iter().zip(PERIODS) {
            if !next || pulls.oldest.is_some_and(|t| t < now - Duration::days(days)) {
                data[format!("activity_prs_{days}d")] = json!(count);
            }
        }
        if data["activity_prs_30d"].is_number() {
            return Some(());
        }
    }
    None
}

pub(super) async fn collect(http: &Http, root: &str, data: &mut Value, now: DateTime<Utc>) {
    if data["activity_commits_30d"].is_null()
        && let Some(head) = data["head_sha"]
            .as_str()
            .filter(|s| files::valid_sha(s))
            .map(str::to_owned)
    {
        windows(http, root, data, now, Some(&head)).await;
    } else if pulls(http, root, data, now).await.is_none() {
        partial(data, "activity_prs");
    }
}

// Without a pinned head GitHub uses the default branch. The same upper
// timestamp bounds both queries, excluding commits after the metadata read.
pub(super) async fn windows(
    http: &Http,
    root: &str,
    data: &mut Value,
    now: DateTime<Utc>,
    head: Option<&str>,
) {
    for days in PERIODS {
        if let Some(n) = commits(http, root, head, now, days).await {
            data[format!("activity_commits_{days}d")] = json!(n);
        } else {
            partial(data, &format!("activity_commits_{days}d"));
        }
    }
    if pulls(http, root, data, now).await.is_none() {
        partial(data, "activity_prs");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::github::Github;
    use anyhow::Result;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{path, query_param},
    };

    const HEAD: &str = "1234567890123456789012345678901234567890";

    fn snapshot() -> DateTime<Utc> {
        "2026-12-21T00:00:00Z".parse().unwrap()
    }

    #[test]
    fn complete_small_history_only() {
        let now = snapshot();
        let mut data = json!({"commits":4, "head_sha":HEAD});
        let mut rows: Vec<_> = [1, 7, 28, 31]
            .into_iter()
            .map(|age| json!({"sha":format!("{age:040x}"),"commit":{"committer":{"date":now-Duration::days(age)}}}))
            .collect();
        rows[0]["sha"] = json!(HEAD);
        complete_history(&mut data, &rows[..3], now);
        assert!(data.get("activity_commits_7d").is_none());
        let mut duplicate = rows.clone();
        duplicate[1]["sha"] = json!(HEAD);
        complete_history(&mut data, &duplicate, now);
        assert!(data.get("activity_commits_7d").is_none());
        rows[3]["commit"]["committer"]["date"] = json!("unknown");
        complete_history(&mut data, &rows, now);
        assert!(data.get("activity_commits_30d").is_none());
        rows[3]["commit"]["committer"]["date"] = json!(now - Duration::days(31));
        complete_history(&mut data, &rows, now);
        assert_eq!(data["activity_commits_7d"], 2);
        assert_eq!(data["activity_commits_30d"], 3);
    }

    #[tokio::test]
    async fn filtered_commits_and_all_pull_states() -> Result<()> {
        let server = MockServer::start().await;
        let http = Http::new()?;
        for (since, links) in [
            (
                "2026-12-14T00:00:00Z",
                r#"<https://api.github.com/commits?page=2>; rel="next", <https://api.github.com/commits?page=31>; rel="last""#,
            ),
            (
                "2026-11-21T00:00:00Z",
                r#"<https://api.github.com/commits?page=2>; rel="next""#,
            ),
        ] {
            Mock::given(path("/commits"))
                .and(query_param("sha", HEAD))
                .and(query_param("per_page", "1"))
                .and(query_param("since", since))
                .and(query_param("until", "2026-12-21T00:00:00Z"))
                .respond_with(
                    ResponseTemplate::new(200)
                        .insert_header("Link", links)
                        .set_body_json(json!([{"sha":HEAD}])),
                )
                .expect(1)
                .mount(&server)
                .await;
        }
        Mock::given(path("/pulls")).and(query_param("state","all"))
            .and(query_param("sort","created")).and(query_param("direction","desc"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([
                {"number":5,"created_at":"2026-12-21T00:00:01Z","state":"open"},
                {"number":4,"created_at":"2026-12-20T00:00:00Z","state":"closed"},
                {"number":3,"created_at":"2026-12-19T00:00:00Z","state":"open"},
                {"number":2,"created_at":"2026-12-05T00:00:00Z","state":"closed","merged_at":"2026-12-10T00:00:00Z"},
                {"number":1,"created_at":"2026-10-21T00:00:00Z","state":"open"}
            ]))).expect(1).mount(&server).await;
        let mut data = json!({"head_sha":HEAD,"commits":150,"prs":7});
        collect(&http, &server.uri(), &mut data, snapshot()).await;
        assert_eq!(data["activity_commits_7d"], 31);
        assert!(data.get("activity_commits_30d").is_none());
        assert_eq!(data["partial_errors"], json!(["activity_commits_30d"]));
        assert_eq!(data["activity_prs_7d"], 2);
        assert_eq!(data["activity_prs_30d"], 3);
        assert_eq!(data["prs"], 7);
        assert_eq!(data["commits"], 150);
        Ok(())
    }

    #[tokio::test]
    async fn keep_only_proven_windows_when_later_page_fails() -> Result<()> {
        let server = MockServer::start().await;
        let rows: Vec<_> = (1..=100)
            .map(|i| json!({"number":i,"created_at":snapshot()-Duration::hours(2*i)}))
            .collect();
        Mock::given(path("/pulls"))
            .and(query_param("page", "1"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header(
                        "Link",
                        r#"<https://api.github.com/pulls?page=2>; rel="next""#,
                    )
                    .set_body_json(rows),
            )
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(path("/pulls"))
            .and(query_param("page", "2"))
            .respond_with(ResponseTemplate::new(403))
            .expect(1)
            .mount(&server)
            .await;
        let mut data = json!({});
        collect(&Http::new()?, &server.uri(), &mut data, snapshot()).await;
        assert_eq!(data["activity_prs_7d"], 84);
        assert!(data.get("activity_prs_30d").is_none());
        assert_eq!(data["partial_errors"], json!(["activity_prs"]));
        Ok(())
    }

    #[test]
    fn invalid_or_repeated_pull_is_not_a_complete_page() {
        let now = snapshot();
        let mut pulls = Pulls::default();
        let pr = json!({"number":1,"created_at":now});
        assert!(pulls.add(std::slice::from_ref(&pr), now).is_some());
        assert!(pulls.add(&[pr], now).is_none());
        assert!(pulls.add(&[json!({"number":2})], now).is_none());
        assert!(
            pulls
                .add(
                    &[json!({"number":3,"created_at":now+Duration::seconds(1)})],
                    now
                )
                .is_none()
        );
    }

    #[tokio::test]
    async fn detail_distinguishes_no_pulls_from_unavailable_commits() -> Result<()> {
        let server = MockServer::start().await;
        Mock::given(path("/repos/x/y"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"full_name":"x/y","private":false})),
            )
            .mount(&server)
            .await;
        Mock::given(path("/repos/x/y/pulls"))
            .and(query_param("state", "all"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .expect(1)
            .mount(&server)
            .await;
        let repo = Github::new(Http::new()?, &server.uri())
            .detail("x/y")
            .await?;
        assert_eq!(repo.data["activity_prs_7d"], 0);
        assert_eq!(repo.data["activity_prs_30d"], 0);
        assert!(repo.data.get("activity_commits_7d").is_none());
        Ok(())
    }
}
