use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::Mutex;

use crate::config::AppConfig;
use crate::elevation::HelperSession;
use crate::error::{AppError, AppResult};

#[derive(Debug, Default)]
pub struct WatchdogState {
    pub failures: u32,
    pub paused: bool,
    pub healthy_since: Option<i64>,
}

pub struct AppState {
    pub config: Mutex<AppConfig>,
    pub busy: AtomicBool,
    pub session: Mutex<Option<HelperSession>>,
    pub watchdog: Mutex<WatchdogState>,
    pub lang: std::sync::Mutex<String>,
    pub close_to_tray: AtomicBool,
}

impl AppState {
    pub fn new(config: AppConfig) -> Self {
        let lang = std::sync::Mutex::new(config.lang.clone());
        let close_to_tray = AtomicBool::new(config.close_to_tray);
        Self {
            config: Mutex::new(config),
            busy: AtomicBool::new(false),
            session: Mutex::new(None),
            watchdog: Mutex::new(WatchdogState::default()),
            lang,
            close_to_tray,
        }
    }
}

pub struct BusyGuard<'a> {
    flag: &'a AtomicBool,
}

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::SeqCst);
    }
}

pub fn try_busy(flag: &AtomicBool) -> AppResult<BusyGuard<'_>> {
    if flag
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err(AppError::Busy);
    }
    Ok(BusyGuard { flag })
}
