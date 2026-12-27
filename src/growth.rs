//! GitHub rankings computed from the same bounded observations for the UI and worker.
use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use serde_json::Value;
use sqlx::PgConnection;
use std::collections::HashMap;

type Stamp = DateTime<Utc>;
pub(crate) const LIMIT_KEY: &str = "growth/limit";
const PERIODS: [i64; 2] = [7, 30];
const METRICS: [&str; 4] = ["stars", "percent", "commits", "prs"];

#[derive(sqlx::FromRow)]
struct Sample {
    id: i64,
    name: String,
    at: Stamp,
    numbers: Value,
}

impl Sample {
    fn number(&self, k: usize) -> Option<i64> {
        self.numbers[k].as_i64().filter(|v| *v >= 0)
    }
}

#[derive(Serialize)]
pub(crate) struct Rankings {
    pub limit: usize,
    as_of: Option<Stamp>,
    oldest: Option<Stamp>,
    coverage: usize,
    activity_count: usize,
    activity_fresh: usize,
    activity_latest: Option<Stamp>,
    lists: Vec<List>,
    pub picks: Vec<Pick>,
}
#[derive(Serialize)]
struct List {
    days: i64,
    metric: &'static str,
    eligible: usize,
    rows: Vec<Row>,
}
#[derive(Serialize)]
struct Row {
    id: i64,
    name: String,
    at: Stamp,
    base_at: Stamp,
    base: Option<i64>,
    stars: Option<i64>,
    value: f64,
}
#[derive(Serialize)]
pub(crate) struct Pick {
    pub id: i64,
    name: String,
    reasons: Vec<Reason>,
    pub status: &'static str,
}
#[derive(Serialize)]
struct Reason {
    days: i64,
    metric: &'static str,
    rank: usize,
    value: f64,
}

impl List {
    fn add(&mut self, s: &Sample, base_at: Stamp, base: Option<i64>, value: f64) {
        self.eligible += 1;
        if value > 0.0 {
            self.rows.push(Row {
                id: s.id,
                name: s.name.clone(),
                at: s.at,
                base_at,
                base,
                stars: s.number(0),
                value,
            });
        }
    }
}

// Match the nearest dated observation, using the same tolerance as scoring.
// Never infer new PRs from the difference between two open-PR counts.
fn measure(samples: &[Sample], cutoff: Stamp, lists: &mut [List]) {
    let recent = || samples.iter().take_while(|s| s.at >= cutoff);
    let latest = recent().find(|s| s.number(0).is_some());
    for (index, days) in PERIODS.into_iter().enumerate() {
        let block = &mut lists[index * 4..index * 4 + 4];
        if let Some(end) = latest {
            let target = end.at - Duration::days(days);
            let tolerance = Duration::hours(if days == 7 { 24 } else { 72 });
            let prev = samples
                .iter()
                .filter(|s| {
                    s.at >= target - tolerance
                        && s.at <= target + Duration::minutes(15)
                        && s.number(0).is_some()
                })
                .min_by_key(|s| (s.at - target).num_milliseconds().unsigned_abs());
            if let Some(start) = prev {
                let base = start.number(0).unwrap();
                let gain = (end.number(0).unwrap() - base) as f64;
                block[0].add(end, start.at, Some(base), gain);
                if base > 0 {
                    block[1].add(end, start.at, Some(base), gain * 100.0 / base as f64);
                }
            }
        }
        for field in 0..2 {
            let k = 1 + index * 2 + field;
            if let Some((s, n)) = recent().find_map(|s| s.number(k).map(|n| (s, n))) {
                block[2 + field].add(s, s.at - Duration::days(days), None, n as f64);
            }
        }
    }
}

fn merge(lists: &mut [List], limit: usize) -> Vec<Pick> {
    for list in &mut *lists {
        list.rows
            .sort_unstable_by(|a, b| b.value.total_cmp(&a.value).then_with(|| a.id.cmp(&b.id)));
        list.rows.truncate(limit);
    }
    let mut picks: Vec<Pick> = Vec::new();
    let mut seen = HashMap::new();
    // Continue even after filling the selection to collect later reasons.
    for i in 0..limit {
        for list in lists.iter() {
            let Some(row) = list.rows.get(i) else {
                continue;
            };
            if picks.len() == limit && !seen.contains_key(&row.id) {
                continue;
            }
            let idx = *seen.entry(row.id).or_insert_with(|| {
                picks.push(Pick {
                    id: row.id,
                    name: row.name.clone(),
                    reasons: vec![],
                    status: "new",
                });
                picks.len() - 1
            });
            picks[idx].reasons.push(Reason {
                days: list.days,
                metric: list.metric,
                rank: i + 1,
                value: row.value,
            });
        }
    }
    picks
}

fn build(samples: &[Sample], now: Stamp, limit: usize, oldest: Option<Stamp>) -> Rankings {
    let mut lists = PERIODS
        .into_iter()
        .flat_map(|days| {
            METRICS.map(|metric| List {
                days,
                metric,
                eligible: 0,
                rows: vec![],
            })
        })
        .collect::<Vec<_>>();
    let cutoff = now - Duration::days(7);
    let mut coverage = 0;
    let mut activity_count = 0;
    let mut activity_fresh = 0;
    let mut activity_latest = None;
    for group in samples.chunk_by(|a, b| a.id == b.id) {
        if group[0].at < cutoff {
            continue;
        }
        coverage += 1;
        if let Some(s) = group
            .iter()
            .take_while(|s| s.at >= cutoff)
            .find(|s| (1..=4).any(|i| s.number(i).is_some()))
        {
            activity_count += 1;
            activity_fresh += usize::from(s.at >= now - Duration::hours(24));
            activity_latest = activity_latest.max(Some(s.at));
        }
        measure(group, cutoff, &mut lists);
    }
    let picks = merge(&mut lists, limit);
    Rankings {
        limit,
        as_of: samples.iter().map(|s| s.at).max(),
        oldest,
        coverage,
        activity_count,
        activity_fresh,
        activity_latest,
        lists,
        picks,
    }
}

pub(crate) async fn rankings(db: &mut PgConnection) -> Result<Rankings> {
    rankings_at(db, Utc::now()).await
}

// Same production query; tests supply a frozen observation window.
pub(crate) async fn rankings_at(db: &mut PgConnection, now: Stamp) -> Result<Rankings> {
    let limit = sqlx::query_scalar::<_, Value>("SELECT value FROM settings WHERE key=$1")
        .bind(LIMIT_KEY)
        .fetch_optional(&mut *db)
        .await?
        .and_then(|n| n.as_u64())
        .filter(|n| matches!(n, 50 | 100))
        .unwrap_or(50) as usize;
    let oldest = sqlx::query_scalar::<_, Option<Stamp>>(
        "SELECT least((SELECT min(fetched_at) FROM project_snapshots WHERE raw_data->>'source'='github'),
             (SELECT min(fetched_at) FROM github_activity_samples))",
    )
    .fetch_one(&mut *db)
    .await?;
    // The oldest allowed baseline is 7 + 30 + 3 days old. Transfer only counters.
    let samples = sqlx::query_as::<_, Sample>(
        "SELECT s.project_id AS id,p.name,s.fetched_at AS at,s.run_id AS seq,
        jsonb_build_array(s.raw_data#>'{data,stars}',s.raw_data#>'{data,activity_commits_7d}',
            s.raw_data#>'{data,activity_prs_7d}',s.raw_data#>'{data,activity_commits_30d}',
            s.raw_data#>'{data,activity_prs_30d}') AS numbers
        FROM project_snapshots s JOIN projects p ON p.id=s.project_id
        WHERE s.raw_data->>'source'='github' AND s.fetched_at BETWEEN $1 AND $2
        UNION ALL
        SELECT a.project_id,p.name,a.fetched_at,0::bigint,
            jsonb_build_array(a.stars,a.commits_7d,a.prs_7d,a.commits_30d,a.prs_30d)
        FROM github_activity_samples a JOIN projects p ON p.id=a.project_id
        WHERE a.fetched_at BETWEEN $1 AND $2
        ORDER BY id,at DESC,seq DESC",
    )
    .bind(now - Duration::days(40))
    .bind(now)
    .fetch_all(&mut *db)
    .await?;
    Ok(build(&samples, now, limit, oldest))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashSet;
    fn sample(id: i64, at: Stamp, numbers: Value) -> Sample {
        Sample {
            id,
            name: format!("repo-{id}"),
            at,
            numbers,
        }
    }
    #[test]
    fn windows_ignore_missing_zero_baseline_and_stale_counts() {
        let now = Utc::now();
        let ago = |days| now - Duration::days(days);
        let s = vec![
            sample(1, now, json!([50, null, null, null, null])),
            sample(1, ago(1), json!([42, 2, 4, 15, 17])),
            sample(1, ago(7), json!([20])),
            sample(1, ago(30), json!([0])),
            sample(2, now, json!([5, null, 0])),
            sample(2, ago(5), json!([1])),
            sample(3, ago(8), json!([90, 500, 100])),
            sample(3, ago(15), json!([2])),
        ];
        let g = build(&s, now, 50, Some(ago(30)));
        assert_eq!(g.coverage, 2);
        assert_eq!(g.activity_count, 2);
        assert_eq!(g.activity_fresh, 2);
        assert_eq!(g.activity_latest, Some(now));
        assert_eq!(g.lists.len(), 8);
        assert_eq!(g.lists[0].rows[0].value, 30.);
        assert_eq!(g.lists[1].rows[0].value, 150.);
        assert_eq!(g.lists[2].rows[0].at, ago(1));
        assert_eq!(g.lists[3].eligible, 2);
        assert_eq!(g.lists[3].rows.len(), 1);
        assert_eq!(g.lists[4].rows[0].value, 50.);
        assert_eq!(g.lists[5].eligible, 0);
        assert_eq!(g.picks.len(), 1);
        assert_eq!(g.picks[0].reasons.len(), 7);
    }

    #[test]
    fn round_robin_caps_distinct_ids_without_losing_late_reasons() {
        let now = Utc::now();
        let mut s = Vec::new();
        for i in 1..=120 {
            s.push(sample(i, now, json!([i + 1, 121 - i, i, 121 - i, i])));
            for days in PERIODS {
                s.push(sample(i, now - Duration::days(days), json!([1])));
            }
        }
        for cap in [50, 100] {
            let g = build(&s, now, cap, None);
            assert_eq!(
                g.picks.iter().map(|p| p.id).collect::<HashSet<_>>().len(),
                cap
            );
            assert_eq!((g.picks[0].id, g.picks[1].id), (120, 1));
            assert!(g.lists.iter().all(|l| l.rows.len() == cap));
            assert_eq!(g.picks[0].reasons.len(), 6);
            if cap == 100 {
                assert!(
                    g.picks
                        .iter()
                        .any(|p| p.reasons.iter().any(|r| r.rank == 100))
                );
            }
        }
    }
}
