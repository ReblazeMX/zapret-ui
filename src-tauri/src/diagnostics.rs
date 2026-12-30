use std::path::{Path, PathBuf};

use serde::Serialize;
use windows::core::PCWSTR;
use windows::Win32::System::Registry::{
    RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};

use crate::elevation::{HelperOp, OpCall};
use crate::error::{AppError, AppResult};
use crate::{paths, service};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagItem {
    pub id: String,
    pub severity: String,
    pub detail: String,
    pub fixable: bool,
    pub fix_id: Option<String>,
    pub destructive: bool,
}

fn item(id: &str, severity: &str, detail: impl Into<String>, fix_id: Option<&str>) -> DiagItem {
    DiagItem {
        id: id.to_string(),
        severity: severity.to_string(),
        detail: detail.into(),
        fixable: fix_id.is_some(),
        fix_id: fix_id.map(|s| s.to_string()),
        destructive: matches!(fix_id, Some(f) if f.starts_with("conflict:") || f == "windivertOrphan" || f == "stopPending"),
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn reg_sz_hkcu(subkey: &str, value: &str) -> Option<String> {
    let subkey = to_wide(subkey);
    let value = to_wide(value);
    let mut buf = [0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut len),
        )
    };
    if !status.is_ok() {
        return None;
    }
    let chars = (len as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..chars.min(buf.len())]))
}

fn reg_dword_hkcu(subkey: &str, value: &str) -> Option<u32> {
    let subkey = to_wide(subkey);
    let value = to_wide(value);
    let mut data = 0u32;
    let mut len = 4u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut _ as *mut _),
            Some(&mut len),
        )
    };
    if status.is_ok() {
        Some(data)
    } else {
        None
    }
}

/// Parse `netsh interface tcp show global` output, stable across locales.
/// netsh is localized (e.g. Russian CP866 when redirected), so do not rely on
/// the English word "timestamps": the RFC number is present in every locale
/// ("RFC 1323 Timestamps" / "Метки времени RFC 1323").
pub fn tcp_timestamps_enabled_in_output(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower
        .lines()
        .find(|line| line.contains("1323") || line.contains("timestamps"))
        .map(|line| line.contains("enabled"))
        .unwrap_or(false)
}

async fn tcp_timestamps_enabled() -> AppResult<bool> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        tokio::process::Command::new("netsh")
            .args(["interface", "tcp", "show", "global"])
            .creation_flags(CREATE_NO_WINDOW)
            .output(),
    )
    .await
    .map_err(|_| AppError::Op("netsh timed out".into()))??;
    Ok(tcp_timestamps_enabled_in_output(&String::from_utf8_lossy(
        &output.stdout,
    )))
}

async fn doh_configured() -> AppResult<bool> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        tokio::process::Command::new("reg")
            .args([
                "query",
                "HKLM\\SYSTEM\\CurrentControlSet\\Services\\Dnscache\\InterfaceSpecificParameters",
                "/s",
                "/v",
                "DohFlags",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output(),
    )
    .await
    .map_err(|_| AppError::Op("reg query timed out".into()))??;
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        if line.contains("DohFlags") && line.contains("REG_DWORD") {
            if let Some(hex) = line.split_whitespace().last() {
                let value = u32::from_str_radix(hex.trim_start_matches("0x"), 16).unwrap_or(0);
                if value > 0 {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

pub fn discord_cache_dirs() -> Vec<PathBuf> {
    let appdata = std::env::var("APPDATA").unwrap_or_default();
    let mut dirs = Vec::new();
    for variant in ["discord", "discordptb", "discordcanary", "discorddevelopment"] {
        let base = Path::new(&appdata).join(variant);
        if base.is_dir() {
            for cache in ["Cache", "Code Cache", "GPUCache"] {
                let dir = base.join(cache);
                if dir.is_dir() {
                    dirs.push(dir);
                }
            }
        }
    }
    dirs
}

pub async fn run_checks(zapret_dir: Option<&Path>) -> AppResult<Vec<DiagItem>> {
    let mut items = Vec::new();

    // Base Filtering Engine
    match service::service_state("BFE").as_deref() {
        Some("RUNNING") => items.push(item("bfe", "ok", "", None)),
        _ => items.push(item("bfe", "bad", "", Some("bfe"))),
    }

    // TCP timestamps
    match tcp_timestamps_enabled().await {
        Ok(true) => items.push(item("tcpTimestamps", "ok", "", None)),
        _ => items.push(item("tcpTimestamps", "warn", "", Some("tcpTimestamps"))),
    }

    // System proxy
    let internet_settings = "Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings";
    let proxy_enabled = reg_dword_hkcu(internet_settings, "ProxyEnable").unwrap_or(0);
    if proxy_enabled == 1 {
        let server = reg_sz_hkcu(internet_settings, "ProxyServer").unwrap_or_default();
        items.push(item("proxy", "warn", server, Some("proxy")));
    } else {
        items.push(item("proxy", "ok", "", None));
    }

    // Conflicting services
    let services = service::enumerate_services().await.unwrap_or_default();
    let mut found_conflicts: Vec<String> = Vec::new();
    for (name, state) in &services {
        let lower = name.to_lowercase();
        let conflict = lower.contains("killer")
            || (lower.contains("intel") && lower.contains("connectivity") && lower.contains("network"))
            || lower.contains("tracsrvwrapper")
            || lower.contains("epwd")
            || lower.contains("smartbyte")
            || lower == "goodbyedpi"
            || lower == "discordfix_zapret"
            || lower == "winws1"
            || lower == "winws2";
        if conflict {
            found_conflicts.push(name.clone());
            items.push(item(
                &format!("conflict:{name}"),
                "bad",
                state.clone(),
                Some(&format!("conflict:{name}")),
            ));
        }
    }
    if found_conflicts.is_empty() {
        items.push(item("conflicts", "ok", "", None));
    }

    // VPN services (warning only)
    let vpns: Vec<String> = services
        .iter()
        .filter(|(name, _)| {
            let lower = name.to_lowercase();
            lower.contains("vpn") || lower.contains("happservice")
        })
        .map(|(name, _)| name.clone())
        .collect();
    if vpns.is_empty() {
        items.push(item("vpn", "ok", "", None));
    } else {
        items.push(item("vpn", "warn", vpns.join(", "), None));
    }

    // Adguard process
    if service::find_process("AdguardSvc.exe").is_some() {
        items.push(item("adguard", "bad", "", None));
    } else {
        items.push(item("adguard", "ok", "", None));
    }

    // WinDivert orphan / STOP_PENDING
    let status = service::query_status()?;
    let windivert_active = matches!(
        status.windivert_state.as_deref(),
        Some("RUNNING") | Some("STOP_PENDING")
    );
    if !status.winws_running && windivert_active {
        items.push(item(
            "windivertOrphan",
            "warn",
            status.windivert_state.clone().unwrap_or_default(),
            Some("windivertOrphan"),
        ));
    } else if status.state == "STOP_PENDING"
        || status.windivert_state.as_deref() == Some("STOP_PENDING")
    {
        items.push(item("stopPending", "warn", "", Some("stopPending")));
    } else {
        items.push(item("windivertOrphan", "ok", "", None));
    }

    // Zapret folder checks
    if let Some(dir) = zapret_dir {
        if !dir.join("bin").join("WinDivert64.sys").is_file() {
            items.push(item("windivertSys", "bad", "", None));
        } else {
            items.push(item("windivertSys", "ok", "", None));
        }
        let warnings = paths::validate_zapret_path(dir);
        if warnings.is_empty() {
            items.push(item("path", "ok", "", None));
        } else {
            let codes: Vec<String> = warnings.iter().map(|w| w.code.clone()).collect();
            items.push(item("path", "warn", codes.join(","), None));
        }
    }

    // Secure DNS / DoH
    match doh_configured().await {
        Ok(true) => items.push(item("secureDns", "ok", "", None)),
        _ => items.push(item("secureDns", "warn", "", None)),
    }

    // Hosts file entries
    let hosts = paths::hosts_path();
    if let Ok(text) = tokio::fs::read_to_string(&hosts).await {
        let lower = text.to_lowercase();
        if lower.contains("youtube.com") || lower.contains("youtu.be") {
            items.push(item("hostsEntries", "warn", "", Some("hostsEntries")));
        } else {
            items.push(item("hostsEntries", "ok", "", None));
        }
    } else {
        items.push(item("hostsEntries", "ok", "", None));
    }

    // Discord cache
    let cache_dirs = discord_cache_dirs();
    if cache_dirs.is_empty() {
        items.push(item("discordCache", "ok", "", None));
    } else {
        items.push(item(
            "discordCache",
            "warn",
            cache_dirs.len().to_string(),
            Some("discordCache"),
        ));
    }

    Ok(items)
}

pub async fn build_fix(fix_id: &str, zapret_dir: Option<&Path>) -> AppResult<Vec<OpCall>> {
    let mut ops = Vec::new();
    if fix_id == "bfe" {
        ops.push(OpCall::new(HelperOp::ScStart { name: "BFE".into() }));
    } else if fix_id == "tcpTimestamps" {
        ops.push(OpCall::new(HelperOp::NetshTimestamps));
    } else if fix_id == "proxy" {
        ops.push(OpCall::new(HelperOp::RegWriteDword {
            key: "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings".into(),
            value: "ProxyEnable".into(),
            data: 0,
        }));
    } else if let Some(name) = fix_id.strip_prefix("conflict:") {
        ops.push(OpCall::optional(HelperOp::ScStop { name: name.into() }));
        ops.push(OpCall::new(HelperOp::ScDelete { name: name.into() }));
        ops.push(OpCall::optional(HelperOp::ScStop { name: "WinDivert".into() }));
        ops.push(OpCall::optional(HelperOp::ScDelete { name: "WinDivert".into() }));
        ops.push(OpCall::optional(HelperOp::ScStop { name: "WinDivert14".into() }));
        ops.push(OpCall::optional(HelperOp::ScDelete { name: "WinDivert14".into() }));
    } else if fix_id == "windivertOrphan" || fix_id == "stopPending" {
        ops.push(OpCall::optional(HelperOp::Taskkill {
            images: vec!["winws.exe".into(), "winws2.exe".into()],
        }));
        ops.push(OpCall::optional(HelperOp::ScStop { name: "WinDivert".into() }));
        ops.push(OpCall::optional(HelperOp::ScDelete { name: "WinDivert".into() }));
        ops.push(OpCall::optional(HelperOp::ScStop { name: "WinDivert14".into() }));
        ops.push(OpCall::optional(HelperOp::ScDelete { name: "WinDivert14".into() }));
    } else if fix_id == "hostsEntries" {
        let hosts = paths::hosts_path();
        let text = tokio::fs::read_to_string(&hosts).await?;
        let cleaned: Vec<&str> = text
            .lines()
            .filter(|line| {
                let lower = line.to_lowercase();
                !(lower.contains("youtube.com") || lower.contains("youtu.be"))
            })
            .collect();
        ops.push(OpCall::new(HelperOp::WriteFile {
            path: hosts.to_string_lossy().to_string(),
            content: cleaned.join("\r\n") + "\r\n",
        }));
    } else if fix_id == "discordCache" {
        ops.push(OpCall::optional(HelperOp::Taskkill {
            images: vec![
                "Discord.exe".into(),
                "DiscordPTB.exe".into(),
                "DiscordCanary.exe".into(),
                "DiscordDevelopment.exe".into(),
            ],
        }));
        for dir in discord_cache_dirs() {
            // Required: if a cache directory is still locked the user must
            // see an error instead of a silent "fixed" toast.
            ops.push(OpCall::new(HelperOp::DeleteDir {
                path: dir.to_string_lossy().to_string(),
            }));
        }
    } else {
        let _ = zapret_dir;
        return Err(AppError::Op(format!("unknown fix: {fix_id}")));
    }
    Ok(ops)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tcp_timestamps_in_english_and_russian_output() {
        assert!(tcp_timestamps_enabled_in_output(
            "RFC 1323 Timestamps                 : enabled \n"
        ));
        assert!(tcp_timestamps_enabled_in_output(
            "Метки времени RFC 1323                 : enabled \n"
        ));
        assert!(!tcp_timestamps_enabled_in_output(
            "RFC 1323 Timestamps                 : disabled \n"
        ));
        assert!(!tcp_timestamps_enabled_in_output("garbage"));
    }
}
