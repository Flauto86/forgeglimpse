use anyhow::Result;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use url::Url;

pub(super) struct History<'a> {
    pub state: Value,
    pub changes: Vec<Value>,
    pub url: &'a str,
}

impl History<'_> {
    fn link(&self, kind: &str, value: &Value) -> String {
        if let Ok(mut url) = Url::parse(self.url)
            && url.host_str() == Some("github.com")
        {
            match kind {
                "release" => {
                    if let Some(tag) = value.as_str()
                        && let Ok(mut path) = url.path_segments_mut()
                    {
                        path.pop_if_empty().extend(["releases", "tag", tag]);
                    }
                }
                "readme" => url.set_fragment(Some("readme")),
                "activity" => url.set_fragment(Some("activity")),
                _ => {}
            }
            return url.into();
        }
        self.url.into()
    }

    pub fn record(&mut self, at: DateTime<Utc>, kind: &str, v: Value) {
        let old = &self.state[kind];
        if v.is_null() || old == &v {
            return;
        }
        // A missing observation is not a deletion, nor is the first observation
        // of an existing license or README evidence of a change.
        if !old.is_null()
            || kind == "found"
            || kind == "release"
            || (kind == "archived" && v == true)
        {
            let event = if kind == "archived" && v == false {
                "resumed"
            } else {
                kind
            };
            self.changes
                .push(json!({"at":at,"kind":event,"old_value":old,"new_value":v,
                "url":self.link(kind,&v)}));
        }
        self.state[kind] = v;
    }

    pub fn observe(&mut self, at: DateTime<Utc>, data: &Value) {
        if data["archived"].is_boolean() {
            self.record(at, "archived", data["archived"].clone());
        }
        if let Some(license) = data["license"]
            .as_str()
            .filter(|s| !matches!(*s, "" | "UNKNOWN" | "NOASSERTION"))
        {
            self.record(at, "license", json!(license));
        }
        let mut activity = self.state["activity"].clone();
        for key in [
            "stars",
            "pushed_at",
            "activity_commits_7d",
            "activity_prs_7d",
        ] {
            if !data[key].is_null() {
                activity[key] = data[key].clone();
            }
        }
        self.record(at, "activity", activity);
    }

    pub async fn replay(
        &mut self,
        db: &mut PgConnection,
        id: i64,
        data: &Value,
        now: DateTime<Utc>,
    ) -> Result<()> {
        // Reconstruct missed transitions, including scans made while serve was
        // offline. Use a baseline before the 30-day window on first encounter.
        let snapshots=sqlx::query_as::<_,(DateTime<Utc>,Value)>(
            "SELECT fetched_at,jsonb_build_object('archived',d->'archived','license',d->'license',
                'stars',d->'stars','pushed_at',d->'pushed_at',
                'activity_commits_7d',d->'activity_commits_7d','activity_prs_7d',d->'activity_prs_7d')
             FROM project_snapshots CROSS JOIN LATERAL (SELECT raw_data->'data' d) s
             WHERE project_id=$1 AND fetched_at>coalesce($2::timestamptz,
                 (SELECT max(fetched_at)-interval '1 microsecond' FROM project_snapshots
                  WHERE project_id=$1 AND fetched_at<now()-interval '30 days'),'-infinity')
             ORDER BY fetched_at,run_id")
            .bind(id).bind(self.state["snapshot_at"].as_str().and_then(|s|s.parse::<DateTime<Utc>>().ok()))
            .fetch_all(&mut *db).await?;
        for (at, raw) in snapshots {
            self.observe(at, &raw);
            self.state["snapshot_at"] = json!(at);
        }
        self.observe(now, data);
        let tags=sqlx::query_as::<_,(DateTime<Utc>,String)>(
            "SELECT coalesce(released_at,fetched_at),tag FROM project_releases t WHERE project_id=$1
             AND NOT EXISTS (SELECT 1 FROM radar_events e WHERE e.project_id=t.project_id
                AND e.kind='release' AND e.new_value=to_jsonb(t.tag))
             ORDER BY fetched_at,tag")
            .bind(id).fetch_all(&mut *db).await?;
        for (at, tag) in tags {
            self.record(at, "release", json!(tag));
        }
        if let Some(tag) = data["release"].as_str().filter(|tag| !tag.is_empty()) {
            let at = data["last_release_at"]
                .as_str()
                .and_then(|s| s.parse().ok())
                .unwrap_or(now);
            self.record(at, "release", json!(tag));
        }
        let docs = sqlx::query_as::<_, (DateTime<Utc>, String)>(
            "SELECT captured_at,digest FROM project_documents WHERE project_id=$1 AND kind='readme'
             AND captured_at>coalesce($2::timestamptz,'-infinity') ORDER BY captured_at,id",
        )
        .bind(id)
        .bind(
            self.state["doc_at"]
                .as_str()
                .and_then(|s| s.parse::<DateTime<Utc>>().ok()),
        )
        .fetch_all(&mut *db)
        .await?;
        for (at, digest) in docs {
            self.record(at, "readme", json!(digest));
            self.state["doc_at"] = json!(at);
        }
        if self.state["doc_at"].is_null() && data["readme_stale"] != true {
            if let Some(digest) = data["readme_digest"].as_str() {
                self.record(now, "readme", json!(digest));
            } else if let Some(text) = data["readme"].as_str().filter(|s| !s.is_empty()) {
                self.record(
                    now,
                    "readme",
                    json!(format!("{:x}", Sha256::digest(text.as_bytes()))),
                );
            }
        }
        Ok(())
    }
}
