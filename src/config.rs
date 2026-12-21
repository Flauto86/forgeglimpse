use crate::model::RawProject;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::{
    collections::{HashMap, HashSet},
    env, fs,
};

mod terms;
pub(crate) use terms::Evidence;

pub const SOURCES: &[&str] = &[
    "github",
    "gitlab",
    "codeberg",
    "huggingface",
    "crates",
    "pypi",
    "npm",
    "dockerhub",
    "hn",
    "reddit",
    "rss",
];
pub(crate) type PathSignals = std::collections::BTreeMap<String, Vec<String>>;

fn path_signals(path: &std::path::Path) -> Result<PathSignals> {
    let mut rules: PathSignals = match fs::read(path) {
        Ok(bytes) => {
            ensure!(bytes.len() <= 131072, "path signals file too large");
            serde_json::from_slice(&bytes).context("invalid config/path-signals.json")?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => PathSignals::from([
            ("storage".into(), vec!["sqlite".into(), "postgres".into()]),
            (
                "accessibility".into(),
                vec!["screen_reader".into(), "accessibility".into()],
            ),
        ]),
        Err(e) => return Err(e.into()),
    };
    ensure!(rules.len() <= 64, "too many path signal groups");
    for (label, keys) in &mut rules {
        ensure!(
            !label.trim().is_empty() && label.len() <= 80 && (1..=128).contains(&keys.len()),
            "invalid path signal group"
        );
        for key in keys {
            ensure!(
                !key.trim().is_empty() && key.len() <= 128,
                "invalid path signal"
            );
            *key = key.trim().to_lowercase().replace('-', "_");
        }
    }
    Ok(rules)
}

#[derive(Deserialize, Clone)]
pub struct Config {
    #[serde(skip)]
    pub(crate) path_signals: std::sync::Arc<PathSignals>,
    #[serde(skip)]
    pub setup_complete: bool,
    #[serde(skip)]
    pub mode: String,
    pub database: Database,
    pub scanner: Scanner,
    pub llm: Llm,
    pub telegram: Telegram,
    pub security: Security,
    pub profiles: Vec<Profile>,
}
#[derive(Deserialize, Clone)]
pub struct Database {
    pub url: String,
}
#[derive(Deserialize, Clone)]
pub struct Scanner {
    pub interval_minutes: i64,
    pub max_projects_per_source: usize,
    pub min_score_for_notification: i64,
    pub detail_limit: usize,
    pub sources: Vec<String>,
    pub rss: Vec<String>,
    pub denied_licenses: Vec<String>,
    pub profile_queries: usize,
}
#[derive(Deserialize, Clone)]
pub struct Llm {
    pub enabled: bool,
    pub provider: String,
    pub base_url: String,
    pub model: String,
    pub embedding_model: String,
    pub models: HashMap<String, String>,
    pub max_projects: usize,
    pub timeout_seconds: u64,
}
#[derive(Deserialize, Clone)]
pub struct Telegram {
    pub enabled: bool,
    pub bot_token: String,
    pub chat_id: String,
    pub notifications: Vec<String>,
    pub profiles: Vec<String>,
    pub daily_hour: u32,
    pub weekly_hour: u32,
}
#[derive(Deserialize, Clone)]
pub struct Security {
    pub sandbox_enabled: bool,
    pub network_enabled: bool,
    pub timeout_seconds: u64,
    pub max_memory_mb: u64,
    pub cpus: f64,
}
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub id: String,
    pub title: String,
    pub keywords: Vec<String>,
    pub synonyms: Vec<String>,
    pub topics: Vec<String>,
    pub languages: Vec<String>,
    pub exclude: Vec<String>,
    pub min_age: i64,
    pub max_age: i64,
    pub priority: i32,
    pub sources: Vec<String>,
    pub interval_minutes: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<Rule>,
}

/// Ordered alternatives. Every group requires at least one literal phrase.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub label: String,
    pub all: Vec<Vec<terms::Phrase>>,
    #[serde(default)]
    pub none: Vec<terms::Phrase>,
    #[serde(default)]
    pub adapt: bool,
}
impl Profile {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.rules.len() <= 30
                && self.rules.iter().all(|rule| {
                    !rule.label.trim().is_empty()
                        && rule.label.len() <= 256
                        && (1..=8).contains(&rule.all.len())
                        && rule.all.iter().all(|g| (1..=150).contains(&g.len()))
                        && rule.none.len() <= 150
                        && rule
                            .all
                            .iter()
                            .flatten()
                            .chain(&rule.none)
                            .all(|t| !t.raw.trim().is_empty() && t.raw.len() <= 160)
                }),
            "profile rules"
        );
        ensure!(
            !self.id.is_empty()
                && self.id.len() <= 50
                && self
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)),
            "profile id"
        );
        ensure!(
            !self.title.trim().is_empty()
                && self.title.len() <= 256
                && !self.sources.is_empty()
                && !self.keywords.is_empty()
                && self
                    .keywords
                    .iter()
                    .chain(&self.topics)
                    .chain(&self.synonyms)
                    .chain(&self.languages)
                    .chain(&self.exclude)
                    .all(|s| !s.trim().is_empty()
                        && s.len() <= 128
                        && !s.contains(['"', '\n', '\r'])),
            "terms"
        );
        ensure!(
            (1..=525600).contains(&self.interval_minutes)
                && (1..=10).contains(&self.priority)
                && self.min_age >= 0
                && (self.min_age..=36500).contains(&self.max_age),
            "profile limits"
        );
        ensure!(
            self.sources
                .iter()
                .all(|s| s == "*" || SOURCES.contains(&s.as_str())),
            "source"
        );
        Ok(())
    }
    pub fn accepts(&self, source: &str) -> bool {
        self.sources.iter().any(|s| s == "*" || s == source)
    }
    fn eligible(&self, r: &RawProject) -> bool {
        let d = &r.data;
        if !self.accepts(&r.source)
            && !d["sources"]
                .as_array()
                .is_some_and(|a| a.iter().any(|s| self.accepts(s.as_str().unwrap_or(""))))
        {
            return false;
        }
        if let Some(t) = d["created_at"]
            .as_str()
            .and_then(|s| s.parse::<chrono::DateTime<chrono::Utc>>().ok())
        {
            if !(self.min_age..=self.max_age).contains(&(r.fetched_at - t).num_days()) {
                return false;
            }
        } else if self.min_age > 0 {
            return false;
        }
        true
    }
    pub fn matches(&self, r: &RawProject) -> bool {
        self.eligible(r)
            && if self.rules.is_empty() {
                terms::matches(self, r)
            } else {
                Evidence::new(r).find(self).is_some()
            }
    }
    pub(crate) fn classify(
        profiles: &[Self],
        r: &RawProject,
    ) -> (Vec<(String, i32)>, serde_json::Value) {
        let mut evidence = None;
        let mut details = serde_json::json!({});
        let mut hits = vec![];
        for p in profiles {
            if !p.eligible(r) {
                continue;
            }
            if p.rules.is_empty() {
                if !terms::matches(p, r) {
                    continue;
                }
            } else {
                let Some(reason) = evidence.get_or_insert_with(|| Evidence::new(r)).find(p) else {
                    continue;
                };
                details[&p.id] = reason;
            }
            hits.push((p.id.clone(), p.priority));
        }
        (hits, details)
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub mode: String,
    pub llm_enabled: bool,
    pub model: String,
    pub telegram_enabled: bool,
}
impl Config {
    pub fn preferences(&self) -> Preferences {
        Preferences {
            mode: self.mode.clone(),
            llm_enabled: self.llm.enabled,
            model: self.llm.model.clone(),
            telegram_enabled: self.telegram.enabled,
        }
    }
    pub fn telegram_ready(&self) -> bool {
        !self.telegram.bot_token.is_empty()
            && self.telegram.chat_id.parse::<u64>().is_ok_and(|n| n > 0)
            && self.telegram.daily_hour < 24
            && self.telegram.weekly_hour < 24
    }
    pub fn apply(&mut self, p: &Preferences) -> Result<()> {
        ensure!(
            matches!(
                p.mode.as_str(),
                "standard" | "eco" | "research" | "business" | "local"
            ),
            "Invalid mode"
        );
        ensure!(
            p.mode != "local" || (p.llm_enabled && self.llm.provider == "ollama"),
            "local mode needs Ollama"
        );
        self.mode = p.mode.clone();
        match p.mode.as_str() {
            "eco" => {
                self.scanner.interval_minutes = 720;
                self.scanner.max_projects_per_source = 20;
                self.scanner.detail_limit = 1;
                self.scanner.profile_queries = 2
            }
            "research" => self.scanner.detail_limit = 4,
            _ => {}
        }
        self.telegram.enabled = p.telegram_enabled && self.telegram_ready();
        if self.llm.provider == "ollama" {
            self.llm.enabled = p.llm_enabled;
            if self.llm.enabled {
                ensure!(
                    !p.model.is_empty()
                        && p.model.len() < 200
                        && !p.model.to_ascii_lowercase().contains("cloud"),
                    "Local Ollama model required"
                );
                self.llm.model = p.model.clone();
            }
        }
        Ok(())
    }

    pub fn load() -> Result<Self> {
        let mut c: Self = toml::from_str(&format!(
            "{}\n{}",
            fs::read_to_string("config/settings.toml")?,
            fs::read_to_string("config/profiles.toml")?
        ))
        .map_err(|e: toml::de::Error| anyhow::anyhow!("config TOML: {}", e.message()))?;
        c.path_signals = std::sync::Arc::new(path_signals("config/path-signals.json".as_ref())?);
        c.mode = "standard".into();
        if let Ok(url) = env::var("OLLAMA_URL")
            && c.llm.provider == "ollama"
            && !url.is_empty()
        {
            c.llm.base_url = url
        }
        let mut ids = HashSet::new();
        for p in &c.profiles {
            p.validate()?;
            ensure!(ids.insert(&p.id), "duplicate profile")
        }
        let s = &c.scanner;
        ensure!(
            (1..=525600).contains(&s.interval_minutes)
                && (1..=100).contains(&s.max_projects_per_source)
                && (0..=100).contains(&s.min_score_for_notification)
                && s.sources.iter().all(|x| SOURCES.contains(&x.as_str())),
            "scanner limits"
        );
        if let Ok(t) = env::var("TELEGRAM_BOT_TOKEN") {
            c.telegram.bot_token = t
        }
        if let Ok(id) = env::var("TELEGRAM_CHAT_ID") {
            c.telegram.chat_id = id
        }
        ensure!(
            !c.telegram.enabled
                || (!c.telegram.bot_token.is_empty()
                    && c.telegram.chat_id.parse::<u64>().is_ok()
                    && c.telegram.daily_hour < 24
                    && c.telegram.weekly_hour < 24),
            "telegram config"
        );
        Ok(c)
    }
    pub async fn connect(&self) -> Result<PgPool> {
        let mut url = env::var("DATABASE_URL").unwrap_or_else(|_| self.database.url.clone());
        if url.is_empty() {
            let pw = match env::var("POSTGRES_PASSWORD_FILE") {
                Ok(f) => fs::read_to_string(f)?.trim().to_string(),
                Err(_) => env::var("POSTGRES_PASSWORD")
                    .context("Set DATABASE_URL for a local PostgreSQL database. See README.md.")?,
            };
            ensure!(
                !pw.is_empty() && pw.chars().all(|c| c.is_ascii_alphanumeric()),
                "use alphanumeric POSTGRES_PASSWORD"
            );
            url = format!("postgres://forgeglimpse:{pw}@postgres:5432/forgeglimpse")
        }
        let db = PgPool::connect(&url).await?;
        sqlx::migrate!().run(&db).await?;
        Ok(db)
    }
    pub async fn effective(&self, db: &PgPool) -> Result<Self> {
        let mut c = self.clone();
        for (key, v) in sqlx::query_as::<_, (String, serde_json::Value)>(
            "SELECT key,value FROM settings WHERE key IN ('sources','profiles','preferences','setup_complete')",
        )
        .fetch_all(db)
        .await?
        {
            if key=="preferences"{c.apply(&serde_json::from_value(v)?)?}
            else if key=="setup_complete"{c.setup_complete=v==true}
            else if key == "sources" {
                c.scanner.sources = serde_json::from_value(v)?
            } else if key == "profiles" {
                c.profiles = serde_json::from_value(v)?
            }
        }
        Ok(c)
    }
    pub async fn sync(&self, db: &PgPool) -> Result<()> {
        let mut tx = db.begin().await?;
        self.sync_in(&mut tx).await?;
        tx.commit().await?;
        Ok(())
    }
    pub async fn sync_in(&self, tx: &mut sqlx::PgConnection) -> Result<()> {
        sqlx::query("UPDATE profiles SET active=false")
            .execute(&mut *tx)
            .await?;
        for p in &self.profiles {
            p.validate()?;
            sqlx::query("INSERT INTO profiles(id,settings) VALUES($1,$2) ON CONFLICT(id) DO UPDATE SET settings=excluded.settings,active=true").bind(&p.id).bind(serde_json::to_value(p)?).execute(&mut *tx).await?;
            sqlx::query("DELETE FROM profile_keywords WHERE profile_id=$1")
                .bind(&p.id)
                .execute(&mut *tx)
                .await?;
            sqlx::query(
                "INSERT INTO profile_keywords SELECT $1, unnest($2::text[]) ON CONFLICT DO NOTHING",
            )
            .bind(&p.id)
            .bind(&p.keywords)
            .execute(&mut *tx)
            .await?;
        }
        Ok(())
    }
}
#[test]
fn defaults() -> Result<()> {
    let c = Config::load()?;
    assert_eq!(c.profiles.len(), 4);
    let p = c.profiles.iter().find(|p| p.id == "rust").unwrap();
    let mut r = RawProject::new("github", "x/trust", "https://github.com/x/trust", "test");
    assert!(!p.matches(&r));
    r.data["language"] = "Rust".into();
    assert!(p.matches(&r));
    r.data["description"] = "course homework".into();
    assert!(!p.matches(&r));
    Ok(())
}
