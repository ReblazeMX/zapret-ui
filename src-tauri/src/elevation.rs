use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use windows::core::PCWSTR;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

use crate::error::{AppError, AppResult};
use crate::{helper, logging, paths};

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
    /// DoH-resolved IPv4 addresses for `url` (avoids poisoned system DNS and
    /// lets the tester retry over another address when one path is flaky).
    #[serde(default)]
    pub ips: Vec<String>,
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
    OptimizeWinws {
        priority: bool,
        p_cores_only: bool,
    },
    StartTrafficMonitor {
        dll_path: String,
        out_path: String,
        stop_path: String,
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

struct BrokerPaths {
    root: PathBuf,
    requests_dir: PathBuf,
    heartbeat: PathBuf,
    keepalive: PathBuf,
    shutdown: PathBuf,
}

/// One persistent elevated helper per GUI process. It is started lazily on
/// the first privileged operation (single UAC prompt) and then serves every
/// further request without additional prompts.
static BROKER: OnceLock<BrokerPaths> = OnceLock::new();

fn broker_paths() -> AppResult<&'static BrokerPaths> {
    if let Some(paths) = BROKER.get() {
        return Ok(paths);
    }
    let root = paths::helper_tmp_root()?.join(format!(
        "broker-{}-{}",
        chrono::Utc::now().timestamp_millis(),
        rand::random::<u32>()
    ));
    std::fs::create_dir_all(root.join("requests"))?;
    let paths = BrokerPaths {
        requests_dir: root.join("requests"),
        heartbeat: root.join("heartbeat"),
        keepalive: root.join("keepalive"),
        shutdown: root.join("shutdown.flag"),
        root,
    };
    let _ = std::fs::write(&paths.keepalive, "keepalive");
    let _ = BROKER.set(paths);
    BROKER
        .get()
        .ok_or_else(|| AppError::Op("helper broker not initialized".into()))
}

fn file_age(path: &Path) -> Option<Duration> {
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
    SystemTime::now().duration_since(modified).ok()
}

fn heartbeat_fresh(path: &Path) -> bool {
    file_age(path)
        .map(|age| age < Duration::from_secs(8))
        .unwrap_or(false)
}

/// Refresh the keepalive file while the GUI is running so the elevated helper
/// stays alive between operations. When the GUI exits the helper shuts down
/// by itself after ~45 seconds.
pub fn touch_broker() {
    if let Some(paths) = BROKER.get() {
        let _ = std::fs::write(&paths.keepalive, "keepalive");
    }
}

/// Stop the persistent elevated helper before installing an update. Waits for
/// the broker process to exit and remove its temporary directory, so the NSIS
/// installer can replace `zapret-ui.exe` without "no permission to close".
pub async fn shutdown_broker() -> AppResult<()> {
    let Some(paths) = BROKER.get() else {
        return Ok(());
    };
    let _ = std::fs::write(&paths.shutdown, "shutdown");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if !paths.root.exists() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // The root directory may fail to remove even though the broker exited;
    // treat a stale heartbeat as sufficient proof that it is gone.
    if !heartbeat_fresh(&paths.heartbeat) {
        return Ok(());
    }
    Err(AppError::Op(
        "elevated helper did not stop in time; quit Zapret UI and retry".into(),
    ))
}

fn ensure_broker(app: &AppHandle) -> AppResult<()> {
    let paths = broker_paths()?;
    if heartbeat_fresh(&paths.heartbeat) {
        return Ok(());
    }
    // A previous update may have requested shutdown; clear the flag before
    // starting a fresh helper in the same session directory.
    let _ = std::fs::remove_file(&paths.shutdown);
    let _ = std::fs::write(&paths.keepalive, "keepalive");
    let exe = std::env::current_exe()?;
    let params = format!("--broker \"{}\"", paths.root.display());
    logging::info(
        app,
        "helper",
        "starting persistent elevated helper (one UAC prompt per app session)",
    );
    elevate(&exe, &params, &paths.root)?;
    Ok(())
}

/// Entry point for `--broker <dir>`: runs elevated, watches the request queue
/// and executes each request through the regular helper executor.
pub fn run_broker(root: &Path) -> i32 {
    let requests_dir = root.join("requests");
    let heartbeat = root.join("heartbeat");
    let keepalive = root.join("keepalive");
    if std::fs::create_dir_all(&requests_dir).is_err() {
        return 1;
    }
    // Keep the heartbeat fresh even while a long request (e.g. a strategy
    // sweep) is running. Otherwise the GUI mistakes a busy broker for a dead
    // one and spawns a second elevated helper — another UAC prompt, and the
    // same request may be executed twice.
    let running = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let heartbeat_thread = {
        let running = running.clone();
        let heartbeat = heartbeat.clone();
        std::thread::spawn(move || {
            while running.load(std::sync::atomic::Ordering::SeqCst) {
                let _ = std::fs::write(&heartbeat, "alive");
                std::thread::sleep(Duration::from_millis(400));
            }
        })
    };
    loop {
        if root.join("shutdown.flag").exists() {
            break;
        }
        let alive = file_age(&keepalive)
            .map(|age| age < Duration::from_secs(45))
            .unwrap_or(false);
        if !alive {
            break;
        }
        if let Ok(entries) = std::fs::read_dir(&requests_dir) {
            for entry in entries.flatten() {
                if root.join("shutdown.flag").exists() {
                    break;
                }
                let dir = entry.path();
                if !dir.is_dir()
                    || !dir.join("request.json").exists()
                    || dir.join("response.json").exists()
                {
                    continue;
                }
                // Atomic lock: only one broker instance may execute a request.
                let lock = dir.join("processing.lock");
                if std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&lock)
                    .is_err()
                {
                    continue;
                }
                helper::run(&dir);
                if !dir.join("response.json").exists() && !dir.join("cancel.flag").exists() {
                    let _ = std::fs::write(
                        dir.join("response.json"),
                        br#"{"id":"unknown","results":[]}"#,
                    );
                }
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    running.store(false, std::sync::atomic::Ordering::SeqCst);
    let _ = heartbeat_thread.join();
    let _ = std::fs::remove_dir_all(root);
    0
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

/// Queue a request for the persistent elevated helper without waiting.
///
/// The helper is launched lazily on the first request (the only UAC prompt of
/// the app session) and reused afterwards.
pub async fn launch_helper(
    app: &AppHandle,
    ops: Vec<OpCall>,
    progress_path: Option<PathBuf>,
) -> AppResult<HelperSession> {
    if ops.is_empty() {
        return Err(AppError::Op("empty helper request".into()));
    }
    ensure_broker(app)?;
    let broker = broker_paths()?;
    let id = format!(
        "{}-{}",
        chrono::Utc::now().timestamp_millis(),
        rand::random::<u32>()
    );
    let dir = broker.requests_dir.join(&id);
    std::fs::create_dir_all(&dir)?;

    let cancel_path = dir.join("cancel.flag");
    let request = HelperRequest {
        id: id.clone(),
        ops,
        progress_path: progress_path.map(|p| p.to_string_lossy().to_string()),
        cancel_path: Some(cancel_path.to_string_lossy().to_string()),
        log_path: paths::logs_dir()?.join("helper.log").to_string_lossy().to_string(),
    };
    std::fs::write(dir.join("request.json"), serde_json::to_vec(&request)?)?;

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
            session.cancel();
            let _ = std::fs::remove_dir_all(&session.dir);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broker_executes_queued_request_without_elevation() {
        let root = std::env::temp_dir().join(format!(
            "zapret-ui-broker-test-{}",
            rand::random::<u32>()
        ));
        let requests = root.join("requests");
        std::fs::create_dir_all(&requests).unwrap();
        std::fs::write(root.join("keepalive"), "alive").unwrap();
        let output = root.join("output.txt");
        let request_dir = requests.join("req1");
        std::fs::create_dir_all(&request_dir).unwrap();
        let request = HelperRequest {
            id: "req1".into(),
            ops: vec![OpCall::new(HelperOp::WriteFile {
                path: output.to_string_lossy().to_string(),
                content: "hello broker".into(),
            })],
            progress_path: None,
            cancel_path: None,
            log_path: root.join("helper.log").to_string_lossy().to_string(),
        };
        std::fs::write(
            request_dir.join("request.json"),
            serde_json::to_vec(&request).unwrap(),
        )
        .unwrap();

        let root_for_thread = root.clone();
        let handle = std::thread::spawn(move || run_broker(&root_for_thread));
        let response_path = request_dir.join("response.json");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !response_path.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        let response: HelperResponse =
            serde_json::from_str(&std::fs::read_to_string(&response_path).unwrap()).unwrap();
        assert!(response.results.first().map(|r| r.ok).unwrap_or(false));
        assert_eq!(std::fs::read_to_string(&output).unwrap(), "hello broker");

        // Stopping the keepalive makes the broker shut down by itself.
        std::fs::remove_file(root.join("keepalive")).unwrap();
        handle.join().unwrap();
    }

    #[test]
    fn broker_heartbeat_stays_fresh_during_long_request() {
        let root = std::env::temp_dir().join(format!(
            "zapret-ui-broker-hb-test-{}",
            rand::random::<u32>()
        ));
        let requests = root.join("requests");
        std::fs::create_dir_all(&requests).unwrap();
        std::fs::write(root.join("keepalive"), "alive").unwrap();

        // Fake slow pack script so the request takes several seconds.
        let pack = root.join("pack");
        std::fs::create_dir_all(pack.join("utils")).unwrap();
        std::fs::write(
            pack.join("utils").join("test zapret.ps1"),
            "Start-Sleep -Seconds 5\n",
        )
        .unwrap();
        let request_dir = requests.join("long1");
        std::fs::create_dir_all(&request_dir).unwrap();
        let request = HelperRequest {
            id: "long1".into(),
            ops: vec![OpCall::new(HelperOp::RunPsTests {
                root: pack.to_string_lossy().to_string(),
                timeout_secs: 25,
            })],
            progress_path: None,
            cancel_path: None,
            log_path: root.join("helper.log").to_string_lossy().to_string(),
        };
        std::fs::write(
            request_dir.join("request.json"),
            serde_json::to_vec(&request).unwrap(),
        )
        .unwrap();

        let root_for_thread = root.clone();
        let handle = std::thread::spawn(move || run_broker(&root_for_thread));

        // While the request is still running, the heartbeat must stay fresh.
        std::thread::sleep(Duration::from_secs(3));
        assert!(
            !request_dir.join("response.json").exists(),
            "test request finished too early to test a long run"
        );
        let age = file_age(&root.join("heartbeat")).expect("heartbeat is missing");
        assert!(
            age < Duration::from_secs(2),
            "heartbeat went stale during a long request: {age:?}"
        );

        let response_path = request_dir.join("response.json");
        let deadline = Instant::now() + Duration::from_secs(25);
        while !response_path.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(response_path.exists(), "long request did not finish");

        std::fs::remove_file(root.join("keepalive")).unwrap();
        handle.join().unwrap();
    }
}
