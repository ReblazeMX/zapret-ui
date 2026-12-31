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
    timeout: Duration,
    connect_timeout: Duration,
    user_agent: &str,
) -> Option<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(timeout)
        .connect_timeout(connect_timeout)
        .no_proxy()
        .user_agent(user_agent)
        .use_native_tls()
        .resolve(host, SocketAddr::new(ip, 443))
        .build()
        .ok()
}

/// Check that `https://<host>/` answers. DoH usually returns several addresses
/// and on some ISPs roughly half of them time out while others answer in under
/// a second. We therefore walk through ALL DoH addresses sequentially with a
/// short connect timeout instead of firing parallel requests at the first few.
pub async fn probe_host(host: &str, timeout_secs: u64) -> bool {
    let url = format!("https://{host}/");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_secs.max(2));
    let ips = resolve(host).await;
    if ips.is_empty() {
        // DoH failed: fall back to the system resolver.
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return false;
        }
        let Ok(client) = reqwest::Client::builder()
            .timeout(remaining.min(Duration::from_secs(6)))
            .connect_timeout(remaining.min(Duration::from_secs(4)))
            .no_proxy()
            .user_agent("curl/8.0")
            .use_native_tls()
            .build()
        else {
            return false;
        };
        return client.get(&url).send().await.is_ok();
    }
    for ip in ips {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            break;
        }
        let remaining = deadline.saturating_duration_since(now);
        let timeout = remaining.min(Duration::from_secs(4));
        let connect_timeout = remaining.min(Duration::from_millis(1500));
        let Some(client) = client_with_ip(host, ip, timeout, connect_timeout, "curl/8.0") else {
            continue;
        };
        if client.get(&url).send().await.is_ok() {
            return true;
        }
    }
    false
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
