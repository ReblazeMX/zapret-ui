use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use windows::core::PCWSTR;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

use crate::error::{AppError, AppResult};
use crate::{logging, paths};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestEntry {
    pub name: String,
    pub exe: String,
    pub args: Vec<String>,
    pub cwd: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestTarget {
    pub name: String,
    pub url: Option<String>,
    pub ping: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum HelperOp {
    ScCreate {
        name: String,
        bin_path: String,
        display_name: String,
        start: String,
        description: String,
    },
    ScStart {
        name: String,
    },
    ScStop {
        name: String,
    },
    ScDelete {
        name: String,
    },
    ScConfigStart {
        name: String,
        start: String,
    },
    RegWriteSz {
        key: String,
        value: String,
        data: String,
    },
    RegWriteDword {
        key: String,
        value: String,
        data: u32,
    },
    RegDeleteValue {
        key: String,
        value: String,
    },
    Taskkill {
        images: Vec<String>,
    },
    NetshTimestamps,
    WriteFile {
        path: String,
        content: String,
    },
    CopyFile {
        src: String,
        dst: String,
    },
    DeleteFile {
        path: String,
    },
    DeleteDir {
        path: String,
    },
    CopyTree {
        src: String,
        dst: String,
        preserve: Vec<String>,
    },
    UnblockTree {
        path: String,
    },
    TestStrategies {
        entries: Vec<TestEntry>,
        targets: Vec<TestTarget>,
        per_strategy_secs: u64,
        /// Stop the sweep as soon as one strategy passes (auto selection).
        #[serde(default)]
        stop_on_first_pass: bool,
    },
    RunPsTests {
        root: String,
        timeout_secs: u64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpCall {
    #[serde(flatten)]
    pub op: HelperOp,
    #[serde(default)]
    pub allow_failure: bool,
}

impl OpCall {
    pub fn new(op: HelperOp) -> Self {
        Self {
            op,
            allow_failure: false,
        }
    }

    pub fn optional(op: HelperOp) -> Self {
        Self {
            op,
            allow_failure: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpResult {
    pub ok: bool,
    pub command: String,
    #[serde(default)]
    pub value: serde_json::Value,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HelperRequest {
    pub id: String,
    pub ops: Vec<OpCall>,
    pub progress_path: Option<String>,
    pub cancel_path: Option<String>,
    pub log_path: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HelperResponse {
    pub id: String,
    pub results: Vec<OpResult>,
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn elevate(exe: &Path, params: &str, cwd: &Path) -> AppResult<()> {
    let operation = to_wide("runas");
    let file = to_wide(&exe.to_string_lossy());
    let parameters = to_wide(params);
    let directory = to_wide(&cwd.to_string_lossy());
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(operation.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR(parameters.as_ptr()),
            PCWSTR(directory.as_ptr()),
            SW_HIDE,
        )
    };
    let code = result.0 as isize;
    if code <= 32 {
        return Err(AppError::ElevationDenied(code as i32));
    }
    Ok(())
}

#[derive(Clone)]
pub struct HelperSession {
    pub dir: PathBuf,
    pub response_path: PathBuf,
    pub cancel_path: PathBuf,
}

impl HelperSession {
    pub fn cancel(&self) {
        let _ = std::fs::write(&self.cancel_path, "cancel");
    }
}

/// Launch the elevated helper (same executable, --helper mode) without waiting.
pub async fn launch_helper(
    app: &AppHandle,
    ops: Vec<OpCall>,
    progress_path: Option<PathBuf>,
) -> AppResult<HelperSession> {
    if ops.is_empty() {
        return Err(AppError::Op("empty helper request".into()));
    }
    let id = format!(
        "{}-{}",
        chrono::Utc::now().timestamp_millis(),
        rand::random::<u32>()
    );
    let dir = paths::helper_tmp_root()?.join(&id);
    std::fs::create_dir_all(&dir)?;

    let cancel_path = dir.join("cancel.flag");
    let op_count = ops.len();
    let request = HelperRequest {
        id: id.clone(),
        ops,
        progress_path: progress_path.map(|p| p.to_string_lossy().to_string()),
        cancel_path: Some(cancel_path.to_string_lossy().to_string()),
        log_path: paths::logs_dir()?.join("helper.log").to_string_lossy().to_string(),
    };
    let request_path = dir.join("request.json");
    std::fs::write(&request_path, serde_json::to_vec(&request)?)?;

    let exe = std::env::current_exe()?;
    let params = format!("--helper \"{}\"", dir.display());
    logging::info(
        app,
        "helper",
        format!("requesting elevation for {op_count} op(s), id {id}"),
    );
    elevate(&exe, &params, &dir)?;

    Ok(HelperSession {
        response_path: dir.join("response.json"),
        cancel_path,
        dir,
    })
}

/// Wait for the helper response, log every executed command, clean up.
pub async fn wait_response(
    app: &AppHandle,
    session: &HelperSession,
    timeout_secs: u64,
) -> AppResult<Vec<OpResult>> {
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    loop {
        if session.response_path.exists() {
            let text = tokio::fs::read_to_string(&session.response_path).await?;
            let response: HelperResponse = serde_json::from_str(&text)?;
            for result in &response.results {
                let level = if result.ok { "info" } else { "warn" };
                logging::emit(
                    app,
                    level,
                    "helper",
                    format!(
                        "{} => {}{}",
                        result.command,
                        if result.ok { "OK" } else { "FAIL" },
                        result
                            .error
                            .as_ref()
                            .map(|e| format!(": {e}"))
                            .unwrap_or_default()
                    ),
                );
            }
            let _ = std::fs::remove_dir_all(&session.dir);
            return Ok(response.results);
        }
        if Instant::now() >= deadline {
            return Err(AppError::HelperTimeout(timeout_secs));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Launch the elevated helper and wait for its JSON response.
pub async fn run_helper(
    app: &AppHandle,
    ops: Vec<OpCall>,
    timeout_secs: u64,
    progress_path: Option<PathBuf>,
) -> AppResult<Vec<OpResult>> {
    if ops.is_empty() {
        return Ok(Vec::new());
    }
    let session = launch_helper(app, ops, progress_path).await?;
    wait_response(app, &session, timeout_secs).await
}

/// Run a transaction; abort on the first non-optional failure.
pub async fn run_transaction(
    app: &AppHandle,
    ops: Vec<OpCall>,
    timeout_secs: u64,
) -> AppResult<Vec<OpResult>> {
    let results = run_helper(app, ops.clone(), timeout_secs, None).await?;
    for (call, result) in ops.iter().zip(results.iter()) {
        if !result.ok && !call.allow_failure {
            return Err(AppError::Op(format!(
                "{}: {}",
                result.command,
                result.error.clone().unwrap_or_else(|| "failed".into())
            )));
        }
    }
    Ok(results)
}
