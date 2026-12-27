use crate::{
    config::{Config, Profile},
    model::RawProject,
    scoring,
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use sqlx::{PgPool, types::Json};
use std::collections::BTreeSet;
use url::Url;

pub fn canonical(raw: &str) -> Result<String> {
    let mut u = Url::parse(raw)?;
    ensure!(
        u.scheme() == "https" && u.username().is_empty() && u.password().is_none(),
        "invalid project URL"
    );
    u.set_fragment(None);
    if matches!(
        u.host_str(),
        Some("github.com" | "www.github.com" | "codeberg.org")
    ) {
        let mut parts = u
            .path_segments()
            .context("no path")?
            .filter(|p| !p.is_empty());
        let owner = parts.next().context("no owner")?;
        let repo = parts.next().context("no repo")?.trim_end_matches(".git");
        ensure!(valid_name(&format!("{owner}/{repo}")), "invalid name");
        return Ok(format!(
            "https://{}/{owner}/{repo}",
            u.host_str().unwrap().trim_start_matches("www.")
        )
        .to_ascii_lowercase());
    }
    Ok(u.as_str().trim_end_matches('/').into())
}
pub fn valid_name(s: &str) -> bool {
    s.split('/').count() == 2
        && s.split('/').all(|p| {
            !matches!(p, "" | "." | "..")
                && p.len() <= 100
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
}
pub fn repo(s: &str) -> Result<String> {
    ensure!(valid_name(s), "owner/repo required");
    canonical(&format!("https://github.com/{s}"))
}
pub async fn watch(db: &PgPool, key: &str, add: bool) -> Result<()> {
    sqlx::query(if add {
        "INSERT INTO watchlist(canonical) VALUES ($1) ON CONFLICT DO NOTHING"
    } else {
        "DELETE FROM watchlist WHERE canonical=$1"
    })
    .bind(key)
    .execute(db)
    .await?;
    Ok(())
}

/// Registry results may share both a repository and an API response URL.
pub(crate) fn evidence_subject(row: &RawProject) -> &str {
    if matches!(row.source.as_str(), "crates" | "npm" | "pypi") {
        &row.name
    } else {
        ""
    }
}

pub async fn record(
    db: &PgPool,
    c: &Config,
    run: i64,
    rows: &[RawProject],
    peers: &[RawProject],
) -> Result<(i64, Value, RawProject)> {
    let mut r = rows
        .iter()
        .rev()
        .max_by_key(|p| {
            (
                p.source == "github",
                p.data["head_sha"].is_string(),
                p.data["stars"].is_number(),
                p.fetched_at,
            )
        })
        .context("empty project")?
        .clone();
    let key = canonical(&r.url)?;
    let mut tx = db.begin().await?;
    // A slow source may finish after a settings edit. Match against the committed profiles.
    sqlx::query("SELECT pg_advisory_xact_lock_shared(190110347)")
        .execute(&mut *tx)
        .await?;
    let active = sqlx::query_scalar::<_, Json<Vec<crate::config::Profile>>>(
        "SELECT value FROM settings WHERE key='profiles'",
    )
    .fetch_optional(&mut *tx)
    .await?;
    let id:i64=sqlx::query_scalar("INSERT INTO projects(canonical,name,url,last_seen,current_data,score) VALUES ($1,$2,$3,$4,$5,'{}') ON CONFLICT(canonical) DO UPDATE SET canonical=excluded.canonical RETURNING id")
 .bind(&key).bind(&r.name).bind(&r.url).bind(r.fetched_at).bind(Json(&r)).fetch_one(&mut *tx).await?;
    for row in rows {
        sqlx::query("INSERT INTO project_sources(project_id,source,evidence,fetched_at,raw_data,subject) VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT(project_id,source,evidence,subject) DO UPDATE SET fetched_at=excluded.fetched_at,raw_data=excluded.raw_data WHERE project_sources.fetched_at < excluded.fetched_at")
 .bind(id).bind(&row.source).bind(&row.evidence).bind(row.fetched_at).bind(Json(row)).bind(evidence_subject(row)).execute(&mut *tx).await?;
    }
    if let Some((score,Json(old)))=sqlx::query_as::<_,(Value,Json<RawProject>)>("SELECT score,raw_data FROM project_scores JOIN project_snapshots USING(project_id,run_id) WHERE project_id=$1 AND run_id=$2").bind(id).bind(run).fetch_optional(&mut *tx).await? {
        tx.commit().await?;
        return Ok((id, score, old));
    }
    for (path, sha, body) in std::mem::take(&mut r.documents) {
        use sha2::{Digest, Sha256};
        let (path, kind) = if path.to_lowercase().starts_with("readme") {
            ("README", "readme")
        } else {
            (path.as_str(), "changelog")
        };
        let hash = format!("{:x}", Sha256::digest(body.as_bytes()));
        crate::readmes::library::archive(&mut tx, id, path, kind, &body, &hash, Some(&sha)).await?;
    }
    let primary = r.clone();
    // Other adapters can finish after the primary observation in this scan.
    // Keep the batch's observed upper bound separate from primary fetched_at.
    let batch_as_of = rows
        .iter()
        .map(|row| row.fetched_at)
        .max()
        .unwrap_or(r.fetched_at);
    r.data["batch_as_of"] = json!(batch_as_of);
    for field in ["downloads", "pulls"] {
        let valid = |p: &RawProject| p.data[field].as_i64().is_some_and(|n| n >= 0);
        let candidate = if valid(&primary) {
            Some(&primary)
        } else {
            rows.iter()
                .filter(|p| valid(p))
                // Reverse iteration makes an equal-date observation first-wins.
                .rev()
                .max_by_key(|p| p.fetched_at)
        };
        if let Some(row) = candidate {
            r.data[field] = row.data[field].clone();
            r.data[format!("{field}_source")] = json!(row.source);
            r.data[format!("{field}_evidence")] = json!(row.evidence);
            r.data[format!("{field}_as_of")] = json!(row.fetched_at);
            // Package identity is separate from the repository and the API
            // response URL, which may be shared by many search results.
            let subject = row.data["package_url"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(&row.name);
            r.data[format!("{field}_subject")] = json!(subject);
            if field == "downloads" {
                r.data["download_window"] = row.data["download_window"].clone();
                if r.data["download_window"].is_null() && row.source == "crates" {
                    r.data["download_window"] = json!("all");
                }
            }
        }
    }
    let stored: Vec<String> = sqlx::query_scalar("SELECT DISTINCT source FROM project_sources WHERE project_id=$1 AND fetched_at>$2-interval '30 days' AND fetched_at<=$2 ORDER BY source")
        .bind(id).bind(r.fetched_at).fetch_all(&mut *tx).await?;
    // Latest-only storage cannot reconstruct overwritten historical evidence.
    // Explicit observations in this scan, including a late primary observation,
    // remain evidence from this batch, never from an unrelated future run.
    let mut sources: BTreeSet<String> = stored.into_iter().collect();
    sources.extend(rows.iter().map(|row| row.source.clone()));
    r.data["mentions"] = json!(sources.len());
    r.data["sources"] = json!(sources);
    let history:Vec<_>=sqlx::query_scalar::<_,Json<RawProject>>("SELECT raw_data FROM project_snapshots WHERE project_id=$1 AND fetched_at<$2 AND fetched_at>$2-interval '34 days' ORDER BY fetched_at DESC").bind(id).bind(r.fetched_at).fetch_all(&mut *tx).await?.into_iter().map(|x|x.0).collect();
    if let Some(prev) = history.iter().find(|x| x.source == r.source) {
        // A matching push timestamp allows cached evidence, always dated separately.
        if r.data["pushed_at"].is_string()
            && r.data["pushed_at"] == prev.data["pushed_at"]
            && r.data["head_sha"].is_null()
            && prev.data["head_sha"].is_string()
        {
            for k in [
                "readme",
                "readme_sha",
                "license_sha",
                "structure",
                "ci",
                "docker",
                "tests",
                "quickstart",
                "examples",
                "dependencies",
                "dependencies_sha",
                "files_reviewed",
                "findings",
                "release",
                "last_release_at",
                "head_sha",
            ] {
                if !r.data[k].is_null() {
                    continue;
                }
                if let Some(v) = prev.data.get(k) {
                    r.data[k] = v.clone()
                }
            }
            r.data["detail_as_of"] = prev
                .data
                .get("detail_as_of")
                .cloned()
                .unwrap_or(json!(prev.fetched_at));
        }
    }
    if let Some(head) = r.data["head_sha"].as_str()
        && let Some((v, at)) = sqlx::query_as::<_, (Value, DateTime<Utc>)>(
            "SELECT result,created_at FROM project_analyses WHERE project_id=$1 AND task='sandbox' AND input->>'head_sha'=$2 AND created_at<=$3 ORDER BY created_at DESC,id DESC LIMIT 1")
            .bind(id).bind(head).bind(r.fetched_at).fetch_optional(&mut *tx).await?
    {
        r.data["sandbox_ok"] = v["sandbox_ok"].clone();
        r.data["sandbox_as_of"] = json!(at);
    }
    // Preserve lightweight evidence across metadata-only observations of
    // the same revision, without writing cached text to historical snapshots.
    let mut view = r.clone();
    if view.data["readme"].is_null() {
        let old: Value =
            sqlx::query_scalar("SELECT current_data->'data' FROM projects WHERE id=$1")
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
        let revision = ["pushed_at", "updated_at", "release"]
            .iter()
            .find(|&&k| old[k].is_string() || r.data[k].is_string());
        let verified_readme = old["readme_as_of"]
            .as_str()
            .and_then(|s| s.parse::<DateTime<Utc>>().ok())
            .is_some_and(|at| at <= r.fetched_at);
        if old["readme_digest"].is_string()
            && old["readme_stale"] != true
            && verified_readme
            && revision.is_some_and(|&k| old[k] == r.data[k])
        {
            for k in ["readme", "readme_as_of", "readme_digest"] {
                view.data[k] = old[k].clone();
            }
        }
    }
    let (profiles, reasons) =
        Profile::classify(active.as_ref().map_or(&c.profiles, |j| &j.0), &view);
    let matched: Vec<_> = profiles.iter().map(|p| p.0.as_str()).collect();
    let mut score = scoring::evaluate(
        &view,
        &history,
        peers,
        &profiles,
        &c.scanner.denied_licenses,
    );
    // Calculation time is distinct from the primary observation date.
    // Cached detail and README evidence keep their own dates in the observation.
    score["score_as_of"] = json!(Utc::now());
    score["evidence_as_of"] = json!(view.fetched_at);
    if reasons != json!({}) {
        score["profile_matches"] = reasons;
    }
    // Preserve an older excerpt only in the current view. A missing field means
    // "not observed", whereas an explicit empty or redacted README supersedes it.
    // Never associate the old excerpt with a newly observed file or commit SHA.
    sqlx::query(
        "UPDATE projects SET last_seen=$7,
         current_data=CASE WHEN $2::jsonb->'data'->>'readme' IS NULL
             AND btrim(current_data->'data'->>'readme') NOT IN ('', '[скрыто из-за возможных секретов]')
         THEN jsonb_set($2, '{data}', ($2->'data') || jsonb_strip_nulls(jsonb_build_object(
             'readme', current_data->'data'->'readme',
             'readme_stale', true,
             'readme_as_of', coalesce(current_data->'data'->'readme_as_of',
                 current_data->'data'->'detail_as_of', current_data->'fetched_at'),
             'readme_cached_sha', CASE WHEN current_data->'data'->>'readme_stale' = 'true'
                 THEN current_data->'data'->'readme_cached_sha'
                 ELSE current_data->'data'->'readme_sha' END)))
         ELSE $2 END,score=$3,matches=$4,name=$5,url=$6 WHERE id=$1 AND (last_seen<$7 OR (last_seen=$7 AND score='{}'::jsonb))",
    )
 .bind(id).bind(Json(&view)).bind(&score).bind(&matched).bind(&r.name).bind(&r.url).bind(r.fetched_at).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO project_snapshots VALUES($1,$2,$3,$4)")
        .bind(id)
        .bind(run)
        .bind(r.fetched_at)
        .bind(Json(&r))
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO project_scores(project_id,run_id,score) VALUES($1,$2,$3)")
        .bind(id)
        .bind(run)
        .bind(&score)
        .execute(&mut *tx)
        .await?;
    if let Some(tag) = r.data["release"].as_str().filter(|s| !s.is_empty()) {
        let t = r.data["last_release_at"]
            .as_str()
            .and_then(|s| s.parse::<DateTime<Utc>>().ok());
        sqlx::query("INSERT INTO project_releases VALUES($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING")
            .bind(id)
            .bind(tag)
            .bind(t)
            .bind(&r.evidence)
            .bind(r.fetched_at)
            .execute(&mut *tx)
            .await?;
    }
    for (k, sql) in [
        (
            "dependencies",
            "INSERT INTO project_dependencies SELECT $1,$2,jsonb_array_elements($3)",
        ),
        (
            "findings",
            "INSERT INTO project_security_findings SELECT $1,$2,jsonb_array_elements($3)",
        ),
    ] {
        if r.data[k].is_array() {
            sqlx::query(sql)
                .bind(id)
                .bind(run)
                .bind(&r.data[k])
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    Ok((id, score, r))
}

pub async fn clusters(db: &PgPool) -> Result<()> {
    sqlx::query("SELECT refresh_clusters()").execute(db).await?;
    Ok(())
}
pub fn distinct(rows: &[RawProject]) -> usize {
    rows.iter()
        .filter_map(|r| canonical(&r.url).ok())
        .collect::<BTreeSet<_>>()
        .len()
}
#[test]
fn identity() -> Result<()> {
    assert_eq!(canonical("https://GitHub.com/A/B.git?ref=1")?, repo("a/b")?);
    assert_eq!(
        canonical("https://github.com/A/b/releases/tag/1")?,
        repo("a/b")?
    );
    assert_ne!(repo("a/b")?, repo("c/b")?);
    assert!(repo("a/..").is_err());
    assert!(canonical("javascript:alert(1)").is_err());
    Ok(())
}

// Re-evaluate the current view only. Historical scores, observations and first/last seen stay immutable.
pub async fn rematch(tx: &mut sqlx::PgConnection, c: &Config) -> Result<()> {
    rematch_rows(tx, &c.profiles, &c.scanner.denied_licenses, None).await
}

pub(crate) async fn rematch_readme(tx: &mut sqlx::PgConnection, c: &Config, id: i64) -> Result<()> {
    let active = sqlx::query_scalar::<_, Json<Vec<Profile>>>(
        "SELECT value FROM settings WHERE key='profiles'",
    )
    .fetch_optional(&mut *tx)
    .await?;
    let profiles = active.as_ref().map_or(&c.profiles, |j| &j.0);
    // A fetched README changes scoring inputs even if profile matches do not change.
    // Only recalculate established scores (or cards subject to explicit profile rules).
    let scored: bool = sqlx::query_scalar(
        "SELECT coalesce(jsonb_typeof(score->'total')='number',false) FROM projects WHERE id=$1",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if scored || profiles.iter().any(|p| !p.rules.is_empty()) {
        rematch_rows(tx, profiles, &c.scanner.denied_licenses, Some(id)).await?;
    }
    Ok(())
}

async fn rematch_rows(
    tx: &mut sqlx::PgConnection,
    active: &[Profile],
    denied: &[String],
    only: Option<i64>,
) -> Result<()> {
    let mut cursor = 0i64;
    let mut peers = None;
    loop {
        let rows=sqlx::query_as::<_,(i64,Json<RawProject>,Vec<String>,Value,Value)>(
            "SELECT id,current_data,matches,coalesce(score->'profiles','[]'),coalesce(score->'profile_matches','{}') FROM projects WHERE id>$1 AND ($2::bigint IS NULL OR id=$2) ORDER BY id LIMIT 200")
            .bind(cursor).bind(only).fetch_all(&mut *tx).await?;
        let finished = rows.len() < 200;
        if rows.is_empty() {
            break;
        }
        for (id, Json(mut r), old, previous, old_reasons) in rows {
            cursor = id;
            // Archived excerpts are for display, not evidence for the new revision.
            if r.data["readme_stale"] == true
                && let Some(data) = r.data.as_object_mut()
            {
                data.remove("readme");
                data.remove("readme_digest");
            }
            let (profiles, reasons) = Profile::classify(active, &r);
            let matched: Vec<_> = profiles.iter().map(|p| p.0.clone()).collect();
            if only.is_none()
                && old == matched
                && previous == json!(profiles)
                && reasons == old_reasons
            {
                continue;
            }
            if peers.is_none() {
                let items=sqlx::query_scalar::<_,Json<RawProject>>("SELECT current_data FROM projects ORDER BY (score->>'total')::int DESC LIMIT 200")
                    .fetch_all(&mut *tx).await?;
                peers = Some(items.into_iter().map(|j| j.0).collect::<Vec<_>>());
            }
            let history=sqlx::query_scalar::<_,Json<RawProject>>("SELECT raw_data FROM project_snapshots WHERE project_id=$1 AND fetched_at<$2 AND fetched_at>$2-interval '34 days' ORDER BY fetched_at DESC")
                .bind(id).bind(r.fetched_at).fetch_all(&mut *tx).await?.into_iter().map(|j|j.0).collect::<Vec<_>>();
            let mut score = scoring::evaluate(
                &r,
                &history,
                peers.as_deref().unwrap_or_default(),
                &profiles,
                denied,
            );
            score["score_as_of"] = json!(Utc::now());
            score["evidence_as_of"] = json!(r.fetched_at);
            if reasons != json!({}) {
                score["profile_matches"] = reasons;
            }
            sqlx::query("UPDATE projects SET matches=$2,score=$3 WHERE id=$1")
                .bind(id)
                .bind(matched)
                .bind(score)
                .execute(&mut *tx)
                .await?;
        }
        if finished {
            break;
        }
    }
    Ok(())
}
