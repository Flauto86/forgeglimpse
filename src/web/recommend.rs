//! Daily local picks. Read-only previews never consume a slot in the history.
#[cfg(test)]
mod e01;
#[cfg(test)]
mod e03;
#[cfg(test)]
mod e03_compare;
mod feedback;
mod quality;
use super::{App, Error, MISSING, Output};
use axum::{
    Json, Router,
    extract::{Query, State},
    http::StatusCode,
    routing::{get, post},
};
use chrono::NaiveDate;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgConnection;

pub(super) fn router() -> Router<App> {
    Router::new()
        .route("/api/recommend", get(read).post(rate))
        .route("/api/recommend/day", post(open))
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Filter {
    profile: String,
    mark: String,
    day: Option<NaiveDate>,
    page: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scope {
    #[serde(default)]
    profile: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rating {
    project_id: i64,
    // Require explicit null for clearing. A missing field must not erase a choice.
    mark: Value,
}

fn known(s: &str) -> bool {
    matches!(s, "interesting" | "later" | "using" | "skip")
}

async fn rate(State(a): State<App>, Json(r): Json<Rating>) -> Output {
    if !r.mark.is_null() && !r.mark.as_str().is_some_and(known) {
        return Err(Error(StatusCode::BAD_REQUEST, "Invalid mark"));
    }
    let mut tx = a.db.begin().await?;
    sqlx::query_scalar::<_, i64>("SELECT id FROM projects WHERE id=$1 FOR UPDATE")
        .bind(r.project_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(MISSING)?;
    sqlx::query(
        "INSERT INTO recommendation_events(project_id,mark)
        SELECT $1,$2::text WHERE $2::text IS DISTINCT FROM
        (SELECT mark FROM recommendation_latest WHERE project_id=$1)",
    )
    .bind(r.project_id)
    .bind(r.mark.as_str())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(
        json!({"ok":true,"project_id":r.project_id,"mark":r.mark}),
    ))
}

// A project competes in just its highest priority matching profile. Bring
// forward unseen projects before recycling the oldest picks in a small pool.
// Give different profiles a turn within each group, then prefer high scores.
#[cfg(test)]
async fn picks(db: &mut PgConnection, day: NaiveDate, scope: &str) -> sqlx::Result<Vec<i64>> {
    sqlx::query_scalar(
        "WITH candidates AS (
            SELECT p.id, pr.id AS profile, pr.priority, p.first_seen, m.total, m.growth,
                h.last_day, today.position
            FROM projects p
            JOIN catalog_metadata m ON m.id=p.id
            JOIN LATERAL (
                SELECT f.id,coalesce((f.settings->>'priority')::int,1) AS priority
                FROM profiles f WHERE f.active AND f.id=ANY(p.matches)
                  AND ($2='' OR f.id=$2)
                ORDER BY priority DESC, f.id LIMIT 1
            ) pr ON true
            LEFT JOIN recommendation_latest e ON e.project_id=p.id
            LEFT JOIN recommendation_days today
                ON today.project_id=p.id AND today.day=$1 AND today.scope=$2
            LEFT JOIN (
                SELECT project_id,max(day) AS last_day FROM recommendation_days
                WHERE day<=$1 GROUP BY project_id
            ) h ON h.project_id=p.id
            WHERE coalesce(m.category,'') NOT IN ('небезопасный','не подходит','дубликат','заброшенный')
              AND (today.position IS NOT NULL OR e.mark IS NULL)
        ), ranked AS (
            SELECT *, row_number() OVER (
                PARTITION BY profile, last_day IS NULL
                ORDER BY last_day NULLS FIRST, total DESC, growth DESC NULLS LAST, first_seen DESC,id
            ) AS turn FROM candidates
        )
        SELECT id FROM ranked ORDER BY position NULLS LAST, last_day IS NULL DESC, turn,
             last_day NULLS FIRST, total+priority DESC, growth DESC NULLS LAST, first_seen DESC,id
        LIMIT 10",
    ).bind(day).bind(scope).fetch_all(db).await
}

async fn open(State(a): State<App>, Json(scope): Json<Scope>) -> Output {
    feed(
        a,
        Filter {
            profile: scope.profile,
            ..Default::default()
        },
        true,
    )
    .await
}

async fn read(State(a): State<App>, Query(f): Query<Filter>) -> Output {
    feed(a, f, false).await
}

#[derive(Clone, Copy)]
enum Policy {
    #[cfg(test)]
    FrozenE01,
    QualityE03,
}

async fn feed(a: App, f: Filter, save: bool) -> Output {
    feed_at_policy(a, f, save, None, Policy::QualityE03).await
}

// Explicit frozen control for the unchanged E01 acceptance test.
#[cfg(test)]
async fn feed_at(
    a: App,
    f: Filter,
    save: bool,
    at: Option<chrono::DateTime<chrono::Utc>>,
) -> Output {
    feed_at_policy(a, f, save, at, Policy::FrozenE01).await
}

// Shared transaction, persistence, and card path for both policies.
async fn feed_at_policy(
    a: App,
    f: Filter,
    save: bool,
    at: Option<chrono::DateTime<chrono::Utc>>,
    policy: Policy,
) -> Output {
    if !f.mark.is_empty() && ((!known(&f.mark) && f.mark != "history") || f.day.is_some()) {
        return Err(Error(StatusCode::BAD_REQUEST, "Invalid view"));
    }
    let profiles = a.c.effective(&a.db).await?.profiles;
    let mut tx = a.db.begin().await?;
    if save {
        // Serialize two tabs opening the same scope. No write lock on the catalog.
        sqlx::query("SELECT pg_advisory_xact_lock(723042,hashtext($1))")
            .bind(&f.profile)
            .execute(&mut *tx)
            .await?;
    } else {
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
    }
    if !f.profile.is_empty()
        && !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM profiles WHERE active AND id=$1)",
        )
        .bind(&f.profile)
        .fetch_one(&mut *tx)
        .await?
    {
        return Err(Error(StatusCode::NOT_FOUND, "Profile not found"));
    }
    let today = sqlx::query_scalar::<_, NaiveDate>(
        "SELECT (coalesce($1::timestamptz, now()) AT TIME ZONE 'Europe/Moscow')::date",
    )
    .bind(at)
    .fetch_one(&mut *tx)
    .await?;
    let mut ids: Vec<i64> = if !f.mark.is_empty() {
        sqlx::query_scalar(
            "SELECT e.project_id FROM recommendation_latest e JOIN projects p ON p.id=e.project_id
                WHERE ($1='' OR $1=ANY(p.matches)) AND ($2='history' OR e.mark=$2)
                ORDER BY e.id DESC",
        )
        .bind(&f.profile)
        .bind(&f.mark)
        .fetch_all(&mut *tx)
        .await?
    } else if let Some(day) = f.day {
        sqlx::query_scalar(
            "SELECT project_id FROM recommendation_days WHERE scope=$1 AND day=$2 ORDER BY position")
            .bind(&f.profile).bind(day).fetch_all(&mut *tx).await?
    } else {
        let ids = match policy {
            #[cfg(test)]
            Policy::FrozenE01 => picks(&mut tx, today, &f.profile).await?,
            Policy::QualityE03 => quality::picks(&mut tx, today, &f.profile, &profiles).await?,
        };
        if save {
            let old: Vec<i64> = sqlx::query_scalar(
                "SELECT project_id FROM recommendation_days WHERE scope=$1 AND day=$2 ORDER BY position")
                .bind(&f.profile).bind(today).fetch_all(&mut *tx).await?;
            if old != ids {
                sqlx::query("DELETE FROM recommendation_days WHERE scope=$1 AND day=$2")
                    .bind(&f.profile)
                    .bind(today)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query("INSERT INTO recommendation_days(scope,day,position,project_id)
                    SELECT $1,$2,ordinality::smallint,id FROM unnest($3::bigint[]) WITH ORDINALITY AS pick(id,ordinality)")
                    .bind(&f.profile).bind(today).bind(&ids).execute(&mut *tx).await?;
            }
        }
        ids
    };
    let days = sqlx::query_scalar::<_, NaiveDate>(
        "SELECT DISTINCT day FROM recommendation_days WHERE scope=$1 AND day<$2 ORDER BY day DESC",
    )
    .bind(&f.profile)
    .bind(today)
    .fetch_all(&mut *tx)
    .await?;
    let total = ids.len();
    let page = (f.page as usize).min(total.saturating_sub(1) / 10);
    ids.truncate((page + 1) * 10);
    let mut projects = cards(&mut tx, &ids[page * 10..]).await?;
    super::catalog::previews(&mut *tx, &mut projects).await?;
    let feedback = feedback::Feedback::load(&mut tx).await?;
    for p in &mut projects {
        let mut raw =
            crate::model::RawProject::new("local", p["name"].as_str().unwrap_or_default(), "", "");
        raw.data = p
            .as_object_mut()
            .and_then(|row| row.remove("match_data"))
            .unwrap_or_default();
        for id in p["matches"].as_array().cloned().unwrap_or_default() {
            if let Some(id) = id.as_str()
                && (f.profile.is_empty() || f.profile == id)
            {
                let value = feedback.adjustment(id, &raw.data);
                if value != 0 {
                    p["topic_signal"][id] = json!(value);
                }
            }
        }
        for profile in &profiles {
            if profile.rules.is_empty()
                && p["matches"].as_array().is_some_and(|ids| {
                    ids.iter()
                        .any(|id| id.as_str() == Some(profile.id.as_str()))
                })
                && let Some(term) = profile.matched_term(&raw)
            {
                p["terms"][&profile.id] = json!(term);
            }
        }
    }
    tx.commit().await?;
    Ok(Json(
        json!({"today":today,"days":days,"projects":projects,"total":total,"page":page}),
    ))
}

// Never return analysis inputs, embeddings or entire documents in the feed.
// The newest answer wins even when another analysis used the same snapshot.
async fn cards(db: &mut PgConnection, ids: &[i64]) -> sqlx::Result<Vec<Value>> {
    sqlx::query_scalar(
        "SELECT jsonb_build_object(
            'id',p.id,'name',p.name,'url',p.url,'matches',p.matches,
            'seen',p.last_seen,'source',m.source,'language',m.language,
            'description',left(p.current_data#>>'{data,description}',400),
            'license',p.current_data#>>'{data,license}',
            'match_data',jsonb_build_object('topics',p.current_data#>'{data,topics}',
                'description',p.current_data#>'{data,description}','language',m.language),
            'signals',jsonb_build_object('docker',p.current_data#>'{data,docker}',
                'quickstart',p.current_data#>'{data,quickstart}','examples',p.current_data#>'{data,examples}'),
            'score',jsonb_build_object(
                'total',m.total,'category',m.category,'growth',m.growth,'commercial_points',m.commercial,
                'utility',p.score->'utility','commercial',p.score->'commercial',
                'risks',p.score->'risks','checks',p.score->'checks',
                'profile_matches',p.score->'profile_matches'),
            'answers',(
                SELECT jsonb_object_agg(task,jsonb_build_object(
                    'at',created_at,'version',version,
                    'hypothesis',CASE WHEN version='catalog/2' THEN result->>'hypothesis' END,
                    'unknown',CASE WHEN version='catalog/2' THEN result->>'unknown' END))
                FROM (SELECT DISTINCT ON (task) task,version,created_at,result
                    FROM project_analyses WHERE project_id=p.id AND provider='ollama'
                    AND task IN ('utility','commercial') AND version IN ('catalog/2','catalog/2-insufficient')
                    ORDER BY task,created_at DESC,id DESC) latest
            ),
            'history',(SELECT jsonb_agg(jsonb_build_object('mark',mark,'at',changed_at) ORDER BY id DESC)
                FROM (SELECT mark,changed_at,id FROM recommendation_events
                    WHERE project_id=p.id ORDER BY id DESC LIMIT 10) events)
        )
        FROM unnest($1::bigint[]) WITH ORDINALITY AS pick(id,ordinality)
        JOIN projects p ON p.id=pick.id JOIN catalog_metadata m ON m.id=p.id ORDER BY pick.ordinality"
    ).bind(ids).fetch_all(db).await
}
