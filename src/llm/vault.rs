//! Credentials and task choices share one authenticated record. Only the local
//! installation holds the wrapping key. Never derive Debug for these structs.
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use rand::{RngCore, rngs::OsRng};
use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{PgPool, Postgres, Transaction};
use std::{collections::BTreeMap, env, fs, io::Write, path::PathBuf};

const RECORD: &str = "ai-connections/v1";
const FILE: &str = "forgeglimpse.key";
#[derive(Clone, Deserialize, Serialize)]
pub struct Connection {
    pub models: Vec<String>,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    pub endpoint: String,
    pub credential: Value,
}
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Route {
    pub provider: String,
    pub model: String,
}
pub type Routes = BTreeMap<String, Route>;

#[derive(Default, Serialize, Deserialize)]
pub struct Vault {
    pub connections: BTreeMap<String, Connection>,
    pub routes: Routes,
    pub registration: Option<Value>,
    pub welcomed: bool,
}
impl Vault {
    pub fn public(&self) -> Value {
        let entries: Vec<_> = self
            .connections
            .iter()
            .map(|(name, c)| json!({"provider":name,"models":c.models,"labels":c.labels,"endpoint":c.endpoint}))
            .collect();
        json!({"connections":entries,"routes":self.routes,"saved_chatgpt":self.registration.is_some()})
    }
    pub fn remove(&mut self, name: &str) {
        self.connections.remove(name);
        self.routes.retain(|_, r| r.provider != name);
    }
    pub fn set_routes(&mut self, routes: Routes, confirm: bool) -> Result<()> {
        for (task, r) in &routes {
            ensure!(
                matches!(task.as_str(), "draft" | "utility" | "commercial" | "digest"),
                "unknown task"
            );
            ensure!(
                r.provider == "ollama" || confirm,
                "cloud confirmation required"
            );
            ensure!(
                self.connections
                    .get(&r.provider)
                    .is_some_and(|c| c.models.contains(&r.model)),
                "connect or select an available model"
            );
        }
        self.routes = routes;
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
struct LocalKey {
    host_id: String,
    key: [u8; 32],
}
fn directory() -> Result<PathBuf> {
    if let Some(dir) = env::var_os("FORGEGLIMPSE_STATE_DIR").filter(|d| !d.is_empty()) {
        return Ok(dir.into());
    }
    let base = if cfg!(windows) {
        env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")))
    };
    Ok(base
        .context("private state directory unavailable")?
        .join("forgeglimpse"))
}
fn local(create: bool) -> Result<LocalKey> {
    let dir = directory()?;
    let path = dir.join(FILE);
    if !path.try_exists()? && create {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&dir)?;
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let id = uuid::Uuid::new_v4();
        let tmp = dir.join(format!("forgeglimpse.key.{id}"));
        let mut file = options.open(&tmp)?;
        let mut key = [0; 32];
        OsRng.fill_bytes(&mut key);
        let data = LocalKey {
            host_id: id.urn().to_string(),
            key,
        };
        file.write_all(&serde_json::to_vec(&data)?)?;
        file.sync_all()?;
        drop(file);
        // Link without replacing a key created by another process in the meantime.
        let linked = fs::hard_link(&tmp, &path);
        fs::remove_file(&tmp)?;
        if let Err(e) = linked
            && e.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(e.into());
        }
    }
    let meta = fs::symlink_metadata(&path)?;
    ensure!(meta.file_type().is_file(), "invalid key file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        ensure!(
            meta.permissions().mode() & 0o077 == 0,
            "insecure key permissions"
        );
    }
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}
pub fn host_id() -> Result<String> {
    Ok(local(true)?.host_id)
}
fn cipher(key: &[u8; 32]) -> Result<LessSafeKey> {
    Ok(LessSafeKey::new(
        UnboundKey::new(&aead::AES_256_GCM, key).map_err(|_| anyhow::anyhow!("invalid key"))?,
    ))
}
fn seal(v: &Vault, key: &[u8; 32]) -> Result<Value> {
    let mut nonce = [0u8; 12];
    OsRng.fill_bytes(&mut nonce);
    let mut data = serde_json::to_vec(v)?;
    cipher(key)?
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(RECORD.as_bytes()),
            &mut data,
        )
        .map_err(|_| anyhow::anyhow!("cannot protect settings"))?;
    Ok(json!({"nonce":B64.encode(nonce),"data":B64.encode(data)}))
}
fn unseal(v: &Value, key: &[u8; 32]) -> Result<Vault> {
    let nonce = B64.decode(v["nonce"].as_str().context("nonce missing")?)?;
    let mut data = B64.decode(v["data"].as_str().context("record missing")?)?;
    let plain = cipher(key)?
        .open_in_place(
            Nonce::try_assume_unique_for_key(&nonce)
                .map_err(|_| anyhow::anyhow!("invalid nonce"))?,
            Aad::from(RECORD.as_bytes()),
            &mut data,
        )
        .map_err(|_| anyhow::anyhow!("unable to unlock connections"))?;
    Ok(serde_json::from_slice(plain)?)
}
async fn read(db: &mut sqlx::PgConnection) -> Result<Vault> {
    let value: Option<Value> = sqlx::query_scalar("SELECT value FROM settings WHERE key=$1")
        .bind(RECORD)
        .fetch_optional(db)
        .await?;
    match value {
        Some(v) => unseal(&v, &local(false)?.key),
        None => Ok(Vault::default()),
    }
}
pub async fn load(db: &PgPool) -> Result<Vault> {
    read(&mut *db.acquire().await?).await
}
pub async fn locked(db: &PgPool) -> Result<(Transaction<'_, Postgres>, Vault)> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(190110348)")
        .execute(&mut *tx)
        .await?;
    let v = read(&mut tx).await?;
    Ok((tx, v))
}
pub async fn save(mut tx: Transaction<'_, Postgres>, v: &Vault) -> Result<()> {
    let val = seal(v, &local(true)?.key)?;
    sqlx::query("INSERT INTO settings(key,value) VALUES ($1,$2) ON CONFLICT(key) DO UPDATE SET value=EXCLUDED.value").bind(RECORD).bind(val).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authenticated_record_and_redaction() -> Result<()> {
        let mut v = Vault::default();
        v.connections.insert(
            "openai".into(),
            Connection {
                labels: Default::default(),
                credential: json!("private_fixture"),
                models: vec!["test-model".into()],
                endpoint: String::new(),
            },
        );
        let routes = serde_json::from_value::<Routes>(
            json!({"commercial":{"provider":"openai","model":"test-model"}}),
        )?;
        assert!(v.set_routes(routes.clone(), false).is_err());
        v.set_routes(routes, true)?;
        assert!(!v.public().to_string().contains("private_fixture"));
        let a = seal(&v, &[1; 32])?;
        let b = seal(&v, &[1; 32])?;
        assert_ne!(a, b);
        assert!(!a.to_string().contains("private_fixture"));
        assert!(unseal(&a, &[2; 32]).is_err());
        let mut restored = unseal(&a, &[1; 32])?;
        assert_eq!(restored.connections["openai"].credential, "private_fixture");
        restored.remove("openai");
        assert!(restored.routes.is_empty());
        let mut fake = a;
        fake["nonce"] = b["nonce"].clone();
        assert!(unseal(&fake, &[1; 32]).is_err());
        Ok(())
    }
}
