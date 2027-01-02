//! Search the entire catalogue, projecting full list rows only for the requested page.
use super::{App, Error, Output};
use axum::{
    Json, Router,
    extract::{Query, State},
    http::StatusCode,
    routing::get,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{PgExecutor, PgPool};

pub(super) fn router() -> Router<App> {
    Router::new()
        .route("/api/catalog", get(page))
        .route("/api/cluster-members", get(cluster_members))
}

pub(super) async fn facets(db: &PgPool) -> sqlx::Result<Value> {
    sqlx::query_scalar(
        "SELECT jsonb_build_object(
            'languages',ARRAY(SELECT DISTINCT language FROM catalog_metadata WHERE language IS NOT NULL),
            'categories',ARRAY(SELECT DISTINCT category FROM catalog_metadata WHERE category IS NOT NULL),
            'sources',ARRAY(SELECT source FROM catalog_metadata WHERE source IS NOT NULL UNION
                SELECT jsonb_array_elements_text(sources) FROM catalog_metadata WHERE jsonb_typeof(sources)='array'),
            'pending',ARRAY(SELECT canonical FROM watchlist w WHERE NOT EXISTS
               (SELECT 1 FROM projects p WHERE p.canonical=w.canonical)))",
    )
    .fetch_one(db)
    .await
}

async fn cluster_members(State(a): State<App>) -> Output {
    let rows = sqlx::query_scalar::<_, Value>(
        "SELECT jsonb_build_object('id',id,'name',name,'total',score->'total')
           FROM projects WHERE id IN (SELECT unnest(projects) FROM active_clusters)",
    )
    .fetch_all(&a.db)
    .await?;
    Ok(Json(json!(rows)))
}

pub(super) async fn summaries<'a>(
    db: impl PgExecutor<'a>,
    ids: Option<&[i64]>,
) -> sqlx::Result<Vec<Value>> {
    sqlx::query_scalar(
        "SELECT jsonb_build_object(
            'id',p.id,'name',p.name,'url',p.url,'first_seen',p.first_seen,'last_seen',p.last_seen,
            'score',p.score-'reasons'-'checks'-'unknowns'-'evidence'-'nearest',
            'matches',p.matches,'source',current_data->'source','data',(current_data->'data')-
                ARRAY['readme','embedding','dependencies','structure','files_reviewed','changelog','release_notes'],
            'watched',w.canonical IS NOT NULL)
         FROM projects p LEFT JOIN watchlist w USING(canonical)
         WHERE $1::bigint[] IS NULL OR p.id=ANY($1)
         ORDER BY array_position($1,p.id),w.canonical IS NOT NULL DESC,p.last_seen DESC,p.id DESC",
    )
    .bind(ids)
    .fetch_all(db)
    .await
}

// Fetch only the preview text for the displayed IDs, never model inputs or README bodies.
pub(super) async fn previews<'a>(
    db: impl PgExecutor<'a>,
    projects: &mut [Value],
) -> sqlx::Result<()> {
    let ids: Vec<_> = projects.iter().filter_map(|p| p["id"].as_i64()).collect();
    let rows = sqlx::query_as::<_, (i64, Option<i64>, Option<String>, Option<String>, Option<String>)>(&format!(
        "SELECT p.id,
          a.id,a.result->>'inference',a.input->>'basis',
          (SELECT CASE WHEN version='catalog/2' THEN result->>'hypothesis' END
           FROM project_analyses a WHERE a.project_id=p.id AND task='utility' AND provider='ollama'
             AND NOT EXISTS (SELECT 1 FROM local_reviews r WHERE r.project_id=p.id AND r.completed_at IS NULL)
           ORDER BY a.id DESC LIMIT 1)
         FROM projects p CROSS JOIN LATERAL (SELECT p.current_data->'data' d) metadata
         LEFT JOIN project_analyses a ON a.project_id=p.id AND a.task='overview_ru'
          AND a.version='ru/1' AND a.fingerprint={}
         WHERE p.id=ANY($1)", crate::llm::overview::SNAPSHOT
    ))
    .bind(ids)
    .fetch_all(db)
    .await?;
    for (id, review, overview, basis, hypothesis) in rows {
        if let Some(p) = projects.iter_mut().find(|p| p["id"] == id) {
            p["overview_basis"] = json!(
                basis.filter(|b| matches!(b.as_str(), "description" | "readme" | "metadata"))
            );
            p["overview_id"] = json!(review);
            p["overview_ru"] = json!(overview);
            p["hypothesis_ru"] = json!(hypothesis);
        }
    }
    Ok(())
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Filters {
    q: String,
    source: String,
    language: String,
    category: String,
    profile: String,
    match_kind: String,
    watched: bool,
    sort: String,
    min: f64,
    page: u32,
    page_size: u32,
}

async fn page(State(a): State<App>, Query(f): Query<Filters>) -> Output {
    let invalid = || Error(StatusCode::BAD_REQUEST, "Invalid search options");
    let sort = match f.sort.as_str() {
        "score" | "" => "m.total",
        "new" => "p.first_seen",
        "growth" => "m.growth",
        "novelty" => "m.novelty",
        "commercial" => "m.commercial",
        "stars" => "m.stars",
        _ => return Err(invalid()),
    };
    let adapt = match f.match_kind.as_str() {
        "" => None,
        "adapt" if !f.profile.is_empty() => Some(true),
        "direct" if !f.profile.is_empty() => Some(false),
        _ => return Err(invalid()),
    };
    if f.q.chars().count() > 256 || !(0.0..=100.0).contains(&f.min) || f.page_size > 100 {
        return Err(invalid());
    }
    let mut words: Vec<_> = f.q.split_whitespace().map(str::to_lowercase).collect();
    words.sort();
    words.dedup();
    if words.len() > 16 {
        return Err(Error(StatusCode::BAD_REQUEST, "16 words maximum"));
    }
    let mut tx = a.db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let hits = if words.is_empty() {
        Value::Null
    } else {
        crate::search::hits(&mut tx, &words).await?
    };
    let query = format!("WITH matches AS (
        SELECT p.id,coalesce(h.fields,ARRAY[]::text[]) AS hits,
               row_number() OVER (ORDER BY {sort} DESC NULLS LAST,m.total DESC,p.id DESC) AS n
        FROM projects p JOIN catalog_metadata m USING(id)
        LEFT JOIN jsonb_to_recordset(coalesce(nullif($1::jsonb,'null'::jsonb),'[]')) h(id bigint,fields text[]) USING(id)
        WHERE ($1::jsonb='null'::jsonb OR h.id IS NOT NULL)
          AND (NOT $2 OR EXISTS(SELECT 1 FROM watchlist w WHERE w.canonical=p.canonical))
          AND ($3='' OR m.source=$3 OR m.sources ? $3)
          AND ($4='' OR m.language=$4)
          AND ($5='' OR $5=ANY(p.matches))
          AND ($6::boolean IS NULL OR (p.score->'profile_matches'->$5->>'adapt')::boolean=$6)
          AND ($7='' OR m.category=$7)
          AND m.total>=$8::float8
        ), bounds AS (
            SELECT count(*) AS total,least($9::bigint,greatest(0,count(*)-1)/$10::bigint) AS page FROM matches
        )
        SELECT b.total,b.page,coalesce(array_agg(m.id ORDER BY m.n) FILTER(WHERE m.id IS NOT NULL),'{{}}'),
               coalesce(jsonb_agg(m.hits ORDER BY m.n) FILTER(WHERE m.id IS NOT NULL),'[]')
        FROM bounds b LEFT JOIN matches m ON m.n>b.page*$10 AND m.n<=(b.page+1)*$10
        GROUP BY b.total,b.page");
    let size = if f.page_size == 0 {
        25
    } else {
        i64::from(f.page_size)
    };
    let (total, page, ids, hits) = sqlx::query_as::<_, (i64, i64, Vec<i64>, Value)>(&query)
        .bind(hits)
        .bind(f.watched)
        .bind(f.source)
        .bind(f.language)
        .bind(f.profile)
        .bind(adapt)
        .bind(f.category)
        .bind(f.min)
        .bind(i64::from(f.page))
        .bind(size)
        .fetch_one(&mut *tx)
        .await?;
    let mut projects = summaries(&mut *tx, Some(&ids)).await?;
    previews(&mut *tx, &mut projects).await?;
    tx.commit().await?;
    for (i, row) in projects.iter_mut().enumerate() {
        row["search_hits"] = hits[i].clone();
    }
    Ok(Json(
        json!({"projects":projects,"total":total,"page":page,"page_size":size}),
    ))
}
