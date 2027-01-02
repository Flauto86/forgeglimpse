//! Rebuild from current marks; undo needs no cache invalidation or training.
use serde_json::Value;
use sqlx::PgConnection;
use std::collections::{BTreeSet, HashMap};

#[derive(Default)]
pub(super) struct Feedback(HashMap<String, HashMap<String, i64>>);

fn topics(data: &Value) -> BTreeSet<String> {
    data["topics"]
        .as_array()
        .into_iter()
        .flatten()
        .take(32)
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 100)
        .map(str::to_lowercase)
        .collect()
}

impl Feedback {
    pub(super) async fn load(db: &mut PgConnection) -> sqlx::Result<Self> {
        let rows = sqlx::query_as::<_, (Vec<String>, Value, String)>(
            "SELECT p.matches,jsonb_build_object('topics',p.current_data#>'{data,topics}'),e.mark
             FROM (SELECT project_id,mark FROM recommendation_latest
                 WHERE mark IN ('interesting','using','skip') ORDER BY id DESC LIMIT 500) e
             JOIN projects p ON p.id=e.project_id",
        )
        .fetch_all(db)
        .await?;
        let mut result = Self::default();
        for (profiles, data, mark) in rows {
            let tags = topics(&data);
            for profile in profiles {
                let weights = result.0.entry(profile).or_default();
                for tag in &tags {
                    *weights.entry(tag.clone()).or_default() += if mark == "skip" { -1 } else { 1 };
                }
            }
        }
        Ok(result)
    }

    pub(super) fn adjustment(&self, profile: &str, data: &Value) -> i64 {
        let Some(weights) = self.0.get(profile) else {
            return 0;
        };
        topics(data)
            .iter()
            .filter_map(|tag| weights.get(tag))
            .sum::<i64>()
            .clamp(-3, 3)
    }
}
