use super::*;
use std::{net::IpAddr, time::Duration};
use tokio::{
    net::lookup_host,
    time::{sleep, timeout},
};

pub(super) async fn collect(a: &Adapter, q: &Query) -> Result<Vec<RawProject>> {
    ensure!(!a.feeds.is_empty(), "no RSS feeds configured");
    let mut rows = vec![];
    let mut failed = 0;
    for (index, raw) in a.feeds.iter().enumerate() {
        match fetch(raw).await.and_then(|body| parse(&body, raw, q)) {
            Ok(entries) => rows.extend(entries),
            Err(_) => {
                failed += 1;
                tracing::warn!(source = "rss", index, "invalid or unavailable feed")
            }
        }
        if rows.len() >= q.limit {
            break;
        }
    }
    ensure!(failed < a.feeds.len(), "RSS unavailable");
    if failed > 0 {
        for row in &mut rows {
            row.data["partial_errors"] = json!(["feed"])
        }
    }
    Ok(rows)
}

fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let [a, b, c, _] = v.octets();
            !(v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || v.is_documentation()
                || a == 0
                || a >= 224
                || (a == 100 && (64..=127).contains(&b))
                || (a == 198 && (18..=19).contains(&b))
                || (a == 192 && ((b == 0 && c == 0) || (b == 88 && c == 99))))
        }
        IpAddr::V6(v) => {
            let [a, b, ..] = v.segments();
            (0x2000..=0x3fff).contains(&a)
                && a != 0x2002
                && !(a == 0x2001 && (b < 0x200 || b == 0xdb8))
                && (a & 0xfff0) != 0x3ff0
        }
    }
}

fn endpoint(raw: &str) -> Result<Url> {
    let url = Url::parse(raw)?;
    ensure!(
        url.scheme() == "https"
            && url.domain().is_some()
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "only public HTTPS feeds without credentials or query parameters"
    );
    Ok(url)
}
// Never follow links or redirects. Pin the DNS result before connecting, use no
// ambient proxy or API credentials, and bound decompressed content separately.
async fn fetch(raw: &str) -> Result<Vec<u8>> {
    let url = endpoint(raw)?;
    let host = url.domain().context("RSS domain")?;
    let addresses: Vec<_> = timeout(Duration::from_secs(4), lookup_host((host, 443)))
        .await??
        .collect();
    ensure!(
        !addresses.is_empty() && addresses.iter().all(|a| public(a.ip())),
        "nonpublic RSS address"
    );
    let client = reqwest::Client::builder()
        .no_proxy()
        .https_only(true)
        .resolve_to_addrs(host, &addresses)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("ForgeGlimpse/0.1 RSS")
        .timeout(Duration::from_secs(12))
        .build()?;
    for i in 0..3 {
        match client.get(url.clone()).send().await {
            Ok(mut r) if r.status().is_success() => {
                let mut body = vec![];
                while let Some(chunk) = r.chunk().await? {
                    ensure!(
                        body.len() + chunk.len() <= 2 * 1024 * 1024,
                        "oversized feed"
                    );
                    body.extend_from_slice(&chunk)
                }
                return Ok(body);
            }
            Ok(r) if !r.status().is_server_error() => bail!("RSS HTTP {}", r.status()),
            _ => {}
        }
        if i < 2 {
            sleep(Duration::from_millis(500 << i)).await
        }
    }
    bail!("RSS retries exhausted")
}
fn parse(body: &[u8], raw: &str, q: &Query) -> Result<Vec<RawProject>> {
    let feed = feed_rs::parser::parse(body)?;
    let mut entries = vec![];
    for entry in feed.entries {
        let title = entry
            .title
            .as_ref()
            .map(|t| t.content.as_str())
            .unwrap_or_default();
        let Some(mut p) = entry
            .links
            .iter()
            .find_map(|l| discussion("rss", &l.href, title, raw))
        else {
            continue;
        };
        if !matches_term(q, &p.name, title) {
            continue;
        }
        if let Some(t) = entry.published.or(entry.updated) {
            p.data["mentioned_at"] = json!(t)
        }
        entries.push(p);
        if entries.len() >= q.limit {
            break;
        }
    }
    Ok(entries)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn excludes_special_addresses() {
        for ip in [
            "127.0.0.1",
            "::1",
            "10.1.2.3",
            "169.254.169.254",
            "100.64.1.2",
            "::ffff:127.0.0.1",
            "fc00::1",
            "192.168.1.1",
            "64:ff9b::1",
        ] {
            assert!(!public(ip.parse().unwrap()))
        }
        for link in [
            "http://feeds.net/x",
            "https://user@example.org/feed",
            "https://example.org/?token=test",
            "https://127.0.0.1/",
        ] {
            assert!(endpoint(link).is_err())
        }
        assert!(public("1.1.1.1".parse().unwrap()))
    }
    #[test]
    fn direct_links_only() -> Result<()> {
        let feed=br#"<rss version="2.0"><channel><title>OSS</title><item><title>Rust</title><link>https://github.com/a/r</link></item><item><title>Rust</title><link>https://example.org/x</link></item></channel></rss>"#;
        let q = Query {
            term: "rust".into(),
            limit: 3,
            ..Default::default()
        };
        let entries = parse(feed, "https://example.org/oss.rss", &q)?;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "a/r");
        Ok(())
    }
}
