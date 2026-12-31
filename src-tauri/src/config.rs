use serde::{Deserialize, Serialize};

use crate::error::AppResult;
use crate::paths;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WatchdogConfig {
    pub enabled: bool,
    pub max_retries: u32,
    pub auto_switch: bool,
    pub interval_secs: u64,
}

impl Default for WatchdogConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_retries: 3,
            auto_switch: false,
            interval_secs: 5,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppConfig {
    pub zapret_dir: Option<String>,
    pub theme: String,
    pub lang: String,
    pub close_to_tray: bool,
    pub start_minimized: bool,
    pub autostart_gui: bool,
    pub service_auto_start: bool,
    pub remove_on_disconnect: bool,
    pub auto_update_check: bool,
    pub favorites: Vec<String>,
    pub last_strategy: Option<String>,
    pub connected_since: Option<i64>,
    pub ignored_update_version: Option<String>,
    pub perf_boost: bool,
    pub perf_priority: String,
    pub perf_eco_qos: bool,
    pub perf_p_cores: bool,
    pub perf_threads: bool,
    pub perf_io: bool,
    pub perf_skip_core0: bool,
    pub watchdog: WatchdogConfig,
    pub onboarding_done: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        let lang = std::env::var("LANG")
            .or_else(|_| std::env::var("LC_ALL"))
            .unwrap_or_default();
        let system_ru = lang.to_lowercase().starts_with("ru") || system_locale_is_ru();
        Self {
            zapret_dir: None,
            theme: "dark".into(),
            lang: if system_ru { "ru".into() } else { "en".into() },
            close_to_tray: true,
            start_minimized: false,
            autostart_gui: false,
            service_auto_start: true,
            remove_on_disconnect: false,
            auto_update_check: true,
            favorites: Vec::new(),
            last_strategy: None,
            connected_since: None,
            ignored_update_version: None,
            perf_boost: true,
            perf_priority: "high".into(),
            perf_eco_qos: true,
            perf_p_cores: false,
            perf_threads: false,
            perf_io: false,
            perf_skip_core0: false,
            watchdog: WatchdogConfig::default(),
            onboarding_done: false,
        }
    }
}

fn system_locale_is_ru() -> bool {
    get_user_default_locale_name()
        .map(|n| n.to_lowercase().starts_with("ru"))
        .unwrap_or(false)
}

#[cfg(windows)]
fn get_user_default_locale_name() -> Option<String> {
    use windows::Win32::Globalization::GetUserDefaultLocaleName;
    let mut buf = [0u16; 85];
    let len = unsafe { GetUserDefaultLocaleName(&mut buf) };
    if len > 0 {
        Some(String::from_utf16_lossy(&buf[..(len as usize - 1)]))
    } else {
        None
    }
}

#[cfg(not(windows))]
fn get_user_default_locale_name() -> Option<String> {
    None
}

impl AppConfig {
    pub fn load() -> AppConfig {
        let path = match paths::config_path() {
            Ok(p) => p,
            Err(_) => return AppConfig::default(),
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
            Err(_) => AppConfig::default(),
        }
    }

    pub fn save(&self) -> AppResult<()> {
        let path = paths::config_path()?;
        let text = serde_json::to_string_pretty(self)?;
        std::fs::write(path, text)?;
        Ok(())
    }
}
