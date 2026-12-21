//! Non-GitHub adapters. API URLs are constants except for the operator's RSS feed list.
//! Repository links from search results are identifiers only and never fetched here.
mod codeberg;
mod crates;
mod dockerhub;
mod gitlab;
mod hn;
mod huggingface;
pub(crate) mod npm;
mod pypi;
mod reddit;
mod rss;

use crate::{
    http::Http,
    model::{Query, RawProject, SourceCollector},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use url::Url;

pub fn build(source: &str, http: Http, rss: &[String]) -> Result<Box<dyn SourceCollector>> {
    let (id, base) = match source {
        "gitlab" => ("gitlab", "https://gitlab.com/api/v4/projects"),
        "codeberg" => ("codeberg", "https://codeberg.org/api/v1/repos/search"),
        "huggingface" => ("huggingface", "https://huggingface.co/api/models"),
        "crates" => ("crates", "https://crates.io/api/v1/crates"),
        "pypi" => ("pypi", "https://pypi.org/rss/packages.xml"),
        "npm" => ("npm", "https://registry.npmjs.org"),
        "dockerhub" => (
            "dockerhub",
            "https://hub.docker.com/v2/search/repositories/",
        ),
        "hn" => ("hn", "https://hn.algolia.com/api/v1/search_by_date"),
        "reddit" => ("reddit", "https://oauth.reddit.com/search"),
        "rss" => ("rss", ""),
        _ => bail!("unknown source"),
    };
    Ok(Box::new(Adapter {
        id,
        http,
        base: base.into(),
        feeds: rss.to_vec(),
    }))
}
fn endpoint(source: &str, name: &str) -> Result<String> {
    ensure!(
        valid_path(name) || source == "npm" && npm::valid_name(name),
        "invalid source name"
    );
    let url = match source {
        "gitlab" => format!(
            "https://gitlab.com/api/v4/projects/{}",
            name.replace('/', "%2F")
        ),
        "codeberg" => format!("https://codeberg.org/api/v1/repos/{name}"),
        "huggingface" => format!("https://huggingface.co/api/models/{name}"),
        "crates" if valid_part(name) => format!("https://crates.io/api/v1/crates/{name}"),
        "pypi" if valid_part(name) => format!("https://pypi.org/pypi/{name}/json"),
        "npm" if npm::valid_name(name) => format!(
            "https://registry.npmjs.org/{}/latest",
            name.replace('/', "%2F")
        ),
        "dockerhub" => format!(
            "https://hub.docker.com/v2/repositories/{}/{}/",
            name.split_once('/').map(|x| x.0).unwrap_or("library"),
            name.rsplit('/').next().unwrap_or(name)
        ),
        _ => bail!("unsupported identity"),
    };
    Ok(url)
}
pub async fn refresh(http: &Http, source: &str, name: &str, canonical: &str) -> Result<RawProject> {
    let url = endpoint(source, name)?;
    let mut v = http.json(&url).await?;
    let mut r = match source {
        "gitlab" => gitlab::parse(&v, &url),
        "codeberg" => codeberg::parse(&v, &url),
        "huggingface" => huggingface::parse(&v, &url),
        "crates" => crates::parse(&v["crate"], &url),
        "dockerhub" if v["name"] == name.rsplit('/').next().unwrap_or(name) => {
            v["repo_name"] = json!(name);
            v["is_official"] = json!(v["namespace"] == "library");
            v["short_description"] = v["description"].clone();
            dockerhub::parse(&v, &url)
        }
        "npm" if v["name"] == name => {
            let mut p = RawProject::new(
                source,
                name,
                &format!("https://www.npmjs.com/package/{name}"),
                &url,
            );
            npm::enrich(&mut p, &v);
            Some(p)
        }
        "pypi" if v["info"].is_object() => {
            let mut p = RawProject::new(
                source,
                name,
                &format!("https://pypi.org/project/{name}/"),
                &url,
            );
            p.data = json!({"language":"Python","package_url":p.url});
            copy(
                &mut p,
                &v["info"],
                &[
                    ("release", "version"),
                    ("description", "summary"),
                    ("license", "license_expression"),
                    ("requires_python", "requires_python"),
                ],
            );
            if let Some(link) = v["info"]["project_urls"].as_object().and_then(|links| {
                links
                    .values()
                    .filter_map(Value::as_str)
                    .filter_map(repository)
                    .find(|u| crate::store::canonical(u).ok().as_deref() == Some(canonical))
            }) {
                p.url = link
            }
            Some(p)
        }
        _ => None,
    }
    .context("watch metadata unavailable")?;
    if r.data["package_url"]
        .as_str()
        .and_then(|s| crate::store::canonical(s).ok())
        .as_deref()
        == Some(canonical)
    {
        r.url = canonical.to_string()
    }
    ensure!(
        crate::store::canonical(&r.url)? == canonical,
        "watch identity changed"
    );
    Ok(r)
}
#[test]
fn refresh_urls() {
    assert!(
        endpoint("npm", "@org/example")
            .unwrap()
            .ends_with("@org%2Fexample/latest")
    );
    assert!(
        endpoint("dockerhub", "alpine")
            .unwrap()
            .ends_with("library/alpine/")
    );
    assert!(endpoint("pypi", "../test").is_err());
    assert!(
        endpoint("gitlab", "group/sub/repo")
            .unwrap()
            .ends_with("group%2Fsub%2Frepo")
    );
}
struct Adapter {
    id: &'static str,
    base: String,
    http: Http,
    feeds: Vec<String>,
}
#[async_trait::async_trait]
impl SourceCollector for Adapter {
    async fn collect(&self, query: &Query) -> Result<Vec<RawProject>> {
        let mut q = query.clone();
        q.limit = q.limit.min(100);
        if q.limit == 0 {
            return Ok(vec![]);
        }
        q.term = q.term.trim().to_string();
        let mut results = match self.id {
            "gitlab" => gitlab::collect(self, &q).await,
            "codeberg" => codeberg::collect(self, &q).await,
            "huggingface" => huggingface::collect(self, &q).await,
            "crates" => crates::collect(self, &q).await,
            "pypi" => pypi::collect(self, &q).await,
            "npm" => npm::collect(self, &q).await,
            "dockerhub" => dockerhub::collect(self, &q).await,
            "hn" => hn::collect(self, &q).await,
            "reddit" => reddit::collect(self, &q).await,
            "rss" => rss::collect(self, &q).await,
            _ => bail!("unknown source"),
        }?;
        results.retain(|p| {
            if let Some(t) = p.data["created_at"]
                .as_str()
                .and_then(|s| s.parse::<chrono::DateTime<chrono::Utc>>().ok())
            {
                let age = (p.fetched_at - t).num_days();
                return age >= q.min_age && (q.max_age <= 0 || age <= q.max_age);
            }
            q.min_age <= 0
        });
        results.truncate(q.limit);
        Ok(results)
    }
}
impl Adapter {
    fn url(&self, params: &[(&str, &str)]) -> Result<Url> {
        let mut url = Url::parse(&self.base)?;
        url.query_pairs_mut()
            .extend_pairs(params.iter().copied().filter(|(_, v)| !v.is_empty()));
        Ok(url)
    }
    async fn list(
        &self,
        q: &Query,
        params: &[(&str, &str)],
        key: &str,
        parse: fn(&Value, &str) -> Option<RawProject>,
    ) -> Result<Vec<RawProject>> {
        let url = self.url(params)?;
        let response = self.http.json(url.as_str()).await?;
        let rows = response
            .pointer(key)
            .and_then(Value::as_array)
            .context("invalid result list")?;
        let projects: Vec<_> = rows
            .iter()
            .filter_map(|v| parse(v, url.as_str()))
            .take(q.limit)
            .collect();
        ensure!(
            rows.is_empty() || !projects.is_empty(),
            "no valid public projects in response"
        );
        Ok(projects)
    }
}

pub(crate) fn valid_part(s: &str) -> bool {
    !matches!(s, "" | "." | "..")
        && s.len() <= 215
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}
pub(crate) fn valid_path(s: &str) -> bool {
    s.len() <= 512 && s.split('/').all(valid_part)
}

// Only retain repository roots. Strip fragments, query strings and the .git suffix.
// Nested GitLab namespaces are supported. Resource pages on GitHub must not become projects.
fn repository(s: &str) -> Option<String> {
    let url = Url::parse(s.trim().strip_prefix("git+").unwrap_or(s.trim())).ok()?;
    if !matches!(url.scheme(), "https" | "git" | "http")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return None;
    }
    let host = match url.host_str()? {
        "github.com" | "www.github.com" => "github.com",
        "gitlab.com" => "gitlab.com",
        "codeberg.org" => "codeberg.org",
        _ => return None,
    };
    let mut parts = url.path_segments()?;
    let owner = parts.next()?;
    let name = parts.next()?;
    if !valid_part(owner)
        || !valid_part(name)
        || matches!(
            owner.to_lowercase().as_str(),
            "topics"
                | "users"
                | "orgs"
                | "explore"
                | "search"
                | "trending"
                | "marketplace"
                | "collections"
                | "sponsors"
                | "features"
                | "settings"
                | "login"
                | "organizations"
                | "apps"
                | "about"
                | "api"
                | "assets"
        )
    {
        return None;
    }
    let mut path = format!("{owner}/{name}");
    if host == "gitlab.com" {
        for part in parts.take_while(|s| *s != "-" && !s.is_empty()) {
            path.push('/');
            path.push_str(part)
        }
    }
    let path = path.strip_suffix(".git").unwrap_or(&path);
    if !valid_path(path) {
        return None;
    }
    Some(format!("https://{host}/{path}"))
}

fn copy(p: &mut RawProject, v: &Value, fields: &[(&str, &str)]) {
    for (to, key) in fields {
        let value = &v[*key];
        if value.is_null() {
            continue;
        }
        p.data[*to] = match value {
            Value::String(s) => json!(
                s.chars()
                    .filter(|c| !c.is_control())
                    .take(if *to == "description" { 800 } else { 150 })
                    .collect::<String>()
            ),
            Value::Array(a) => json!(
                a.iter()
                    .filter_map(Value::as_str)
                    .filter(|s| s.len() <= 100)
                    .take(60)
                    .collect::<Vec<_>>()
            ),
            Value::Bool(_) | Value::Number(_) => value.clone(),
            _ => continue,
        }
    }
}
fn matches_term(q: &Query, name: &str, desc: &str) -> bool {
    let term = q.term.to_lowercase();
    term.is_empty() || name.to_lowercase().contains(&term) || desc.to_lowercase().contains(&term)
}

fn discussion(source: &str, link: &str, title: &str, evidence: &str) -> Option<RawProject> {
    let url = repository(link)?;
    let name = url.splitn(4, '/').nth(3)?;
    let mut p = RawProject::new(source, name, &url, evidence);
    p.data["description"] = json!(
        title
            .chars()
            .filter(|c| !c.is_control())
            .take(500)
            .collect::<String>()
    );
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{path, query_param},
    };
    #[test]
    fn canonical_repo() {
        assert_eq!(
            repository("git+https://github.com/Foo/bar.git#hi").as_deref(),
            Some("https://github.com/Foo/bar")
        );
        assert_eq!(
            repository("https://gitlab.com/team/sub/repo/-/issues/8").as_deref(),
            Some("https://gitlab.com/team/sub/repo")
        );
        for bad in [
            "https://github.com/orgs/team",
            "https://github.com/Org/%2fetc",
            "https://github.com.evil.test/o/x",
            "https://a@github.com/o/x",
            "file:///etc/passwd",
            "https://localhost/o/r",
        ] {
            assert!(repository(bad).is_none())
        }
    }
    #[tokio::test]
    async fn gitlab_query_and_bad_response() -> Result<()> {
        let server = MockServer::start().await;
        Mock::given(path("/projects")).and(query_param("search","a & b")).and(query_param("per_page","2"))
   .respond_with(ResponseTemplate::new(200).set_body_json(json!([{"path_with_namespace":"a/b","visibility":"public","star_count":8},{"path_with_namespace":"a/c","visibility":"private"}]))).mount(&server).await;
        Mock::given(path("/broken"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"error":"offline"})))
            .mount(&server)
            .await;
        let mut a = Adapter {
            id: "gitlab",
            base: format!("{}/projects", server.uri()),
            http: Http::new()?,
            feeds: vec![],
        };
        let q = Query {
            term: "a & b".into(),
            limit: 2,
            ..Default::default()
        };
        let rows = a.collect(&q).await?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].data["stars"], 8);
        assert_eq!(rows[0].url, "https://gitlab.com/a/b");
        assert!(rows[0].data.get("downloads").is_none());
        a.base = format!("{}/broken", server.uri());
        assert!(a.collect(&q).await.is_err());
        Ok(())
    }
}
