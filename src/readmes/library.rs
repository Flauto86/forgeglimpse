//! Bounded, read-only inspection. No links or commands from repository content are followed.
use super::fetch::cooldown;
use crate::config::PathSignals;
use crate::sources::{github::sensitive, other::valid_path};
use anyhow::Result;
use chrono::Utc;
use reqwest::{Client, Url};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};
use std::time::Duration;

pub(crate) async fn archive(
    tx: &mut PgConnection,
    id: i64,
    path: &str,
    kind: &str,
    body: &str,
    digest: &str,
    blob: Option<&str>,
) -> Result<()> {
    sqlx::query("INSERT INTO project_documents(project_id,path,kind,quality,body,digest,blob)
        VALUES($1,$2,$3,'full',$4,$5,$6)
        ON CONFLICT(project_id,path,digest,quality) DO UPDATE SET captured_at=clock_timestamp(),blob=excluded.blob")
        .bind(id).bind(path).bind(kind).bind(body).bind(digest).bind(blob).execute(tx).await?;
    Ok(())
}

// None selects the active alternatives only. Explicit requests can also
// inspect an ordinary project. Leave active host leases and retry times intact.
pub(crate) async fn architecture(db: &PgPool, id: Option<i64>) -> Result<()> {
    let mut tx = db.begin().await?;
    sqlx::query("INSERT INTO readme_hosts(site) VALUES('github.com'),('api.github.com') ON CONFLICT DO NOTHING").execute(&mut *tx).await?;
    let targets:Vec<i64>=sqlx::query_scalar("SELECT p.id FROM projects p LEFT JOIN radar_projects r ON r.project_id=p.id
        WHERE p.canonical LIKE 'https://github.com/%' AND (p.id=$1 OR ($1 IS NULL AND r.active AND
        NOT EXISTS (SELECT FROM radar_latest l WHERE l.project_id=p.id AND l.feature='' AND l.decision='reject')))")
        .bind(id).fetch_all(&mut *tx).await?;
    if !targets.is_empty() {
        // The initial library backfill can already contain thousands of trees.
        // Promote its existing rows without resetting a rate limit or lease.
        sqlx::query("UPDATE library_jobs SET architecture_requested=true,priority=-1,etag=NULL
            WHERE project_id=ANY($1) AND path='' AND due IS NOT NULL AND NOT architecture_requested")
            .bind(&targets).execute(&mut *tx).await?;
        sqlx::query("UPDATE readme_jobs SET priority=0 WHERE project_id=ANY($1) AND due IS NOT NULL AND priority>0")
            .bind(&targets).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO readme_jobs(project_id,site,priority,revision)
            SELECT id,'github.com',0,coalesce(current_data->'data'->>'pushed_at',current_data->'data'->>'updated_at') FROM projects WHERE id=ANY($1)
            ON CONFLICT(project_id) DO UPDATE SET priority=0,state='pending',failures=0,due=now(),revision=excluded.revision
            WHERE readme_jobs.due IS NULL AND (excluded.revision IS DISTINCT FROM readme_jobs.revision
             OR readme_jobs.checked_at<now()-interval '7 days')")
            .bind(&targets).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO library_jobs(project_id,site,priority,architecture_requested,revision)
            SELECT id,'api.github.com',-1,true,coalesce(current_data->'data'->>'pushed_at',current_data->'data'->>'updated_at') FROM projects WHERE id=ANY($1)
            ON CONFLICT(project_id,path) DO UPDATE SET priority=-1,architecture_requested=true,revision=excluded.revision,state='pending',failures=0,due=now(),etag=NULL
            WHERE library_jobs.due IS NULL AND ($2 OR NOT library_jobs.architecture_requested OR library_jobs.revision IS DISTINCT FROM excluded.revision
                OR library_jobs.checked_at<now()-interval '7 days')")
            .bind(&targets).bind(id.is_some()).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn enqueue_library(db: &PgPool) -> Result<(i64, i64)> {
    super::enqueue(db).await?;
    let mut tx = db.begin().await?;
    sqlx::query("INSERT INTO readme_hosts(site) VALUES('api.github.com') ON CONFLICT DO NOTHING")
        .execute(&mut *tx)
        .await?;
    // The old cache only held cleaned prose. Never label that as original Markdown.
    sqlx::query("INSERT INTO project_documents(project_id,path,kind,quality,body,digest,captured_at)
        SELECT p.id,'README','readme','excerpt',doc,coalesce(j.digest,md5(doc)),coalesce(j.checked_at,p.last_seen)
        FROM projects p JOIN readme_jobs j ON p.id=j.project_id
        CROSS JOIN LATERAL (SELECT coalesce(j.excerpt,p.current_data->'data'->>'readme') doc) d
        WHERE length(doc) BETWEEN 1 AND 3500 AND doc<>'[скрыто из-за возможных секретов]'
        AND NOT EXISTS(SELECT 1 FROM project_documents a WHERE a.project_id=p.id AND a.path='README')
        ON CONFLICT DO NOTHING").execute(&mut *tx).await?;
    // A conditional 304 cannot recover the missing tail. Only expand capped legacy entries once.
    sqlx::query("UPDATE readme_jobs j SET expanding=true,due=coalesce(j.due,now()),
        failures=CASE WHEN j.due IS NULL THEN 0 ELSE j.failures END,
        state=CASE WHEN j.due IS NULL THEN 'pending' ELSE j.state END
        FROM project_documents a WHERE a.project_id=j.project_id AND a.path='README' AND a.quality='excerpt'
        AND length(a.body)=3500 AND NOT j.expanding
        AND NOT EXISTS(SELECT 1 FROM project_documents b WHERE b.project_id=j.project_id AND b.path='README' AND b.quality='full')").execute(&mut *tx).await?;
    sqlx::query("INSERT INTO library_jobs(project_id,site,priority,revision)
      SELECT p.id,CASE WHEN j.site='github.com' THEN 'api.github.com' ELSE j.site END,
       CASE WHEN w.canonical IS NOT NULL THEN 0 WHEN p.score?'profile_matches' THEN 1
         WHEN 'music'=ANY(p.matches) THEN 2 WHEN cardinality(p.matches)>0 THEN 3 ELSE 4 END,
       coalesce(p.current_data->'data'->>'pushed_at',p.current_data->'data'->>'updated_at',p.current_data->'data'->>'release')
      FROM projects p JOIN readme_jobs j ON j.project_id=p.id LEFT JOIN watchlist w USING(canonical)
      WHERE j.site IN ('github.com','gitlab.com','codeberg.org','huggingface.co')
      ON CONFLICT(project_id,path) DO UPDATE SET due=now(),revision=excluded.revision,
          priority=excluded.priority,state='pending',failures=0
      WHERE library_jobs.due IS NULL AND ((excluded.revision IS NOT NULL AND library_jobs.revision IS DISTINCT FROM excluded.revision)
       OR (library_jobs.site='codeberg.org' AND library_jobs.http_status=301 AND library_jobs.state IN ('unavailable','unsupported'))
       OR library_jobs.checked_at<now()-interval '7 days')").execute(&mut *tx).await?;
    let counts = sqlx::query_as(
        "SELECT (SELECT count(*) FROM readme_jobs WHERE due IS NOT NULL),
        (SELECT count(*) FROM library_jobs WHERE due IS NOT NULL AND kind='tree')",
    )
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(counts)
}

#[derive(sqlx::FromRow)]
struct Task {
    architecture_requested: bool,
    project_id: i64,
    site: String,
    canonical: String,
    path: String,
    kind: String,
    priority: i32,
    failures: i32,
    blob: Option<String>,
    etag: Option<String>,
    revision: Option<String>,
}
impl Task {
    fn endpoint(&self) -> Option<Url> {
        let (host, repo) = self.canonical.strip_prefix("https://")?.split_once('/')?;
        if !valid_path(repo)
            || (host != "huggingface.co" && !repo.contains('/'))
            || (host != "gitlab.com" && repo.matches('/').count() > 1)
        {
            return None;
        }
        let tree = self.path.is_empty();
        if !tree && !safe_path(&self.path) {
            return None;
        }
        let url = match (host, self.site.as_str(), tree) {
            ("github.com", "api.github.com", true) => {
                format!("https://api.github.com/repos/{repo}/git/trees/HEAD?recursive=1")
            }
            ("github.com", "github.com", false) => format!(
                "https://raw.githubusercontent.com/{repo}/HEAD/{}",
                encoded(&self.path, false)
            ),
            ("gitlab.com", "gitlab.com", true) => format!(
                "https://gitlab.com/api/v4/projects/{}/repository/tree?recursive=true&per_page=100",
                encoded(repo, true)
            ),
            ("gitlab.com", "gitlab.com", false) => format!(
                "https://gitlab.com/api/v4/projects/{}/repository/files/{}/raw?ref=HEAD",
                encoded(repo, true),
                encoded(&self.path, true)
            ),
            ("codeberg.org", "codeberg.org", true) => {
                format!("https://codeberg.org/api/v1/repos/{repo}/git/trees/HEAD?recursive=true")
            }
            ("codeberg.org", "codeberg.org", false) => format!(
                "https://codeberg.org/api/v1/repos/{repo}/raw/{}",
                encoded(&self.path, false)
            ),
            ("huggingface.co", "huggingface.co", true) => {
                format!("https://huggingface.co/api/models/{repo}/tree/main?recursive=true")
            }
            ("huggingface.co", "huggingface.co", false) => format!(
                "https://huggingface.co/{repo}/raw/main/{}",
                encoded(&self.path, false)
            ),
            _ => return None,
        };
        Url::parse(&url).ok()
    }
}
fn encoded(s: &str, slash: bool) -> String {
    s.bytes()
        .map(|c| {
            if c.is_ascii_alphanumeric() || b"._-~".contains(&c) || (!slash && c == b'/') {
                (c as char).to_string()
            } else {
                format!("%{c:02X}")
            }
        })
        .collect()
}
fn safe_path(s: &str) -> bool {
    s.len() <= 500
        && !s.contains(['\\', '%', '?', '#'])
        && !s.chars().any(char::is_control)
        && s.split('/').all(|part| !matches!(part, "" | "." | ".."))
        && !sensitive(s)
}
fn signals<'a>(p: &str, rules: &'a PathSignals) -> Vec<&'a str> {
    rules
        .iter()
        .filter(|(_, keys)| keys.iter().any(|k| p.contains(k)))
        .map(|(label, _)| label.as_str())
        .collect()
}
fn file_kind(p: &str, signal: bool, deep: bool) -> Option<(&'static str, u8)> {
    let name = p.rsplit('/').next()?;
    if p.split('/').any(|s| {
        matches!(
            s,
            "node_modules"
                | "vendor"
                | "third_party"
                | ".git"
                | "dist"
                | "target"
                | "build"
                | "venv"
                | ".venv"
        )
    }) {
        return None;
    }
    if deep
        && matches!(
            p,
            "cargo.toml"
                | "pubspec.yaml"
                | "package.json"
                | "pyproject.toml"
                | "go.mod"
                | "pom.xml"
                | "composer.json"
                | "gemfile"
                | "requirements.txt"
                | "build.gradle"
                | "build.gradle.kts"
                | "dockerfile"
                | "compose.yaml"
                | "compose.yml"
                | "docker_compose.yml"
                | "docker_compose.yaml"
        )
    {
        return Some(("source", 0));
    }
    if deep
        && matches!(
            p,
            "src/main.rs"
                | "src/lib.rs"
                | "src/index.ts"
                | "src/index.js"
                | "src/main.ts"
                | "src/main.py"
                | "main.py"
                | "app.py"
                | "main.go"
                | "index.js"
                | "server.js"
                | "manage.py"
                | "program.cs"
                | "index.ts"
                | "src/app.ts"
        )
    {
        return Some(("source", 1));
    }
    if deep
        && let Some((stem, ext)) = name.rsplit_once('.')
        && matches!(
            ext,
            "py" | "go"
                | "js"
                | "jsx"
                | "ts"
                | "tsx"
                | "cs"
                | "rs"
                | "kt"
                | "java"
                | "rb"
                | "php"
                | "dart"
                | "swift"
        )
        && matches!(
            stem,
            "routes"
                | "router"
                | "api"
                | "db"
                | "database"
                | "models"
                | "storage"
                | "worker"
                | "jobs"
                | "tasks"
                | "queue"
                | "urls"
                | "views"
                | "app"
                | "main"
                | "server"
                | "index"
                | "cli"
                | "lib"
                | "web"
                | "repository"
                | "service"
                | "controller"
                | "handlers"
                | "store"
                | "schema"
                | "pipeline"
        )
    {
        return Some(("source", 2));
    }
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    if matches!(ext, "md" | "rst" | "mdx" | "txt" | "adoc" | "markdown" | "") {
        let base = name.split('.').next()?;
        if !p.contains('/') && matches!(name, "readme.md" | "readme.rst" | "readme" | "readme.txt")
        {
            return Some(("root", 0));
        }
        if matches!(
            base,
            "architecture" | "design" | "system_design" | "overview"
        ) {
            return Some(("guide", 0));
        }
        if base.starts_with("readme") {
            return Some(("guide", if signal { 0 } else { 4 }));
        }
        if matches!(base, "changelog" | "changes" | "release_notes" | "releases") {
            return Some(("changelog", 2));
        }
        if matches!(base, "roadmap" | "todo" | "plans") {
            return Some(("roadmap", 1));
        }
        if matches!(base, "license" | "copying" | "licence" | "notice") {
            return Some(("license", 3));
        }
        if matches!(
            base,
            "install"
                | "installation"
                | "usage"
                | "quickstart"
                | "model_card"
                | "dataset_card"
                | "getting_started"
        ) {
            return Some(("guide", 2));
        }
        if p.split('/')
            .any(|s| matches!(s, "docs" | "doc" | "examples" | "documentation"))
        {
            return Some(("guide", if signal { 1 } else { 5 }));
        }
    }
    if signal
        && matches!(
            ext,
            "rs" | "py"
                | "swift"
                | "java"
                | "kt"
                | "kts"
                | "cpp"
                | "c"
                | "h"
                | "ts"
                | "tsx"
                | "ets"
                | "go"
                | "js"
                | "cs"
                | "dart"
                | "json5"
                | "yaml"
                | "yml"
        )
    {
        return Some(("source", 1));
    }
    None
}

struct Selection {
    path: String,
    kind: &'static str,
    sha: String,
    rank: u8,
}
struct Tree {
    summary: Value,
    files: Vec<Selection>,
}
fn analyze(v: &Value, more: bool, rules: &PathSignals, deep: bool) -> Option<Tree> {
    let rows = v.as_array().or_else(|| v["tree"].as_array())?;
    let mut files = vec![];
    let mut examples = vec![];
    let mut paths = vec![];
    let mut counts = std::collections::BTreeMap::new();
    let mut skipped = 0usize;
    let mut seen = 0usize;
    for row in rows {
        if !matches!(row["type"].as_str(), Some("blob" | "file")) || row["mode"] == "120000" {
            continue;
        }
        let Some(path) = row["path"].as_str().filter(|s| safe_path(s)) else {
            skipped += 1;
            continue;
        };
        seen += 1;
        if paths.len() < 4000 {
            paths.push(path)
        }
        let p = path.to_lowercase().replace('-', "_");
        let tags = signals(&p, rules);
        for tag in &tags {
            *counts.entry(*tag).or_insert(0usize) += 1
        }
        if !tags.is_empty() && examples.len() < 100 {
            examples.push(json!({"path":path,"tags":tags}))
        }
        let Some((kind, rank)) = file_kind(&p, !tags.is_empty(), deep) else {
            continue;
        };
        if row["size"].as_u64().is_some_and(|s| s > 524288) {
            skipped += 1;
            continue;
        }
        let Some(sha) = ["sha", "id", "oid"]
            .iter()
            .find_map(|k| row[*k].as_str())
            .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        else {
            skipped += 1;
            continue;
        };
        files.push(Selection {
            path: path.to_owned(),
            sha: sha.to_owned(),
            kind,
            rank,
        })
    }
    // Prefer a named driver over generic helpers in the same platform directory.
    for f in &mut files {
        let name = f.path.rsplit('/').next().unwrap_or_default().to_lowercase();
        if f.kind == "source" && !signals(&name, rules).is_empty() {
            f.rank = 0
        }
    }
    files.sort_by(|a, b| {
        (a.rank, a.path.matches('/').count(), &a.path).cmp(&(
            b.rank,
            b.path.matches('/').count(),
            &b.path,
        ))
    });
    let candidates = files.len();
    let mut code = 0;
    let mut docs = 0;
    files.retain(|f| {
        if f.kind == "source" {
            code += 1;
            code <= if deep { 12 } else { 3 }
        } else if f.kind == "root" {
            true
        } else {
            docs += 1;
            docs <= 8
        }
    });
    // The selected manifest is part of the immutable inventory, not reconstructed
    // from mutable jobs or whichever archived versions happen to be latest.
    let selected_files: Vec<_> = files
        .iter()
        .map(|f| json!({"path":f.path,"blob":f.sha,"kind":f.kind}))
        .collect();
    let summary = json!({"files":seen,"paths":paths,"paths_limited":seen>paths.len(),"signals":counts,"examples":examples,
          "incomplete":more || v["truncated"]==true, "skipped":skipped,"candidates":candidates,"selected":files.len(),"tree":v["sha"],"selected_files":selected_files});
    Some(Tree { summary, files })
}

struct Response {
    status: &'static str,
    http: Option<i32>,
    wait: i64,
    etag: Option<String>,
    tree: Option<Tree>,
    body: Option<String>,
}
impl Response {
    fn new(status: &'static str) -> Self {
        Self {
            status,
            http: None,
            wait: 0,
            etag: None,
            tree: None,
            body: None,
        }
    }
}

// The raw file endpoint follows the default branch. Check its Git object ID
// against the index before attaching it, even if the branch advanced mid-job.
fn git_blob(bytes: &[u8]) -> String {
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY);
    ctx.update(format!("blob {}\0", bytes.len()).as_bytes());
    ctx.update(bytes);
    ctx.finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

// Keep our recursive query whether Codeberg includes it or omits it.
// Only the two repository components may change on a rename.
fn codeberg_rename(url: &Url, location: &str) -> Option<Url> {
    const PREFIX: &str = "/api/v1/repos/";
    if url.host_str() != Some("codeberg.org") {
        return None;
    }
    let location = match location.split_once('?') {
        Some((path, query)) if Some(query) == url.query() => path,
        Some(_) => return None,
        None => location,
    };
    let suffix = url.path().strip_prefix(PREFIX)?.splitn(3, '/').nth(2)?;
    let repo = location
        .strip_prefix(PREFIX)?
        .strip_suffix(&format!("/{suffix}"))?;
    if !valid_path(repo) || repo.matches('/').count() != 1 {
        return None;
    }
    let mut next = url.join(location).ok()?;
    next.set_query(url.query());
    Some(next)
}

async fn fetch(http: &Client, t: &Task, url: Url, rules: &PathSignals) -> Response {
    let mut request = http.get(url.clone());
    if url.host_str() == Some("api.github.com")
        && let Ok(token) = std::env::var("GITHUB_TOKEN")
        && !token.is_empty()
    {
        request = request.bearer_auth(token);
    }
    if let Some(tag) = &t.etag {
        request = request.header("if-none-match", tag)
    }
    let mut out = Response::new("error");
    let Ok(mut r) = request.send().await else {
        return out;
    };
    if r.status().as_u16() == 301
        && t.site == "codeberg.org"
        && cooldown(r.headers(), 301, Utc::now().timestamp()) == 0
        && let Some(next) = r
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| codeberg_rename(&url, v))
    {
        tokio::time::sleep(Duration::from_millis(1200)).await;
        let mut follow = http.get(next);
        if let Some(tag) = &t.etag {
            follow = follow.header("if-none-match", tag);
        }
        let Ok(response) = follow.send().await else {
            return out;
        };
        r = response;
    }
    let code = r.status().as_u16();
    out.http = Some(code.into());
    let h = r.headers();
    let field = |name: &str| h.get(name).and_then(|x| x.to_str().ok());
    let now = Utc::now().timestamp();
    out.wait = cooldown(h, code, now);
    if t.site == "api.github.com"
        && field("x-ratelimit-remaining")
            .and_then(|s| s.parse::<u64>().ok())
            .is_some_and(|n| n <= 20)
    {
        let reset = field("x-ratelimit-reset")
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(now + 3600);
        out.wait = out.wait.max(reset.saturating_sub(now).clamp(60, 86400));
    }
    if code == 403 {
        out.wait = out.wait.max(300)
    }
    out.status = match code {
        200 => "error",
        304 if t.etag.is_some() => "unchanged",
        301 if t.site == "codeberg.org" => "unsupported",
        429 => "limited",
        403 if field("retry-after").is_some()
            || field("x-ratelimit-remaining") == Some("0")
            || field("ratelimit-remaining") == Some("0") =>
        {
            "limited"
        }
        404 | 410 => "missing",
        408 | 500..=599 => "error",
        _ => "unavailable",
    };
    if code != 200 {
        return out;
    }
    let more = field("link").is_some_and(|s| s.contains("rel=\"next\""))
        || field("x-next-page").is_some_and(|s| !s.is_empty());
    out.etag = field("etag").filter(|s| s.len() <= 512).map(str::to_owned);
    let limit = if t.kind == "tree" {
        8 * 1024 * 1024
    } else {
        512 * 1024
    };
    let mut bytes = Vec::new();
    loop {
        match r.chunk().await {
            Ok(Some(chunk)) if bytes.len() + chunk.len() <= limit => {
                bytes.extend_from_slice(&chunk)
            }
            Ok(Some(_)) => {
                out.status = "oversize";
                return out;
            }
            Ok(None) => break,
            Err(_) => return out,
        }
    }
    if t.kind == "tree" {
        out.tree = serde_json::from_slice(&bytes).ok().and_then(|v: Value| {
            let partial =
                more || (t.site == "gitlab.com" && v.as_array().is_some_and(|a| a.len() == 100));
            analyze(&v, partial, rules, t.architecture_requested)
        });
        out.status = match &out.tree {
            Some(tr) if tr.summary["incomplete"] == true => "partial",
            Some(_) => "ready",
            None => "invalid",
        };
    } else if t.blob.as_deref() != Some(git_blob(&bytes).as_str()) {
        out.status = "changed";
    } else if let Ok(s) = String::from_utf8(bytes) {
        if s.contains('\0')
            || s.trim().is_empty()
            || s.starts_with("version https://git-lfs.github.com/")
        {
            out.status = "invalid"
        } else if sensitive(&s) {
            out.status = "redacted"
        } else {
            out.status = "ready";
            out.body = Some(s)
        }
    } else {
        out.status = "invalid"
    }
    out
}

async fn schedule(tx: &mut PgConnection, t: &Task, tree: &Tree) -> Result<()> {
    let site = if t.site == "api.github.com" {
        "github.com"
    } else {
        &t.site
    };
    if tree.summary["incomplete"] == false {
        let selected: Vec<_> = tree.files.iter().map(|f| f.path.as_str()).collect();
        sqlx::query("UPDATE library_jobs SET due=NULL,state='not_selected' WHERE project_id=$1 AND path<>'' AND NOT(path=ANY($2))")
           .bind(t.project_id).bind(selected).execute(&mut *tx).await?;
    }
    for f in &tree.files {
        // Primary README belongs to the existing lightweight worker.
        if f.kind == "root" {
            let is_missing:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM readme_jobs WHERE project_id=$1 AND state='missing' AND due IS NULL)").bind(t.project_id).fetch_one(&mut *tx).await?;
            if !is_missing {
                continue;
            }
        }
        let revision = tree.summary["tree"]
            .as_str()
            .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()));
        sqlx::query("INSERT INTO library_jobs(project_id,path,site,kind,priority,blob,revision)
            VALUES ($1,$2,$3,$4,$5,$6,$7)
            ON CONFLICT(project_id,path) DO UPDATE SET blob=excluded.blob,priority=excluded.priority,revision=excluded.revision,
              due=CASE WHEN library_jobs.blob IS NOT DISTINCT FROM excluded.blob AND library_jobs.state='ready' THEN library_jobs.due ELSE now() END,
              state=CASE WHEN library_jobs.blob IS NOT DISTINCT FROM excluded.blob AND library_jobs.state='ready' THEN 'ready' ELSE 'pending' END,
              failures=0,etag=NULL
            WHERE library_jobs.blob IS DISTINCT FROM excluded.blob OR library_jobs.revision IS DISTINCT FROM excluded.revision OR library_jobs.state IN ('error','not_selected','changed')")
            .bind(t.project_id).bind(&f.path).bind(site).bind(f.kind).bind(t.priority).bind(&f.sha).bind(revision).execute(&mut *tx).await?;
    }
    Ok(())
}

async fn finish(db: &PgPool, t: &Task, out: Response) -> Result<Duration> {
    let mut tx = db.begin().await?;
    let spacing = if t.site == "api.github.com" {
        4000
    } else {
        1200
    };
    let pause = Duration::from_millis(spacing + (out.wait.max(0) as u64) * 1000);
    let retry = out.status == "error" && t.failures < 3;
    sqlx::query("UPDATE readme_hosts SET available_at=clock_timestamp()+$2*interval '1 millisecond' WHERE site=$1")
        .bind(&t.site).bind(pause.as_millis() as f64).execute(&mut *tx).await?;
    let changed = sqlx::query(
        "UPDATE library_jobs SET state=$3,http_status=$4,checked_at=clock_timestamp(),
        failures=CASE WHEN $3='error' THEN failures+1 ELSE 0 END,
        due=CASE WHEN $5 THEN clock_timestamp()+make_interval(secs=>$6) END,
        etag=CASE WHEN $7::jsonb IS NOT NULL THEN $8 ELSE etag END,inventory=coalesce($7,inventory)
        WHERE project_id=$1 AND path=$2 AND blob IS NOT DISTINCT FROM $9
          AND revision IS NOT DISTINCT FROM $10 AND architecture_requested=$11 AND due IS NOT NULL",
    )
    .bind(t.project_id)
    .bind(&t.path)
    .bind(out.status)
    .bind(out.http)
    .bind(retry || out.status == "limited")
    .bind(if retry {
        (60u64 << (t.failures * 2)) as f64
    } else {
        0.0
    })
    .bind(out.tree.as_ref().map(|v| &v.summary))
    .bind(&out.etag)
    .bind(&t.blob)
    .bind(&t.revision)
    .bind(t.architecture_requested)
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() > 0 {
        if let Some(tree) = out.tree {
            schedule(&mut tx, t, &tree).await?;
        }
        if let Some(body) = out.body {
            let digest = format!("{:x}", Sha256::digest(body.as_bytes()));
            archive(
                &mut tx,
                t.project_id,
                &t.path,
                &t.kind,
                &body,
                &digest,
                t.blob.as_deref(),
            )
            .await?;
        }
    }
    tx.commit().await?;
    Ok(pause)
}

pub(super) async fn step(
    db: &PgPool,
    http: &Client,
    site: &str,
    rules: &PathSignals,
) -> Result<Option<Duration>> {
    let mut tx = db.begin().await?;
    // The same lease is used by readmes and the supplementary worker. Don't
    // spend GitLab's limited budget on secondary docs ahead of pending READMEs.
    let next = sqlx::query_as::<_, Task>(
        "SELECT j.project_id,j.site,j.path,j.kind,j.priority,j.failures,j.blob,j.etag,p.canonical,j.architecture_requested,j.revision
        FROM readme_hosts h JOIN library_jobs j USING(site) JOIN projects p ON p.id=j.project_id
        WHERE h.site=$1 AND h.available_at<=now() AND j.due<=now()
        AND ($1<>'api.github.com' OR (SELECT count(*) FROM library_jobs recent
            WHERE recent.site='api.github.com' AND recent.checked_at>now()-interval '1 hour')<$2)
        AND NOT EXISTS(SELECT 1 FROM readme_jobs r WHERE r.site=$1 AND r.due<=now() AND
            ($1='gitlab.com' OR r.priority<=j.priority))
        ORDER BY j.priority,j.due,j.project_id,j.path LIMIT 1 FOR UPDATE OF h SKIP LOCKED",
    )
    .bind(site)
    .bind(
        if std::env::var("GITHUB_TOKEN").is_ok_and(|s| !s.is_empty()) {
            300i64
        } else {
            35i64
        },
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(t) = next else {
        tx.commit().await?;
        return Ok(None);
    };
    sqlx::query("UPDATE readme_hosts SET available_at=clock_timestamp()+interval '60 seconds' WHERE site=$1")
        .bind(site).execute(&mut *tx).await?;
    tx.commit().await?;
    let response = if let Some(url) = t.endpoint() {
        fetch(http, &t, url, rules).await
    } else {
        Response::new("unsupported")
    };
    Ok(Some(finish(db, &t, response).await?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};
    fn task() -> Task {
        Task {
            architecture_requested: false,
            project_id: 1,
            site: "api.github.com".into(),
            canonical: "https://github.com/owner/repo".into(),
            path: String::new(),
            kind: "tree".into(),
            priority: 0,
            failures: 0,
            etag: None,
            blob: None,
            revision: None,
        }
    }
    #[test]
    fn codeberg_rename_stays_on_the_same_resource() {
        let url =
            Url::parse("https://codeberg.org/api/v1/repos/old/name/git/trees/HEAD?recursive=true")
                .unwrap();
        let next = codeberg_rename(&url, "/api/v1/repos/new/repo/git/trees/HEAD").unwrap();
        assert_eq!(
            codeberg_rename(&url, "/api/v1/repos/new/repo/git/trees/HEAD?recursive=true"),
            Some(next.clone())
        );
        assert_eq!(
            next.as_str(),
            "https://codeberg.org/api/v1/repos/new/repo/git/trees/HEAD?recursive=true"
        );
        for path in [
            "/api/v1/repos/new/repo/git/trees/HEAD?recursive=false",
            "//other.org/api/v1/repos/new/repo/git/trees/HEAD",
            "/api/v1/repos/new/../git/trees/HEAD",
            "/api/v1/repos/new/repo/raw/private",
        ] {
            assert!(codeberg_rename(&url, path).is_none());
        }
        let file = Url::parse("https://codeberg.org/api/v1/repos/old/name/raw/docs/a.md").unwrap();
        assert!(codeberg_rename(&file, "/api/v1/repos/new/repo/raw/docs/a.md").is_some());
        assert!(codeberg_rename(&file, "/api/v1/repos/new/repo/raw/docs/b.md").is_none());
    }
    #[sqlx::test]
    async fn promote_existing_tree_without_resetting_backoff(db: PgPool) -> Result<()> {
        super::super::tests::seed(&db, "https://github.com/owner/repo").await?;
        enqueue_library(&db).await?;
        let (id,due):(i64,chrono::DateTime<Utc>)=sqlx::query_as("UPDATE library_jobs SET priority=3,due=now()+interval '1 hour' WHERE path='' RETURNING project_id,due").fetch_one(&db).await?;
        architecture(&db, Some(id)).await?;
        let r:(bool,i32,chrono::DateTime<Utc>)=sqlx::query_as("SELECT architecture_requested,priority,due FROM library_jobs WHERE project_id=$1 AND path=''").bind(id).fetch_one(&db).await?;
        assert_eq!(r, (true, -1, due));
        Ok(())
    }
    #[test]
    fn architecture_sample_is_bounded_and_opt_in() {
        let paths = [
            "Cargo.toml",
            "src/main.rs",
            "src/db.rs",
            "src/api.rs",
            "src/worker.rs",
            "src/routes.rs",
            "src/web.rs",
            "src/views.rs",
            "src/tasks.rs",
            "src/cli.rs",
            "src/schema.rs",
            "src/store.rs",
            "src/storage.rs",
            "vendor/main.rs",
            ".env",
            "secrets.json",
        ];
        let tree = json!({"tree":paths.map(|path|json!({"type":"blob","path":path,"sha":"a".repeat(40)}))});
        let rules = PathSignals::new();
        assert!(
            analyze(&tree, false, &rules, false)
                .unwrap()
                .files
                .is_empty()
        );
        let sample = analyze(&tree, false, &rules, true).unwrap();
        assert_eq!(sample.files.len(), 12);
        for path in ["Cargo.toml", "src/main.rs", "src/api.rs", "src/db.rs"] {
            assert!(sample.files.iter().any(|f| f.path == path));
        }
        assert!(sample.files.iter().all(|f| !f.path.starts_with("vendor/")
            && !f.path.contains(".env")
            && !f.path.contains("secrets")));
    }
    #[test]
    fn recursive_inventory_checks_all_paths_and_bounds_review() {
        let mut files = vec![json!({"type":"blob","path":"src/a.rs"}); 4100];
        for path in [
            "compat/disk-io/README.md",
            "docs/PLAN.md",
            "ROADMAP.md",
            "CHANGELOG.md",
            "sensor.kt",
            "nested/README_CN.md",
            "docs/../bad.md",
            "vendor/sensor.kt",
        ] {
            files.push(json!({"type":"blob","path":path,"sha":"a".repeat(40)}));
        }
        files.push(
            json!({"type":"blob","mode":"120000","path":"docs/link.md","sha":"a".repeat(40)}),
        );
        let rules = PathSignals::from([
            ("hardware".into(), vec!["sensor".into()]),
            ("storage".into(), vec!["disk_io".into()]),
        ]);
        let tree = analyze(
            &json!({"truncated":true,"tree":files}),
            false,
            &rules,
            false,
        )
        .unwrap();
        assert_eq!(tree.summary["incomplete"], true);
        assert_eq!(tree.summary["paths_limited"], true);
        assert_eq!(tree.summary["signals"]["storage"], 1);
        assert_eq!(tree.files.len(), 6);
        assert!(
            tree.files
                .iter()
                .any(|f| f.kind == "source" && f.path == "sensor.kt")
        );
        assert!(!tree.files.iter().any(|f| f.path.starts_with("vendor/")));
        let mut t = task();
        t.path = "../x".into();
        t.site = "github.com".into();
        assert!(t.endpoint().is_none());
        t.canonical = "https://github.com@other.org/owner/repo".into();
        t.path = "README.md".into();
        assert!(t.endpoint().is_none());
    }
    #[tokio::test]
    async fn only_accept_pinned_public_text() -> Result<()> {
        let mut t = task();
        t.kind = "guide".into();
        t.path = "docs/Данные #.md".into();
        t.site = "gitlab.com".into();
        t.canonical = "https://gitlab.com/group/project".into();
        assert!(t.endpoint().is_none());
        t.path = "docs/Данные 1.md".into();
        assert!(t.endpoint().unwrap().as_str().contains("docs%2F%D0"));
        for (body, expected) in [
            ("Hello", "ready"),
            ("README moved", "changed"),
            ("token=synthetic_example_12345", "redacted"),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .respond_with(ResponseTemplate::new(200).set_body_string(body))
                .mount(&server)
                .await;
            t.blob = Some(git_blob(if expected == "changed" {
                b"before"
            } else {
                body.as_bytes()
            }));
            let out = fetch(
                &Client::new(),
                &t,
                server.uri().parse()?,
                &PathSignals::new(),
            )
            .await;
            assert_eq!(out.status, expected);
            assert_eq!(out.body.is_some(), expected == "ready");
        }
        Ok(())
    }
    #[sqlx::test]
    async fn stale_tree_completion_cannot_replace_new_generation(db: PgPool) -> Result<()> {
        super::super::tests::seed(&db, "https://github.com/owner/repo").await?;
        enqueue_library(&db).await?;
        sqlx::query("UPDATE library_jobs SET revision='old',due=now() WHERE path=''")
            .execute(&db)
            .await?;
        // The old Task was claimed before a replacement became pending.
        let mut t = task();
        t.revision = Some("old".into());
        let newer = json!({"tree":"b".repeat(40),"paths":["docs/new.md"]});
        sqlx::query("UPDATE library_jobs SET revision='new',due=now(),inventory=$1,state='pending' WHERE path=''")
            .bind(&newer).execute(&db).await?;
        let mut old = Response::new("ready");
        old.tree = analyze(
            &json!({"sha":"a".repeat(40),"tree":[{"type":"blob","sha":"a".repeat(40),"path":"docs/old.md"}]}),
            false,
            &PathSignals::new(),
            false,
        );
        finish(&db, &t, old).await?;
        let got: (Value, String, bool) = sqlx::query_as(
            "SELECT inventory,state,due IS NOT NULL FROM library_jobs WHERE path=''",
        )
        .fetch_one(&db)
        .await?;
        assert_eq!(got, (newer, "pending".into(), true));
        let n: i64 =
            sqlx::query_scalar("SELECT count(*) FROM library_jobs WHERE path='docs/old.md'")
                .fetch_one(&db)
                .await?;
        assert_eq!(n, 0);
        Ok(())
    }

    #[sqlx::test]
    async fn rate_limit_and_tree_only_progress(db: PgPool) -> Result<()> {
        super::super::tests::seed(&db, "https://github.com/owner/repo").await?;
        enqueue_library(&db).await?;
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "300"))
            .mount(&server)
            .await;
        let t = task();
        let out = fetch(
            &Client::new(),
            &t,
            server.uri().parse()?,
            &PathSignals::new(),
        )
        .await;
        assert_eq!(out.status, "limited");
        assert!(finish(&db, &t, out).await?.as_secs() >= 300);
        let blocked:bool=sqlx::query_scalar("SELECT available_at>now()+interval '4 min' FROM readme_hosts WHERE site='api.github.com'").fetch_one(&db).await?;
        assert!(blocked);
        let tree = json!({"tree":[{"type":"blob","sha":"a".repeat(40),"path":"docs/install.md"}]});
        for i in 0..2 {
            sqlx::query("UPDATE library_jobs SET due=now() WHERE kind='tree'")
                .execute(&db)
                .await?;
            let mut out = Response::new("ready");
            out.tree = analyze(&tree, false, &PathSignals::new(), false);
            finish(&db, &t, out).await?;
            let n: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM library_jobs WHERE kind='guide' AND due IS NOT NULL",
            )
            .fetch_one(&db)
            .await?;
            assert_eq!(n, 1 - i);
            sqlx::query("UPDATE library_jobs SET due=NULL,state='ready' WHERE kind='guide'")
                .execute(&db)
                .await?;
        }
        Ok(())
    }
}
