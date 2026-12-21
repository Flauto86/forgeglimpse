//! The alternatives board reads only the local index. Decisions are an append-only
//! journal, independent of recommendations and watchlist subscriptions.
use super::{App, Error, MISSING, Output};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};

pub(super) fn router() -> Router<App> {
    Router::new()
        .route("/api/radar", get(read))
        .route("/api/radar/{id}/history", get(history))
        .route("/api/radar/decision", post(decide))
}

const PAGE: i64 = 12;
const INVALID: Error = Error(StatusCode::BAD_REQUEST, "Invalid radar parameters");

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Filter {
    days: Option<i32>,
    page: u32,
    kind: String,
    feature: String,
    event: String,
    decision: String,
    q: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    project_id: i64,
    #[serde(default)]
    feature: String,
    decision: String,
    reason: String,
}

fn known(key: &str) -> bool {
    matches!(key, "use" | "adapt" | "watch" | "reject")
}

async fn decide(State(a): State<App>, Json(d): Json<Decision>) -> Output {
    let reason = d.reason.trim();
    if !known(&d.decision)
        || reason.is_empty()
        || reason.chars().count() > 500
        || reason.contains('\0')
        || d.feature.len() > 64
        || d.feature.contains('\0')
    {
        return Err(INVALID);
    }
    // Serialize concurrent submissions for the same project. An identical retry
    // should not duplicate the latest decision, but a revised reason is history.
    let mut tx = a.db.begin().await?;
    let valid = sqlx::query_scalar::<_, bool>(
        "SELECT $2='' OR features ? $2 OR EXISTS (
             SELECT 1 FROM radar_latest WHERE project_id=$1 AND feature=$2)
         FROM radar_projects WHERE project_id=$1 FOR UPDATE",
    )
    .bind(d.project_id)
    .bind(&d.feature)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(MISSING)?;
    if !valid {
        return Err(INVALID);
    }
    let result = sqlx::query(
        "INSERT INTO radar_decisions(project_id,feature,decision,reason)
         SELECT $1,$2,$3,$4 WHERE NOT EXISTS (
             SELECT 1 FROM radar_latest WHERE project_id=$1 AND feature=$2
               AND decision=$3 AND reason=$4)",
    )
    .bind(d.project_id)
    .bind(&d.feature)
    .bind(&d.decision)
    .bind(reason)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"ok":true,"changed":result.rows_affected()>0})))
}

fn period(days: Option<i32>) -> Result<i32, Error> {
    match days.unwrap_or(7) {
        valid @ (7 | 30) => Ok(valid),
        _ => Err(INVALID),
    }
}

#[derive(Deserialize)]
struct Window {
    days: Option<i32>,
}

async fn history(State(a): State<App>, Path(id): Path<i64>, Query(w): Query<Window>) -> Output {
    let data=sqlx::query_scalar::<_,Value>(
        "SELECT jsonb_build_object(
            'events',coalesce((SELECT jsonb_agg(jsonb_build_object('kind',kind,'at',at,
                'old',old_value,'new',new_value,'url',url) ORDER BY at DESC,id DESC)
                FROM radar_events WHERE project_id=$1 AND at BETWEEN now()-make_interval(days=>$2) AND now()), '[]'),
            'decisions',coalesce((SELECT jsonb_agg(jsonb_build_object('feature',feature,
                'decision',decision,'reason',reason,'at',decided_at) ORDER BY id DESC)
                FROM radar_decisions WHERE project_id=$1),'[]')
        ) FROM radar_projects WHERE project_id=$1")
        .bind(id).bind(period(w.days)?).fetch_optional(&a.db).await?.ok_or(MISSING)?;
    Ok(Json(data))
}

async fn read(State(a): State<App>, Query(f): Query<Filter>) -> Output {
    let days = period(f.days)?;
    if !matches!(f.kind.as_str(), "" | "direct" | "component" | "inactive")
        || !matches!(
            f.event.as_str(),
            "" | "new"
                | "changed"
                | "important"
                | "release"
                | "license"
                | "archived"
                | "resumed"
                | "readme"
                | "activity"
                | "features"
                | "sources"
        )
        || (!matches!(f.decision.as_str(), "" | "pending") && !known(&f.decision))
        || f.feature.len() > 64
        || f.q.chars().count() > 200
        || f.q.contains('\0')
        || f.feature.contains('\0')
    {
        return Err(INVALID);
    }
    // Keep the seven-day picks independent from catalog filters and pagination.
    // Project snapshots can be large, so only read those on the visible page.
    let data=sqlx::query_scalar::<_,Value>(
        "WITH recent AS (
            SELECT project_id,max(at) AS last_change,
                max(at) FILTER (WHERE kind<>'activity') AS important_at,
                array_agg(DISTINCT kind) AS changes
            FROM radar_events WHERE kind<>'found' AND at BETWEEN now()-make_interval(days=>$1) AND now()
            GROUP BY project_id
        ), base AS (
            SELECT r.project_id AS id,r.kind,r.active,r.first_seen,r.checked_at,
                p.name,p.url,r.state->>'archived'='true' AS archived,
                r.first_seen>=now()-make_interval(days=>$1) AS fresh,
                e.last_change,e.important_at,e.changes,
                coalesce((SELECT jsonb_object_agg(feature,decision) FROM radar_latest
                          WHERE project_id=r.project_id),'{}') AS decisions
            FROM radar_projects r JOIN projects p ON p.id=r.project_id
            LEFT JOIN recent e USING(project_id)
        ), filtered AS (
            SELECT b.* FROM base b JOIN radar_projects r ON r.project_id=b.id
            WHERE ($2='' OR b.kind=$2 OR ($2='inactive' AND NOT b.active))
              AND ($3='' OR r.features ? $3)
              AND ($4='' OR ($4='new' AND fresh) OR ($4='changed' AND last_change IS NOT NULL)
                OR ($4='important' AND important_at IS NOT NULL) OR $4=ANY(changes))
              AND ($5='' OR CASE WHEN $3='' THEN
                  ($5='pending' AND decisions='{}') OR EXISTS (
                      SELECT 1 FROM jsonb_each_text(decisions) d WHERE d.value=$5)
                ELSE coalesce(decisions->>$3,decisions->>'','pending')=$5 END)
              AND ($6='' OR strpos(search_fold(concat_ws(' ',b.name,b.url,r.reasons::text,r.features::text)),search_fold($6))>0)
        ), page AS (
            SELECT * FROM filtered ORDER BY greatest(last_change,first_seen) DESC,id
            LIMIT $7 OFFSET $8
        ), cards AS (
            SELECT b.*,r.reasons,r.features,r.parent_url,p.first_seen AS catalog_at,
                p.current_data#>>'{data,created_at}' AS created_at,
                r.state->'sources' AS sources,r.state->>'license' AS license,m.stars,
                EXISTS(SELECT 1 FROM watchlist WHERE canonical=p.canonical) AS watched
            FROM page b JOIN radar_projects r ON r.project_id=b.id
            JOIN projects p ON p.id=b.id JOIN catalog_metadata m ON m.id=b.id
        ), candidates AS (
            SELECT b.id,b.name,b.url,f.key AS feature,f.value AS proof,b.kind,
                b.decisions->>f.key AS decision,
                CASE coalesce(b.decisions->>f.key,b.decisions->>'')
                    WHEN 'use' THEN 3 WHEN 'adapt' THEN 2 WHEN 'watch' THEN 1 ELSE 0 END AS preference,
                coalesce(b.important_at>=now()-interval '7 days',false) AS updated,
                (f.value->>'doc_id' IS NOT NULL OR lower(f.value->>'path') LIKE 'readme%') AS documented,m.total
            FROM base b JOIN radar_projects r ON b.id=r.project_id
            JOIN catalog_metadata m ON m.id=b.id
            CROSS JOIN LATERAL jsonb_each(r.features) f
            WHERE b.active AND b.archived IS NOT TRUE
              AND greatest(b.checked_at,b.last_change,b.first_seen)>=now()-interval '7 days'
              AND coalesce(b.decisions->>f.key,b.decisions->>'','')<>'reject'
              AND f.key<>'license' AND coalesce(f.value->>'excerpt','')<>''
        ), leaders AS (
            SELECT DISTINCT ON (feature) * FROM candidates
            ORDER BY feature,preference DESC,documented DESC NULLS LAST,updated DESC,
                (kind='direct') DESC,total DESC,id
        ), diverse AS (
            SELECT *,row_number() OVER(PARTITION BY id ORDER BY preference DESC,
                (feature IN ('discovery','tracking','growth','recommendations','analysis')) DESC,
                documented DESC NULLS LAST,feature) AS feature_rank FROM leaders
        ), picks AS (
            SELECT * FROM diverse
            ORDER BY preference DESC,feature_rank,documented DESC NULLS LAST,updated DESC,
                (kind='direct') DESC,total DESC,feature
            LIMIT 5
        )
        SELECT jsonb_build_object(
            'total',(SELECT count(*) FROM filtered),
            'count',(SELECT count(*) FROM base),
            'fresh',(SELECT count(*) FROM base WHERE fresh),
            'changed',(SELECT count(*) FROM base WHERE last_change IS NOT NULL),
            'new_week',(SELECT count(*) FROM base WHERE first_seen>=now()-interval '7 days'),
            'important_week',(SELECT count(*) FROM base WHERE important_at>=now()-interval '7 days'),
            'pending_index',(SELECT count(*) FROM radar_dirty),
            'days',$1,'size',$7,
            'projects',coalesce((SELECT jsonb_agg(to_jsonb(c) ORDER BY greatest(last_change,first_seen) DESC,id) FROM cards c),'[]'),
            'weekly',coalesce((SELECT jsonb_agg(to_jsonb(w)) FROM picks w),'[]'))")
        .bind(days).bind(f.kind).bind(f.feature).bind(f.event).bind(f.decision)
        .bind(f.q.trim()).bind(PAGE).bind(i64::from(f.page)*PAGE)
        .fetch_one(&a.db).await?;
    Ok(Json(data))
}
