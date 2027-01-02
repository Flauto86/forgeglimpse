//! E03 independent synthetic regression: post-scoring evidence and judgements
//! are separate. No production data, no network, no manual labels in projects.
mod feedback;
use super::*;
use anyhow::{Result, anyhow, ensure};
use std::{collections::BTreeSet, sync::Arc, time::Instant};

async fn seed(db: &sqlx::PgPool) -> Result<App> {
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
        "profiles":[{"id":"backup","title":"Backup tooling","keywords":["backup"],"synonyms":["restore"],"topics":[],"languages":[],"exclude":[],"min_age":0,"max_age":730,"priority":8,"sources":["*"],"interval_minutes":360}]
    }))?;
    c.sync(db).await?;
    // Assess these examples independently of rank. 1 and 2 have the same
    // documented upstream. 3 has a stale profile assignment, no matching evidence.
    let items = [
        (
            1,
            "acme/safebox",
            "Backup and verified restore snapshots",
            99,
            12,
            10,
            None,
        ),
        (
            2,
            "mirror/safebox",
            "Backup snapshot mirror",
            98,
            11,
            2,
            Some("acme/safebox"),
        ),
        (
            3,
            "example/promo",
            "Cloud sales landing page",
            97,
            0,
            0,
            None,
        ),
        (
            4,
            "tools/verify",
            "Backup archive integrity verifier",
            90,
            12,
            9,
            None,
        ),
        (
            5,
            "tools/restore",
            "Restore snapshots with checksum verification",
            89,
            13,
            10,
            None,
        ),
        (
            6,
            "tools/schedule",
            "Backup scheduling service",
            88,
            11,
            8,
            None,
        ),
        (
            7,
            "tools/delta",
            "Incremental backup engine",
            87,
            12,
            11,
            None,
        ),
        (
            8,
            "tools/config",
            "Backup configuration validator",
            86,
            10,
            8,
            None,
        ),
        (
            9,
            "tools/rotate",
            "Backup retention and rotation",
            85,
            10,
            9,
            None,
        ),
        (
            10,
            "tools/check",
            "Backup verification reports",
            84,
            12,
            9,
            None,
        ),
        (
            11,
            "tools/export",
            "Backup manifest exporter",
            83,
            11,
            8,
            None,
        ),
        (
            12,
            "tools/encrypt",
            "Encrypted backup archive tool",
            82,
            13,
            11,
            None,
        ),
        (
            13,
            "tools/import",
            "Restore deduplicated archive snapshots",
            81,
            12,
            10,
            None,
        ),
    ];
    for (id, name, description, total, utility, novelty, parent) in items {
        let url = format!("https://github.com/{name}");
        let mut data = json!({"description":description,"fork":parent.is_some(),"quickstart":id!=3,"examples":id!=3});
        if let Some(parent) = parent {
            data["parent"] = json!(parent);
        }
        let score = json!({"total":total,"category":"наблюдать","points":{"utility":utility,"novelty":novelty},"metrics":{"growth_7d":100-id}});
        sqlx::query("INSERT INTO projects(id,canonical,name,url,first_seen,last_seen,matches,current_data,score) VALUES($1,$2,$3,$2,now()-interval '60 days',now(),ARRAY['backup'],$4,$5)")
            .bind(i64::from(id)).bind(url).bind(name).bind(json!({"source":"github","data":data})).bind(score)
            .execute(db).await?;
    }
    Ok(App {
        db: db.clone(),
        c: Arc::new(c),
        drafts: Arc::new(tokio::sync::Semaphore::new(1)),
        logins: Arc::default(),
    })
}

async fn actual(app: &App, save: bool) -> Result<Vec<i64>> {
    let started = Instant::now();
    let Json(v) = feed(
        app.clone(),
        Filter {
            profile: "backup".into(),
            ..Default::default()
        },
        save,
    )
    .await
    .map_err(|e| anyhow!("feed {} {}", e.0, e.1))?;
    let ids: Vec<_> = v["projects"]
        .as_array()
        .ok_or_else(|| anyhow!("projects"))?
        .iter()
        .map(|p| p["id"].as_i64().ok_or_else(|| anyhow!("id")))
        .collect::<Result<_>>()?;
    let relevant = ids.iter().filter(|id| **id != 3).count();
    let duplicate_family = usize::from(ids.contains(&1) && ids.contains(&2));
    println!(
        "E03 independent: ids={ids:?} P@10_lower={relevant}/10 duplicate_family_slots={duplicate_family} unknown=0 elapsed_us={}",
        started.elapsed().as_micros()
    );
    ensure!(
        ids.len() == 10 && ids.iter().collect::<BTreeSet<_>>().len() == 10,
        "unique top ten"
    );
    Ok(ids)
}

#[sqlx::test(migrations = "./migrations")]
async fn e03_independent_relevance(db: sqlx::PgPool) -> Result<()> {
    let app = seed(&db).await?;
    let ids = actual(&app, false).await?;
    ensure!(
        !ids.contains(&3),
        "E03_STALE_PROFILE: unconfirmed high-total candidate displaced a relevant tool"
    );
    Ok(())
}

#[sqlx::test(migrations = "./migrations")]
async fn e03_independent_family(db: sqlx::PgPool) -> Result<()> {
    let app = seed(&db).await?;
    let ids = actual(&app, true).await?;
    ensure!(
        !(ids.contains(&1) && ids.contains(&2)),
        "E03_DUPLICATE_FAMILY: explicit GitHub upstream repeated despite eligible alternatives"
    );
    assert_eq!(actual(&app, true).await?, ids);
    Ok(())
}

async fn selected(
    app: &App,
    policy: Policy,
    save: bool,
    at: chrono::DateTime<chrono::Utc>,
    day: Option<NaiveDate>,
) -> Result<Vec<i64>> {
    let Json(value) = feed_at_policy(
        app.clone(),
        Filter {
            profile: "backup".into(),
            day,
            ..Default::default()
        },
        save,
        Some(at),
        policy,
    )
    .await
    .map_err(|e| anyhow!("feed {} {}", e.0, e.1))?;
    value["projects"]
        .as_array()
        .ok_or_else(|| anyhow!("projects"))?
        .iter()
        .map(|p| p["id"].as_i64().ok_or_else(|| anyhow!("id")))
        .collect()
}

#[sqlx::test(migrations = "./migrations")]
async fn saved_day_survives_profile_rematch(db: sqlx::PgPool) -> Result<()> {
    let app = seed(&db).await?;
    let at = "2026-01-14T12:00:00Z".parse::<chrono::DateTime<chrono::Utc>>()?;
    let policy = Policy::QualityE03;
    let first = selected(&app, policy, true, at, None).await?;
    assert_eq!(first.len(), 10);
    sqlx::query("UPDATE projects SET matches=ARRAY[]::text[] WHERE id=$1")
        .bind(first[0])
        .execute(&db)
        .await?;
    assert_eq!(selected(&app, policy, false, at, None).await?, first);
    assert_eq!(selected(&app, policy, true, at, None).await?, first);
    let next = at + chrono::Duration::days(1);
    let later = selected(&app, policy, true, next, None).await?;
    assert!(!later.contains(&first[0]));
    assert_eq!(
        selected(&app, policy, false, next, Some(at.date_naive())).await?,
        first
    );
    // A saved position must not override a newly discovered safety exclusion.
    sqlx::query("UPDATE projects SET score=score || jsonb_build_object('category','небезопасный') WHERE id=$1")
        .bind(later[0])
        .execute(&db)
        .await?;
    let safe = selected(&app, policy, true, next, None).await?;
    assert!(!safe.contains(&later[0]));
    Ok(())
}

#[sqlx::test(migrations = "./migrations")]
async fn e03_small_pool_history(db: sqlx::PgPool) -> Result<()> {
    let app = seed(&db).await?;
    sqlx::query("UPDATE projects SET matches=ARRAY[]::text[] WHERE id>3")
        .execute(&db)
        .await?;
    let at = "2026-01-14T20:59:59Z".parse::<chrono::DateTime<chrono::Utc>>()?;
    let next = at + chrono::Duration::seconds(1);
    let policy = Policy::QualityE03;
    let first = selected(&app, policy, true, at, None).await?;
    assert_eq!(first.len(), 3);
    assert_eq!(
        first.iter().copied().collect::<BTreeSet<_>>(),
        BTreeSet::from([1, 2, 3])
    );
    // Soft diversification never discards the only eligible candidates.
    assert_eq!(selected(&app, policy, true, at, None).await?, first);
    let Json(rating) = rate(
        State(app.clone()),
        Json(Rating {
            project_id: 1,
            mark: json!("skip"),
        }),
    )
    .await
    .map_err(|e| anyhow!("rating {} {}", e.0, e.1))?;
    assert_eq!(rating, json!({"ok":true,"project_id":1,"mark":"skip"}));
    assert_eq!(selected(&app, policy, true, at, None).await?, first);
    let following = selected(&app, policy, true, next, None).await?;
    assert_eq!(
        following.iter().copied().collect::<BTreeSet<_>>(),
        BTreeSet::from([2, 3])
    );
    assert_eq!(
        selected(
            &app,
            policy,
            false,
            next,
            NaiveDate::from_ymd_opt(2026, 1, 14)
        )
        .await?,
        first
    );
    Ok(())
}

#[sqlx::test(migrations = "./migrations")]
async fn e03_separate_utility_and_novelty(db: sqlx::PgPool) -> Result<()> {
    let app = seed(&db).await?;
    sqlx::query("UPDATE projects SET matches=ARRAY[]::text[] WHERE id NOT IN(4,5,6)")
        .execute(&db)
        .await?;
    // Hold total, profile and growth equal: compare genuine scoring component
    // inputs, not labels. Utility is the primary evidence component, novelty
    // distinguishes equal utility.
    for (id, utility, novelty) in [(4_i64, 8, 15), (5, 9, 1), (6, 9, 7)] {
        sqlx::query("UPDATE projects SET score=$2 WHERE id=$1")
          .bind(id).bind(json!({"total":80,"category":"наблюдать","points":{"utility":utility,"novelty":novelty},"metrics":{"growth_7d":1}})).execute(&db).await?;
    }
    let at = chrono::Utc::now();
    assert_eq!(
        selected(&app, Policy::QualityE03, false, at, None).await?,
        vec![6, 5, 4]
    );
    Ok(())
}

#[sqlx::test(migrations = "./migrations")]
async fn e03_bounded_load(db: sqlx::PgPool) -> Result<()> {
    let app = seed(&db).await?;
    sqlx::query("INSERT INTO projects(id,canonical,name,url,first_seen,last_seen,matches,current_data,score)
        SELECT g,'https://github.com/load/tool-'||g,'load/tool-'||g,'https://github.com/load/tool-'||g,now(),now(),ARRAY['backup'],
        jsonb_build_object('source','github','data',jsonb_build_object('description','Backup utility')),
        jsonb_build_object('total',g%70,'category','наблюдать','points',jsonb_build_object('utility',6,'novelty',5))
        FROM generate_series(100,1599) AS g").execute(&db).await?;
    let at = chrono::Utc::now();
    for (name, policy) in [("before", Policy::FrozenE01), ("after", Policy::QualityE03)] {
        let mut times = Vec::new();
        let mut expected = None;
        for _ in 0..5 {
            let start = Instant::now();
            let ids = selected(&app, policy, false, at, None).await?;
            times.push(start.elapsed().as_micros());
            assert_eq!(ids.len(), 10);
            assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), 10);
            if let Some(previous) = &expected {
                assert_eq!(previous, &ids);
            } else {
                expected = Some(ids);
            }
        }
        times.sort_unstable();
        println!(
            "E03 bounded load {name} candidate_count=1513 median_us={} max_us={} ids={expected:?}",
            times[2], times[4]
        );
    }
    Ok(())
}
