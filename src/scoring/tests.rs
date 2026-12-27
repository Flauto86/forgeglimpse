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
fn b06_same_canonical_project_is_not_its_own_duplicate() {
    let words = (1..100)
        .map(|i| format!("word{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    let p = project(json!({"readme":words,"structure":["src","main.rs","db.rs","Cargo.toml"]}));
    let mut alias = p.clone();
    alias.url = "https://www.github.com/ORG/A.git?ref=example".into();
    let r = evaluate(&p, &[], &[alias], &[], &[]);
    assert_ne!(
        r["category"], "дубликат",
        "canonical alias was compared as different project"
    );
    assert!(r["nearest"].is_null());
}

#[test]
fn b06_incompatible_counter_origins_do_not_measure_growth() {
    let p = project(json!({"downloads":20000,"downloads_source":"crates",
        "downloads_subject":"https://crates.io/crates/tool","downloads_as_of":"2026-06-15T12:00:00Z",
        "downloads_evidence":"https://crates.io/api/v1/crates/tool"}));
    let mut previous = project(json!({"downloads":10,"downloads_source":"npm",
        "downloads_subject":"https://www.npmjs.com/package/tool","downloads_as_of":"2026-06-08T12:00:00Z",
        "downloads_evidence":"https://registry.npmjs.org/tool"}));
    previous.fetched_at -= Duration::days(7);
    let r = evaluate(&p, &[previous.clone()], &[], &[], &[]);
    assert!(
        r["metrics"]["downloads_7d"].is_null(),
        "different registry counters are incomparable"
    );
    assert_eq!(r["points"]["growth"], 0);
    previous.data = json!({"downloads":20000,"downloads_source":"crates",
        "downloads_subject":"https://crates.io/crates/other","downloads_as_of":"2026-06-08T12:00:00Z",
        "downloads_evidence":"https://crates.io/api/v1/crates/other"});
    assert!(
        history::metrics(&p, &[previous.clone()])["downloads_7d"].is_null(),
        "different packages in one registry are incomparable"
    );
    previous.data["downloads_subject"] = p.data["downloads_subject"].clone();
    assert_eq!(
        history::metrics(&p, &[previous.clone()])["downloads_7d"],
        0,
        "same observed counter with no change must remain zero even if endpoint differs"
    );
    previous
        .data
        .as_object_mut()
        .unwrap()
        .remove("downloads_as_of");
    assert!(
        history::metrics(&p, &[previous])["downloads_7d"].is_null(),
        "legacy merged counter time is unknown"
    );
}

#[test]
fn b06_rolling_download_window_is_not_cumulative_growth() {
    let mut now = project(json!({"downloads":20000,"download_window":"month",
        "package_url":"https://www.npmjs.com/package/tool"}));
    now.source = "npm".into();
    let mut before = now.clone();
    before.fetched_at -= Duration::days(7);
    before.data["downloads"] = json!(10);
    let r = evaluate(&now, &[before], &[], &[], &[]);
    assert!(r["metrics"]["downloads_7d"].is_null());
    assert_eq!(r["points"]["growth"], 0);
}

#[test]
fn b06_counter_interval_uses_its_own_observations() {
    let now = project(json!({"downloads":20000,"downloads_source":"crates",
        "downloads_subject":"https://crates.io/crates/tool","downloads_as_of":"2026-06-08T12:00:00Z",
        "downloads_evidence":"https://crates.io/api/v1/crates/tool","download_window":"all"}));
    let mut before = now.clone();
    before.fetched_at -= Duration::days(7);
    before.data["downloads"] = json!(10);
    assert!(
        history::metrics(&now, &[before.clone()])["downloads_7d"].is_null(),
        "one shared observation time cannot establish growth"
    );
    let mut next = now.clone();
    next.data["downloads_as_of"] = json!(now.fetched_at);
    let measured = history::metrics(&next, &[before]);
    assert_eq!(measured["downloads_7d"], 19990);
}

#[test]
fn b06_counter_baseline_uses_comparable_measurement() {
    let now = project(json!({"downloads":20000,"downloads_source":"crates",
        "downloads_subject":"https://crates.io/crates/tool","downloads_as_of":"2026-06-15T12:00:00Z"}));
    let mut nearest = now.clone();
    nearest.fetched_at -= Duration::days(7);
    nearest.data["downloads_subject"] = json!("https://crates.io/crates/other");
    nearest.data["downloads_as_of"] = json!(nearest.fetched_at);
    let mut compatible = now.clone();
    compatible.fetched_at -= Duration::days(7) + Duration::hours(1);
    compatible.data["downloads_as_of"] = json!(compatible.fetched_at);
    compatible.data["downloads"] = json!(10);
    let m = history::metrics(&now, &[nearest, compatible]);
    assert_eq!(m["downloads_7d"], 19990);
    assert_eq!(m["downloads_span_7d_seconds"], 7 * 86400 + 3600);
}

#[test]
fn b06_novelty_excludes_future_peer() {
    let words = (1..100)
        .map(|i| format!("word{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    let p = project(json!({"readme":words,"structure":["src","main.rs","db.rs","Cargo.toml"]}));
    let mut other = p.clone();
    other.url = "https://github.com/other/a".into();
    other.fetched_at += Duration::days(1);
    let r = evaluate(&p, &[], &[other.clone()], &[], &[]);
    assert_ne!(r["category"], "дубликат");
    assert!(r["nearest"].is_null());
    other.fetched_at -= Duration::days(2);
    assert_eq!(
        evaluate(&p, &[], &[other], &[], &[])["category"],
        "дубликат"
    );
}

#[test]
fn b06_known_zero_differs_from_missing_history() {
    let now = project(json!({"stars":10}));
    let mut before = now.clone();
    before.fetched_at -= Duration::days(7);
    let unknown = history::metrics(&now, &[]);
    let zero = history::metrics(&now, &[before]);
    assert!(unknown["growth_7d"].is_null());
    assert_eq!(zero["growth_7d"], 0);
    assert!(unknown["baseline_7d"].is_null());
    assert!(zero["baseline_7d"].is_string());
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
fn c01_category_basis_is_saved_not_inferred_from_missing_growth() {
    let active = project(json!({"stars":10,"pushed_at":"2026-06-14T12:00:00Z"}));
    let mut before = active.clone();
    before.fetched_at -= Duration::days(7);
    let unknown = evaluate(&active, &[], &[], &[], &[]);
    let zero = evaluate(&active, &[before], &[], &[], &[]);
    assert!(unknown["metrics"]["growth_7d"].is_null());
    assert_eq!(zero["metrics"]["growth_7d"], 0);
    assert_eq!(unknown["category_reason"], zero["category_reason"]);
    assert!(unknown["category_reason"].is_string());
    let archived = score(json!({"stars":10,"archived":true}));
    let idle = score(json!({"stars":10,"pushed_at":"2024-06-15T12:00:00Z"}));
    assert_eq!(archived["category"], "заброшенный");
    assert_eq!(archived["category_reason"], "archived");
    assert_eq!(idle["category_reason"], "inactive_over_year");
    let unsafe_archived = score(json!({"archived":true,"findings":[{"severity":"high"}]}));
    assert_eq!(unsafe_archived["category_reason"], "security");
}

#[test]
fn c01_score_saves_only_actual_evidence_provenance() {
    let p = project(json!({"sources":["github","crates"],"mentions":2,
        "downloads":70,"downloads_source":"crates","downloads_subject":"https://crates.io/crates/tool",
        "downloads_evidence":"https://crates.io/api/v1/crates?q=tool","downloads_as_of":"2026-06-15T12:00:01Z",
        "download_window":"all","batch_as_of":"2026-06-15T12:00:01Z",
        "readme":"Documentation","readme_as_of":"2026-06-14T12:00:00Z","partial_errors":["details"]}));
    let result = evaluate(&p, &[], &[], &[], &[]);
    let evidence = &result["evidence_details"];
    assert_eq!(evidence["sources"], json!(["github", "crates"]));
    assert_eq!(evidence["downloads"]["value"], 70);
    assert_eq!(evidence["downloads"]["source"], "crates");
    assert_eq!(evidence["downloads"]["as_of"], "2026-06-15T12:00:01Z");
    assert_eq!(evidence["readme_as_of"], "2026-06-14T12:00:00Z");
    assert!(evidence["detail_as_of"].is_null());
    assert_eq!(evidence["partial_errors"], json!(["details"]));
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
