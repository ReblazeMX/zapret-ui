use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_autostart::ManagerExt;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextW, IsWindowVisible, SW_SHOWNORMAL,
};

use crate::config::AppConfig;
use crate::diagnostics::{self, DiagItem};
use crate::engine_settings::{self, ActiveFakes, EngineSettings, GameFilter};
use crate::error::{AppError, AppResult};
use crate::paths::{self, PathWarning};
use crate::service::{self, ServiceStatus};
use crate::state::{try_busy, AppState};
use crate::strategies::{self, Strategy};
use crate::tester::{self, StrategyTestResult};
use crate::updater::{self, HostsDiff, PackVersionInfo, UpdateOutcome};
use crate::{logging, service_ops, tray, watchdog};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FullStatus {
    pub service: ServiceStatus,
    pub engine: Option<EngineSettings>,
    pub local_version: Option<String>,
    pub path_warnings: Vec<PathWarning>,
    pub zapret_dir: Option<String>,
    pub watchdog_paused: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StrategyView {
    pub file: String,
    pub name: String,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub test: Option<StrategyTestResult>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderCheck {
    pub valid: bool,
    pub warnings: Vec<PathWarning>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListFile {
    pub name: String,
    pub size: u64,
    pub modified: Option<i64>,
}

pub fn current_lang(app: &AppHandle) -> String {
    app.try_state::<Arc<AppState>>()
        .map(|s| s.lang.lock().unwrap().clone())
        .unwrap_or_else(|| "ru".into())
}

fn state_of(app: &AppHandle) -> Arc<AppState> {
    app.state::<Arc<AppState>>().inner().clone()
}

pub async fn build_status(app: &AppHandle) -> AppResult<FullStatus> {
    let state = state_of(app);
    let config = state.config.lock().await.clone();
    let mut service_status = service::query_status()?;

    if service_status.winws_running {
        if config.connected_since.is_none() {
            let since = service_status
                .uptime_since
                .unwrap_or_else(|| chrono::Utc::now().timestamp());
            state.config.lock().await.connected_since = Some(since);
            let _ = state.config.lock().await.save();
        }
    } else if service_status.state == "STOPPED" || service_status.state == "NOT_INSTALLED" {
        let mut cfg = state.config.lock().await;
        if cfg.connected_since.is_some() && !state.busy.load(std::sync::atomic::Ordering::SeqCst) {
            cfg.connected_since = None;
            let _ = cfg.save();
        }
    }
    if service_status.uptime_since.is_none() {
        service_status.uptime_since = state.config.lock().await.connected_since;
    }

    let dir = config.zapret_dir.clone();
    let mut engine = None;
    let mut local_version = None;
    let mut warnings = Vec::new();
    if let Some(raw) = &dir {
        let path = Path::new(raw);
        if paths::is_valid_zapret_dir(path) {
            engine = engine_settings::read_engine_settings(path).ok();
            local_version = engine_settings::local_version(path);
            warnings = paths::validate_zapret_path(path);
        }
    }

    let watchdog_paused = state.watchdog.lock().await.paused;
    Ok(FullStatus {
        service: service_status,
        engine,
        local_version,
        path_warnings: warnings,
        zapret_dir: dir,
        watchdog_paused,
    })
}

pub async fn emit_status(app: &AppHandle) -> AppResult<FullStatus> {
    let status = build_status(app).await?;
    let _ = app.emit("status", status.clone());
    let _ = tray::refresh(app);
    Ok(status)
}

fn progress(app: &AppHandle, step: &str, detail: &str) {
    let _ = app.emit(
        "connect-progress",
        json!({ "step": step, "detail": detail }),
    );
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Availability {
    pub youtube: bool,
    /// Discord website/HTTPS only.
    pub discord: bool,
    /// Actual Discord voice media flow from the client's RTC stats. `status`
    /// is `None` when there is no active call to test, rather than false.
    pub discord_voice: crate::voice_media::VoiceMedia,
}

static AVAILABILITY_CACHE: std::sync::OnceLock<
    tokio::sync::Mutex<Option<(std::time::Instant, Availability)>>,
> = std::sync::OnceLock::new();

/// Voice status used by the home screen. With no active/last call media result
/// the automatic no-call preflight wins: TLS to the real voice-control server
/// plus UDP IP Discovery. Both checks come from the Discord client logs and do
/// not require joining a call.
async fn voice_status() -> crate::voice_media::VoiceMedia {
    let mut media = crate::voice_media::check_voice_media().await;
    if !crate::voice_media::needs_preflight(&media.reason) {
        return media;
    }
    let preflight = crate::voice::check_discord_voice().await;
    if let Some(ok) = preflight.available {
        media.status = Some(ok);
        media.reason = if ok { "preflight_ok" } else { "preflight_failed" }.into();
        media.audio_packets_sent = 0;
        media.audio_packets_failed = 0;
        media.bytes_sent = 0;
        media.bytes_received = 0;
        media.rtt_ms = None;
        media.sample_age_ms = None;
    }
    media
}

async fn compute_availability() -> Availability {
    // Coalesce concurrent probes (startup probe + UI request) and reuse the
    // result briefly, so we do not hammer the network with duplicate checks.
    let cache = AVAILABILITY_CACHE.get_or_init(|| tokio::sync::Mutex::new(None));
    let mut guard = cache.lock().await;
    if let Some((at, value)) = guard.as_ref() {
        if at.elapsed() < std::time::Duration::from_secs(3) {
            return value.clone();
        }
    }
    let (discord, youtube, voice) = tokio::join!(
        crate::doh::probe_host("discord.com", 6),
        crate::doh::probe_host("www.youtube.com", 10),
        voice_status(),
    );
    let value = Availability {
        youtube,
        discord,
        discord_voice: voice,
    };
    *guard = Some((std::time::Instant::now(), value.clone()));
    value
}

pub async fn probe_availability(app: &AppHandle) {
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    let availability = compute_availability().await;
    logging::info(
        app,
        "probe",
        format!(
            "discord_web={} discord_voice={:?} reason={} youtube={}",
            availability.discord,
            availability.discord_voice.status,
            availability.discord_voice.reason,
            availability.youtube
        ),
    );
    let _ = app.emit("availability", availability);
}

#[tauri::command]
pub async fn get_availability(app: AppHandle, force: Option<bool>) -> AppResult<Availability> {
    if force.unwrap_or(false) {
        let cache = AVAILABILITY_CACHE.get_or_init(|| tokio::sync::Mutex::new(None));
        *cache.lock().await = None;
    }
    let availability = compute_availability().await;
    logging::info(
        &app,
        "probe",
        format!(
            "discord_web={} discord_voice={:?} reason={} youtube={}",
            availability.discord,
            availability.discord_voice.status,
            availability.discord_voice.reason,
            availability.youtube
        ),
    );
    let _ = app.emit("availability", availability.clone());
    Ok(availability)
}

#[tauri::command]
pub async fn get_voice_media() -> AppResult<crate::voice_media::VoiceMedia> {
    Ok(voice_status().await)
}

#[tauri::command]
pub async fn start_traffic_monitor(app: AppHandle) -> AppResult<()> {
    let state = state_of(&app);
    let config = state.config.lock().await.clone();
    let dir = paths::require_zapret_dir(&config.zapret_dir)?;
    let dll = dir.join("bin").join("WinDivert.dll");
    if !dll.is_file() {
        return Err(AppError::Op("WinDivert.dll not found in zapret pack".into()));
    }
    let app_dir = paths::app_dir()?;
    let out = app_dir.join("traffic.json");
    let stop = app_dir.join("traffic.stop");
    let _ = std::fs::remove_file(&stop);
    let _ = std::fs::remove_file(&out);
    let ops = vec![crate::elevation::OpCall::new(
        crate::elevation::HelperOp::StartTrafficMonitor {
            dll_path: dll.to_string_lossy().to_string(),
            out_path: out.to_string_lossy().to_string(),
            stop_path: stop.to_string_lossy().to_string(),
        },
    )];
    crate::elevation::run_helper(&app, ops, 30, None).await?;
    logging::info(&app, "monitor", "traffic monitor started");
    Ok(())
}

#[tauri::command]
pub async fn stop_traffic_monitor(app: AppHandle) -> AppResult<()> {
    let stop = paths::app_dir()?.join("traffic.stop");
    let _ = std::fs::write(&stop, "stop");
    logging::info(&app, "monitor", "traffic monitor stop requested");
    Ok(())
}

#[tauri::command]
pub async fn get_traffic_stats() -> AppResult<Option<crate::monitor::TrafficSnapshot>> {
    let path = paths::app_dir()?.join("traffic.json");
    let Ok(text) = tokio::fs::read_to_string(&path).await else {
        return Ok(None);
    };
    let Ok(snapshot) = serde_json::from_str::<crate::monitor::TrafficSnapshot>(&text) else {
        return Ok(None);
    };
    let now = chrono::Utc::now().timestamp_millis();
    if now - snapshot.timestamp_ms > 5000 {
        return Ok(None);
    }
    Ok(Some(snapshot))
}

pub async fn do_connect(app: &AppHandle, strategy: Option<String>) -> AppResult<FullStatus> {
    let state = state_of(app);
    let _guard = try_busy(&state.busy)?;
    watchdog::reset(app).await;

    let dir = {
        let config = state.config.lock().await;
        paths::require_zapret_dir(&config.zapret_dir)?
    };

    let file = match strategy {
        Some(s) => s,
        None => {
            let config = state.config.lock().await;
            config
                .last_strategy
                .clone()
                .or_else(|| service::read_strategy_registry().map(|n| format!("{n}.bat")))
                .or_else(|| {
                    strategies::list_strategies(&dir)
                        .ok()
                        .and_then(|l| l.first().map(|s| s.file.clone()))
                })
                .ok_or_else(|| AppError::StrategyNotFound("no strategy available".into()))?
        }
    };
    if !dir.join(&file).is_file() {
        return Err(AppError::StrategyNotFound(file));
    }

    let start = if state.config.lock().await.service_auto_start {
        "auto"
    } else {
        "demand"
    };

    progress(app, "uac", "");
    logging::info(app, "connect", format!("strategy {file}"));
    progress(app, "install", &file);
    service_ops::install(app, &dir, &file, start).await?;
    progress(app, "start", "");

    // Give the service a moment to crash if it is going to (e.g. bad args),
    // so verification reports the real state instead of a transient RUNNING.
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    let status = service::query_status()?;
    if status.state != "RUNNING" || !status.winws_running {
        progress(app, "error", "service did not reach RUNNING state");
        return Err(AppError::Service(format!(
            "service state: {}, winws running: {}",
            status.state, status.winws_running
        )));
    }
    progress(app, "verify", "");

    {
        let mut config = state.config.lock().await;
        config.last_strategy = Some(file.clone());
        config.connected_since = Some(
            status
                .uptime_since
                .unwrap_or_else(|| chrono::Utc::now().timestamp()),
        );
        let _ = config.save();
    }
    progress(app, "done", &file);
    let status = emit_status(app).await?;
    probe_availability(app).await;
    Ok(status)
}

pub async fn do_disconnect(app: &AppHandle) -> AppResult<FullStatus> {
    let state = state_of(app);
    let _guard = try_busy(&state.busy)?;
    let remove = state.config.lock().await.remove_on_disconnect;
    service_ops::disconnect(app, remove).await?;
    {
        let mut config = state.config.lock().await;
        config.connected_since = None;
        let _ = config.save();
    }
    watchdog::reset(app).await;
    emit_status(app).await
}

#[tauri::command]
pub async fn get_config(app: AppHandle) -> AppResult<AppConfig> {
    Ok(state_of(&app).config.lock().await.clone())
}

#[tauri::command]
pub async fn set_config(app: AppHandle, config: AppConfig) -> AppResult<AppConfig> {
    let state = state_of(&app);
    let old = state.config.lock().await.clone();
    let mut config = config;
    if config.lang != "ru" && config.lang != "en" {
        config.lang = "ru".into();
    }
    if config.theme != "dark" && config.theme != "light" {
        config.theme = "dark".into();
    }
    if !matches!(
        config.perf_priority.as_str(),
        "normal" | "aboveNormal" | "high"
    ) {
        config.perf_priority = "high".into();
    }
    config.save()?;
    *state.lang.lock().unwrap() = config.lang.clone();
    state
        .close_to_tray
        .store(config.close_to_tray, std::sync::atomic::Ordering::SeqCst);

    if config.autostart_gui != old.autostart_gui {
        let manager = app.autolaunch();
        let result = if config.autostart_gui {
            manager.enable()
        } else {
            manager.disable()
        };
        if let Err(e) = result {
            logging::warn(&app, "config", format!("autostart change failed: {e}"));
        }
    }
    if config.perf_boost != old.perf_boost
        || config.perf_priority != old.perf_priority
        || config.perf_eco_qos != old.perf_eco_qos
        || config.perf_p_cores != old.perf_p_cores
        || config.perf_threads != old.perf_threads
        || config.perf_io != old.perf_io
        || config.perf_skip_core0 != old.perf_skip_core0
    {
        let running = service::query_status()
            .map(|s| s.state == "RUNNING" && s.winws_running)
            .unwrap_or(false);
        if running {
            let ops = vec![crate::elevation::OpCall::optional(
                crate::elevation::HelperOp::OptimizeWinws {
                    options: crate::perf::PerfOptions::from_config(&config),
                },
            )];
            if let Err(e) = crate::elevation::run_helper(&app, ops, 60, None).await {
                logging::warn(&app, "perf", format!("applying performance settings failed: {e}"));
            }
        }
    }
    *state.config.lock().await = config.clone();
    let _ = tray::refresh(&app);
    Ok(config)
}

#[tauri::command]
pub async fn get_status(app: AppHandle) -> AppResult<FullStatus> {
    emit_status(&app).await
}

#[tauri::command]
pub async fn validate_zapret_folder(path: String) -> AppResult<FolderCheck> {
    let p = PathBuf::from(&path);
    Ok(FolderCheck {
        valid: paths::is_valid_zapret_dir(&p),
        warnings: paths::validate_zapret_path(&p),
    })
}

#[tauri::command]
pub async fn set_zapret_dir(app: AppHandle, path: String) -> AppResult<FullStatus> {
    let p = PathBuf::from(&path);
    if !paths::is_valid_zapret_dir(&p) {
        return Err(AppError::BadZapretDir(path));
    }
    let state = state_of(&app);
    let _ = engine_settings::ensure_user_lists(&p);
    let _ = strategies::ensure_ui_strategies(&p);
    state.config.lock().await.zapret_dir = Some(p.to_string_lossy().to_string());
    state.config.lock().await.save()?;
    logging::info(&app, "config", format!("zapret dir set to {}", p.display()));
    emit_status(&app).await
}

#[tauri::command]
pub async fn download_pack(app: AppHandle) -> AppResult<FullStatus> {
    let state = state_of(&app);
    let _guard = try_busy(&state.busy)?;
    let dest = paths::default_zapret_dir();
    updater::download_pack(&app, &dest).await?;
    state.config.lock().await.zapret_dir = Some(dest.to_string_lossy().to_string());
    state.config.lock().await.save()?;
    emit_status(&app).await
}

#[tauri::command]
pub async fn list_strategies(app: AppHandle) -> AppResult<Vec<StrategyView>> {
    let state = state_of(&app);
    let config = state.config.lock().await.clone();
    let dir = paths::require_zapret_dir(&config.zapret_dir)?;
    let list = strategies::list_strategies(&dir)?;
    let cache = tester::load_cache();
    Ok(list
        .into_iter()
        .map(|s: Strategy| {
            let test = tester::cached_result(&cache, &dir, &s.file).cloned();
            StrategyView {
                favorite: config.favorites.contains(&s.file),
                file: s.file,
                name: s.name,
                tags: s.tags,
                test,
            }
        })
        .collect())
}

#[tauri::command]
pub async fn connect(app: AppHandle, strategy: Option<String>) -> AppResult<FullStatus> {
    do_connect(&app, strategy).await
}

#[tauri::command]
pub async fn disconnect(app: AppHandle) -> AppResult<FullStatus> {
    do_disconnect(&app).await
}

#[tauri::command]
pub async fn remove_services(app: AppHandle) -> AppResult<FullStatus> {
    let state = state_of(&app);
    let _guard = try_busy(&state.busy)?;
    service_ops::remove_all(&app).await?;
    {
        let mut config = state.config.lock().await;
        config.connected_since = None;
        config.last_strategy = None;
        let _ = config.save();
    }
    watchdog::reset(&app).await;
    emit_status(&app).await
}

#[tauri::command]
pub async fn auto_connect(app: AppHandle) -> AppResult<FullStatus> {
    let state = state_of(&app);
    let _guard = try_busy(&state.busy)?;
    watchdog::reset(&app).await;
    let dir = {
        let config = state.config.lock().await;
        paths::require_zapret_dir(&config.zapret_dir)?
    };
    let winner = crate::autoselect::auto_connect(&app, &state, &dir).await?;
    logging::info(&app, "auto", format!("selected strategy {winner}"));
    let status = emit_status(&app).await?;
    probe_availability(&app).await;
    Ok(status)
}

#[tauri::command]
pub async fn test_strategy(app: AppHandle, file: String) -> AppResult<StrategyTestResult> {
    let state = state_of(&app);
    let _guard = try_busy(&state.busy)?;
    let dir = {
        let config = state.config.lock().await;
        paths::require_zapret_dir(&config.zapret_dir)?
    };
    let previous = service_ops::stop_for_test(&app).await?;
    let results =
        tester::run_tests(&app, &state, &dir, &[file.clone()], "test-progress", 90, false).await;
    if let Some(prev) = previous {
        let start = if state.config.lock().await.service_auto_start {
            "auto"
        } else {
            "demand"
        };
        let _ = service_ops::install(&app, &dir, &format!("{prev}.bat"), start).await;
    }
    let mut results = results?;
    let result = results
        .drain(..)
        .next()
        .ok_or_else(|| AppError::Op("no test result".into()))?;
    let _ = emit_status(&app).await;
    let probe_app = app.clone();
    tauri::async_runtime::spawn(async move {
        probe_availability(&probe_app).await;
    });
    Ok(result)
}

#[tauri::command]
pub async fn run_ps_tests(app: AppHandle) -> AppResult<Vec<StrategyTestResult>> {
    let state = state_of(&app);
    let _guard = try_busy(&state.busy)?;
    let dir = {
        let config = state.config.lock().await;
        paths::require_zapret_dir(&config.zapret_dir)?
    };
    tester::ps_tests(&app, &state, &dir).await
}

/// Test every strategy in the pack without installing a new one. If a strategy
/// was active before, it is restored after the sweep.
#[tauri::command]
pub async fn test_all_strategies(app: AppHandle) -> AppResult<Vec<StrategyTestResult>> {
    let state = state_of(&app);
    let _guard = try_busy(&state.busy)?;
    let dir = {
        let config = state.config.lock().await;
        paths::require_zapret_dir(&config.zapret_dir)?
    };
    let list = strategies::list_strategies(&dir)?;
    let files: Vec<String> = list.into_iter().map(|s| s.file).collect();
    if files.is_empty() {
        return Err(AppError::Op("no strategies available".into()));
    }
    let previous = service_ops::stop_for_test(&app).await?;
    let results = tester::run_tests(&app, &state, &dir, &files, "test-progress", 90, false).await;
    if let Some(prev) = previous {
        let start = if state.config.lock().await.service_auto_start {
            "auto"
        } else {
            "demand"
        };
        let _ = service_ops::install(&app, &dir, &format!("{prev}.bat"), start).await;
    }
    let results = results?;
    let _ = emit_status(&app).await;
    let probe_app = app.clone();
    tauri::async_runtime::spawn(async move {
        probe_availability(&probe_app).await;
    });
    Ok(results)
}

#[tauri::command]
pub async fn cancel_operation(app: AppHandle) -> AppResult<()> {
    let state = state_of(&app);
    if let Some(session) = state.session.lock().await.as_ref() {
        session.cancel();
        logging::info(&app, "helper", "cancel requested");
    }
    Ok(())
}

#[tauri::command]
pub async fn get_engine_settings(app: AppHandle) -> AppResult<EngineSettings> {
    let state = state_of(&app);
    let config = state.config.lock().await;
    let dir = paths::require_zapret_dir(&config.zapret_dir)?;
    engine_settings::read_engine_settings(&dir)
}

#[tauri::command]
pub async fn set_game_filter(app: AppHandle, game_filter: GameFilter) -> AppResult<EngineSettings> {
    let state = state_of(&app);
    let config = state.config.lock().await;
    let dir = paths::require_zapret_dir(&config.zapret_dir)?;
    engine_settings::write_game_filter(&dir, &game_filter)?;
    logging::info(&app, "settings", format!("game filter: {}", game_filter.mode));
    engine_settings::read_engine_settings(&dir)
}

#[tauri::command]
pub async fn set_youtube_ws(app: AppHandle, mode: String) -> AppResult<EngineSettings> {
    let state = state_of(&app);
    let config = state.config.lock().await;
    let dir = paths::require_zapret_dir(&config.zapret_dir)?;
    engine_settings::write_youtube_ws_mode(&dir, &mode)?;
    logging::info(&app, "settings", format!("youtube ws: {mode}"));
    engine_settings::read_engine_settings(&dir)
}

#[tauri::command]
pub async fn set_check_updates(app: AppHandle, enabled: bool) -> AppResult<EngineSettings> {
    let state = state_of(&app);
    let config = state.config.lock().await;
    let dir = paths::require_zapret_dir(&config.zapret_dir)?;
    engine_settings::set_check_updates(&dir, enabled)?;
    engine_settings::read_engine_settings(&dir)
}

#[tauri::command]
pub async fn set_ipset_mode(app: AppHandle, mode: String) -> AppResult<EngineSettings> {
    let state = state_of(&app);
    let config = state.config.lock().await;
    let dir = paths::require_zapret_dir(&config.zapret_dir)?;
    engine_settings::set_ipset_mode(&dir, &mode)?;
    logging::info(&app, "settings", format!("ipset mode: {mode}"));
    engine_settings::read_engine_settings(&dir)
}

#[tauri::command]
pub async fn get_fakes(app: AppHandle) -> AppResult<ActiveFakes> {
    let state = state_of(&app);
    let config = state.config.lock().await;
    let dir = paths::require_zapret_dir(&config.zapret_dir)?;
    engine_settings::list_active_fakes(&dir)
}

#[tauri::command]
pub async fn replace_fake(app: AppHandle, kind: String, name: String) -> AppResult<ActiveFakes> {
    let state = state_of(&app);
    let config = state.config.lock().await;
    let dir = paths::require_zapret_dir(&config.zapret_dir)?;
    engine_settings::replace_active_fake(&dir, &kind, &name)?;
    logging::info(&app, "settings", format!("replaced ACTIVE_{kind} fake with {name}"));
    engine_settings::list_active_fakes(&dir)
}

#[tauri::command]
pub async fn run_diagnostics(app: AppHandle) -> AppResult<Vec<DiagItem>> {
    let state = state_of(&app);
    let dir = state.config.lock().await.zapret_dir.clone();
    diagnostics::run_checks(dir.as_deref().map(Path::new)).await
}

#[tauri::command]
pub async fn fix_diag(app: AppHandle, fix_id: String) -> AppResult<Vec<DiagItem>> {
    let state = state_of(&app);
    let _guard = try_busy(&state.busy)?;
    let dir = state.config.lock().await.zapret_dir.clone();
    let ops = diagnostics::build_fix(&fix_id, dir.as_deref().map(Path::new)).await?;
    crate::elevation::run_transaction(&app, ops, 120).await?;
    logging::info(&app, "diagnostics", format!("fix applied: {fix_id}"));
    diagnostics::run_checks(dir.as_deref().map(Path::new)).await
}

#[tauri::command]
pub async fn check_pack_update(app: AppHandle) -> AppResult<PackVersionInfo> {
    let state = state_of(&app);
    let config = state.config.lock().await;
    let dir = paths::require_zapret_dir(&config.zapret_dir)?;
    updater::check_pack_version(&dir).await
}

#[tauri::command]
pub async fn update_pack(app: AppHandle) -> AppResult<UpdateOutcome> {
    let state = state_of(&app);
    let _guard = try_busy(&state.busy)?;
    let dir = {
        let config = state.config.lock().await;
        paths::require_zapret_dir(&config.zapret_dir)?
    };
    let outcome = updater::update_pack(&app, &dir).await?;
    let _ = emit_status(&app).await;
    Ok(outcome)
}

#[tauri::command]
pub async fn update_ipset(app: AppHandle) -> AppResult<EngineSettings> {
    let state = state_of(&app);
    let _guard = try_busy(&state.busy)?;
    let dir = {
        let config = state.config.lock().await;
        paths::require_zapret_dir(&config.zapret_dir)?
    };
    updater::update_ipset(&app, &dir).await?;
    engine_settings::read_engine_settings(&dir)
}

#[tauri::command]
pub async fn get_hosts_diff() -> AppResult<HostsDiff> {
    updater::fetch_hosts_diff().await
}

#[tauri::command]
pub async fn apply_hosts(app: AppHandle, content: String) -> AppResult<()> {
    let state = state_of(&app);
    let _guard = try_busy(&state.busy)?;
    updater::apply_hosts(&app, &content).await
}

#[tauri::command]
pub async fn get_test_cache(app: AppHandle) -> AppResult<Vec<StrategyTestResult>> {
    let state = state_of(&app);
    let config = state.config.lock().await;
    let Ok(dir) = paths::require_zapret_dir(&config.zapret_dir) else {
        return Ok(Vec::new());
    };
    let cache = tester::load_cache();
    Ok(cache
        .values()
        .filter(|r| r.signature == tester::strategy_signature(&dir, &r.name))
        .cloned()
        .collect())
}

#[tauri::command]
pub async fn import_bat(app: AppHandle, path: String) -> AppResult<Vec<StrategyView>> {
    let state = state_of(&app);
    let config = state.config.lock().await.clone();
    let dir = paths::require_zapret_dir(&config.zapret_dir)?;
    let source = PathBuf::from(&path);
    let name = source
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .ok_or_else(|| AppError::Op("invalid file name".into()))?;
    if !name.to_lowercase().ends_with(".bat") || name.to_lowercase().starts_with("service") {
        return Err(AppError::Op("only non-service .bat files can be imported".into()));
    }
    std::fs::copy(&source, dir.join(&name))?;
    logging::info(&app, "strategies", format!("imported {name}"));
    list_strategies(app).await
}

#[tauri::command]
pub async fn clear_discord_cache(app: AppHandle) -> AppResult<Vec<DiagItem>> {
    fix_diag(app, "discordCache".into()).await
}

#[tauri::command]
pub async fn get_log_history() -> AppResult<Vec<String>> {
    let path = paths::logs_dir()?.join("zapret-ui.log");
    let text = tokio::fs::read_to_string(&path).await.unwrap_or_default();
    let lines: Vec<String> = text.lines().rev().take(400).map(|s| s.to_string()).collect();
    Ok(lines.into_iter().rev().collect())
}

fn shell_open(target: &str) -> AppResult<()> {
    let operation: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    let file: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(operation.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if result.0 as isize <= 32 {
        return Err(AppError::Op(format!("cannot open {target}")));
    }
    Ok(())
}

struct WindowTitleSearch {
    needle: String,
    found: bool,
}

unsafe extern "system" fn window_title_search_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let search = &mut *(lparam.0 as *mut WindowTitleSearch);
    if IsWindowVisible(hwnd).as_bool() {
        let mut buf = [0u16; 512];
        let len = GetWindowTextW(hwnd, &mut buf);
        if len > 0 {
            let title = String::from_utf16_lossy(&buf[..len as usize]).to_lowercase();
            if title.contains(&search.needle) {
                search.found = true;
                return BOOL(0);
            }
        }
    }
    BOOL(1)
}

/// True when a visible top-level window has `needle` in its title. Used to
/// verify that the default editor really opened the file: a broken handler can
/// return success from ShellExecute yet exit immediately without a window.
fn window_with_title_contains(needle: &str) -> bool {
    let mut search = WindowTitleSearch {
        needle: needle.to_lowercase(),
        found: false,
    };
    let _ = unsafe {
        EnumWindows(
            Some(window_title_search_proc),
            LPARAM(&mut search as *mut WindowTitleSearch as isize),
        )
    };
    search.found
}

fn open_with_notepad(path: &Path) -> AppResult<()> {
    std::process::Command::new("notepad.exe")
        .arg(path)
        .spawn()
        .map_err(|e| AppError::Op(format!("cannot start notepad: {e}")))?;
    Ok(())
}

#[tauri::command]
pub async fn open_logs_folder(app: AppHandle) -> AppResult<()> {
    let dir = paths::logs_dir()?;
    logging::info(&app, "ui", "opening logs folder");
    shell_open(&dir.to_string_lossy())
}

#[tauri::command]
pub async fn list_files(app: AppHandle) -> AppResult<Vec<ListFile>> {
    let state = state_of(&app);
    let dir = {
        let config = state.config.lock().await;
        paths::require_zapret_dir(&config.zapret_dir)?
    };
    let _ = engine_settings::ensure_user_lists(&dir);
    let lists_dir = dir.join("lists");
    let mut files = Vec::new();
    if lists_dir.is_dir() {
        for entry in std::fs::read_dir(&lists_dir)? {
            let entry = entry?;
            if !entry.file_type()?.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.to_lowercase().ends_with(".txt") {
                continue;
            }
            let meta = entry.metadata()?;
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64);
            files.push(ListFile {
                name,
                size: meta.len(),
                modified,
            });
        }
    }
    files.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(files)
}

#[tauri::command]
pub async fn open_list_file(app: AppHandle, name: String) -> AppResult<()> {
    let state = state_of(&app);
    let dir = {
        let config = state.config.lock().await;
        paths::require_zapret_dir(&config.zapret_dir)?
    };
    let lower = name.to_lowercase();
    if !lower.ends_with(".txt")
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
    {
        return Err(AppError::Op(format!("invalid list file name: {name}")));
    }
    let path = dir.join("lists").join(&name);
    if !path.is_file() {
        return Err(AppError::Op(format!("list file not found: {name}")));
    }
    logging::info(&app, "ui", format!("opening list file {name}"));
    shell_open(&path.to_string_lossy())?;
    // Verify that a window for this file really appeared; otherwise the
    // association is broken and we open the file in the built-in Notepad.
    let mut opened = window_with_title_contains(&name);
    if !opened {
        for _ in 0..15 {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            if window_with_title_contains(&name) {
                opened = true;
                break;
            }
        }
    }
    if !opened {
        logging::warn(
            &app,
            "ui",
            format!("default editor did not open {name}; opening with notepad"),
        );
        open_with_notepad(&path)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn open_url(url: String) -> AppResult<()> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err(AppError::Op("only http(s) URLs can be opened".into()));
    }
    shell_open(&url)
}

#[tauri::command]
pub async fn get_app_version() -> AppResult<String> {
    Ok(env!("CARGO_PKG_VERSION").to_string())
}

/// Called by the UI after the update is downloaded and right before launching
/// the installer: the elevated helper must release the installed executable.
#[tauri::command]
pub async fn prepare_for_update(app: AppHandle) -> AppResult<()> {
    logging::info(&app, "updater", "stopping elevated helper before installing update");
    crate::elevation::shutdown_broker().await
}

#[tauri::command]
pub async fn restart_strategy(app: AppHandle) -> AppResult<FullStatus> {
    let strategy = state_of(&app).config.lock().await.last_strategy.clone();
    do_connect(&app, strategy).await
}
