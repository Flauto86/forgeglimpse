//! Local, bounded analysis. Keep the source text in the existing archive.
//! All labels are fixed strings. File references come from the saved index.
use super::{App, MISSING, Output};
use crate::sources::github::sensitive;
use axum::{
    Json, Router,
    extract::{Path, State},
    routing::get,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

mod inspect;

pub(super) fn router() -> Router<App> {
    Router::new().route("/api/architecture/{id}", get(read))
}

#[derive(sqlx::FromRow)]
struct Document {
    id: i64,
    path: String,
    kind: String,
    body: String,
    partial: bool,
    total: i64,
}

async fn read(State(a): State<App>, Path(id): Path<i64>) -> Output {
    let (data, tree, github, pending) = sqlx::query_as::<_, (Value, Option<Value>, bool, i64)>(
        "SELECT coalesce((p.current_data->'data') - 'embedding', '{}'::jsonb), j.inventory,
        p.canonical LIKE 'https://github.com/%',
        (SELECT count(*) FROM library_jobs WHERE project_id=p.id AND due IS NOT NULL)
        FROM projects p LEFT JOIN library_jobs j ON j.project_id=p.id AND j.path='' WHERE p.id=$1",
    )
    .bind(id)
    .fetch_optional(&a.db)
    .await?
    .ok_or(MISSING)?;
    // Deduplicate before applying the budget. A large history of README
    // revisions must not displace code. Only fetch the selected bodies.
    let docs = sqlx::query_as::<_, Document>(
        "WITH latest AS (
            SELECT DISTINCT ON (path) path,id,kind FROM project_documents
            WHERE project_id=$1 ORDER BY path,captured_at DESC,id DESC
         ), sample AS (
            SELECT id,count(*) OVER () AS total FROM latest
            ORDER BY (kind IN ('source','manifest','config')) DESC, (kind='readme') DESC, path LIMIT 24
         )
         SELECT d.id,d.path,d.kind,left(d.body,98304) AS body,
            (quality='excerpt' OR length(d.body)>98304) AS partial,s.total
         FROM sample s JOIN project_documents d USING(id) ORDER BY d.path"
    ).bind(id).fetch_all(&a.db).await?;
    let mut result =
        tokio::task::spawn_blocking(move || analyze(&data, &tree.unwrap_or_default(), docs))
            .await
            .map_err(anyhow::Error::from)?;
    result["github"] = json!(github);
    result["pending"] = json!(pending);
    Ok(Json(result))
}

#[derive(Serialize, Clone, PartialEq)]
struct Proof {
    source: &'static str,
    path: String,
    doc: Option<i64>,
    line: Option<usize>,
}
impl Proof {
    fn new(source: &'static str, path: &str) -> Self {
        Self {
            source,
            path: path.into(),
            doc: None,
            line: None,
        }
    }
    fn line(source: &'static str, document: &Document, n: usize) -> Self {
        Self {
            source,
            path: document.path.clone(),
            doc: Some(document.id),
            line: Some(n),
        }
    }
}

#[derive(Default)]
struct Report {
    signals: BTreeMap<(&'static str, String), Vec<Proof>>,
    edges: Vec<(String, String, &'static str, Proof)>,
    limited: bool,
}
impl Report {
    fn add(&mut self, layer: &'static str, label: &str, proof: &Proof) {
        let examples = self.signals.entry((layer, label.into())).or_default();
        if examples.len() < 3
            && !examples
                .iter()
                .any(|x| x.path == proof.path && x.source == proof.source)
        {
            examples.push(proof.clone());
        }
    }
    fn edge(&mut self, from: &str, to: &str, kind: &'static str, proof: &Proof) {
        if from == to
            || self
                .edges
                .iter()
                .any(|(a, b, k, p)| a == from && b == to && *k == kind && p.path == proof.path)
        {
            return;
        }
        if self.edges.len() >= 32
            || self
                .edges
                .iter()
                .filter(|(_, _, _, p)| p.path == proof.path)
                .count()
                >= 8
        {
            self.limited = true;
            return;
        }
        self.edges
            .push((from.into(), to.into(), kind, proof.clone()));
    }
}

fn visible(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 500
        && !path.chars().any(char::is_control)
        && !path.split('/').any(|p| {
            matches!(
                p,
                "" | "." | ".." | "node_modules" | "target" | "vendor" | ".venv" | ".git" | "dist"
            )
        })
        && !sensitive(path)
}

fn analyze(data: &Value, tree: &Value, docs: Vec<Document>) -> Value {
    let mut report = Report::default();
    let mut paths = BTreeSet::new();
    let total = docs.first().map_or(0, |d| d.total);
    let mut partial = 0;
    let mut code = 0;
    let mut reviewed = 0;
    let mut manifests = 0;
    let mut readme = false;
    let indexed = tree["paths"].is_array();
    let index = if indexed {
        &tree["paths"]
    } else {
        &data["structure"]
    };
    for path in index
        .as_array()
        .into_iter()
        .flatten()
        .take(4000)
        .filter_map(Value::as_str)
        .filter(|s| visible(s))
    {
        paths.insert(path);
    }
    for doc in &docs {
        if visible(&doc.path) {
            paths.insert(&doc.path);
        }
    }
    for doc in &docs {
        if !paths.contains(doc.path.as_str()) || sensitive(&doc.body) {
            continue;
        }
        reviewed += 1;
        partial += usize::from(doc.partial);
        readme |= doc.kind == "readme";
        let kind = inspect::document(&mut report, doc, &paths);
        code += usize::from(kind == "code");
        manifests += usize::from(kind == "manifest");
    }
    if !readme && let Some(text) = data["readme"].as_str() {
        inspect::mentions(&mut report, text, &Proof::new("excerpt", "README"));
    }
    let metadata = Proof::new("metadata", "");
    if let Some(lang) = data["language"]
        .as_str()
        .filter(|v| visible(v) && v.len() <= 40)
    {
        report.add("stack", lang, &metadata);
    }
    for (key, layer, label) in [
        ("ci", "checks", "CI"),
        ("tests", "checks", "tests"),
        ("docker", "deploy", "Docker"),
    ] {
        if data[key] == true {
            report.add(layer, label, &metadata);
        }
    }
    for dep in data["dependencies"]
        .as_array()
        .into_iter()
        .flatten()
        .take(300)
    {
        if let Some(name) = dep["name"].as_str() {
            let proof = Proof::new(
                if dep["locked"] == true {
                    "lock"
                } else {
                    "dependency"
                },
                "",
            );
            inspect::technology(&mut report, name, &proof);
        }
    }
    for path in &paths {
        inspect::path(&mut report, path);
    }
    let signals: Vec<_> = report
        .signals
        .into_iter()
        .map(|((layer, name), proof)| json!({"layer":layer,"name":name,"proof":proof}))
        .collect();
    json!({
        "paths":paths.len(),"tree_complete":indexed && tree["incomplete"]==false && tree["paths_limited"]==false && tree["skipped"]==0,
        "reviewed":reviewed,"total":total,"partial":partial,"code":code,"manifests":manifests,
        "limited":report.limited,"signals":signals,"edges":report.edges
    })
}

#[cfg(test)]
mod tests;
