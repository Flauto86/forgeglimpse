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

fn git_sha(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn git_blob(body: &str) -> String {
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY);
    ctx.update(format!("blob {}\0", body.len()).as_bytes());
    ctx.update(body.as_bytes());
    ctx.finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(serde::Deserialize)]
struct Selected {
    path: String,
    blob: String,
    kind: String,
}

// Legacy inventory has no verifiable selected manifest. Do not infer membership
// from job rows or a mutable project card. Fail closed on malformed manifests.
fn selection(tree: &Value) -> Option<(&str, Vec<Selected>)> {
    let revision = tree["tree"].as_str().filter(|s| git_sha(s))?;
    let files: Vec<Selected> = serde_json::from_value(tree["selected_files"].clone()).ok()?;
    let mut paths = BTreeSet::new();
    if files.len() > 24
        || tree["selected"].as_u64()? != files.len() as u64
        || !files
            .iter()
            .all(|f| visible(&f.path) && git_sha(&f.blob) && paths.insert(&f.path))
    {
        return None;
    }
    Some((revision, files))
}

fn tag_proof(proof: &mut Value, revision: &str, blobs: &BTreeMap<i64, (String, String)>) {
    if let Some((blob, digest)) = proof["doc"].as_i64().and_then(|id| blobs.get(&id)) {
        proof["revision"] = json!(revision);
        proof["blob"] = json!(blob);
        proof["digest"] = json!(digest);
    } else if proof["source"] == "path" {
        proof["revision"] = json!(revision);
    }
}

async fn read(State(a): State<App>, Path(id): Path<i64>) -> Output {
    use sha2::{Digest, Sha256};
    // The inventory, jobs, and archive must be from the same MVCC snapshot.
    let mut tx = a.db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let (data, tree, github, pending_jobs, tree_state, tree_pending) =
        sqlx::query_as::<_, (Value, Option<Value>, bool, i64, Option<String>, bool)>(
            "SELECT coalesce((p.current_data->'data') - 'embedding', '{}'::jsonb), j.inventory,
        p.canonical LIKE 'https://github.com/%',
        (SELECT count(*) FROM library_jobs WHERE project_id=p.id AND due IS NOT NULL),
        j.state, j.due IS NOT NULL
        FROM projects p LEFT JOIN library_jobs j ON j.project_id=p.id AND j.path='' WHERE p.id=$1",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(MISSING)?;
    let tree = tree.unwrap_or_default();
    let selection = selection(&tree);
    let revision = selection.as_ref().map(|(r, _)| (*r).to_owned());
    let selected = selection
        .as_ref()
        .map(|(_, f)| f.as_slice())
        .unwrap_or_default();
    let total = selected.len();
    let manifest = if revision.is_some() {
        tree["selected_files"].clone()
    } else {
        json!([])
    };
    let (historical, unverified_archive): (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE d.blob IS NOT NULL AND $3 AND NOT EXISTS (
          SELECT 1 FROM jsonb_to_recordset($2::jsonb) AS s(path text,blob text,kind text)
          WHERE s.blob=d.blob AND (s.path=d.path OR (s.kind='root' AND d.path='README' AND d.kind='readme')))),
          count(*) FILTER (WHERE d.blob IS NULL OR NOT $3)
          FROM project_documents d WHERE d.project_id=$1"
    ).bind(id).bind(&manifest).bind(revision.is_some()).fetch_one(&mut *tx).await?;
    let mut docs = Vec::new();
    let mut blobs = BTreeMap::new();
    let (mut pending, mut unavailable, mut changed, mut unknown) = (0usize, 0usize, 0usize, 0usize);
    for file in selected {
        // Exact bytes only. A root README archived under the canonical README
        // key can be reused only when its full Git blob hash matches.
        let doc: Option<(i64, String, String)> = sqlx::query_as(
            "SELECT id,body,kind FROM project_documents WHERE project_id=$1 AND blob=$3 AND quality='full'
             AND (path=$2 OR ($4='root' AND path='README' AND kind='readme'))
             ORDER BY (path=$2) DESC,captured_at DESC,id DESC LIMIT 1"
        ).bind(id).bind(&file.path).bind(&file.blob).bind(&file.kind).fetch_optional(&mut *tx).await?;
        if let Some((doc_id, body, kind)) = doc {
            if git_blob(&body) != file.blob || sensitive(&body) {
                changed += 1;
                continue;
            }
            let digest = format!("{:x}", Sha256::digest(body.as_bytes()));
            blobs.insert(doc_id, (file.blob.clone(), digest));
            // Bound the parser, only after verifying the uncut blob.
            let partial = body.chars().count() > 98304;
            let body: String = body.chars().take(98304).collect();
            docs.push(Document {
                id: doc_id,
                path: file.path.clone(),
                kind,
                body,
                partial,
                total: total as i64,
            });
            continue;
        }
        let job: Option<(String, bool)> = sqlx::query_as(
            "SELECT state,due IS NOT NULL FROM library_jobs WHERE project_id=$1 AND path=$2 AND blob=$3 AND revision=$4"
        ).bind(id).bind(&file.path).bind(&file.blob).bind(revision.as_deref()).fetch_optional(&mut *tx).await?;
        match job {
            Some((state, _)) if state == "changed" => changed += 1,
            Some((_, true)) => pending += 1,
            Some((state, false))
                if matches!(
                    state.as_str(),
                    "unavailable"
                        | "missing"
                        | "oversize"
                        | "invalid"
                        | "redacted"
                        | "unsupported"
                        | "error"
                ) =>
            {
                unavailable += 1
            }
            _ => unknown += 1,
        }
    }
    tx.commit().await?;
    let excluded = tree["candidates"]
        .as_u64()
        .unwrap_or(0)
        .saturating_sub(total as u64);
    let coherent_tree = if revision.is_some() {
        tree.clone()
    } else {
        Value::Null
    };
    let mut result = tokio::task::spawn_blocking(move || {
        let mut result = analyze(&Value::Null, &coherent_tree, docs);
        // Card metadata and legacy structure are explicitly unverified.
        let hints = analyze(&data, &Value::Null, vec![]);
        result["unverified_signals"] = hints["signals"].clone();
        result
    })
    .await
    .map_err(anyhow::Error::from)?;
    if let Some(revision) = revision.as_deref() {
        if let Some(signals) = result["signals"].as_array_mut() {
            for signal in signals {
                if let Some(proof) = signal["proof"].as_array_mut() {
                    for item in proof {
                        tag_proof(item, revision, &blobs);
                    }
                }
            }
        }
        if let Some(edges) = result["edges"].as_array_mut() {
            for edge in edges {
                tag_proof(&mut edge[3], revision, &blobs);
            }
        }
    }
    result["total"] = json!(total);
    result["revision"] = json!(revision);
    result["tree_state"] = json!(tree_state);
    result["tree_pending"] = json!(tree_pending);
    result["historical"] = json!(historical);
    result["unverified_archive"] = json!(unverified_archive);
    result["github"] = json!(github);
    result["pending_jobs"] = json!(pending_jobs);
    result["pending"] = json!(pending);
    result["unavailable"] = json!(unavailable);
    result["changed"] = json!(changed);
    result["unknown"] = json!(unknown);
    result["excluded"] = json!(excluded);
    result["coverage_complete"] = json!(
        revision.is_some()
            && !tree_pending
            && result["tree_state"] == "ready"
            && result["tree_complete"] == true
            && result["reviewed"] == json!(total)
            && result["paths"] == json!(total)
            && excluded == 0
            && result["partial"] == 0
            && result["limited"] == false
    );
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
