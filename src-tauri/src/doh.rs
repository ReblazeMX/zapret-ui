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

pub async fn resolve_first(host: &str) -> Option<IpAddr> {
    resolve(host).await.into_iter().next()
}

/// Build an HTTP client whose connections to `hosts` use DoH-resolved IPs.
/// Hosts that fail DoH resolution fall back to the system resolver.
pub async fn client_for_hosts(
    hosts: &[&str],
    timeout_secs: u64,
    connect_timeout_secs: u64,
    user_agent: &str,
) -> reqwest::Client {
    let mut builder = reqwest::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .connect_timeout(Duration::from_secs(connect_timeout_secs))
        .no_proxy()
        .user_agent(user_agent);
    let resolved = futures_util::future::join_all(
        hosts
            .iter()
            .map(|host| async move { (*host, resolve_first(host).await) }),
    )
    .await;
    for (host, ip) in resolved {
        if let Some(ip) = ip {
            builder = builder.resolve(host, SocketAddr::new(ip, 443));
        }
    }
    builder.build().unwrap_or_else(|_| reqwest::Client::new())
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
}
