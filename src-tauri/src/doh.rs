//! DNS-over-HTTPS helpers.
//!
//! System DNS on many ISPs is poisoned or blocked. That made healthy
//! strategies look broken (especially YouTube) because HTTPS probes could not
//! resolve the target host. These helpers resolve names through Cloudflare or
//! Google DoH over fixed IPs, independent of the system resolver.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use serde::Deserialize;

const CLOUDFLARE_URL: &str = "https://cloudflare-dns.com/dns-query";
const GOOGLE_URL: &str = "https://dns.google/resolve";

#[derive(Deserialize)]
struct DnsResponse {
    #[serde(default, rename = "Answer")]
    answer: Vec<DnsAnswer>,
}

#[derive(Deserialize)]
struct DnsAnswer {
    #[serde(rename = "type")]
    kind: u32,
    data: String,
}

/// Extract the hostname from an absolute URL without pulling in a URL crate.
pub fn host_from_url(url: &str) -> Option<String> {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    if let Some(bracketed) = host.strip_prefix('[') {
        return bracketed
            .split(']')
            .next()
            .filter(|h| !h.is_empty())
            .map(|h| h.to_string());
    }
    let host = host.split(':').next()?;
    if host.is_empty() || host.chars().any(|c| c.is_whitespace()) {
        None
    } else {
        Some(host.to_string())
    }
}

fn literal_ip(host: &str) -> Option<IpAddr> {
    host.trim_matches(['[', ']']).parse().ok()
}

fn doh_client(doh_host: &str, doh_ip: &str) -> Option<reqwest::Client> {
    let addr = format!("{doh_ip}:443").parse::<SocketAddr>().ok()?;
    reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .connect_timeout(Duration::from_secs(3))
        .no_proxy()
        .user_agent("ZapretUI/1.0")
        .use_native_tls()
        .resolve(doh_host, addr)
        .build()
        .ok()
}

async fn query(host: &str, url: &str, doh_host: &str, doh_ip: &str) -> Option<Vec<IpAddr>> {
    let client = doh_client(doh_host, doh_ip)?;
    let response = client
        .get(url)
        .query(&[("name", host), ("type", "A")])
        .header("accept", "application/dns-json")
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    let parsed: DnsResponse = response.json().await.ok()?;
    let ips: Vec<IpAddr> = parsed
        .answer
        .iter()
        .filter(|answer| answer.kind == 1)
        .filter_map(|answer| answer.data.parse::<IpAddr>().ok())
        .filter(|ip| ip.is_ipv4())
        .collect();
    if ips.is_empty() {
        None
    } else {
        Some(ips)
    }
}

/// Resolve a hostname through DoH: Cloudflare 1.1.1.1, then Google 8.8.8.8.
pub async fn resolve(host: &str) -> Vec<IpAddr> {
    if let Some(ip) = literal_ip(host) {
        return vec![ip];
    }
    if let Some(ips) = query(host, CLOUDFLARE_URL, "cloudflare-dns.com", "1.1.1.1").await {
        return ips;
    }
    if let Some(ips) = query(host, GOOGLE_URL, "dns.google", "8.8.8.8").await {
        return ips;
    }
    Vec::new()
}

fn client_with_ip(
    host: &str,
    ip: IpAddr,
    timeout_secs: u64,
    connect_timeout_secs: u64,
    user_agent: &str,
) -> Option<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .connect_timeout(Duration::from_secs(connect_timeout_secs))
        .no_proxy()
        .user_agent(user_agent)
        .use_native_tls()
        .resolve(host, SocketAddr::new(ip, 443))
        .build()
        .ok()
}

/// Check that `https://<host>/` answers. Connections are spread over several
/// DoH-resolved addresses in parallel: single YouTube IPs are often flaky
/// (one times out while another answers), which used to show "YouTube: not
/// working" even though the site opened fine in a browser.
pub async fn probe_host(host: &str, timeout_secs: u64) -> bool {
    let url = format!("https://{host}/");
    let connect_timeout = timeout_secs.saturating_sub(2).max(2);
    let mut clients: Vec<reqwest::Client> = Vec::new();
    for ip in resolve(host).await.into_iter().take(4) {
        if let Some(client) =
            client_with_ip(host, ip, timeout_secs, connect_timeout, "curl/8.0")
        {
            clients.push(client);
        }
    }
    if clients.is_empty() {
        // DoH failed: fall back to the system resolver.
        if let Ok(client) = reqwest::Client::builder()
            .timeout(Duration::from_secs(timeout_secs))
            .connect_timeout(Duration::from_secs(connect_timeout))
            .no_proxy()
            .user_agent("curl/8.0")
            .use_native_tls()
            .build()
        {
            clients.push(client);
        }
    }
    if clients.is_empty() {
        return false;
    }
    let futures = clients.iter().map(|client| {
        let url = url.clone();
        async move { client.get(&url).send().await.is_ok() }
    });
    futures_util::future::join_all(futures)
        .await
        .into_iter()
        .any(|ok| ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_extraction_handles_common_urls() {
        assert_eq!(
            host_from_url("https://www.youtube.com/watch?v=1").as_deref(),
            Some("www.youtube.com")
        );
        assert_eq!(
            host_from_url("https://user@example.com:8443/path").as_deref(),
            Some("example.com")
        );
        assert_eq!(host_from_url("https://[::1]:443/").as_deref(), Some("::1"));
        assert_eq!(host_from_url("not a url"), None);
    }

    // Manual live check (requires network + a working strategy):
    // cargo test --manifest-path src-tauri/Cargo.toml live_probe -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn live_probe() {
        let ips = resolve("www.youtube.com").await;
        println!("www.youtube.com resolved via DoH to: {ips:?}");
        println!("discord probe: {}", probe_host("discord.com", 6).await);
        println!("youtube probe: {}", probe_host("www.youtube.com", 6).await);
    }

    // cargo test --manifest-path src-tauri/Cargo.toml live_github_manifest -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn live_github_manifest() {
        let url = "https://github.com/ReblazeMX/zapret-ui/releases/latest/download/latest.json";
        for (name, native) in [("rustls", false), ("native-tls", true)] {
            let mut builder = reqwest::Client::builder()
                .user_agent("tauri-plugin-updater/2.14.1")
                .timeout(Duration::from_secs(20));
            builder = if native {
                builder.use_native_tls()
            } else {
                builder.use_rustls_tls()
            };
            let client = builder.build().unwrap();
            match client
                .get(url)
                .header("accept", "application/json")
                .send()
                .await
            {
                Ok(response) => println!(
                    "{name}: status={} content_type={:?} location={:?}",
                    response.status(),
                    response.headers().get("content-type"),
                    response.headers().get("location")
                ),
                Err(error) => println!("{name}: ERROR {error:?}"),
            }
        }
    }
}
