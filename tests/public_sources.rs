use forgeglimpse::{http::Http, sources::other, store::canonical};
#[tokio::test]
#[ignore = "requires live public registry and repository APIs"]
async fn refresh_watchlist() -> anyhow::Result<()> {
    let http = Http::new()?;
    let mut failed = vec![];
    for (source, name, expected) in [
        (
            "gitlab",
            "gitlab-org/gitlab",
            "https://gitlab.com/gitlab-org/gitlab",
        ),
        ("dockerhub", "php", "https://hub.docker.com/_/php"),
        (
            "huggingface",
            "google-bert/bert-base-uncased",
            "https://huggingface.co/google-bert/bert-base-uncased",
        ),
        ("npm", "semver", "https://www.npmjs.com/package/semver"),
        ("pypi", "packaging", "https://pypi.org/project/packaging"),
        ("crates", "serde", "https://crates.io/crates/serde"),
    ] {
        match other::refresh(&http, source, name, expected).await {
            Ok(p) => {
                assert_eq!(canonical(&p.url)?, expected);
                assert_eq!(p.source, source);
            }
            Err(e) => failed.push(format!("{source} {e}")),
        }
    }
    anyhow::ensure!(failed.is_empty(), "{failed:?}");
    Ok(())
}
