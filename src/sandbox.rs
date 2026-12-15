//! Trusted controller only. The untrusted program travels through stdin to the isolated process.
use crate::config::Security;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::timeout,
};
const IMAGE: &str =
    "alpine@sha256:d9e853e87e55526f6b2917df91a2115c36dd7c696a35be12163d44e6e2a4b6bc";
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub sha256: String,
    pub exit: Option<i32>,
    pub timed_out: bool,
    pub image: String,
}
fn args(c: &Security, name: &str) -> Result<Vec<String>> {
    ensure!(
        c.sandbox_enabled && !c.network_enabled,
        "only offline sandbox permitted"
    );
    ensure!(
        (1..=300).contains(&c.timeout_seconds)
            && (32..=2048).contains(&c.max_memory_mb)
            && (0.1..=2.0).contains(&c.cpus),
        "invalid limits"
    );
    Ok([
        "run",
        "--rm",
        "--pull=never",
        "--interactive",
        "--name",
        name,
        "--network=none",
        "--read-only",
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
        "--pids-limit=48",
        "--user=65534:65534",
        "--tmpfs=/tmp:rw,noexec,nosuid,nodev,size=32m,mode=1777",
        "--workdir=/tmp",
        "--log-driver=none",
        "--cpus",
        &c.cpus.to_string(),
        "--memory",
        &format!("{}m", c.max_memory_mb),
        "--memory-swap",
        &format!("{}m", c.max_memory_mb),
        "--entrypoint=/bin/sh",
        IMAGE,
        "-s",
    ]
    .into_iter()
    .map(String::from)
    .collect())
}
pub async fn run(c: &Security) -> Result<Receipt> {
    let docker = if std::env::var("FORGEGLIMPSE_DOCKER_EXE").as_deref() == Ok("1") {
        "docker.exe"
    } else {
        "docker"
    };
    let name = format!(
        "forgeglimpse-check-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_micros()
    );
    let args = args(c, &name)?;
    let mut script = Vec::new();
    tokio::io::stdin()
        .take(131073)
        .read_to_end(&mut script)
        .await?;
    ensure!(
        !script.is_empty() && script.len() <= 131072,
        "expected bounded POSIX shell program on stdin"
    );
    let mut child = Command::new(docker)
        .args(args)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().context("stdin")?;
    let result = timeout(Duration::from_secs(c.timeout_seconds), async {
        let _ = input.write_all(&script).await;
        drop(input);
        child.wait().await
    })
    .await;
    let exit = match result {
        Ok(Ok(status)) => status.code(),
        other => {
            let _ = child.kill().await;
            let clean = timeout(
                Duration::from_secs(15),
                Command::new(docker)
                    .args(["rm", "-f", &name])
                    .kill_on_drop(true)
                    .output(),
            )
            .await??;
            ensure!(
                clean.status.success()
                    || String::from_utf8_lossy(&clean.stderr).contains("No such container"),
                "cleanup failed: {name}"
            );
            if let Ok(Err(e)) = other {
                return Err(e.into());
            }
            None
        }
    };
    ensure!(
        exit != Some(125),
        "Docker failed to start the sandbox or returned reserved status 125"
    );
    Ok(Receipt {
        sha256: format!("{:x}", Sha256::digest(&script)),
        exit,
        timed_out: exit.is_none(),
        image: IMAGE.into(),
    })
}
pub async fn save(db: &PgPool, id: i64) -> Result<()> {
    let mut buf = vec![];
    tokio::io::stdin().take(4096).read_to_end(&mut buf).await?;
    let r: Receipt = serde_json::from_slice(&buf)?;
    ensure!(
        r.image == IMAGE
            && r.sha256.len() == 64
            && r.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            && r.timed_out == r.exit.is_none(),
        "invalid receipt"
    );
    let (url,head):(String,String)=sqlx::query_as("SELECT url,current_data->'data'->>'head_sha' FROM projects WHERE id=$1 AND current_data->'data'->>'head_sha' IS NOT NULL").bind(id).fetch_one(db).await.context("inspect the repository first")?;
    let fingerprint = format!("{}:{head}:{:?}", r.sha256, r.exit);
    sqlx::query("INSERT INTO project_analyses(project_id,task,provider,model,version,input,result,fingerprint) VALUES($1,'sandbox','docker',$2,'runner/1',$3,$4,$5) ON CONFLICT DO NOTHING")
 .bind(id).bind(IMAGE).bind(json!({"head_sha":head,"url":url,"script_sha256":r.sha256})).bind(json!({"sandbox_ok":r.exit==Some(0),"timed_out":r.timed_out,"exit":r.exit})).bind(fingerprint).execute(db).await?;
    Ok(())
}
#[test]
fn locked_down() {
    let mut c = crate::config::Config::load().unwrap().security;
    let a = args(&c, "test").unwrap();
    for f in [
        "--rm",
        "--network=none",
        "--cap-drop=ALL",
        "--read-only",
        "--log-driver=none",
    ] {
        assert!(a.contains(&f.to_string()))
    }
    assert!(
        a.iter()
            .all(|s| !s.contains("docker.sock") && !s.starts_with("--mount"))
    );
    c.network_enabled = true;
    assert!(args(&c, "test").is_err())
}
