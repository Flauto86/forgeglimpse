use super::*;
use chrono::Duration;

fn project(data: Value) -> RawProject {
    let mut p = RawProject::new(
        "github",
        "org/a",
        "https://github.com/org/a",
        "https://api.github.com/repos/org/a",
    );
    p.fetched_at = "2026-06-15T12:00:00Z".parse().unwrap();
    p.data = data;
    p
}
fn score(data: Value) -> Value {
    evaluate(&project(data), &[], &[], &[], &[])
}

#[test]
fn no_history_is_not_zero_growth() {
    let r = score(json!({}));
    for k in [
        "age_days",
        "growth_1d",
        "growth_7d",
        "growth_30d",
        "stability",
        "acceleration",
        "forks_per_star",
        "contributors_per_star",
        "releases_per_month",
        "license_changed",
    ] {
        assert_eq!(r["metrics"].get(k), Some(&Value::Null), "{k}");
    }
    assert_eq!(r["penalties"], json!({}));
    assert_eq!(r["total"], 0);
}

#[test]
fn deltas_stability_acceleration_and_changes() {
    let p = project(
        json!({"stars":100,"forks":10,"contributors":2,"commits":20,"releases":5,
        "pushed_at":"2026-06-10T12:00:00Z","created_at":"2026-01-01T03:00:00+03:00",
        "license":"MIT","readme_sha":"A","dependencies_sha":"D"}),
    );
    let mut history = vec![];
    for (days, stars, commits) in [(1, 103, 20), (7, 79, 20), (14, 72, 10), (30, 25, 3)] {
        let mut h = project(
            json!({"stars":stars,"commits":commits,"release":"v1","releases":2,
            "license":"BSD-2-Clause","readme_sha":"B","dependencies_sha":"D"}),
        );
        h.fetched_at -= Duration::days(days);
        history.push(h);
    }
    let m = history::metrics(&p, &history);
    assert_eq!(m["growth_1d"], -3);
    assert_eq!(m["growth_7d"], 21);
    assert_eq!(m["growth_30d"], 75);
    assert_eq!(m["inactive_days"], 5);
    assert_eq!(m["age_days"], 165);
    assert_eq!(m["stability"], 0.5);
    assert_eq!(m["acceleration"], 2.);
    assert_eq!(m["releases_per_month"], 3.);
    assert_eq!(m["forks_per_star"], 0.1);
    assert_eq!(m["contributors_per_star"], 0.02);
    assert_eq!(m["license_changed"], true);
    assert_eq!(m["readme_changed"], true);
    assert_eq!(m["dependencies_changed"], false);
}

#[test]
fn stale_or_unrelated_baselines_are_ignored() {
    let p = project(json!({"stars":10}));
    let mut wrong = project(json!({"stars":1}));
    wrong.source = "gitlab".into();
    wrong.fetched_at -= Duration::days(1);
    let mut stale = project(json!({"stars":1}));
    stale.fetched_at -= Duration::days(3);
    let mut young = project(json!({"stars":1}));
    young.fetched_at -= Duration::hours(18);
    assert!(history::metrics(&p, &[young, wrong, stale])["growth_1d"].is_null());
}

#[test]
fn no_market_or_safety_claims_from_stars() {
    let r = score(json!({"stars":100_000}));
    assert_eq!(r["points"]["commercial"], 0);
    assert_eq!(r["points"]["growth"], 0);
    assert_eq!(r["penalties"], json!({}));
    assert_ne!(r["category"], "коммерчески интересный");
    assert!(r["commercial"].as_str().unwrap().contains("неизвестны"));
}

#[test]
fn copying_requires_multiple_signals() {
    let words = (1..100)
        .map(|i| format!("word{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    let p = project(
        json!({"readme":words,"structure":["src","main.rs","db.rs","Cargo.toml"],
        "topics":["rust"],"embedding":[1.,1.],"embedding_model":"local"}),
    );
    let mut q = p.clone();
    q.url = "https://github.com/other/project".into();
    q.name = "other/project".into();
    let copy = evaluate(&p, &[], &[q.clone()], &[], &[]);
    assert_eq!(copy["category"], "дубликат");
    assert_eq!(copy["points"]["novelty"], 0);
    assert_eq!(copy["nearest"]["signals"]["structure"], 1.);
    assert!(copy["nearest"]["signals"]["embedding"].as_f64().unwrap() > 0.99);
    q.data["structure"] = json!(["lib.rs"]);
    q.data["embedding_model"] = json!("other");
    let r = evaluate(&p, &[], &[q], &[], &[]);
    assert_ne!(r["category"], "дубликат");
    assert!(r["nearest"]["signals"].get("embedding").is_none());
}

#[test]
fn missing_licenses_are_distinct_from_unknown_or_denied() {
    assert_eq!(
        score(json!({"license":null}))["penalties"]["missing_license"],
        12
    );
    assert_eq!(
        score(json!({"license":"NOASSERTION"}))["penalties"],
        json!({})
    );
    let r = evaluate(
        &project(json!({"license":"AGPL-3.0-only"})),
        &[],
        &[],
        &[],
        &["agpl-3.0-only".into()],
    );
    assert_eq!(r["category"], "не подходит");
    assert_eq!(r["penalties"]["incompatible_license"], 20);
}

#[test]
fn security_overrides_archival_and_hype() {
    let mut d = json!({"stars":3000,"forks":2,"contributors":1});
    assert_eq!(
        score(d.clone())["category"],
        "хайп без подтверждённой ценности"
    );
    d["archived"] = json!(true);
    assert_eq!(score(d.clone())["category"], "заброшенный");
    d["findings"] = json!([{"severity":"HIGH","kind":"osv"}]);
    let r = score(d);
    assert_eq!(r["category"], "небезопасный");
    assert_eq!(r["serious_findings"], 1);
    assert_eq!(r["total"], 0);
}

#[test]
fn bounded_and_recomputable_with_multiple_profiles() {
    let p = project(
        json!({"contributors":6,"license":"MIT","stars":10000,"forks":100,"quickstart":true,
        "ci":true,"ci_state":"success","examples":true,"tests":true,"release":"v1","active_contributors":10,
        "readme":"Multilingual self-hosted SaaS for enterprise teams with pricing and API examples.",
        "description":"Help companies make products","sandbox_ok":true,"docker":true,"downloads":1000,
        "mentions":3,"pushed_at":"2026-06-14T12:00:00Z"}),
    );
    let r = evaluate(&p, &[], &[], &[("a".into(), 9), ("b".into(), 10)], &[]);
    assert_eq!(r["points"]["profile"], 10);
    let mut sum = 0;
    for (k, max) in [
        ("novelty", 15),
        ("growth", 15),
        ("health", 15),
        ("activity", 10),
        ("docs", 10),
        ("utility", 10),
        ("profile", 10),
        ("commercial", 10),
        ("community", 5),
    ] {
        let v = r["points"][k].as_i64().unwrap();
        assert!((0..=max).contains(&v), "{k}");
        sum += v;
    }
    assert_eq!(r["total"], sum);
    assert_eq!(r["category"], "коммерчески интересный");
    assert_eq!(r["fetched_at"], json!(p.fetched_at));
}

#[test]
fn nearest_baseline_uses_actual_observation_time() {
    let p = project(json!({"stars":50}));
    let mut h = project(json!({"stars":20}));
    h.fetched_at -= Duration::minutes(1439);
    let mut old = project(json!({"stars":2}));
    old.fetched_at -= Duration::hours(30);
    let r = evaluate(&p, &[h, old], &[], &[], &[]);
    assert_eq!(r["metrics"]["growth_1d"], 30);
    assert_eq!(r["metrics"]["span_1d_seconds"], 1439 * 60);
    assert_eq!(r["points"]["growth"], 12);
}

#[test]
fn dependency_license_can_trigger_policy() {
    let p =
        project(json!({"license":"MIT","dependencies":[{"name":"x","license":"AGPL-3.0-only"}]}));
    let r = evaluate(&p, &[], &[], &[], &["AGPL-3.0-only".into()]);
    assert_eq!(r["category"], "не подходит");
    assert_eq!(r["penalties"]["incompatible_license"], 20);
}

#[test]
fn extreme_counters_and_zero_stars() {
    let r = score(json!({"stars":0,"forks":i64::MAX,"contributors":1,"sandbox_ok":false}));
    assert!(r["metrics"]["forks_per_star"].is_null());
    assert_eq!(r["penalties"]["launch_failed"], 10);
}
