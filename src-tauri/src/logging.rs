use serde::Serialize;
use tauri::{AppHandle, Emitter};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    pub ts: i64,
    pub level: String,
    pub source: String,
    pub message: String,
}

pub fn emit(app: &AppHandle, level: &str, source: &str, message: impl Into<String>) {
    let message = message.into();
    match level {
        "error" => log::error!(target: "zapret_ui", "[{source}] {message}"),
        "warn" => log::warn!(target: "zapret_ui", "[{source}] {message}"),
        "debug" => log::debug!(target: "zapret_ui", "[{source}] {message}"),
        _ => log::info!(target: "zapret_ui", "[{source}] {message}"),
    }
    let entry = LogEntry {
        ts: chrono::Utc::now().timestamp_millis(),
        level: level.to_string(),
        source: source.to_string(),
        message,
    };
    let _ = app.emit("app-log", entry);
}

pub fn info(app: &AppHandle, source: &str, message: impl Into<String>) {
    emit(app, "info", source, message);
}

pub fn warn(app: &AppHandle, source: &str, message: impl Into<String>) {
    emit(app, "warn", source, message);
}

pub fn error(app: &AppHandle, source: &str, message: impl Into<String>) {
    emit(app, "error", source, message);
}
