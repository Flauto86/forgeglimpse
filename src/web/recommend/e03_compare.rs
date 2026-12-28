//! E03 comparison with the unchanged E01 fixture and its exact seeding contract.
use super::*;
use anyhow::{Result, anyhow, ensure};
use chrono::{DateTime, Duration, Utc};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Instant,
};

#[derive(Deserialize)]
struct Fixture {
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
async fn seed(db: &sqlx::PgPool, f: &Fixture) -> Result<App> {
    ensure!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM projects")
            .fetch_one(db)
            .await?
            == 0,
        "requires empty test database"
    );
    let c: crate::config::Config = serde_json::from_value(json!({
        "database":{"url":""},
        "scanner":{"interval_minutes":60,"max_projects_per_source":100,"min_score_for_notification":100,"detail_limit":0,"sources":[],"rss":[],"denied_licenses":[],"profile_queries":1},
        "llm":{"enabled":false,"provider":"ollama","base_url":"","model":"","embedding_model":"","models":{},"max_projects":0,"timeout_seconds":1},
        "telegram":{"enabled":false,"bot_token":"","chat_id":"","notifications":[],"profiles":[],"daily_hour":0,"weekly_hour":0},
        "security":{"sandbox_enabled":false,"network_enabled":false,"timeout_seconds":1,"max_memory_mb":128,"cpus":1.0},
        "profiles":f.profiles
    }))?;
    c.sync(db).await?;
    for p in &f.projects {
        let url = format!("https://example.invalid/fixture/{}", p.name);
        let data = json!({"source":p.source,"data":{"description":p.description,"stars":p.stars}});
        let growth = p.stars.zip(p.stars7).map(|(now, old)| now - old);
        let score = json!({"total":p.total,"category":p.category,"metrics":{"growth_7d":growth}});
        sqlx::query("INSERT INTO projects(id,canonical,name,url,first_seen,last_seen,matches,current_data,score) VALUES($1,$2,$3,$2,$4,$5,$6,$7,$8)")
          .bind(p.id).bind(url).bind(&p.name).bind(f.as_of-Duration::days(60)).bind(f.as_of)
          .bind(&p.matches).bind(data).bind(score).execute(db).await?;
        if p.source == "github" {
            for (days, stars) in [(0, p.stars), (7, p.stars7), (30, p.stars30)] {
                sqlx::query("INSERT INTO github_activity_samples(project_id,fetched_at,stars,commits_7d,prs_7d,commits_30d,prs_30d) VALUES($1,$2,$3,NULL,NULL,NULL,NULL)")
                   .bind(p.id).bind(f.as_of-Duration::days(days)).bind(stars).execute(db).await?;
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
async fn reset(a: &App) -> Result<()> {
    // Test database contains only fixture rows.
    sqlx::query("DELETE FROM recommendation_days")
        .execute(&a.db)
        .await?;
    sqlx::query("DELETE FROM recommendation_events")
        .execute(&a.db)
        .await?;
    Ok(())
}
fn response(r: Output) -> Result<Value> {
    r.map(|Json(v)| v)
        .map_err(|e| anyhow!("feed {} {}", e.0, e.1))
}
async fn select(
    a: &App,
    scope: &str,
    save: bool,
    at: DateTime<Utc>,
    day: Option<NaiveDate>,
    policy: Policy,
) -> Result<Vec<i64>> {
    let v = response(
        feed_at_policy(
            a.clone(),
            Filter {
                profile: scope.into(),
                day,
                ..Default::default()
            },
            save,
            Some(at),
            policy,
        )
        .await,
    )?;
    let ids = v["projects"]
        .as_array()
        .ok_or_else(|| anyhow!("projects"))?
        .iter()
        .map(|p| p["id"].as_i64().ok_or_else(|| anyhow!("id")))
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        ids.len() == 10 && ids.iter().collect::<BTreeSet<_>>().len() == 10,
        "unique top ten"
    );
    Ok(ids)
}
fn metrics(f: &Fixture, ids: &[i64], scope: &str, prior: &BTreeSet<i64>) -> Value {
    let (mut relevant, mut unjudged) = (0, 0);
    let mut families = BTreeSet::new();
    for id in ids {
        let p = f.projects.iter().find(|p| p.id == *id).expect("fixture ID");
        let label = if scope.is_empty() {
            if p.labels.values().any(|v| *v == Some(true)) {
                Some(true)
            } else if p.labels.values().all(Option::is_some) {
                Some(false)
            } else {
                None
            }
        } else {
            p.labels.get(scope).copied().flatten()
        };
        relevant += usize::from(label == Some(true));
        unjudged += usize::from(label.is_none());
        families.insert(&p.family);
    }
    json!({"ids":ids,"relevant":relevant,"p_at_10_lower":relevant as f64/10.0,"unjudged":unjudged,"duplicate_family_slots":ids.len()-families.len(),"unseen":ids.iter().filter(|id|!prior.contains(id)).count()})
}
async fn scenario(a: &App, f: &Fixture, policy: Policy) -> Result<Value> {
    reset(a).await?;
    let start = Instant::now();
    let first = select(a, "", false, f.as_of, None, policy).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM recommendation_days")
            .fetch_one(&a.db)
            .await?,
        0
    );
    assert_eq!(select(a, "", true, f.as_of, None, policy).await?, first);
    response(
        rate(
            State(a.clone()),
            Json(Rating {
                project_id: first[0],
                mark: json!("skip"),
            }),
        )
        .await,
    )?;
    assert_eq!(select(a, "", true, f.as_of, None, policy).await?, first);
    let after_ai = select(a, "ai", true, f.as_of, None, policy).await?;
    assert!(!after_ai.contains(&first[0]));
    let prior: BTreeSet<_> = first.iter().chain(&after_ai).copied().collect();
    let next = select(a, "", true, f.next_day, None, policy).await?;
    assert!(!next.contains(&first[0]));
    assert!(next.iter().any(|id| !prior.contains(id)));
    let history = select(
        a,
        "",
        false,
        f.next_day,
        NaiveDate::from_ymd_opt(2026, 1, 14),
        policy,
    )
    .await?;
    assert_eq!(history, first);
    let mut by_scope = BTreeMap::new();
    for scope in ["music", "ai"] {
        reset(a).await?;
        let ids = select(a, scope, true, f.as_of, None, policy).await?;
        by_scope.insert(scope, metrics(f, &ids, scope, &BTreeSet::new()));
    }
    let result = json!({"first":metrics(f,&first,"",&BTreeSet::new()),"after_ai":metrics(f,&after_ai,"ai",&first.iter().copied().collect()),"next_day":metrics(f,&next,"",&prior),"by_scope":by_scope,"same_day":first,"history":history});
    println!("E03 E01 scenario time_us={}", start.elapsed().as_micros());
    Ok(result)
}
#[sqlx::test(migrations = "./migrations")]
async fn e03_frozen_comparison(db: sqlx::PgPool) -> Result<()> {
    let f: Fixture = serde_json::from_str(include_str!("../../../tests/fixtures/e01.json"))?;
    let a = seed(&db, &f).await?;
    let old = scenario(&a, &f, Policy::FrozenE01).await?;
    let new = scenario(&a, &f, Policy::QualityE03).await?;
    println!("E03_FROZEN_BEFORE {old}");
    println!("E03_FROZEN_AFTER {new}");
    // Without explicit parent/points the new policy must not invent evidence.
    assert_eq!(old, new);
    Ok(())
}
