use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RawProject {
    pub source: String,
    pub name: String,
    pub url: String,
    pub evidence: String,
    pub fetched_at: DateTime<Utc>,
    pub data: Value,
}
impl RawProject {
    pub fn new(source: &str, name: &str, url: &str, evidence: &str) -> Self {
        Self {
            source: source.into(),
            name: name.into(),
            url: url.into(),
            evidence: evidence.into(),
            fetched_at: Utc::now(),
            data: json!({}),
        }
    }
}

#[derive(Clone, Default, Debug)]
pub struct Query {
    pub term: String,
    pub limit: usize,
    pub min_age: i64,
    pub max_age: i64,
    pub mode: String,
}
#[async_trait::async_trait]
pub trait SourceCollector: Send + Sync {
    async fn collect(&self, query: &Query) -> Result<Vec<RawProject>>;
}
