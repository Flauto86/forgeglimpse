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
    let c = config.effective(&db).await?;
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
