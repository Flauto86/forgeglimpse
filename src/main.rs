use anyhow::{Result, bail};
use forgeglimpse::config::Config;
#[tokio::main]
async fn main() -> Result<()> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "forgeglimpse=info".into()),
        )
        .init();
    let cmd = std::env::args().nth(1).unwrap_or_else(|| "serve".into());
    if cmd == "health" {
        reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(3))
            .build()?
            .get(format!(
                "http://127.0.0.1:{}/health",
                std::env::var("FORGEGLIMPSE_LISTEN")
                    .unwrap_or_else(|_| "127.0.0.1:17862".into())
                    .parse::<std::net::SocketAddr>()?
                    .port()
            ))
            .send()
            .await?
            .error_for_status()?;
        return Ok(());
    }
    let config = Config::load()?;
    if cmd == "sandbox" {
        println!(
            "{}",
            serde_json::to_string(&forgeglimpse::sandbox::run(&config.security).await?)?
        );
        return Ok(());
    }
    let db = config.connect().await?;
    if cmd == "documents" {
        let (readmes, trees) = forgeglimpse::readmes::enqueue_library(&db).await?;
        tracing::info!(readmes, trees, "document queue ready for the local server");
        return Ok(());
    }
    if cmd == "readmes" {
        let queued = forgeglimpse::readmes::enqueue(&db).await?;
        tracing::info!(queued, "README queue ready for the local server");
        return Ok(());
    }
    let c = config.effective(&db).await?;
    if cmd == "review-ru" {
        let args: Vec<_> = std::env::args().skip(2).collect();
        return forgeglimpse::llm::overview::run(&db, &c.llm, &args).await;
    }
    if cmd == "quality-repair" {
        let mut args = std::env::args().skip(2);
        let name = args
            .next()
            .ok_or_else(|| anyhow::anyhow!("batch name required"))?;
        let apply = match args.next().as_deref() {
            None => false,
            Some("--apply") => true,
            _ => bail!("expected --apply"),
        };
        if args.next().is_some() {
            bail!("unexpected argument")
        }
        return forgeglimpse::batch::repair(&db, &c.llm, &name, apply).await;
    }
    if cmd == "rematch" {
        let mut tx = db.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock(190110347)")
            .execute(&mut *tx)
            .await?;
        let mut current = config.effective(&db).await?;
        if let Some(mode) = std::env::args().nth(2) {
            if mode != "--append" || std::env::args().len() != 3 {
                bail!("expected rematch --append < profiles.json")
            }
            let additions: Vec<forgeglimpse::config::Profile> =
                serde_json::from_reader(std::io::stdin().lock())?;
            for p in additions {
                p.validate()?;
                if let Some(old) = current.profiles.iter().find(|old| old.id == p.id) {
                    if serde_json::to_value(old)? != serde_json::to_value(&p)? {
                        bail!("existing profile differs: {}", p.id)
                    }
                    continue;
                }
                current.profiles.push(p);
            }
            if current.profiles.len() > 100 {
                bail!("profile limit")
            }
            sqlx::query("INSERT INTO settings(key,value) VALUES('profiles',$1) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
                .bind(sqlx::types::Json(&current.profiles)).execute(&mut *tx).await?;
        }
        current.sync_in(&mut tx).await?;
        forgeglimpse::store::rematch(&mut tx, &current).await?;
        tx.commit().await?;
        return Ok(());
    }
    if cmd == "ollama-batch" {
        let name = std::env::args()
            .nth(2)
            .ok_or_else(|| anyhow::anyhow!("batch name required"))?;
        let mut retry = false;
        let mut follow = false;
        for option in std::env::args().skip(3) {
            match option.as_str() {
                "--retry-failed" => retry = true,
                "--follow" => follow = true,
                _ => bail!("expected --follow or --retry-failed"),
            }
        }
        return if follow {
            forgeglimpse::batch::follow(&db, c.llm, &name, retry).await
        } else {
            forgeglimpse::batch::run(&db, c.llm, &name, retry).await
        };
    }
    c.sync(&db).await?;
    match cmd.as_str() {
        "scan" | "inspect" => {
            let arg = std::env::args().nth(2);
            let only = if cmd == "inspect" {
                Some(
                    arg.as_deref()
                        .ok_or_else(|| anyhow::anyhow!("owner/repo"))?,
                )
            } else {
                None
            };
            let key = if only.is_some() || arg.is_none() {
                format!("manual-{}", chrono::Utc::now().timestamp_micros())
            } else {
                format!("manual-{}", arg.as_deref().unwrap())
            };
            forgeglimpse::scan::run(&db, &config, &key, only).await?;
        }
        "import-sandbox" => {
            forgeglimpse::sandbox::save(
                &db,
                std::env::args()
                    .nth(2)
                    .ok_or_else(|| anyhow::anyhow!("project id"))?
                    .parse()?,
            )
            .await?
        }
        "serve" => forgeglimpse::web::serve(db, config).await?,
        "migrate" => tracing::info!(profiles = c.profiles.len(), "schema ready"),
        _ => bail!("unknown command"),
    }
    Ok(())
}
