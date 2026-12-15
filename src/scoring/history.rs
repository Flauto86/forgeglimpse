use super::{RawProject, count, text};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

fn timestamp(data: &Value, key: &str) -> Option<DateTime<Utc>> {
    text(data, key)?.parse().ok()
}

// Small early jitter allows a job at 09:59 to use yesterday's 10:00 sample.
// Do not extrapolate short histories. Save actual spans alongside each delta.
fn baseline<'a>(now: &RawProject, history: &'a [RawProject], days: i64) -> Option<&'a RawProject> {
    let seconds = days * 86_400;
    let tolerance = match days {
        1 => 6,
        30 => 72,
        _ => 24,
    } * 3600;
    history
        .iter()
        .filter(|p| {
            let elapsed = (now.fetched_at - p.fetched_at).num_seconds();
            p.source == now.source && (seconds - 900..=seconds + tolerance).contains(&elapsed)
        })
        .min_by_key(|p| ((now.fetched_at - p.fetched_at).num_seconds() - seconds).unsigned_abs())
}

fn delta(current: &RawProject, previous: Option<&RawProject>, key: &str) -> Option<i64> {
    Some(count(&current.data, key)? - count(&previous?.data, key)?)
}

fn ratio(numerator: Option<i64>, denominator: Option<i64>) -> Option<f64> {
    Some(numerator? as f64 / denominator.filter(|v| *v > 0)? as f64)
}

fn changed(now: &RawProject, history: &[RawProject], keys: &[&str]) -> Option<bool> {
    // Do not interpret a failed request as a disappearing README or licence.
    for key in keys {
        for p in history
            .iter()
            .filter(|p| p.source == now.source && p.fetched_at < now.fetched_at)
        {
            if let (Some(a), Some(b)) = (now.data.get(*key), p.data.get(*key))
                && (*key == "license" || (!a.is_null() && !b.is_null()))
            {
                return Some(a != b);
            }
        }
    }
    None
}

pub(super) fn metrics(now: &RawProject, history: &[RawProject]) -> Value {
    let d = &now.data;
    let age = |k| {
        timestamp(d, k)
            .filter(|t| *t <= now.fetched_at)
            .map(|t| (now.fetched_at - t).num_days())
    };
    let days = age("created_at");
    let inactive = ["pushed_at", "last_commit_at", "last_release_at"]
        .into_iter()
        .filter_map(age)
        .min();
    let stars = count(d, "stars");
    let mut result = json!({
        "age_days":days,"inactive_days":inactive,
        "contributors_per_star":ratio(count(d,"contributors"),stars),
        "forks_per_star":ratio(count(d,"forks"),stars),
        "license_changed":changed(now,history,&["license_sha","license"]),
        "readme_changed":changed(now,history,&["readme_sha","readme"]),
        "dependencies_changed":changed(now,history,&["dependencies_sha","dependencies"])
    });
    let mut rates = Vec::new();
    let mut newer = Some(now);
    // Four consecutive independent weekly intervals. Stability = fraction
    // of observed weeks with new commits; acceleration in stars/day per week.
    for week in 1..=4 {
        let older = baseline(now, history, week * 7);
        let commits = newer
            .and_then(|n| delta(n, older, "commits"))
            .filter(|n| *n >= 0);
        if let Some(v) = commits {
            rates.push(v > 0);
        }
        newer = older;
    }
    result["stability"] = json!(
        (rates.len() >= 2)
            .then(|| rates.iter().filter(|b| **b).count() as f64 / rates.len() as f64)
    );
    result["weeks_observed"] = json!(rates.len());
    let rate = |a: &RawProject, b: &RawProject, k: &str| -> Option<f64> {
        Some(
            delta(a, Some(b), k)? as f64 * 86400.0
                / (a.fetched_at - b.fetched_at).num_seconds() as f64,
        )
    };
    let w1 = baseline(now, history, 7);
    let w2 = baseline(now, history, 14);
    result["acceleration"] = json!(
        w1.zip(w2)
            .and_then(|(a, b)| Some(rate(now, a, "stars")? - rate(a, b, "stars")?))
    );
    result["releases_per_month"] = json!(
        baseline(now, history, 30)
            .and_then(|b| rate(now, b, "releases"))
            .filter(|v| *v >= 0.0)
            .map(|v| v * 30.0)
    );
    for days in [1, 7, 30] {
        let b = baseline(now, history, days);
        result[format!("baseline_{days}d")] = json!(b.map(|p| p.fetched_at));
        result[format!("span_{days}d_seconds")] =
            json!(b.map(|p| (now.fetched_at - p.fetched_at).num_seconds()));
        for k in [
            "stars",
            "forks",
            "watchers",
            "issues",
            "prs",
            "contributors",
            "commits",
            "releases",
            "downloads",
            "pulls",
            "mentions",
        ] {
            let key = if k == "stars" { "growth" } else { k };
            result[format!("{key}_{days}d")] = json!(delta(now, b, k));
        }
    }
    result
}
