use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};

use crate::elevation::{self, HelperOp, OpCall, TestEntry, TestTarget};
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::{engine_settings, logging, paths, service, strategies};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetResult {
    pub name: String,
    pub kind: String,
    pub ok: bool,
    pub detail: String,
    pub ms: u128,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StrategyTestResult {
    pub name: String,
    pub passed: bool,
    pub started: bool,
    #[serde(default)]
    pub dns_blocked: bool,
    pub url_ok: u32,
    pub url_total: u32,
    pub targets: Vec<TargetResult>,
    pub tested_at: i64,
    pub signature: String,
    pub source: String,
    pub error: Option<String>,
}

pub type TestCache = HashMap<String, StrategyTestResult>;

/// Single source of truth for "this strategy works".
///
/// A strategy passes when at least half of the HTTPS targets answered.
/// Endpoints differ a lot (DPI resets, DNS poisoning, QUIC-only sites), so
/// demanding 100% — or requiring both Discord and YouTube simultaneously —
/// produces false "unavailable" verdicts and breaks auto selection.
pub fn is_working_native(url_ok: u32, url_total: u32) -> bool {
    url_total > 0 && url_ok > 0 && url_ok.saturating_mul(2) >= url_total
}

const DEFAULT_TARGETS: &[(&str, &str)] = &[
    ("DiscordMain", "https://discord.com"),
    ("DiscordGateway", "https://gateway.discord.gg"),
    ("DiscordCDN", "https://cdn.discordapp.com"),
    ("DiscordUpdates", "https://updates.discord.com"),
    ("YouTubeWeb", "https://www.youtube.com"),
    ("YouTubeShort", "https://youtu.be"),
    ("YouTubeImage", "https://i.ytimg.com"),
    ("YouTubeVideoRedirect", "https://redirector.googlevideo.com"),
    ("GoogleMain", "https://www.google.com"),
    ("GoogleGstatic", "https://www.gstatic.com"),
    ("CloudflareWeb", "https://www.cloudflare.com"),
    ("CloudflareCDN", "https://cdnjs.cloudflare.com"),
];

pub fn parse_targets(dir: &Path) -> Vec<TestTarget> {
    let path = dir.join("utils").join("targets.txt");
    let mut targets = Vec::new();
    if let Ok(text) = std::fs::read_to_string(&path) {
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((key, value)) = line.split_once('=') {
                let key = key.trim().to_string();
                let value = value.trim().trim_matches('"').to_string();
                if key.is_empty() || value.is_empty() {
                    continue;
                }
                if let Some(ip) = value.strip_prefix("PING:") {
                    targets.push(TestTarget {
                        name: key,
                        url: None,
                        ping: Some(ip.trim().to_string()),
                        ips: Vec::new(),
                    });
                } else {
                    targets.push(TestTarget {
                        name: key,
                        url: Some(value),
                        ping: None,
                        ips: Vec::new(),
                    });
                }
            }
        }
    }
    if targets.is_empty() {
        for (name, url) in DEFAULT_TARGETS {
            targets.push(TestTarget {
                name: name.to_string(),
                url: Some(url.to_string()),
                ping: None,
                ips: Vec::new(),
            });
        }
    }
    targets
}

pub fn strategy_signature(dir: &Path, file: &str) -> String {
    let mut hasher = Sha256::new();
    if let Ok(meta) = std::fs::metadata(dir.join(file)) {
        hasher.update(meta.len().to_le_bytes());
        if let Ok(modified) = meta.modified() {
            if let Ok(duration) = modified.duration_since(std::time::UNIX_EPOCH) {
                hasher.update(duration.as_secs().to_le_bytes());
            }
        }
    }
    if let Ok(settings) = engine_settings::read_engine_settings(dir) {
        hasher.update(serde_json::to_vec(&settings).unwrap_or_default());
    }
    format!("{:x}", hasher.finalize())
}

pub fn load_cache() -> TestCache {
    let Ok(path) = paths::test_cache_path() else {
        return TestCache::new();
    };
    let mut cache: TestCache = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    // Re-evaluate results cached by older builds that used the strict
    // "all core targets must pass" rule. The stored counters are real
    // measurements, so the verdict can be corrected without re-testing.
    let mut migrated = false;
    for result in cache.values_mut() {
        if result.source == "native" {
            let passed = is_working_native(result.url_ok, result.url_total);
            if result.passed != passed {
                result.passed = passed;
                migrated = true;
            }
        }
    }
    if migrated {
        save_cache(&cache);
    }
    cache
}

pub fn save_cache(cache: &TestCache) {
    if let Ok(path) = paths::test_cache_path() {
        if let Ok(text) = serde_json::to_string_pretty(cache) {
            let _ = std::fs::write(path, text);
        }
    }
}

pub fn cached_result<'a>(
    cache: &'a TestCache,
    dir: &Path,
    file: &str,
) -> Option<&'a StrategyTestResult> {
    let result = cache.get(file)?;
    if result.signature == strategy_signature(dir, file) {
        Some(result)
    } else {
        None
    }
}

fn results_from_value(
    value: &serde_json::Value,
    dir: &Path,
    source: &str,
) -> Vec<StrategyTestResult> {
    let mut results = Vec::new();
    let Some(array) = value.get("results").and_then(|v| v.as_array()) else {
        return results;
    };
    for entry in array {
        let name = entry
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let targets: Vec<TargetResult> = entry
            .get("targets")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|t| TargetResult {
                        name: t.get("name").and_then(|v| v.as_str()).unwrap_or_default().into(),
                        kind: t.get("kind").and_then(|v| v.as_str()).unwrap_or("https").into(),
                        ok: t.get("ok").and_then(|v| v.as_bool()).unwrap_or(false),
                        detail: t.get("detail").and_then(|v| v.as_str()).unwrap_or_default().into(),
                        ms: t.get("ms").and_then(|v| v.as_u64()).unwrap_or(0) as u128,
                    })
                    .collect()
            })
            .unwrap_or_default();
        results.push(StrategyTestResult {
            signature: strategy_signature(dir, &name),
            name,
            passed: entry.get("passed").and_then(|v| v.as_bool()).unwrap_or(false),
            started: entry.get("started").and_then(|v| v.as_bool()).unwrap_or(false),
            dns_blocked: entry.get("dnsBlocked").and_then(|v| v.as_bool()).unwrap_or(false),
            url_ok: entry.get("urlOk").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
            url_total: entry.get("urlTotal").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
            targets,
            tested_at: chrono::Utc::now().timestamp(),
            source: source.into(),
            error: entry
                .get("error")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
        });
    }
    results
}

/// Run native tests for the given strategies through one elevated helper
/// session, streaming progress events to the frontend.
pub async fn run_tests(
    app: &AppHandle,
    state: &AppState,
    dir: &Path,
    files: &[String],
    event: &str,
    per_strategy_secs: u64,
    stop_on_first_pass: bool,
) -> AppResult<Vec<StrategyTestResult>> {
    let vars = engine_settings::engine_vars(dir)?;
    let mut entries = Vec::new();
    for file in files {
        match strategies::parse_strategy(dir, file, &vars) {
            Ok(parsed) => entries.push(TestEntry {
                name: file.clone(),
                exe: parsed.exe,
                args: strategies::split_args(&parsed.args_raw),
                cwd: parsed.cwd,
            }),
            Err(e) => logging::warn(app, "tester", format!("skipping {file}: {e}")),
        }
    }
    if entries.is_empty() {
        return Err(AppError::Op("no parseable strategies".into()));
    }
    let mut targets = parse_targets(dir);
    // Resolve HTTPS target hosts through DoH: system DNS is often poisoned,
    // which used to mark YouTube (and other hosts) as unreachable even when
    // the strategy itself worked. Keep several addresses so the tester can
    // retry over another one when a single path is flaky.
    let resolved = futures_util::future::join_all(targets.iter().map(|target| async {
        match target
            .url
            .as_deref()
            .and_then(crate::doh::host_from_url)
        {
            Some(host) => crate::doh::resolve(&host)
                .await
                .into_iter()
                .take(3)
                .map(|ip| ip.to_string())
                .collect::<Vec<_>>(),
            None => Vec::new(),
        }
    }))
    .await;
    for (target, ips) in targets.iter_mut().zip(resolved) {
        if target.ips.is_empty() {
            target.ips = ips;
        }
    }
    let progress_path = paths::app_dir()?.join(format!(
        "progress-{}.jsonl",
        rand::random::<u32>()
    ));
    let _ = std::fs::remove_file(&progress_path);

    let op = OpCall::new(HelperOp::TestStrategies {
        entries,
        targets,
        per_strategy_secs,
        stop_on_first_pass,
    });
    let session = elevation::launch_helper(app, vec![op], Some(progress_path.clone())).await?;
    *state.session.lock().await = Some(session.clone());

    let timeout = per_strategy_secs * files.len() as u64 + 240;
    let deadline = Instant::now() + Duration::from_secs(timeout);
    let mut offset = 0usize;
    let mut cancelled = false;

    loop {
        if let Ok(text) = tokio::fs::read_to_string(&progress_path).await {
            if text.len() > offset {
                for line in text[offset..].lines() {
                    if let Ok(value) = serde_json::from_str::<serde_json::Value>(line) {
                        let _ = app.emit(event, value);
                    }
                }
                offset = text.len();
            }
        }
        if session.response_path.exists() {
            break;
        }
        if session.cancel_path.exists() {
            cancelled = true;
            break;
        }
        if Instant::now() >= deadline {
            session.cancel();
            *state.session.lock().await = None;
            let _ = std::fs::remove_file(&progress_path);
            return Err(AppError::HelperTimeout(timeout));
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }

    *state.session.lock().await = None;
    let _ = std::fs::remove_file(&progress_path);

    if cancelled {
        // The helper notices the cancel flag between targets and exits soon;
        // clean up its session in the background.
        let app_bg = app.clone();
        let session_bg = session.clone();
        tauri::async_runtime::spawn(async move {
            let _ = elevation::wait_response(&app_bg, &session_bg, 120).await;
        });
        return Err(AppError::Cancelled);
    }

    let results = elevation::wait_response(app, &session, 30).await?;
    let value = results
        .first()
        .map(|r| r.value.clone())
        .unwrap_or(json!({}));
    let parsed = results_from_value(&value, dir, "native");

    let mut cache = load_cache();
    for result in &parsed {
        cache.insert(result.name.clone(), result.clone());
    }
    save_cache(&cache);

    Ok(parsed)
}

fn extract_number(text: &str, label: &str) -> u32 {
    text.split(label)
        .nth(1)
        .and_then(|rest| rest.split(',').next())
        .and_then(|value| value.trim().parse::<u32>().ok())
        .unwrap_or(0)
}

/// Fallback: run the original `utils\test zapret.ps1` elevated and parse its
/// analytics report.
pub async fn ps_tests(
    app: &AppHandle,
    state: &AppState,
    dir: &Path,
) -> AppResult<Vec<StrategyTestResult>> {
    let status = service::query_status()?;
    if status.installed {
        return Err(AppError::Op("psTestsRequireNoService".into()));
    }
    let op = OpCall::new(HelperOp::RunPsTests {
        root: dir.to_string_lossy().to_string(),
        timeout_secs: 900,
    });
    let session = elevation::launch_helper(app, vec![op], None).await?;
    *state.session.lock().await = Some(session.clone());
    let results = elevation::wait_response(app, &session, 960).await;
    *state.session.lock().await = None;
    let results = results?;
    let report = results
        .first()
        .and_then(|r| r.value.get("report"))
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    if report.is_empty() {
        return Err(AppError::Op(
            results
                .first()
                .and_then(|r| r.error.clone())
                .unwrap_or_else(|| "no test report produced".into()),
        ));
    }

    let mut parsed = Vec::new();
    let mut cache = load_cache();
    for line in report.lines() {
        if !line.contains("HTTP OK:") {
            continue;
        }
        let Some((config_name, stats)) = line.split_once(':') else {
            continue;
        };
        let name = config_name.trim().to_string();
        if !name.to_lowercase().ends_with(".bat") {
            continue;
        }
        let ok = extract_number(stats, "HTTP OK:");
        let err = extract_number(stats, "ERR:");
        let result = StrategyTestResult {
            signature: strategy_signature(dir, &name),
            name: name.clone(),
            passed: err == 0 && ok > 0,
            started: true,
            dns_blocked: false,
            url_ok: ok,
            url_total: ok + err,
            targets: Vec::new(),
            tested_at: chrono::Utc::now().timestamp(),
            source: "ps1".into(),
            error: None,
        };
        cache.insert(name, result.clone());
        parsed.push(result);
    }
    save_cache(&cache);
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pass_rule_accepts_majority_and_rejects_minority() {
        assert!(is_working_native(9, 12));
        assert!(is_working_native(6, 12));
        assert!(is_working_native(1, 1));
        assert!(is_working_native(1, 2));
        assert!(!is_working_native(5, 12));
        assert!(!is_working_native(3, 12));
        assert!(!is_working_native(0, 12));
        assert!(!is_working_native(0, 0));
    }
}
