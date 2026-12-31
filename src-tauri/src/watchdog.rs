use std::sync::Arc;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;

use crate::state::{try_busy, AppState};
use crate::{logging, service, service_ops, tray};

fn notify(app: &AppHandle, lang: &str, title_ru: &str, title_en: &str, body_ru: &str, body_en: &str) {
    let (title, body) = if lang == "ru" {
        (title_ru, body_ru)
    } else {
        (title_en, body_en)
    };
    let _ = app
        .notification()
        .builder()
        .title(title)
        .body(body)
        .show();
}

pub fn spawn(app: AppHandle, state: Arc<AppState>) {
    tauri::async_runtime::spawn(async move {
        loop {
            let interval = state.config.lock().await.watchdog.interval_secs.max(2);
            tokio::time::sleep(Duration::from_secs(interval)).await;
            // Read the config AFTER the sleep: a disconnect during the sleep
            // must be seen, otherwise the watchdog "recovers" a deliberate
            // disconnect using a stale intent flag.
            let (enabled, max_retries, auto_switch, lang, last_strategy, should_run) = {
                let config = state.config.lock().await;
                (
                    config.watchdog.enabled,
                    config.watchdog.max_retries.max(1),
                    config.watchdog.auto_switch,
                    config.lang.clone(),
                    config.last_strategy.clone(),
                    // Intent to be connected: cleared by manual disconnect.
                    config.connected_since.is_some(),
                )
            };
            if !enabled {
                continue;
            }
            if state.busy.load(std::sync::atomic::Ordering::SeqCst) {
                continue;
            }
            let paused = state.watchdog.lock().await.paused;
            if paused {
                continue;
            }
            if !should_run {
                continue;
            }
            let status = match service::query_status() {
                Ok(s) => s,
                Err(_) => continue,
            };
            let healthy = status.state == "RUNNING" && status.winws_running;
            let now = chrono::Utc::now().timestamp();
            if healthy {
                let mut wd = state.watchdog.lock().await;
                if wd.healthy_since.is_none() {
                    wd.healthy_since = Some(now);
                }
                // Reset the retry counter only after sustained health, so a
                // crash-looping service cannot trigger endless UAC prompts.
                if now - wd.healthy_since.unwrap_or(now) >= 30 {
                    wd.failures = 0;
                }
                continue;
            }

            let mut wd = state.watchdog.lock().await;
            wd.healthy_since = None;
            wd.failures += 1;
            let attempt = wd.failures;
            if attempt > max_retries {
                wd.paused = true;
                drop(wd);
                logging::error(&app, "watchdog", "gave up after max retries");
                notify(
                    &app,
                    &lang,
                    "Zapret UI: обход остановлен",
                    "Zapret UI: bypass stopped",
                    "Служба zapret не отвечает. Автоперезапуск исчерпал попытки — проверьте диагностику.",
                    "The zapret service is not responding. Auto-restart retries exhausted — check diagnostics.",
                );
                let _ = app.emit("watchdog-gave-up", serde_json::json!({}));
                continue;
            }
            drop(wd);

            let Ok(_guard) = try_busy(&state.busy) else {
                continue;
            };
            logging::warn(
                &app,
                "watchdog",
                format!("service not healthy, recovery attempt {attempt}/{max_retries}"),
            );
            notify(
                &app,
                &lang,
                "Zapret UI: перезапуск обхода",
                "Zapret UI: restarting bypass",
                "Служба zapret остановилась. Пробую восстановить…",
                "The zapret service stopped. Trying to recover…",
            );

            let dir = {
                let config = state.config.lock().await;
                config.zapret_dir.clone()
            };
            let recovered = if auto_switch {
                if let Some(dir) = dir {
                    crate::autoselect::auto_connect(&app, &state, std::path::Path::new(&dir))
                        .await
                        .is_ok()
                } else {
                    false
                }
            } else if let Some(strategy) = last_strategy.clone() {
                // Prefer a plain start when the service is still installed:
                // cheaper, and avoids delete/create races.
                let installed = service::query_status()
                    .map(|s| s.installed)
                    .unwrap_or(false);
                if installed {
                    let performance = crate::config::AppConfig::load();
                    let ops = vec![
                        crate::elevation::OpCall::optional(crate::elevation::HelperOp::Taskkill {
                            images: vec!["winws.exe".into(), "winws2.exe".into()],
                        }),
                        crate::elevation::OpCall::new(crate::elevation::HelperOp::ScStart {
                            name: service::SERVICE_NAME.into(),
                        }),
                        crate::elevation::OpCall::optional(
                            crate::elevation::HelperOp::OptimizeWinws {
                                priority: performance.perf_boost,
                                p_cores_only: performance.perf_p_cores,
                            },
                        ),
                    ];
                    crate::elevation::run_transaction(&app, ops, 90).await.is_ok()
                } else if let Some(dir) = dir {
                    service_ops::install(&app, std::path::Path::new(&dir), &strategy, "auto")
                        .await
                        .is_ok()
                } else {
                    false
                }
            } else {
                false
            };

            if recovered {
                logging::info(&app, "watchdog", "recovery installed; awaiting sustained health");
                notify(
                    &app,
                    &lang,
                    "Zapret UI: перезапуск обхода",
                    "Zapret UI: bypass restart",
                    "Служба zapret переустановлена. Проверяю стабильность…",
                    "The zapret service was reinstalled. Checking stability…",
                );
            }
            let _ = tray::refresh(&app);
            let _ = app.emit("status-changed", serde_json::json!({}));
        }
    });
}

pub async fn reset(app: &AppHandle) {
    if let Some(state) = app.try_state::<Arc<AppState>>() {
        let mut wd = state.watchdog.lock().await;
        wd.failures = 0;
        wd.paused = false;
        wd.healthy_since = None;
    }
}
