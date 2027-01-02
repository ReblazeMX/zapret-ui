//! Discord voice reachability check.
//!
//! The Discord website and the voice chat use completely different paths:
//! the site is HTTPS, while native Discord voice starts with a 74-byte
//! IP Discovery packet over UDP (ports 19294-19344 or 50000-50100).
//! Checking only `https://discord.com` therefore reports a healthy Discord
//! while the voice handshake may be blocked by DPI.
//!
//! Discord's voice servers answer IP Discovery requests carrying an arbitrary
//! SSRC, so reachability can be tested without joining a call or logging in.
//! The voice server addresses are taken from the client's own recent WebRTC
//! logs. If there are no fresh logs, the result is "unknown" instead of a
//! misleading green/red.

use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use native_tls::TlsConnector;
use tokio::net::UdpSocket;

const VOICE_UDP_PORTS: &[(u16, u16)] = &[(19294, 19344), (50000, 50100)];
/// Only endpoints mentioned by logs touched during the last two weeks are
/// considered fresh enough to assert that voice is broken.
const MAX_LOG_AGE: Duration = Duration::from_secs(14 * 24 * 60 * 60);
const MAX_ENDPOINTS: usize = 8;
const MAX_TLS_HOSTS: usize = 4;
const PROBE_ATTEMPTS: usize = 2;
const PROBE_TIMEOUT: Duration = Duration::from_millis(1200);
const PREFLIGHT_CACHE_TTL: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Default)]
pub struct VoiceCheck {
    /// `None` means there was not enough fresh data to check voice at all.
    pub available: Option<bool>,
    pub endpoints: usize,
    pub replies: usize,
    pub tls_hosts: usize,
    pub tls_ok: usize,
}

fn discovery_request(ssrc: u32) -> [u8; 74] {
    let mut packet = [0u8; 74];
    packet[0..2].copy_from_slice(&1u16.to_be_bytes());
    packet[2..4].copy_from_slice(&70u16.to_be_bytes());
    packet[4..8].copy_from_slice(&ssrc.to_be_bytes());
    packet
}

/// A valid Discord IP Discovery response starts with type `0x0002`. Some
/// voice servers also send unrelated RTP/RTCP packets; those must not count
/// as a successful voice handshake.
fn is_discovery_response(packet: &[u8]) -> bool {
    packet.len() >= 8 && packet[0] == 0x00 && packet[1] == 0x02
}

fn is_voice_port(port: u16) -> bool {
    VOICE_UDP_PORTS
        .iter()
        .any(|(start, end)| (*start..=*end).contains(&port))
}

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    if ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_unspecified()
        || ip.is_broadcast()
    {
        return false;
    }
    let octets = ip.octets();
    // Carrier-grade NAT (100.64.0.0/10) is not a public voice server either.
    !(octets[0] == 100 && (64..=127).contains(&octets[1]))
}

/// Extract public `IPv4:port` voice endpoints from arbitrary log text.
///
/// We intentionally avoid a regex dependency: log lines contain timestamps
/// such as `15:24:57.431` and ordinary `host:port` tokens, which simply fail
/// to parse as an IP address.
fn extract_endpoints(text: &str, seen: &mut HashSet<SocketAddr>, out: &mut Vec<SocketAddr>) {
    for token in text.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == ':')) {
        let Some((host, port)) = token.rsplit_once(':') else {
            continue;
        };
        let Ok(port) = port.parse::<u16>() else {
            continue;
        };
        if !is_voice_port(port) {
            continue;
        }
        let Ok(ip) = host.parse::<Ipv4Addr>() else {
            continue;
        };
        if !is_public_ipv4(ip) {
            continue;
        }
        let addr = SocketAddr::V4(SocketAddrV4::new(ip, port));
        if seen.insert(addr) {
            out.push(addr);
        }
    }
}

/// Extract `wss://<voice-host>.discord.media:<port>` endpoints from Discord
/// logs. The voice control WebSocket is protected by TLS; unlike UDP voice
/// media, its TLS handshake can be checked without joining a call.
fn extract_voice_hosts(
    text: &str,
    seen: &mut HashSet<String>,
    out: &mut Vec<(String, u16)>,
) {
    let mut rest = text;
    while let Some(start) = rest.find("wss://") {
        rest = &rest[start + 6..];
        let end = rest
            .find(|c: char| {
                c == '/'
                    || c == '?'
                    || c == '#'
                    || c.is_whitespace()
                    || c == '"'
                    || c == '\''
                    || c == ','
                    || c == ')'
            })
            .unwrap_or(rest.len());
        let authority = &rest[..end];
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => match port.parse::<u16>() {
                Ok(port) => (host, port),
                Err(_) => (authority, 443),
            },
            None => (authority, 443),
        };
        let host = host.to_ascii_lowercase();
        if host == "discord.media" || host.ends_with(".discord.media") {
            let key = format!("{host}:{port}");
            if seen.insert(key) {
                out.push((host, port));
            }
        }
        rest = &rest[end..];
    }
}

/// Smaller value = tried first. Discord's own networks are the most likely
/// to contain an active voice server; other addresses may be stale candidates.
fn endpoint_priority(addr: SocketAddr) -> u8 {
    let octets = match addr.ip() {
        std::net::IpAddr::V4(ip) => ip.octets(),
        _ => return 3,
    };
    match (octets[0], octets[1]) {
        (104, 29) | (66, 22) | (162, 159) | (35, 217) => 0,
        _ => 1,
    }
}

fn voice_log_dir_from_env() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let Some(appdata) = std::env::var_os("APPDATA") else {
        return dirs;
    };
    let base = PathBuf::from(appdata);
    for name in [
        "discord",
        "discordptb",
        "discordcanary",
        "Vesktop",
        "vencord",
    ] {
        dirs.push(base.join(name).join("logs"));
    }
    dirs
}

fn recent_logs(dir: &Path, needle: &str, take: usize) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let now = SystemTime::now();
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .to_ascii_lowercase()
                .contains(needle)
        })
        .filter_map(|entry| {
            let modified = entry.metadata().ok()?.modified().ok()?;
            now.duration_since(modified)
                .ok()
                .filter(|age| *age <= MAX_LOG_AGE)
                .map(|_| (modified, entry.path()))
        })
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    files.into_iter().take(take).map(|(_, path)| path).collect()
}

#[derive(Default)]
struct VoiceCandidates {
    endpoints: Vec<SocketAddr>,
    hosts: Vec<(String, u16)>,
}

/// Read recent Discord WebRTC/renderer logs and return voice-server
/// candidates: UDP IP Discovery endpoints and TLS voice-control hostnames.
///
/// This is blocking file I/O and is therefore executed on a blocking task.
fn load_candidates() -> VoiceCandidates {
    let mut files = Vec::new();
    for dir in voice_log_dir_from_env() {
        files.extend(recent_logs(&dir, "webrtc", 4));
        // The renderer log contains the voice control URL and, around a
        // call, the selected media server. One current file is enough and
        // avoids reading the large rotated renderer history.
        files.extend(recent_logs(&dir, "renderer_js", 1));
    }
    files.sort_by_key(|path| {
        std::fs::metadata(path)
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH)
    });
    files.reverse();

    let mut seen = HashSet::new();
    let mut endpoints = Vec::new();
    let mut seen_hosts = HashSet::new();
    let mut hosts = Vec::new();
    for file in files.into_iter().take(5) {
        // WebRTC logs may contain non-UTF-8 bytes in diagnostic dumps;
        // read_to_string would reject the whole file, so decode lossily.
        let Ok(bytes) = std::fs::read(&file) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        extract_endpoints(&text, &mut seen, &mut endpoints);
        extract_voice_hosts(&text, &mut seen_hosts, &mut hosts);
    }
    endpoints.sort_by_key(|addr| endpoint_priority(*addr));
    endpoints.truncate(MAX_ENDPOINTS);
    // Prefer the most recently discovered voice-control hosts. The renderer
    // log is appended chronologically, so later entries win.
    if hosts.len() > MAX_TLS_HOSTS {
        hosts = hosts.split_off(hosts.len() - MAX_TLS_HOSTS);
    }
    VoiceCandidates { endpoints, hosts }
}

async fn probe_endpoint(addr: SocketAddr) -> bool {
    for _ in 0..PROBE_ATTEMPTS {
        let Ok(socket) = UdpSocket::bind("0.0.0.0:0").await else {
            return false;
        };
        if socket.connect(addr).await.is_err() {
            continue;
        }
        let packet = discovery_request(rand::random());
        if socket.send(&packet).await.is_err() {
            continue;
        }
        let deadline = tokio::time::Instant::now() + PROBE_TIMEOUT;
        let mut buffer = [0u8; 2048];
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            match tokio::time::timeout(remaining, socket.recv(&mut buffer)).await {
                Ok(Ok(n)) if is_discovery_response(&buffer[..n]) => return true,
                // Ignore unrelated packets from the same server and keep
                // waiting for the actual IP Discovery response.
                Ok(Ok(_)) => continue,
                _ => break,
            }
        }
    }
    false
}

fn tls_probe_blocking(host: String, port: u16, ips: Vec<IpAddr>) -> bool {
    let Ok(connector) = TlsConnector::builder().build() else {
        return false;
    };
    let mut addresses: Vec<SocketAddr> = ips
        .into_iter()
        .map(|ip| SocketAddr::new(ip, port))
        .collect();
    if addresses.is_empty() {
        if let Ok(resolved) = (host.as_str(), port).to_socket_addrs() {
            addresses.extend(resolved);
        }
    }
    for address in addresses {
        let Ok(stream) = TcpStream::connect_timeout(&address, Duration::from_millis(1500)) else {
            continue;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
        if connector.clone().connect(&host, stream).is_ok() {
            return true;
        }
    }
    false
}

async fn probe_tls_host(host: String, port: u16) -> bool {
    let ips = crate::doh::resolve(&host).await;
    tokio::task::spawn_blocking(move || tls_probe_blocking(host, port, ips))
        .await
        .unwrap_or(false)
}

static PREFLIGHT_CACHE: OnceLock<tokio::sync::Mutex<Option<(tokio::time::Instant, VoiceCheck)>>> =
    OnceLock::new();

/// Check the native Discord voice handshake through the real voice servers
/// recently used by the installed Discord client.
pub async fn check_discord_voice() -> VoiceCheck {
    // TLS probing is cached briefly so the 4-second UI poll does not create
    // a new HTTPS/TCP connection to Discord every time.
    let cache = PREFLIGHT_CACHE.get_or_init(|| tokio::sync::Mutex::new(None));
    let mut guard = cache.lock().await;
    if let Some((at, value)) = guard.as_ref() {
        if at.elapsed() < PREFLIGHT_CACHE_TTL {
            return value.clone();
        }
    }
    let candidates = tokio::task::spawn_blocking(load_candidates)
        .await
        .unwrap_or_default();
    let results = futures_util::future::join_all(
        candidates
            .endpoints
            .iter()
            .copied()
            .map(probe_endpoint),
    )
    .await;
    let replies = results.into_iter().filter(|ok| *ok).count();
    let tls_results = futures_util::future::join_all(
        candidates
            .hosts
            .iter()
            .cloned()
            .map(|(host, port)| probe_tls_host(host, port)),
    )
    .await;
    let tls_ok = tls_results.into_iter().filter(|ok| *ok).count();
    let udp_status = if candidates.endpoints.is_empty() {
        None
    } else {
        Some(replies > 0)
    };
    let tls_status = if candidates.hosts.is_empty() {
        None
    } else {
        Some(tls_ok > 0)
    };
    let available = match (udp_status, tls_status) {
        (Some(udp), Some(tls)) => Some(udp && tls),
        (Some(udp), None) => Some(udp),
        (None, Some(tls)) => Some(tls),
        (None, None) => None,
    };
    let value = VoiceCheck {
        available,
        endpoints: candidates.endpoints.len(),
        replies,
        tls_hosts: candidates.hosts.len(),
        tls_ok,
    };
    *guard = Some((tokio::time::Instant::now(), value.clone()));
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_request_layout_matches_protocol() {
        let packet = discovery_request(0x1234_5678);
        assert_eq!(packet.len(), 74);
        assert_eq!(&packet[0..4], &[0x00, 0x01, 0x00, 0x46]);
        assert_eq!(&packet[4..8], &[0x12, 0x34, 0x56, 0x78]);
        assert!(packet[8..].iter().all(|byte| *byte == 0));
    }

    #[test]
    fn only_type_two_packets_are_discovery_responses() {
        let mut response = [0u8; 74];
        response[1] = 0x02;
        assert!(is_discovery_response(&response));
        let mut rtp = [0u8; 1200];
        rtp[0] = 0xc3;
        assert!(!is_discovery_response(&rtp));
        assert!(!is_discovery_response(&[0x00, 0x02]));
        assert!(!is_discovery_response(&[0x00, 0x01, 0, 70, 0, 0, 0, 0]));
    }

    #[test]
    fn extracts_public_voice_endpoints_only() {
        let text = "\
            [2026-12-31 15:24:57.431] Sending latency test ping to IP 104.29.136.218:19318\n\
            [2026-12-31 15:24:57.431] candidate 35.217.9.21:50007 and 192.168.1.5:19300\n\
            local 127.0.0.1:50010, self 100.64.1.1:19310, tcp 104.29.136.218:443\n\
            duplicate 104.29.136.218:19318, timestamp 15:24:57.431\n";
        let mut seen = HashSet::new();
        let mut endpoints = Vec::new();
        extract_endpoints(text, &mut seen, &mut endpoints);
        assert_eq!(
            endpoints,
            vec![
                "104.29.136.218:19318".parse::<SocketAddr>().unwrap(),
                "35.217.9.21:50007".parse::<SocketAddr>().unwrap(),
            ]
        );
    }

    #[test]
    fn prioritizes_discord_networks() {
        let low: SocketAddr = "80.234.89.10:50007".parse().unwrap();
        let high: SocketAddr = "104.29.136.218:19318".parse().unwrap();
        assert!(endpoint_priority(high) < endpoint_priority(low));
    }

    #[test]
    fn extracts_voice_control_tls_hosts() {
        let text = "\
            wss://finland14008.discord.media:443/ and wss://gateway.discord.gg/?v=9\n\
            [CONNECT] wss://finland14144.discord.media:443/\n";
        let mut seen = HashSet::new();
        let mut hosts = Vec::new();
        extract_voice_hosts(text, &mut seen, &mut hosts);
        assert_eq!(
            hosts,
            vec![
                ("finland14008.discord.media".to_string(), 443),
                ("finland14144.discord.media".to_string(), 443),
            ]
        );
    }

    #[tokio::test]
    #[ignore = "requires Discord logs and network access"]
    async fn live_discord_voice_probe() {
        println!("log dirs: {:?}", voice_log_dir_from_env());
        for dir in voice_log_dir_from_env() {
            println!(
                "recent logs in {dir:?}: {:?}",
                recent_logs(&dir, "webrtc", 4)
            );
        }
        let result = check_discord_voice().await;
        println!(
            "discord voice: {:?} (endpoints={}, replies={}, tls_hosts={}, tls_ok={})",
            result.available,
            result.endpoints,
            result.replies,
            result.tls_hosts,
            result.tls_ok
        );
        assert_eq!(
            result.endpoints > 0 || result.tls_hosts > 0,
            result.available.is_some()
        );
    }
}
