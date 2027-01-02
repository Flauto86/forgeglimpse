pub mod activity;
mod details;
pub mod monitor;
pub mod profiles;
use crate::{
    config::{Config, Profile},
    http::Http,
    model::{Query, RawProject, SourceCollector},
    sources::github::Github,
    store,
};
use anyhow::{Context, Result, ensure};
use chrono::Utc;
use sqlx::{PgPool, types::Json};
use std::collections::{BTreeMap, HashSet};

pub async fn error(db: &PgPool, run: i64, source: &str, msg: &str) -> Result<()> {
    tracing::warn!(source, run, error = msg, "scan incomplete");
    sqlx::query("INSERT INTO source_errors(run_id,source,message) VALUES($1,$2,$3)")
        .bind(run)
        .bind(source)
        .bind(msg)
        .execute(db)
        .await?;
    Ok(())
}
async fn status(db: &PgPool, src: &str, count: usize, failed: bool) -> Result<()> {
    let state = match (failed, count) {
        (true, 0) => "unavailable",
        (true, _) => "partial",
        _ => "ok",
    };
    sqlx::query("INSERT INTO source_status(source,status,count) VALUES($1,$2,$3) ON CONFLICT(source) DO UPDATE SET checked_at=now(),status=$2,count=$3").bind(src).bind(state).bind(count as i32).execute(db).await?;
    Ok(())
}
// Candidate checkpoints are not durable until all retained observations have been saved.
type ObservationKey = (String, String, String, String);

struct Checkpoint {
    profile: Profile,
    source: String,
    evidence: Vec<(ObservationKey, chrono::DateTime<Utc>)>,
}

fn observation_key(row: &RawProject) -> Option<ObservationKey> {
    Some((
        store::canonical(&row.url).ok()?,
        row.source.clone(),
        row.evidence.clone(),
        store::evidence_subject(row).to_owned(),
    ))
}

impl Checkpoint {
    fn new(profile: &Profile, source: &str, rows: &[RawProject]) -> Option<Self> {
        Some(Self {
            profile: profile.clone(),
            source: source.to_owned(),
            evidence: rows
                .iter()
                .map(|row| Some((observation_key(row)?, row.fetched_at)))
                .collect::<Option<Vec<_>>>()?,
        })
    }

    fn retained(&self, rows: &HashSet<ObservationKey>) -> bool {
        self.evidence.iter().all(|(key, _)| rows.contains(key))
    }
}

async fn commit_checkpoints(db: &PgPool, run: i64, checked: Vec<Checkpoint>) -> Result<()> {
    commit_checkpoints_for(db, run, checked, None).await
}

async fn commit_checkpoints_for(
    db: &PgPool,
    run: i64,
    checked: Vec<Checkpoint>,
    targeted_key: Option<&str>,
) -> Result<()> {
    if checked.is_empty() {
        return Ok(());
    }
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock_shared(190110347)")
        .execute(&mut *tx)
        .await?;
    for checkpoint in checked {
        // Replayed groups can have returned early, so verify the evidence really exists.
        let mut saved = true;
        for ((canonical, source, evidence, subject), fetched_at) in &checkpoint.evidence {
            let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects p JOIN project_sources s ON s.project_id=p.id WHERE p.canonical=$1 AND s.source=$2 AND s.evidence=$3 AND s.subject=$4 AND s.fetched_at >= $5)")
                .bind(canonical).bind(source).bind(evidence).bind(subject).bind(fetched_at).fetch_one(&mut *tx).await?;
            if !exists {
                saved = false;
                break;
            }
        }
        if !saved {
            continue;
        }
        // Settings edits share this lock. An old profile or a failed source cannot advance.
        sqlx::query("WITH stamp AS (
            INSERT INTO profile_runs(profile_id,source)
            SELECT p.id,$2 FROM profiles p WHERE id=$1 AND active AND settings=$3
              AND coalesce((SELECT value ? $2 FROM settings WHERE key='sources'),true)
              AND ($5::text IS NULL OR EXISTS(SELECT 1 FROM profile_search q WHERE q.profile_id=p.id AND q.run_key=$5))
              AND NOT EXISTS(SELECT 1 FROM source_errors e JOIN scan_runs r ON r.id=e.run_id WHERE e.run_id=$4 AND e.source=$2 AND e.id>r.attempt_error_floor)
            ON CONFLICT(profile_id,source) DO UPDATE SET checked_at=now() RETURNING profile_id
        ) UPDATE profiles SET last_scan=now() WHERE id IN (SELECT profile_id FROM stamp)")
            .bind(&checkpoint.profile.id).bind(&checkpoint.source)
            .bind(Json(&checkpoint.profile)).bind(run).bind(targeted_key).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}
async fn due(db: &PgPool, c: &Config, source: &str) -> Result<Vec<Profile>> {
    let ids:Vec<String>=sqlx::query_scalar("SELECT p.id FROM profiles p LEFT JOIN profile_runs r ON r.profile_id=p.id AND source=$1 WHERE active AND (checked_at IS NULL OR checked_at<=now()-make_interval(mins=>(settings->>'interval_minutes')::int)) ORDER BY checked_at NULLS FIRST,(settings->>'priority')::int DESC,p.id").bind(source).fetch_all(db).await?;
    Ok(ids
        .into_iter()
        .filter_map(|id| c.profiles.iter().find(|p| p.id == id).cloned())
        .collect())
}
fn profile_query(p: &Profile, limit: usize) -> Query {
    let mut terms: Vec<_> = p
        .search_terms()
        .into_iter()
        .map(|t| format!("\"{t}\""))
        .collect();
    terms.extend(p.topics.iter().map(|s| format!("topic:{s}")));
    terms.extend(p.languages.iter().map(|s| format!("language:{s}")));
    let i = Utc::now().timestamp() as usize / (60 * p.interval_minutes as usize);
    Query {
        term: terms[i % terms.len()].clone(),
        limit,
        min_age: p.min_age,
        max_age: p.max_age,
        mode: "profile".into(),
    }
}
async fn github(
    db: &PgPool,
    c: &Config,
    run: i64,
    http: Http,
    due: &[Profile],
    only: Option<&str>,
    checked: &mut Vec<Checkpoint>,
) -> Result<Vec<RawProject>> {
    let g = Github::new(http, "https://api.github.com");
    let limit = c.scanner.max_projects_per_source;
    let mut detail_count = 0;
    let mut rows = vec![];
    let mut failed = false;
    let mut names = if let Some(name) = only {
        vec![name.to_owned()]
    } else {
        sqlx::query_scalar::<_,String>("SELECT substring(w.canonical from 20) FROM watchlist w LEFT JOIN projects p USING(canonical) WHERE w.canonical LIKE 'https://github.com/%' ORDER BY p.last_seen NULLS FIRST,w.added_at LIMIT $1").bind(limit as i64).fetch_all(db).await?
    };
    let mut signals = Vec::new();
    if only.is_none() {
        let profiles: Vec<_> = due
            .iter()
            .filter(|p| p.accepts("github"))
            .take(c.scanner.profile_queries.min(limit / 2))
            .collect();
        let general = limit - profiles.len() * ((limit / 2) / profiles.len().max(1)).min(10);
        let mut queries = vec![];
        for (i, mode) in ["recent", "trending", "first"].iter().enumerate() {
            let n = general / 3 + usize::from(i < general % 3);
            if n > 0 {
                queries.push((
                    None,
                    Query {
                        mode: mode.to_string(),
                        limit: n,
                        ..Query::default()
                    },
                ))
            }
        }
        for p in &profiles {
            queries.push((
                Some(*p),
                profile_query(p, ((limit / 2) / profiles.len()).min(10)),
            ))
        }
        for (id, q) in queries {
            match g.collect(&q).await {
                Ok(mut got) => {
                    if got.iter().any(|r| r.data["partial_errors"].is_array()) {
                        failed = true;
                        error(db, run, "github", "incomplete search results").await?;
                    }
                    if let Some(p) = id
                        && let Some(checkpoint) = Checkpoint::new(p, "github", &got)
                    {
                        checked.push(checkpoint);
                    }
                    rows.append(&mut got);
                }
                Err(e) => {
                    failed = true;
                    error(db, run, "github", &e.to_string()).await?
                }
            }
        }
        match g.signals().await {
            Ok(events) => signals = events,
            Err(e) => {
                failed = true;
                error(db, run, "github", &format!("events: {e}")).await?
            }
        }
        // Revisit recent candidates, even when they have left the discovery window.
        let previous:Vec<String>=sqlx::query_scalar("SELECT name FROM projects WHERE current_data->>'source'='github' AND last_seen<now()-interval '20 hours' ORDER BY (score->>'total')::int DESC,last_seen LIMIT 3").fetch_all(db).await?;
        names.extend(previous);
        // Rotate two unpinned alternatives within the ordinary per-source budget.
        let follow: Vec<String> = sqlx::query_scalar("SELECT substring(p.canonical from 20) FROM radar_projects r JOIN projects p ON p.id=r.project_id
            WHERE coalesce((SELECT value='true' FROM settings WHERE key='radar_enabled'),true) AND NOT EXISTS (SELECT FROM radar_latest l WHERE l.project_id=p.id AND l.feature='' AND l.decision='reject') AND p.canonical LIKE 'https://github.com/%' AND NOT EXISTS (SELECT FROM watchlist w WHERE w.canonical=p.canonical)
            ORDER BY p.last_seen,p.id LIMIT 2").fetch_all(db).await?;
        names.extend(follow);
        let fresh: Vec<_> = rows
            .iter()
            .filter_map(|r| store::repo(&r.name).ok())
            .collect();
        let planned = details::plan(db, &fresh, c.scanner.detail_limit.min(limit)).await?;
        detail_count = planned.len();
        names.splice(..0, planned);
    }
    names.extend(signals.iter().map(|(name, _, _)| name.clone()));
    let priority: HashSet<_> = names.iter().map(|n| n.to_ascii_lowercase()).collect();
    let mut seen = HashSet::new();
    for (i, name) in names
        .into_iter()
        .filter(|s| seen.insert(s.to_lowercase()))
        .take(limit)
        .enumerate()
    {
        let res = if only.is_some() || i < detail_count {
            // Count failed HTTP attempts too, so one inaccessible repo cannot block the queue.
            details::attempted(db, &name).await?;
            g.detail(&name).await
        } else {
            g.watch(&name).await
        };
        match res {
            Ok(mut r) => {
                if let Some((_, kind, at)) = signals.iter().find(|(n, _, _)| n == &name) {
                    r.data["event"] = serde_json::json!({"kind":kind,"at":at,"url":"https://api.github.com/events?per_page=100","fetched_at":r.fetched_at});
                }
                if let Some(stages) = r.data["partial_errors"].as_array() {
                    failed = true;
                    error(db, run, "github", &format!("{}: {:?}", r.name, stages)).await?
                }
                rows.push(r)
            }
            Err(e) => {
                failed = true;
                error(db, run, "github", &e.to_string()).await?
            }
        }
    }
    rows.sort_by_key(|p| {
        std::cmp::Reverse((
            priority.contains(&p.name.to_ascii_lowercase()),
            p.data["head_sha"].is_string(),
        ))
    });
    let mut keep = HashSet::new();

    rows.retain(|p| {
        if keep.len() < limit {
            keep.insert(p.url.clone());
            true
        } else {
            keep.contains(&p.url)
        }
    });
    status(db, "github", store::distinct(&rows), failed).await?;
    Ok(rows)
}

pub async fn run(db: &PgPool, c: &Config, key: &str, only: Option<&str>) -> Result<i64> {
    let mut lock = db.begin().await?;
    ensure!(
        sqlx::query_scalar::<_, bool>("SELECT pg_try_advisory_xact_lock(190110345)")
            .fetch_one(&mut *lock)
            .await?,
        "scan already running"
    );
    let result = run_locked(db, c, key, only, None).await;
    lock.commit().await?;
    result
}
async fn run_locked(
    db: &PgPool,
    c: &Config,
    key: &str,
    only: Option<&str>,
    target: Option<&Profile>,
) -> Result<i64> {
    sqlx::query("UPDATE scan_runs SET status='interrupted',finished_at=now(),processed=(SELECT count(*) FROM project_snapshots WHERE run_id=scan_runs.id) WHERE status='running' AND run_key<>$1").bind(key).execute(db).await?;
    let (run,state):(i64,String)=sqlx::query_as("INSERT INTO scan_runs(run_key) VALUES($1) ON CONFLICT(run_key) DO UPDATE SET run_key=$1 RETURNING id,status").bind(key).fetch_one(db).await?;
    if matches!(state.as_str(), "ok" | "partial") {
        return Ok(run);
    }
    // Preserve historical diagnostics, but count only errors from this attempt.
    sqlx::query("UPDATE scan_runs SET status='running',finished_at=NULL,attempt_started_at=now(),attempt_error_floor=coalesce((SELECT max(id) FROM source_errors WHERE run_id=$1),0) WHERE id=$1")
        .bind(run)
        .execute(db)
        .await?;
    let result = match target {
        Some(p) => profiles::collect(db, c, run, p, key).await,
        None => collect(db, c, run, only).await,
    };
    let n = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM project_snapshots WHERE run_id=$1")
        .bind(run)
        .fetch_one(db)
        .await?;
    let errors = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM source_errors e JOIN scan_runs r ON r.id=e.run_id WHERE e.run_id=$1 AND e.id>r.attempt_error_floor")
        .bind(run)
        .fetch_one(db)
        .await?;
    let state = if result.is_err() || target.is_none() && n == 0 && errors > 0 {
        "failed"
    } else if errors > 0 {
        "partial"
    } else {
        "ok"
    };
    sqlx::query("UPDATE scan_runs SET status=$2,processed=$3,finished_at=now() WHERE id=$1")
        .bind(run)
        .bind(state)
        .bind(n as i32)
        .execute(db)
        .await?;
    tracing::info!(run, state, n, errors, "scan complete");
    result?;
    ensure!(state != "failed", "no results, see source_errors");
    Ok(run)
}
async fn collect(db: &PgPool, c: &Config, run: i64, only: Option<&str>) -> Result<()> {
    collect_with(db, c, run, only, crate::sources::other::build).await
}

type CollectorFactory = fn(&str, Http, &[String]) -> Result<Box<dyn SourceCollector>>;

#[cfg(test)]
mod reliability_tests;

async fn collect_with(
    db: &PgPool,
    c: &Config,
    run: i64,
    only: Option<&str>,
    build: CollectorFactory,
) -> Result<()> {
    let c = &c.effective(db).await?;
    let http = Http::new()?;
    let mut raw = vec![];
    let mut checked = Vec::new();
    let profiles = due(db, c, "github").await?;
    if only.is_some() || c.scanner.sources.iter().any(|s| s == "github") {
        raw.extend(github(db, c, run, http.clone(), &profiles, only, &mut checked).await?);
    }
    if only.is_none() {
        use futures_util::{StreamExt, stream};
        let sources = c
            .scanner
            .sources
            .iter()
            .filter(|s| *s != "github")
            .cloned()
            .collect::<Vec<_>>();
        let jobs = stream::iter(sources)
            .map(|src| {
                let http = http.clone();
                async move {
                    let profiles = due(db, c, &src).await?;
                    let adapter = build(&src, http.clone(), &c.scanner.rss)?;
                    let mut rows = vec![];
                    let mut candidate = None;
                    let mut failed = false;
                    let limit = c.scanner.max_projects_per_source;
                    let p = profiles.iter().find(|p| p.accepts(&src));
                    let quota = if p.is_some() { (limit / 3).min(15) } else { 0 };
                    let mut queries = vec![(
                        None,
                        Query {
                            limit: limit - quota,
                            ..Query::default()
                        },
                    )];
                    if let Some(p) = p
                        && quota > 0
                    {
                        queries.push((
                            Some(p),
                            Query {
                                term: {
                                    let terms=p.search_terms();
                                    let slot=Utc::now().timestamp() as usize/(60*p.interval_minutes as usize);
                                    terms[slot%terms.len()].clone()
                                },
                                limit: quota,
                                min_age: p.min_age,
                                max_age: p.max_age,
                                mode: "profile".into(),
                            },
                        ))
                    }
                    for (id, q) in queries {
                        match adapter.collect(&q).await {
                            Ok(mut got) => {
                                if got.iter().any(|r| r.data["partial_errors"].is_array()) {
                                    failed = true;
                                    error(db, run, &src, "partial response").await?
                                }
                                if let Some(p) = id {
                                    candidate = Checkpoint::new(p, &src, &got);
                                }
                                rows.append(&mut got);
                            }
                            Err(e) => {
                                failed = true;
                                error(db, run, &src, &e.to_string()).await?;
                                break;
                            }
                        }
                    }
                    if !matches!(src.as_str(), "hn" | "reddit" | "rss") {
                        let watched: Vec<(String, String)> = sqlx::query_as(
                            "SELECT p.canonical, (array_agg(s.raw_data->>'name' ORDER BY s.fetched_at DESC))[1]
                             FROM watchlist w JOIN projects p USING(canonical)
                             JOIN project_sources s ON s.project_id=p.id
                             WHERE s.source=$1 GROUP BY p.canonical
                             ORDER BY max(s.fetched_at) LIMIT $2",
                        )
                        .bind(&src)
                        .bind(limit.min(10) as i64)
                        .fetch_all(db)
                        .await?;
                        for (key, name) in watched {
                            if rows.iter().any(|r| store::canonical(&r.url).ok().as_deref() == Some(&key)) {
                                continue;
                            }
                            match crate::sources::other::refresh(&http, &src, &name, &key).await {
                                Ok(r) => {
                                    if rows.len() >= limit {
                                        rows.pop();
                                    }
                                    rows.insert(0, r)
                                }
                                Err(e) => {
                                    failed = true;
                                    error(db, run, &src, &e.to_string()).await?;
                                }
                            }
                        }
                    }
                    status(db, &src, store::distinct(&rows), failed).await?;
                    Ok::<_, anyhow::Error>((rows, candidate))
                }
            })
            .buffer_unordered(5);
        futures_util::pin_mut!(jobs);
        while let Some(result) = jobs.next().await {
            let (rows, candidate) = result?;
            raw.extend(rows);
            checked.extend(candidate);
        }
    }
    let retained: HashSet<_> = raw.iter().filter_map(observation_key).collect();
    checked.retain(|candidate| candidate.retained(&retained));
    persist(db, c, run, raw, only, false).await?;
    commit_checkpoints(db, run, checked).await
}

async fn persist(
    db: &PgPool,
    c: &Config,
    run: i64,
    raw: Vec<RawProject>,
    only: Option<&str>,
    targeted: bool,
) -> Result<()> {
    let mut groups: BTreeMap<String, Vec<RawProject>> = BTreeMap::new();
    for r in raw {
        match store::canonical(&r.url) {
            Ok(key) => groups.entry(key).or_default().push(r),
            Err(_) => error(db, run, &r.source, "invalid project URL").await?,
        }
    }
    let mut selected: Vec<_> = groups
        .iter()
        .filter(|(_, rows)| rows[0].data["readme"].is_string() || only.is_some())
        .map(|(k, rows)| (rows[0].data["stars"].as_i64(), k.clone()))
        .collect();
    selected.sort_by(|a, b| b.cmp(a));
    let mut chosen = HashSet::new();
    // An external reviewer can own analysis without changing saved provider choices.
    let external = std::env::var("FORGEGLIMPSE_EXTERNAL_REVIEW").as_deref() == Ok("1");
    let routes = if targeted || external {
        None
    } else {
        match crate::llm::vault::load(db).await {
            Ok(v) => Some(v.routes),
            Err(_) => {
                error(db, run, "llm", "cannot unlock AI connections").await?;
                None
            }
        }
    };
    if routes
        .as_ref()
        .is_some_and(|m| c.llm.enabled || m.contains_key("utility") || m.contains_key("commercial"))
    {
        for (_, key) in selected.into_iter().take(c.llm.max_projects) {
            let r = &mut groups.get_mut(&key).unwrap()[0];
            if c.llm.enabled
                && let Err(e) = crate::llm::embedding(&c.llm, r).await
            {
                error(db, run, "embedding", &e.to_string()).await?
            }
            chosen.insert(key);
        }
    }
    let mut peers: Vec<_> = sqlx::query_scalar::<_, Json<RawProject>>(
        "SELECT current_data FROM projects ORDER BY (score->>'total')::int DESC LIMIT 200",
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|x| x.0)
    .collect();
    let mut keys: HashSet<_> = peers
        .iter()
        .filter_map(|r| store::canonical(&r.url).ok())
        .collect();
    for (k, rows) in &groups {
        if keys.insert(k.clone()) && peers.len() < 300 {
            peers.push(rows[0].clone())
        }
    }
    for (key, rows) in &groups {
        let (id, _score, r) = store::record(db, c, run, rows, &peers)
            .await
            .context("save project")?;
        if !targeted {
            crate::telegram::events(db, c, id, &r, &_score).await?;
        }
        if chosen.contains(key)
            && let Some(routes) = routes.as_ref()
            && let Err(e) = crate::llm::routed_analysis(db, &c.llm, id, &r, routes).await
        {
            error(db, run, "llm", &e.to_string()).await?
        }
    }
    if !targeted && only.is_none() && !groups.is_empty() {
        store::clusters(db).await?;
    }
    Ok(())
}
