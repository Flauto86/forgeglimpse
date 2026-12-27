//! E01: exercise the actual local ranking and persistence paths, not a second
//! implementation of the ranking. All projects and judgements are synthetic.
use super::*;
use anyhow::{Result, anyhow, ensure};
use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Instant,
};

#[derive(Deserialize)]
struct Fixture {
    version: String,
    as_of: DateTime<Utc>,
    next_day: DateTime<Utc>,
    profiles: Value,
    projects: Vec<Candidate>,
}

#[derive(Deserialize)]
struct Candidate {
    id: i64,
    name: String,
    description: String,
    matches: Vec<String>,
    labels: BTreeMap<String, Option<bool>>,
    total: i64,
    stars: Option<i64>,
    stars7: Option<i64>,
    stars30: Option<i64>,
    category: String,
    family: String,
    source: String,
}

fn config(f: &Fixture) -> Result<crate::config::Config> {
    Ok(serde_json::from_value(json!({
        "database": {"url": ""},
        "scanner": {"interval_minutes":60,"max_projects_per_source":100,"min_score_for_notification":100,"detail_limit":0,"sources":[],"rss":[],"denied_licenses":[],"profile_queries":1},
        "llm": {"enabled":false,"provider":"ollama","base_url":"","model":"","embedding_model":"","models":{},"max_projects":0,"timeout_seconds":1},
        "telegram": {"enabled":false,"bot_token":"","chat_id":"","notifications":[],"profiles":[],"daily_hour":0,"weekly_hour":0},
        "security": {"sandbox_enabled":false,"network_enabled":false,"timeout_seconds":1,"max_memory_mb":128,"cpus":1.0},
        "profiles": f.profiles,
    }))?)
}

async fn seed(db: &sqlx::PgPool, fixture: &Fixture) -> Result<App> {
    // SQLx supplies an empty migrated test DB. Refuse to seed existing data.
    ensure!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM projects")
            .fetch_one(db)
            .await?
            == 0,
        "E01 requires a newly migrated empty test database"
    );
    let c = config(fixture)?;
    c.sync(db).await?;
    for p in &fixture.projects {
        let url = format!("https://example.invalid/fixture/{}", p.name);
        let data = json!({"source":p.source,"data":{"description":p.description,"stars":p.stars}});
        let growth = p.stars.zip(p.stars7).map(|(now, old)| now - old);
        let score = json!({"total":p.total,"category":p.category,"metrics":{"growth_7d":growth}});
        sqlx::query("INSERT INTO projects(id,canonical,name,url,first_seen,last_seen,matches,current_data,score) VALUES($1,$2,$3,$2,$4,$5,$6,$7,$8)")
            .bind(p.id)
            .bind(url)
            .bind(&p.name)
            .bind(fixture.as_of - Duration::days(60))
            .bind(fixture.as_of)
            .bind(&p.matches)
            .bind(data)
            .bind(score)
            .execute(db)
            .await?;
        if p.source == "github" {
            for (days, stars) in [(0, p.stars), (7, p.stars7), (30, p.stars30)] {
                sqlx::query("INSERT INTO github_activity_samples(project_id,fetched_at,stars,commits_7d,prs_7d,commits_30d,prs_30d) VALUES($1,$2,$3,NULL,NULL,NULL,NULL)")
                    .bind(p.id)
                    .bind(fixture.as_of - Duration::days(days))
                    .bind(stars)
                    .execute(db)
                    .await?;
            }
        }
    }
    Ok(App {
        db: db.clone(),
        c: Arc::new(c),
        drafts: Arc::new(tokio::sync::Semaphore::new(1)),
        logins: Arc::default(),
    })
}

fn response(result: Output) -> Result<Value> {
    result
        .map(|Json(value)| value)
        .map_err(|e| anyhow!("feed error {} {}", e.0, e.1))
}

async fn feed(
    app: &App,
    profile: &str,
    save: bool,
    at: DateTime<Utc>,
    day: Option<NaiveDate>,
) -> Result<Value> {
    response(
        feed_at(
            app.clone(),
            Filter {
                profile: profile.into(),
                day,
                ..Default::default()
            },
            save,
            Some(at),
        )
        .await,
    )
}

fn ids(feed: &Value) -> Result<Vec<i64>> {
    feed["projects"]
        .as_array()
        .ok_or_else(|| anyhow!("projects not array"))?
        .iter()
        .map(|p| p["id"].as_i64().ok_or_else(|| anyhow!("missing id")))
        .collect()
}

fn label(p: &Candidate, scope: &str) -> Option<bool> {
    if scope.is_empty() {
        if p.labels.values().any(|v| *v == Some(true)) {
            Some(true)
        } else if p.labels.values().all(Option::is_some) {
            Some(false)
        } else {
            None
        }
    } else {
        p.labels.get(scope).copied().flatten()
    }
}

fn metrics(f: &Fixture, picks: &[i64], scope: &str, previous: &BTreeSet<i64>) -> Result<Value> {
    let mut source_mix = BTreeMap::<String, usize>::new();
    let mut profile_mix = BTreeMap::<String, usize>::new();
    let mut families = BTreeSet::new();
    let mut relevant = 0;
    let mut judged = 0;
    let mut unknown_stars = 0;
    for id in picks {
        let p = f
            .projects
            .iter()
            .find(|p| p.id == *id)
            .ok_or_else(|| anyhow!("unknown fixture id {id}"))?;
        if let Some(is_relevant) = label(p, scope) {
            judged += 1;
            relevant += usize::from(is_relevant);
        }
        *source_mix.entry(p.source.clone()).or_default() += 1;
        for profile in &p.matches {
            *profile_mix.entry(profile.clone()).or_default() += 1;
        }
        families.insert(&p.family);
        unknown_stars += usize::from(p.stars.is_none());
    }
    let unique = picks.iter().collect::<BTreeSet<_>>().len();
    let candidate_judged = f
        .projects
        .iter()
        .filter(|p| {
            (scope.is_empty() && !p.matches.is_empty() || p.matches.iter().any(|v| v == scope))
                && label(p, scope).is_some()
        })
        .count();
    let fraction = |n: usize, d: usize| {
        if d == 0 {
            None
        } else {
            Some(n as f64 / d as f64)
        }
    };
    Ok(json!({
        "ordered_ids":picks,"returned":picks.len(),"relevant":relevant,"judged":judged,
        "unjudged":picks.len()-judged,"precision_at_10_lower_bound":fraction(relevant,10),
        "judged_precision":fraction(relevant,judged),"judged_coverage":fraction(judged,picks.len()),
        "judged_candidate_count":candidate_judged,"judged_candidate_retrieval":fraction(judged,candidate_judged),
        "source_mix":source_mix,"profile_mix_multi_membership":profile_mix,
        "duplicate_ids":picks.len()-unique,"duplicate_family_slots":picks.len()-families.len(),
        "unknown_stars":unknown_stars,"previously_unseen":picks.iter().filter(|i| !previous.contains(i)).count()
    }))
}

async fn reset(app: &App, f: &Fixture) -> Result<()> {
    let ids: Vec<_> = f.projects.iter().map(|p| p.id).collect();
    sqlx::query("DELETE FROM recommendation_days WHERE project_id = ANY($1)")
        .bind(&ids)
        .execute(&app.db)
        .await?;
    sqlx::query("DELETE FROM recommendation_events WHERE project_id = ANY($1)")
        .bind(&ids)
        .execute(&app.db)
        .await?;
    Ok(())
}

async fn scenario(app: &App, f: &Fixture) -> Result<Value> {
    reset(app, f).await?;
    let preview = feed(app, "", false, f.as_of, None).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM recommendation_days")
            .fetch_one(&app.db)
            .await?,
        0
    );
    let first = ids(&preview)?;
    assert_eq!(first.len(), 10);
    let opened = feed(app, "", true, f.as_of, None).await?;
    assert_eq!(ids(&opened)?, first);
    assert_eq!(opened["today"], "2026-01-14");
    let marked = first[0];
    response(
        rate(
            State(app.clone()),
            Json(Rating {
                project_id: marked,
                mark: json!("skip"),
            }),
        )
        .await,
    )?;
    let reopened = feed(app, "", true, f.as_of, None).await?;
    assert_eq!(
        ids(&reopened)?,
        first,
        "same-day opening changed saved positions"
    );
    let ai_scope = ids(&feed(app, "ai", true, f.as_of, None).await?)?;
    assert!(!ai_scope.contains(&marked));
    let both_prior: BTreeSet<_> = first.iter().chain(&ai_scope).copied().collect();
    let next = feed(app, "", true, f.next_day, None).await?;
    assert_eq!(next["today"], "2026-01-15");
    let next_ids = ids(&next)?;
    assert!(!next_ids.contains(&marked));
    assert!(
        next_ids.iter().any(|x| !both_prior.contains(x)),
        "no new candidate selected after midnight"
    );
    let historical = feed(
        app,
        "",
        false,
        f.next_day,
        Some(NaiveDate::from_ymd_opt(2026, 1, 14).unwrap()),
    )
    .await?;
    assert_eq!(ids(&historical)?, first);
    let mut fresh_by_scope = BTreeMap::new();
    for scope in ["music", "ai"] {
        reset(app, f).await?;
        let fresh = ids(&feed(app, scope, true, f.as_of, None).await?)?;
        assert_eq!(fresh.len(), 10);
        fresh_by_scope.insert(scope, metrics(f, &fresh, scope, &BTreeSet::new())?);
    }
    Ok(json!({
        "fresh_combined":metrics(f,&first,"",&BTreeSet::new())?,
        "fresh_by_scope":fresh_by_scope,
        "same_day_reopen":first,
        "marked":marked,
        "after_combined_ai_scope":metrics(f,&ai_scope,"ai",&first.iter().copied().collect())?,
        "next_day":metrics(f,&next_ids,"",&both_prior)?,
        "historical":ids(&historical)?
    }))
}

async fn growth(app: &App, f: &Fixture) -> Result<Value> {
    let mut db = app.db.acquire().await?;
    let r = crate::growth::rankings_at(&mut db, f.as_of).await?;
    let r = serde_json::to_value(r)?;
    assert_eq!(r["limit"], 50);
    let picks = r["picks"]
        .as_array()
        .ok_or_else(|| anyhow!("growth picks missing"))?;
    let ids = picks
        .iter()
        .map(|p| p["id"].as_i64().ok_or_else(|| anyhow!("growth id missing")))
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(ids.len(), 50);
    assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), ids.len());
    let families: BTreeSet<_> = f
        .projects
        .iter()
        .filter(|p| ids.contains(&p.id))
        .map(|p| &p.family)
        .collect();
    Ok(
        json!({"ordered_ids":ids,"coverage":r["coverage"],"activity_count":r["activity_count"],"duplicate_ids":0,"duplicate_family_slots":ids.len()-families.len(),"lists":r["lists"].as_array().ok_or_else(|| anyhow!("growth lists missing"))?.iter().map(|v| json!({"days":v["days"],"metric":v["metric"],"eligible":v["eligible"],"rows":v["rows"].as_array().map_or(0,Vec::len)})).collect::<Vec<_>>()}),
    )
}

#[sqlx::test]
async fn e01_frozen_baseline(db: sqlx::PgPool) -> Result<()> {
    let fixture: Fixture = serde_json::from_str(include_str!("../../../tests/fixtures/e01.json"))?;
    assert_eq!(fixture.projects.len(), 70);
    assert_eq!(
        fixture
            .projects
            .iter()
            .filter(|p| p.labels.values().any(Option::is_some))
            .count(),
        32
    );
    let app = seed(&db, &fixture).await?;
    let start = Instant::now();
    let first = scenario(&app, &fixture).await?;
    let first_ms = start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    let repeat = scenario(&app, &fixture).await?;
    let repeat_ms = start.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(first, repeat, "reset baseline changed");
    let start = Instant::now();
    let g = growth(&app, &fixture).await?;
    let growth_ms = start.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(g, growth(&app, &fixture).await?);
    let observed: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/e01_observed.json"))?;
    let expected = &observed["recommend"];
    assert_eq!(
        first["fresh_combined"]["ordered_ids"],
        expected["fresh_combined"]["ordered_ids"]
    );
    for scope in ["ai", "music"] {
        assert_eq!(
            first["fresh_by_scope"][scope]["ordered_ids"],
            expected["fresh_by_scope"][scope]["ordered_ids"]
        );
    }
    for scenario in ["after_combined_ai_scope", "next_day"] {
        assert_eq!(
            first[scenario]["ordered_ids"],
            expected[scenario]["ordered_ids"]
        );
    }
    assert_eq!(g["ordered_ids"], observed["growth"]["ordered_ids"]);
    println!(
        "E01_RESULT {}",
        json!({
            "fixture":fixture.version,"recommend":first,"growth":g,
            "timing_ms":{"scenario":first_ms,"repeat":repeat_ms,"growth":growth_ms},
            "local_invocations":{"feed_per_scenario":8,"rate_per_scenario":1,"growth":2},
            "external_api":{"requests":0,"scope":"local feed/ranker only; no collection or model calls"}
        })
    );
    Ok(())
}
