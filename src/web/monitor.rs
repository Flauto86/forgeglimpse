use super::{App, Error, MISSING, Output};
use crate::scan::monitor;
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{get, post},
};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(super) fn router() -> Router<App> {
    Router::new()
        .route("/api/architecture/{id}/collect", post(collect))
        .route("/api/radar/sources", get(sources).post(toggle))
        .route("/api/radar/compare/{id}", get(preview).post(save))
}
async fn collect(State(a): State<App>, Path(id): Path<i64>) -> Output {
    let url: String = sqlx::query_scalar("SELECT canonical FROM projects WHERE id=$1")
        .bind(id)
        .fetch_optional(&a.db)
        .await?
        .ok_or(MISSING)?;
    if url
        .strip_prefix("https://github.com/")
        .and_then(|n| crate::store::repo(n).ok())
        .is_none()
    {
        return Err(Error(StatusCode::BAD_REQUEST, "GitHub repository required"));
    }
    crate::readmes::library::architecture(&a.db, Some(id)).await?;
    Ok(Json(json!({"ok":true,"queued":true})))
}
#[derive(Deserialize)]
struct Toggle {
    enabled: bool,
}
async fn toggle(State(a): State<App>, Json(v): Json<Toggle>) -> Output {
    sqlx::query("INSERT INTO settings(key,value) VALUES ('radar_enabled',to_jsonb($1::bool)) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
        .bind(v.enabled).execute(&a.db).await?;
    Ok(Json(json!({"enabled":v.enabled})))
}
async fn sources(State(a): State<App>) -> Output {
    let c = a.c.effective(&a.db).await?;
    let rows = sqlx::query_scalar::<_, Value>(
        "SELECT to_jsonb(s) FROM radar_sources s WHERE source=ANY($1)",
    )
    .bind(&c.scanner.sources)
    .fetch_all(&a.db)
    .await?;
    let items = c
        .scanner
        .sources
        .iter()
        .map(|src| {
            let mut v = rows
                .iter()
                .find(|r| r["source"] == *src)
                .cloned()
                .unwrap_or_else(|| json!({"source":src}));
            let cursor = v["cursor"].as_i64().unwrap_or_default();
            v["next"] = json!(monitor::term(cursor));
            if !v["attempted_at"].is_null() {
                v["phrase"] = json!(monitor::term(if v["problem"].is_null() {
                    cursor.saturating_sub(1).max(0)
                } else {
                    cursor
                }));
            }
            v
        })
        .collect::<Vec<_>>();
    let gaps = sqlx::query_scalar::<_, Value>(
        "SELECT to_jsonb(g) FROM radar_gaps g WHERE source=ANY($1) ORDER BY id DESC LIMIT 30",
    )
    .bind(&c.scanner.sources)
    .fetch_all(&a.db)
    .await?;
    let pending: i64 = sqlx::query_scalar("SELECT count(*) FROM radar_dirty")
        .fetch_one(&a.db)
        .await?;
    Ok(Json(
        json!({"enabled":monitor::enabled(&a.db).await?,"items":items,"gaps":gaps,"pending":pending}),
    ))
}

const INVALID: Error = Error(StatusCode::BAD_REQUEST, "Invalid comparison");
#[derive(Deserialize)]
struct Window {
    days: i32,
    #[serde(default)]
    profiles: String,
}
impl Window {
    async fn scope(&self, a: &App, id: i64) -> Result<Vec<String>, Error> {
        if !matches!(self.days, 7 | 30) || self.profiles.len() > 8192 {
            return Err(INVALID);
        }
        if !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM radar_projects WHERE project_id=$1)",
        )
        .bind(id)
        .fetch_one(&a.db)
        .await?
        {
            return Err(MISSING);
        }
        let c = a.c.effective(&a.db).await?;
        let mut list = Vec::new();
        if !self.profiles.is_empty() {
            for s in self.profiles.split(',') {
                if !c.profiles.iter().any(|p| p.id == s) {
                    return Err(INVALID);
                }
                list.push(s.to_owned());
            }
        }
        list.sort();
        list.dedup();
        Ok(list)
    }
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Metrics {
    unique: u32,
    marked: u32,
    useful: u32,
    lag: Option<f64>,
    hits: Option<u32>,
    calls: Option<u32>,
    seconds: Option<f64>,
    memory: Option<f64>,
}
impl Metrics {
    fn valid(&self) -> bool {
        self.useful <= self.marked
            && self.marked <= self.unique
            && self.hits.is_none_or(|n| n >= self.unique)
            && [self.lag, self.seconds, self.memory]
                .into_iter()
                .flatten()
                .all(|n| (0.0..=1e12).contains(&n))
            && (self.unique > 0 || self.lag.is_none())
    }
}
async fn baseline(
    a: &App,
    scope: &[String],
    days: i32,
    until: DateTime<Utc>,
) -> Result<Metrics, Error> {
    // Repeated snapshots are observations, not duplicate results. The raw
    // pre-deduplication hit count is available only in an instrumented trial.
    let rows=sqlx::query_as::<_,(DateTime<Utc>,Option<String>,Option<String>)>("SELECT p.first_seen,p.current_data#>>'{data,created_at}',m.mark FROM projects p
        LEFT JOIN LATERAL (SELECT mark FROM recommendation_events WHERE project_id=p.id AND changed_at<=$1 ORDER BY id DESC LIMIT 1) m ON true
        WHERE p.first_seen>$2 AND p.first_seen<=$1 AND (cardinality($3::text[])=0 OR p.matches && $3)")
        .bind(until).bind(until-Duration::days(days.into())).bind(scope).fetch_all(&a.db).await?;
    let mut counts = Metrics::default();
    let mut sum = 0.0;
    let mut n = 0;
    for (seen, created, mark) in rows {
        counts.unique += 1;
        if let Some(m) = mark {
            counts.marked += 1;
            counts.useful += u32::from(matches!(m.as_str(), "using" | "interesting"));
        }
        if let Some(created) = created
            .and_then(|s| s.parse::<DateTime<Utc>>().ok())
            .filter(|&d| d <= seen)
        {
            sum += (seen - created).num_seconds() as f64 / 3600.0;
            n += 1;
        }
    }
    if n > 0 {
        counts.lag = Some(sum / f64::from(n));
    }
    Ok(counts)
}
async fn preview(State(a): State<App>, Path(id): Path<i64>, Query(w): Query<Window>) -> Output {
    let scope = w.scope(&a, id).await?;
    let until = Utc::now();
    let local = baseline(&a, &scope, w.days, until).await?;
    let history=sqlx::query_scalar::<_,Value>("SELECT to_jsonb(t) FROM radar_trials t WHERE project_id=$1 AND scope=$2 AND days=$3 ORDER BY id DESC LIMIT 10")
        .bind(id).bind(&scope).bind(w.days).fetch_all(&a.db).await?;
    Ok(Json(
        json!({"until":until,"baseline":local,"history":history}),
    ))
}
#[derive(Deserialize)]
struct Trial {
    #[serde(flatten)]
    window: Window,
    until: DateTime<Utc>,
    baseline: Metrics,
    candidate: Metrics,
    evidence: String,
}
async fn save(State(a): State<App>, Path(id): Path<i64>, Json(v): Json<Trial>) -> Output {
    let scope = v.window.scope(&a, id).await?;
    let evidence = v.evidence.trim();
    let now = Utc::now();
    if !(now - Duration::hours(1)..=now).contains(&v.until)
        || evidence.is_empty()
        || evidence.chars().count() > 700
        || evidence.contains('\0')
        || !v.candidate.valid()
        || !v.baseline.valid()
    {
        return Err(INVALID);
    }
    let mut local = baseline(&a, &scope, v.window.days, v.until).await?;
    if (local.unique, local.marked, local.useful)
        != (v.baseline.unique, v.baseline.marked, v.baseline.useful)
    {
        return Err(Error(StatusCode::CONFLICT, "Refresh local observations"));
    }
    local.calls = v.baseline.calls;
    local.memory = v.baseline.memory;
    local.hits = v.baseline.hits;
    local.seconds = v.baseline.seconds;
    let saved=sqlx::query("INSERT INTO radar_trials(project_id,scope,days,until_at,baseline,candidate,evidence) VALUES ($1,$2,$3,$4,$5,$6,$7) ON CONFLICT DO NOTHING")
        .bind(id).bind(scope).bind(v.window.days).bind(v.until).bind(json!(local)).bind(json!(v.candidate)).bind(evidence).execute(&a.db).await?;
    Ok(Json(json!({"saved":saved.rows_affected()>0})))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn impossible_measurements() {
        let mut m = Metrics {
            unique: 7,
            marked: 4,
            useful: 5,
            ..Metrics::default()
        };
        assert!(!m.valid());
        m.useful = 4;
        assert!(m.valid());
        m.hits = Some(6);
        assert!(!m.valid());
        m.hits = None;
        m.seconds = Some(-1.);
        assert!(!m.valid())
    }
}
