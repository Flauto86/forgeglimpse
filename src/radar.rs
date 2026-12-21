//! Local, incremental index of discovery tools and complementary components.
//! No remote requests, model runs or writes to user profiles.
mod classify;
mod history;

use anyhow::Result;
use chrono::{DateTime, Utc};
use classify::{Text, classify};
use history::History;
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use std::{collections::HashMap, time::Duration};

pub fn candidate(project: &crate::model::RawProject) -> bool {
    classify(&project.name, &project.url, &project.data, Vec::new()).is_some()
}

#[derive(sqlx::FromRow)]
struct Project {
    id: i64,
    name: String,
    url: String,
    data: Value,
    classify: bool,
    state: Option<Value>,
}

async fn index(db: &mut PgConnection, p: Project, docs: Vec<Text>) -> Result<()> {
    let matched = if p.classify {
        classify(&p.name, &p.url, &p.data, docs)
    } else {
        None
    };
    if matched.is_none() && p.state.is_none() {
        return Ok(());
    }
    let now = Utc::now();
    let mut history = History {
        state: p.state.unwrap_or_else(|| json!({})),
        changes: Vec::new(),
        url: &p.url,
    };
    if let Some(m) = matched {
        if history.state["found"].is_null() {
            history.record(now, "found", json!(m.kind));
        }
        let keys = m
            .features
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .filter(|s| *s != "license")
            .chain(m.methods)
            .collect::<Vec<_>>();
        history.record(now, "features", json!(keys));
        history.record(now, "sources", m.sources);
        sqlx::query(
            "INSERT INTO radar_projects(project_id,kind,reasons,features,first_seen)
             VALUES($1,$2,$3,$4,$5)
             ON CONFLICT(project_id) DO UPDATE SET kind=excluded.kind,reasons=excluded.reasons,
                 features=excluded.features,active=true",
        )
        .bind(p.id)
        .bind(m.kind)
        .bind(m.reasons)
        .bind(m.features)
        .bind(now)
        .execute(&mut *db)
        .await?;
    } else if p.classify {
        // Preserve last supporting excerpts, first detection, user decisions and
        // the history if the current description no longer matches.
        sqlx::query("UPDATE radar_projects SET active=false WHERE project_id=$1")
            .bind(p.id)
            .execute(&mut *db)
            .await?;
    }
    history.replay(db, p.id, &p.data, now).await?;
    let parent = p.data["parent"]
        .as_str()
        .filter(|name| crate::store::valid_name(name))
        .map(|name| format!("https://github.com/{name}"));
    sqlx::query(
        "UPDATE radar_projects SET checked_at=clock_timestamp(),state=$2,
                parent_url=coalesce($3,parent_url) WHERE project_id=$1",
    )
    .bind(p.id)
    .bind(history.state)
    .bind(parent)
    .execute(&mut *db)
    .await?;
    if !history.changes.is_empty() {
        sqlx::query(
            "INSERT INTO radar_events(project_id,at,kind,old_value,new_value,url)
             SELECT $1,e.* FROM jsonb_to_recordset($2)
                AS e(at timestamptz,kind text,old_value jsonb,new_value jsonb,url text)
             ON CONFLICT DO NOTHING",
        )
        .bind(p.id)
        .bind(Value::Array(history.changes))
        .execute(db)
        .await?;
    }
    Ok(())
}

/// Drain all work visible on entry. The chunk size only bounds memory and
/// transaction duration. A concurrent collector cannot prolong this pass.
pub async fn refresh(db: &PgPool) -> Result<usize> {
    let until: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(db)
        .await?;
    let mut count = 0;
    loop {
        let mut tx = db.begin().await?;
        let batch = sqlx::query_as::<_, Project>(
            "SELECT p.id,p.name,p.url,CASE WHEN jsonb_typeof(p.current_data->'data')='object'
                THEN (p.current_data->'data')-'embedding' ELSE '{}'::jsonb END AS data,
                d.classify,r.state FROM radar_dirty d JOIN projects p ON p.id=d.project_id
             LEFT JOIN radar_projects r ON r.project_id=d.project_id
             WHERE d.queued_at<=$1 ORDER BY d.queued_at,d.project_id LIMIT 32
             FOR KEY SHARE OF p SKIP LOCKED FOR UPDATE OF d SKIP LOCKED",
        )
        .bind(until)
        .fetch_all(&mut *tx)
        .await?;
        if batch.is_empty() {
            tx.commit().await?;
            return Ok(count);
        }
        let ids: Vec<_> = batch.iter().map(|p| p.id).collect();
        let full: Vec<_> = batch.iter().filter(|p| p.classify).map(|p| p.id).collect();
        let mut docs = HashMap::<i64, Vec<Text>>::new();
        if !full.is_empty() {
            let rows = sqlx::query_as::<_, (i64, i64, String, String)>(
                "SELECT DISTINCT ON (project_id,path) project_id,id,path,body
                 FROM project_documents WHERE project_id=ANY($1)
                   AND kind IN ('readme','guide','document','docs')
                 ORDER BY project_id,path,captured_at DESC,id DESC",
            )
            .bind(&full)
            .fetch_all(&mut *tx)
            .await?;
            for (pid, id, path, body) in rows {
                docs.entry(pid).or_default().push(Text {
                    path,
                    body,
                    doc_id: Some(id),
                });
            }
        }
        for p in batch {
            let text = docs.remove(&p.id).unwrap_or_default();
            index(&mut tx, p, text).await?;
        }
        sqlx::query("DELETE FROM radar_dirty WHERE project_id=ANY($1)")
            .bind(&ids)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        count += ids.len();
        tokio::task::yield_now().await;
    }
}

pub async fn worker(db: PgPool) {
    loop {
        match refresh(&db).await {
            Err(e) => tracing::warn!(error=%e,"radar refresh failed, queue retained"),
            Ok(n) if n > 0 => tracing::info!(processed = n, "local radar refreshed"),
            Ok(_) => {}
        }
        tokio::time::sleep(Duration::from_secs(15)).await;
    }
}
