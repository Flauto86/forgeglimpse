//! Low-priority, counter-only checks. Claim the same host lease as repository
//! trees. Never hold a DB connection during I/O or take the normal scan lock.
use crate::{
    config::Config,
    http::{GitHubQuota, Http},
    model::RawProject,
    sources::github::Github,
};
use anyhow::Result;
use chrono::Utc;
use sqlx::PgPool;
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::Mutex,
    time::{sleep, timeout},
};

pub(crate) fn enabled(c: &Config) -> bool {
    c.setup_complete
        && c.scanner.detail_limit > 0
        && c.scanner.sources.iter().any(|s| s == "github")
}

struct Job {
    id: i64,
    repo: String,
    turn: i64,
    lease: chrono::DateTime<Utc>,
}

async fn claim(db: &PgPool, period: i64, authenticated: bool) -> Result<Option<Job>> {
    let mut tx = db.begin().await?;
    // One shared lease covers all 4–6 requests. If the worker disappears,
    // both queues become runnable after 65 seconds without any manual reset.
    let Some(turn) = sqlx::query_scalar::<_, i64>(
        "SELECT c.turn FROM github_activity_clock c,readme_hosts h
         WHERE h.site='api.github.com' AND h.available_at<=now() AND c.next_at<=now()
         AND NOT EXISTS (SELECT 1 FROM pg_locks WHERE locktype='advisory' AND granted
             AND classid=0 AND objid=190110345 AND objsubid=1
             AND database=(SELECT oid FROM pg_database WHERE datname=current_database()))
         FOR UPDATE OF c,h SKIP LOCKED",
    )
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(None);
    };
    // Without credentials, leave the last quota window before a long-cycle
    // discovery run to the main scanner. Short cycles retain the normal reserve.
    if !authenticated && period >= 7200 {
        let reserved = sqlx::query(
            "WITH schedule AS (
               SELECT max(started_at)+make_interval(secs=>$1) AS due FROM scan_runs
               WHERE status IN ('ok','partial') AND processed>1 AND run_key NOT LIKE 'profile-%'
                 AND run_key NOT LIKE 'inspect-%')
             UPDATE github_activity_clock SET next_at=due+interval '1 minute',state='reserved'
             FROM schedule WHERE due BETWEEN now() AND now()+interval '65 minutes'",
        )
        .bind(period as f64)
        .execute(&mut *tx)
        .await?;
        if reserved.rows_affected() != 0 {
            tx.commit().await?;
            return Ok(None);
        }
    }
    // Two priority slots, then oldest due regardless of score. Break ties
    // deterministically; a new high scorer cannot displace FIFO forever.
    let Some((id, repo)) = sqlx::query_as::<_, (i64, String)>(
        "SELECT id,repo FROM github_activity_queue WHERE due<=now() ORDER BY
         CASE WHEN $1 THEN watched END DESC,
         CASE WHEN $1 THEN matched END DESC,
         CASE WHEN $1 THEN total END DESC,due,id LIMIT 1",
    )
    .bind(turn % 3 != 2)
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(None);
    };
    sqlx::query("UPDATE github_activity_clock SET turn=turn+1,state='checking',next_at=clock_timestamp()+interval '65 seconds'")
        .execute(&mut *tx).await?;
    let lease=sqlx::query_scalar("UPDATE readme_hosts SET available_at=clock_timestamp()+interval '65 seconds' WHERE site='api.github.com' RETURNING available_at")
        .fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(Some(Job {
        id,
        repo,
        turn: turn + 1,
        lease,
    }))
}

fn spacing(q: GitHubQuota, now: i64, authenticated: bool) -> i64 {
    if q.retry_at > now {
        return q.retry_at - now;
    }
    let fallback = if authenticated { 30 } else { 600 };
    let (Some(left), Some(reset)) = (q.remaining, q.reset) else {
        return fallback;
    };
    let seconds = reset.saturating_sub(now).clamp(0, 86400);
    if left < 26 {
        return seconds.max(60);
    }
    if seconds == 0 {
        return fallback;
    }
    // Plan for all six calls per repository and leave 20 core requests.
    (seconds * 6 / (left - 20)).clamp(if authenticated { 10 } else { 60 }, 3600)
}

async fn finish(
    db: &PgPool,
    job: &Job,
    p: Option<&RawProject>,
    q: GitHubQuota,
    authenticated: bool,
) -> Result<()> {
    let now = Utc::now();
    let wait = spacing(q, now.timestamp(), authenticated);
    let limited = q.retry_at > now.timestamp() || q.remaining.is_some_and(|n| n < 26);
    let mut tx = db.begin().await?;
    // An expired lease may already have been reclaimed by another instance.
    if sqlx::query_scalar::<_, i64>("SELECT turn FROM github_activity_clock FOR UPDATE")
        .fetch_one(&mut *tx)
        .await?
        != job.turn
    {
        return Ok(());
    }
    let (status, delay) = if let Some(p) = p {
        let num = |k: &str| p.data[k].as_i64().filter(|n| *n >= 0);
        let fields = [
            "stars",
            "activity_commits_7d",
            "activity_prs_7d",
            "activity_commits_30d",
            "activity_prs_30d",
        ]
        .map(num);
        if fields.iter().any(Option::is_some) {
            sqlx::query("INSERT INTO github_activity_samples(project_id,fetched_at,stars,commits_7d,prs_7d,commits_30d,prs_30d)
              VALUES($1,$2,$3,$4,$5,$6,$7) ON CONFLICT DO NOTHING")
              .bind(job.id).bind(p.fetched_at).bind(fields[0]).bind(fields[1]).bind(fields[2])
              .bind(fields[3]).bind(fields[4]).execute(&mut *tx).await?;
        }
        if fields.iter().all(Option::is_some) {
            ("ok", 86400)
        } else if limited {
            ("limited", wait)
        } else {
            ("partial", 43200)
        }
    } else if limited {
        ("limited", wait)
    } else if matches!(q.status, 404 | 410) {
        ("missing", 86400)
    } else {
        ("error", 3600)
    };
    let state = if limited { "limited" } else { status };
    sqlx::query(
        "INSERT INTO github_activity_jobs(project_id,attempted_at,due,status)
        VALUES($1,$2,$2::timestamptz+make_interval(secs=>$3),$4) ON CONFLICT(project_id) DO UPDATE
        SET attempted_at=excluded.attempted_at,due=excluded.due,status=excluded.status
        WHERE github_activity_jobs.attempted_at<excluded.attempted_at",
    )
    .bind(job.id)
    .bind(now)
    .bind(delay as f64)
    .bind(status)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE github_activity_clock SET state=$1,next_at=clock_timestamp()+make_interval(secs=>$2),
        remaining=$3,reset_at=to_timestamp($4)")
        .bind(state).bind(wait as f64).bind(q.remaining)
        .bind(q.reset.filter(|r| r.abs_diff(now.timestamp())<86401).map(|r|r as f64)).execute(&mut *tx).await?;
    sqlx::query(
        "UPDATE readme_hosts SET available_at=clock_timestamp()+make_interval(secs=>$1)
        WHERE site='api.github.com' AND available_at=$2",
    )
    .bind((q.retry_at - now.timestamp()).max(4) as f64)
    .bind(job.lease)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    tracing::info!(project = job.id, state, wait, "GitHub activity checked");
    Ok(())
}

async fn step(db: &PgPool, c: &Config, base: &str) -> Result<()> {
    if !enabled(c) {
        return Ok(());
    }
    let token = std::env::var("GITHUB_TOKEN").is_ok_and(|t| !t.is_empty());
    let Some(job) = claim(db, c.scanner.interval_minutes * 60, token).await? else {
        return Ok(());
    };
    let budget = Arc::new(Mutex::new(GitHubQuota::default()));
    let gh = Github::new(Http::for_activity(budget.clone())?, base);
    let sample = match timeout(Duration::from_secs(50), gh.activity(&job.repo)).await {
        Ok(Ok(p)) => Some(p),
        _ => None,
    };
    let quota = *budget.lock().await;
    finish(db, &job, sample.as_ref(), quota, token).await
}

pub async fn worker(db: PgPool, c: Config) {
    loop {
        sleep(Duration::from_secs(10)).await;
        let result = async {
            let effective = c.effective(&db).await?;
            step(&db, &effective, "https://api.github.com").await
        }
        .await;
        if let Err(e) = result {
            tracing::warn!(error=%e,"GitHub activity queue unavailable");
            sleep(Duration::from_secs(30)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderMap;
    use serde_json::json;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

    #[test]
    fn quotas_adapt_to_headers_and_keep_a_reserve() {
        let mut q = GitHubQuota::default();
        let mut headers = HeaderMap::new();
        assert_eq!(spacing(q, 100, false), 600);
        headers.insert("x-ratelimit-remaining", "55".parse().unwrap());
        headers.insert("x-ratelimit-reset", "3600".parse().unwrap());
        q.observe(200, &headers, 100);
        assert_eq!(spacing(q, 100, false), 600);
        headers.insert("x-ratelimit-remaining", "25".parse().unwrap());
        q.observe(200, &headers, 100);
        assert_eq!(spacing(q, 100, false), 3500);
        headers.insert("x-ratelimit-remaining", "20".parse().unwrap());
        q.observe(200, &headers, 100);
        assert_eq!(q.retry_at, 3600);
        let mut q = GitHubQuota::default();
        headers.clear();
        headers.insert("retry-after", "121".parse().unwrap());
        q.observe(429, &headers, 100);
        assert_eq!(spacing(q, 100, false), 121);
    }

    async fn seed(db: &PgPool) -> Result<()> {
        sqlx::query("INSERT INTO projects(id,canonical,name,url,last_seen,current_data,first_seen,score,matches)
            SELECT n,'https://github.com/test/'||n,'test/'||n,'https://github.com/test/'||n,now(),
            $1,now()-n*interval '1 day',jsonb_build_object('total',100-n),
            CASE WHEN n=3 THEN ARRAY['music'] ELSE '{}' END
            FROM generate_series(1,4) n")
        .bind(json!({"source":"github","data":{}})).execute(db).await?;
        sqlx::query("INSERT INTO watchlist(canonical) VALUES('https://github.com/test/2')")
            .execute(db)
            .await?;
        Ok(())
    }

    async fn advance(db: &PgPool) -> Result<()> {
        sqlx::query("UPDATE github_activity_clock SET next_at=now()")
            .execute(db)
            .await?;
        sqlx::query("UPDATE readme_hosts SET available_at=now() WHERE site='api.github.com'")
            .execute(db)
            .await?;
        Ok(())
    }

    #[sqlx::test]
    async fn shared_lease_fair_queue_and_schedule_reservation(db: PgPool) -> Result<()> {
        seed(&db).await?;
        sqlx::query("INSERT INTO scan_runs(run_key,started_at,status,processed) VALUES('periodic',now()-interval '5 hours','ok',10)")
            .execute(&db).await?;
        assert!(claim(&db, 21600, false).await?.is_none());
        advance(&db).await?;
        for id in [2, 3, 4, 1] {
            let job = claim(&db, 21600, true).await?.unwrap();
            assert_eq!(job.id, id);
            assert!(claim(&db, 21600, true).await?.is_none());
            finish(&db, &job, None, GitHubQuota::default(), false).await?;
            advance(&db).await?;
        }
        assert!(claim(&db, 21600, true).await?.is_none());
        Ok(())
    }

    #[sqlx::test]
    async fn activity_preserves_catalog_and_combines_real_counters(db: PgPool) -> Result<()> {
        seed(&db).await?;
        let s = MockServer::start().await;
        Mock::given(path("/repos/test/2"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(
                    json!({"full_name":"test/2","private":false,"stargazers_count":14}),
                ),
            )
            .expect(1)
            .mount(&s)
            .await;
        Mock::given(path("/repos/test/2/commits"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!([{"sha":"0123456789012345678901234567890123456789"}])),
            )
            .expect(2)
            .mount(&s)
            .await;
        Mock::given(path("/repos/test/2/pulls"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .expect(1)
            .mount(&s)
            .await;
        sqlx::query(
            "WITH r AS (INSERT INTO scan_runs(run_key) VALUES('base') RETURNING id)
            INSERT INTO project_snapshots(project_id,run_id,fetched_at,raw_data)
            SELECT 2,id,now()-interval '7 days',$1 FROM r",
        )
        .bind(json!({"source":"github","data":{"stars":10}}))
        .execute(&db)
        .await?;
        let mut c = Config::load()?;
        c.scanner.sources = vec!["github".into()];
        c.scanner.detail_limit = 2;
        c.setup_complete = false;
        step(&db, &c, &s.uri()).await?;
        assert!(s.received_requests().await.unwrap().is_empty());
        c.setup_complete = true;
        step(&db, &c, &s.uri()).await?;
        let mut conn = db.acquire().await?;
        let g = json!(crate::growth::rankings(&mut conn).await?);
        assert_eq!(g["activity_count"], 1);
        assert_eq!(g["activity_fresh"], 1);
        assert_eq!(g["lists"][0]["rows"][0]["value"], 4.0);
        assert_eq!(g["lists"][2]["rows"][0]["value"], 1.0);
        assert_eq!(g["lists"][3]["eligible"], 1);
        assert_eq!(g["lists"][3]["rows"], json!([]));
        let unchanged: bool = sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM project_snapshots)=1
          AND (SELECT count(*) FROM github_activity_samples)=1
          AND NOT EXISTS (SELECT 1 FROM projects WHERE current_data#>'{data,stars}' IS NOT NULL)",
        )
        .fetch_one(&mut *conn)
        .await?;
        assert!(unchanged);
        Ok(())
    }

    #[sqlx::test]
    async fn stop_mid_sample_on_low_quota(db: PgPool) -> Result<()> {
        seed(&db).await?;
        let s = MockServer::start().await;
        Mock::given(path("/repos/test/2"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("x-ratelimit-remaining", "19")
                    .set_body_json(
                        json!({"full_name":"test/2","private":false,"stargazers_count":20}),
                    ),
            )
            .expect(1)
            .mount(&s)
            .await;
        let mut c = Config::load()?;
        c.scanner.sources = vec!["github".into()];
        c.scanner.detail_limit = 2;
        c.setup_complete = true;
        step(&db, &c, &s.uri()).await?;
        assert_eq!(s.received_requests().await.unwrap().len(), 1);
        let blocked: bool = sqlx::query_scalar(
            "SELECT state='limited' AND next_at>now()+interval '50 minutes'
           AND available_at>now()+interval '50 minutes' FROM github_activity_clock, readme_hosts
           WHERE site='api.github.com'",
        )
        .fetch_one(&db)
        .await?;
        assert!(blocked);
        let missing: bool = sqlx::query_scalar(
            "SELECT stars=20 AND commits_7d IS NULL AND prs_7d IS NULL
            FROM github_activity_samples WHERE project_id=2",
        )
        .fetch_one(&db)
        .await?;
        assert!(missing);
        Ok(())
    }
}
