use std::collections::HashMap;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::json;

use crate::elevation::{HelperOp, HelperRequest, HelperResponse, OpResult, TestEntry, TestTarget};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn log_line(log_path: &str, text: &str) {
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(log_path) {
        let _ = writeln!(
            file,
            "{} {}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            text
        );
    }
}

struct CmdOutcome {
    ok: bool,
    code: Option<i32>,
    stdout: String,
    stderr: String,
    timed_out: bool,
}

fn run_command(
    exe: &str,
    args: &[String],
    cwd: Option<&str>,
    stdin_data: Option<&str>,
    timeout: Duration,
    work_dir: &Path,
    tag: &str,
) -> CmdOutcome {
    let out_path = work_dir.join(format!("{tag}.out"));
    let err_path = work_dir.join(format!("{tag}.err"));
    let out_file = match std::fs::File::create(&out_path) {
        Ok(f) => f,
        Err(e) => {
            return CmdOutcome {
                ok: false,
                code: None,
                stdout: String::new(),
                stderr: format!("cannot create output file: {e}"),
                timed_out: false,
            }
        }
    };
    let err_file = match std::fs::File::create(&err_path) {
        Ok(f) => f,
        Err(e) => {
            return CmdOutcome {
                ok: false,
                code: None,
                stdout: String::new(),
                stderr: format!("cannot create error file: {e}"),
                timed_out: false,
            }
        }
    };

    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdout(Stdio::from(out_file))
        .stderr(Stdio::from(err_file))
        .creation_flags(CREATE_NO_WINDOW);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    if stdin_data.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return CmdOutcome {
                ok: false,
                code: None,
                stdout: String::new(),
                stderr: format!("spawn failed: {e}"),
                timed_out: false,
            }
        }
    };
    if let Some(data) = stdin_data {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(data.as_bytes());
        }
    }

    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    timed_out = true;
                    break None;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => break None,
        }
    };

    let stdout = std::fs::read_to_string(&out_path).unwrap_or_default();
    let stderr = std::fs::read_to_string(&err_path).unwrap_or_default();
    let code = status.and_then(|s| s.code());
    let ok = !timed_out && code == Some(0);
    CmdOutcome {
        ok,
        code,
        stdout,
        stderr,
        timed_out,
    }
}

fn outcome_to_result(command: String, outcome: CmdOutcome) -> OpResult {
    let error = if outcome.ok {
        None
    } else if outcome.timed_out {
        Some("timed out".to_string())
    } else {
        let detail = outcome.stderr.trim();
        let detail = if detail.is_empty() {
            outcome.stdout.trim()
        } else {
            detail
        };
        Some(if detail.is_empty() {
            format!("exit code {:?}", outcome.code)
        } else {
            truncate(detail, 2000)
        })
    };
    OpResult {
        ok: outcome.ok,
        command,
        value: json!({
            "exitCode": outcome.code,
            "stdout": truncate(&outcome.stdout, 8000),
            "stderr": truncate(&outcome.stderr, 4000),
        }),
        error,
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        s.to_string()
    } else {
        format!("{}...[truncated]", &s[..max])
    }
}

fn wildcard_match(pattern: &str, text: &str) -> bool {
    let pattern = pattern.to_lowercase();
    let text = text.to_lowercase();
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == text;
    }
    let mut pos = 0usize;
    if !parts[0].is_empty() {
        if !text.starts_with(parts[0]) {
            return false;
        }
        pos = parts[0].len();
    }
    for part in &parts[1..parts.len() - 1] {
        if part.is_empty() {
            continue;
        }
        match text[pos..].find(part) {
            Some(idx) => pos += idx + part.len(),
            None => return false,
        }
    }
    let last = parts[parts.len() - 1];
    if last.is_empty() {
        return true;
    }
    text[pos..].ends_with(last) && text.len() - pos >= last.len()
}

fn copy_tree(src: &Path, dst: &Path, preserve: &[String]) -> std::io::Result<u32> {
    let mut copied = 0u32;
    if !src.is_dir() {
        return Ok(0);
    }
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        let target = dst.join(&name);
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            copied += copy_tree(&entry.path(), &target, preserve)?;
        } else {
            let preserved = preserve.iter().any(|p| wildcard_match(p, &name));
            if preserved && target.exists() {
                continue;
            }
            std::fs::copy(entry.path(), &target)?;
            copied += 1;
        }
    }
    Ok(copied)
}

fn ps_escape(path: &str) -> String {
    path.replace('\'', "''")
}

fn execute_op(op: &HelperOp, work_dir: &Path, idx: usize, progress_path: Option<&str>, cancel_path: Option<&str>) -> OpResult {
    let tag = format!("op{idx}");
    match op {
        HelperOp::ScCreate {
            name,
            bin_path,
            display_name,
            start,
            description,
        } => {
            let args: Vec<String> = vec![
                "create".into(),
                name.clone(),
                "binPath=".into(),
                bin_path.clone(),
                "DisplayName=".into(),
                display_name.clone(),
                "start=".into(),
                start.clone(),
            ];
            let command = format!("sc {}", args.join(" "));
            // 1072 = service marked for deletion: the previous instance is
            // still shutting down. Wait and retry instead of failing.
            let mut outcome = run_command("sc", &args, None, None, Duration::from_secs(30), work_dir, &tag);
            let mut attempt = 0;
            while !outcome.ok && outcome.code == Some(1072) && attempt < 6 {
                std::thread::sleep(Duration::from_secs(1));
                outcome = run_command(
                    "sc",
                    &args,
                    None,
                    None,
                    Duration::from_secs(30),
                    work_dir,
                    &format!("{tag}r{attempt}"),
                );
                attempt += 1;
            }
            if outcome.ok && !description.is_empty() {
                let desc_args: Vec<String> =
                    vec!["description".into(), name.clone(), description.clone()];
                let _ = run_command(
                    "sc",
                    &desc_args,
                    None,
                    None,
                    Duration::from_secs(15),
                    work_dir,
                    &format!("{tag}d"),
                );
            }
            outcome_to_result(command, outcome)
        }
        HelperOp::ScStart { name } => {
            let args: Vec<String> = vec!["start".into(), name.clone()];
            let command = format!("sc {}", args.join(" "));
            let outcome = run_command("sc", &args, None, None, Duration::from_secs(45), work_dir, &tag);
            outcome_to_result(command, outcome)
        }
        HelperOp::ScStop { name } => {
            let args: Vec<String> = vec!["stop".into(), name.clone()];
            let command = format!("net stop {name}");
            let mut outcome = run_command("net", &args, None, None, Duration::from_secs(45), work_dir, &tag);
            if !outcome.ok {
                let sc_args: Vec<String> = vec!["stop".into(), name.clone()];
                let sc_outcome = run_command(
                    "sc",
                    &sc_args,
                    None,
                    None,
                    Duration::from_secs(30),
                    work_dir,
                    &format!("{tag}s"),
                );
                if sc_outcome.ok {
                    outcome = sc_outcome;
                }
            }
            outcome_to_result(command, outcome)
        }
        HelperOp::ScDelete { name } => {
            let args: Vec<String> = vec!["delete".into(), name.clone()];
            let command = format!("sc {}", args.join(" "));
            let outcome = run_command("sc", &args, None, None, Duration::from_secs(30), work_dir, &tag);
            outcome_to_result(command, outcome)
        }
        HelperOp::ScConfigStart { name, start } => {
            let args: Vec<String> = vec!["config".into(), name.clone(), "start=".into(), start.clone()];
            let command = format!("sc {}", args.join(" "));
            let outcome = run_command("sc", &args, None, None, Duration::from_secs(30), work_dir, &tag);
            outcome_to_result(command, outcome)
        }
        HelperOp::RegWriteSz { key, value, data } => {
            let args: Vec<String> = vec![
                "add".into(),
                key.clone(),
                "/v".into(),
                value.clone(),
                "/t".into(),
                "REG_SZ".into(),
                "/d".into(),
                data.clone(),
                "/f".into(),
            ];
            let command = format!("reg {}", args.join(" "));
            let outcome = run_command("reg", &args, None, None, Duration::from_secs(20), work_dir, &tag);
            outcome_to_result(command, outcome)
        }
        HelperOp::RegWriteDword { key, value, data } => {
            let args: Vec<String> = vec![
                "add".into(),
                key.clone(),
                "/v".into(),
                value.clone(),
                "/t".into(),
                "REG_DWORD".into(),
                "/d".into(),
                data.to_string(),
                "/f".into(),
            ];
            let command = format!("reg {}", args.join(" "));
            let outcome = run_command("reg", &args, None, None, Duration::from_secs(20), work_dir, &tag);
            outcome_to_result(command, outcome)
        }
        HelperOp::RegDeleteValue { key, value } => {
            let args: Vec<String> = vec!["delete".into(), key.clone(), "/v".into(), value.clone(), "/f".into()];
            let command = format!("reg {}", args.join(" "));
            let outcome = run_command("reg", &args, None, None, Duration::from_secs(20), work_dir, &tag);
            outcome_to_result(command, outcome)
        }
        HelperOp::Taskkill { images } => {
            let mut all_ok = true;
            let mut details = Vec::new();
            for (i, image) in images.iter().enumerate() {
                let args: Vec<String> = vec!["/F".into(), "/IM".into(), image.clone()];
                let outcome = run_command(
                    "taskkill",
                    &args,
                    None,
                    None,
                    Duration::from_secs(20),
                    work_dir,
                    &format!("{tag}t{i}"),
                );
                // 128 = process not found: acceptable for cleanup.
                let ok = outcome.ok || outcome.code == Some(128);
                if !ok {
                    all_ok = false;
                }
                details.push(format!(
                    "taskkill /F /IM {image} => {}",
                    if ok { "OK" } else { "FAIL" }
                ));
            }
            OpResult {
                ok: all_ok,
                command: details.join("; "),
                value: json!({}),
                error: if all_ok {
                    None
                } else {
                    Some("taskkill failed".into())
                },
            }
        }
        HelperOp::NetshTimestamps => {
            let show_args: Vec<String> = vec![
                "interface".into(),
                "tcp".into(),
                "show".into(),
                "global".into(),
            ];
            let shown = run_command(
                "netsh",
                &show_args,
                None,
                None,
                Duration::from_secs(20),
                work_dir,
                &tag,
            );
            let enabled =
                crate::diagnostics::tcp_timestamps_enabled_in_output(&shown.stdout);
            if enabled {
                return OpResult {
                    ok: true,
                    command: "netsh interface tcp show global (timestamps already enabled)".into(),
                    value: json!({}),
                    error: None,
                };
            }
            let set_args: Vec<String> = vec![
                "interface".into(),
                "tcp".into(),
                "set".into(),
                "global".into(),
                "timestamps=enabled".into(),
            ];
            let command = format!("netsh {}", set_args.join(" "));
            let outcome = run_command("netsh", &set_args, None, None, Duration::from_secs(20), work_dir, &format!("{tag}s"));
            outcome_to_result(command, outcome)
        }
        HelperOp::WriteFile { path, content } => {
            let command = format!("write_file {path} ({} bytes)", content.len());
            let result = (|| -> std::io::Result<()> {
                let p = Path::new(path);
                if let Some(parent) = p.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(p, content)
            })();
            OpResult {
                ok: result.is_ok(),
                command,
                value: json!({}),
                error: result.err().map(|e| e.to_string()),
            }
        }
        HelperOp::CopyFile { src, dst } => {
            let command = format!("copy_file {src} -> {dst}");
            let result = std::fs::copy(src, dst);
            OpResult {
                ok: result.is_ok(),
                command,
                value: json!({}),
                error: result.err().map(|e| e.to_string()),
            }
        }
        HelperOp::DeleteFile { path } => {
            let command = format!("delete_file {path}");
            let result = if Path::new(path).exists() {
                std::fs::remove_file(path)
            } else {
                Ok(())
            };
            OpResult {
                ok: result.is_ok(),
                command,
                value: json!({}),
                error: result.err().map(|e| e.to_string()),
            }
        }
        HelperOp::DeleteDir { path } => {
            let command = format!("delete_dir {path}");
            let p = Path::new(path);
            let mut ok = !p.is_dir();
            let mut last_err = None;
            if p.is_dir() {
                // A process that was just terminated (e.g. Discord) may still
                // hold its cache files for a moment; retry instead of
                // reporting a bogus success.
                for _ in 0..10 {
                    if !p.is_dir() {
                        ok = true;
                        break;
                    }
                    match std::fs::remove_dir_all(p) {
                        Ok(()) => {
                            ok = true;
                            break;
                        }
                        Err(e) => last_err = Some(e.to_string()),
                    }
                    std::thread::sleep(Duration::from_millis(300));
                }
                if !ok && !p.is_dir() {
                    ok = true;
                }
            }
            OpResult {
                ok,
                command,
                value: json!({}),
                error: if ok {
                    None
                } else {
                    Some(
                        last_err
                            .unwrap_or_else(|| "directory is still in use".to_string()),
                    )
                },
            }
        }
        HelperOp::CopyTree { src, dst, preserve } => {
            let command = format!("copy_tree {src} -> {dst} (preserve: {})", preserve.join(","));
            let result = copy_tree(Path::new(src), Path::new(dst), preserve);
            let copied = result.as_ref().copied().unwrap_or(0);
            OpResult {
                ok: result.is_ok(),
                command,
                value: json!({ "copied": copied }),
                error: result.err().map(|e| e.to_string()),
            }
        }
        HelperOp::UnblockTree { path } => {
            let script = format!(
                "Get-ChildItem -LiteralPath '{}' -Recurse -Force -ErrorAction SilentlyContinue | Unblock-File -ErrorAction SilentlyContinue; Unblock-File -LiteralPath '{}' -ErrorAction SilentlyContinue",
                ps_escape(path),
                ps_escape(path)
            );
            let args: Vec<String> = vec![
                "-NoProfile".into(),
                "-Command".into(),
                script,
            ];
            let command = format!("powershell Unblock-File -Recurse {path}");
            let outcome = run_command(
                "powershell",
                &args,
                None,
                None,
                Duration::from_secs(120),
                work_dir,
                &tag,
            );
            outcome_to_result(command, outcome)
        }
        HelperOp::TestStrategies {
            entries,
            targets,
            per_strategy_secs,
            stop_on_first_pass,
        } => {
            let command = format!("test_strategies ({} strategies)", entries.len());
            let results = test_strategies(
                entries,
                targets,
                *per_strategy_secs,
                *stop_on_first_pass,
                progress_path,
                cancel_path,
                work_dir,
            );
            OpResult {
                ok: true,
                command,
                value: json!({ "results": results }),
                error: None,
            }
        }
        HelperOp::RunPsTests { root, timeout_secs } => {
            let script = Path::new(root).join("utils").join("test zapret.ps1");
            let command = format!("powershell -File \"{}\"", script.display());
            if !script.is_file() {
                return OpResult {
                    ok: false,
                    command,
                    value: json!({}),
                    error: Some("test zapret.ps1 not found".into()),
                };
            }
            let args: Vec<String> = vec![
                "-NoProfile".into(),
                "-ExecutionPolicy".into(),
                "Bypass".into(),
                "-File".into(),
                script.to_string_lossy().to_string(),
            ];
            // standard tests / all configs / final "press any key" line
            let outcome = run_command(
                "powershell",
                &args,
                Some(root),
                Some("1\r\n1\r\n\r\n"),
                Duration::from_secs(*timeout_secs),
                work_dir,
                &tag,
            );
            let results_dir = Path::new(root).join("utils").join("test results");
            let mut latest: Option<(std::time::SystemTime, PathBuf)> = None;
            if let Ok(entries) = std::fs::read_dir(&results_dir) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.starts_with("test_results_") && name.ends_with(".txt") {
                        if let Ok(meta) = entry.metadata() {
                            if let Ok(modified) = meta.modified() {
                                if latest.as_ref().map(|(t, _)| modified > *t).unwrap_or(true) {
                                    latest = Some((modified, entry.path()));
                                }
                            }
                        }
                    }
                }
            }
            let report = latest
                .and_then(|(_, p)| std::fs::read_to_string(p).ok())
                .unwrap_or_default();
            OpResult {
                ok: outcome.ok || !report.is_empty(),
                command,
                value: json!({
                    "report": report,
                    "stdout": truncate(&outcome.stdout, 16000),
                }),
                error: if outcome.ok || !report.is_empty() {
                    None
                } else if outcome.timed_out {
                    Some("tests timed out".into())
                } else {
                    Some(truncate(&outcome.stderr, 2000))
                },
            }
        }
        HelperOp::OptimizeWinws { options } => {
            let command = format!(
                "optimize_winws enabled={} priority={} eco_qos_off={} p_cores_only={} threads={} io={} skip_core0={}",
                options.enabled,
                options.priority,
                options.eco_qos_off,
                options.p_cores_only,
                options.threads,
                options.io,
                options.skip_core0
            );
            match crate::perf::optimize_winws(options) {
                Ok(detail) => OpResult {
                    ok: true,
                    command,
                    value: json!({ "detail": detail }),
                    error: None,
                },
                Err(e) => OpResult {
                    ok: false,
                    command,
                    value: json!({}),
                    error: Some(e),
                },
            }
        }
        HelperOp::StartTrafficMonitor {
            dll_path,
            out_path,
            stop_path,
        } => {
            let command = "start_traffic_monitor".to_string();
            match crate::monitor::start(dll_path, out_path, stop_path) {
                Ok(()) => OpResult {
                    ok: true,
                    command,
                    value: json!({}),
                    error: None,
                },
                Err(e) => OpResult {
                    ok: false,
                    command,
                    value: json!({}),
                    error: Some(e),
                },
            }
        }
    }
}

fn write_progress(progress_path: Option<&str>, value: serde_json::Value) {
    if let Some(path) = progress_path {
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(file, "{}", value);
        }
    }
}

fn check_url(client: &reqwest::blocking::Client, url: &str) -> (bool, String, u128) {
    let start = Instant::now();
    match client.get(url).send() {
        Ok(response) => {
            let status = response.status().as_u16();
            (true, format!("HTTP {status}"), start.elapsed().as_millis())
        }
        Err(e) => {
            let msg = format!("{e}").to_lowercase();
            let dns = msg.contains("dns error")
                || msg.contains("resolve")
                || msg.contains("no such host")
                || msg.contains("name or service not known");
            let detail = if dns {
                "dns lookup failed".to_string()
            } else if e.is_connect() {
                "connect failed".to_string()
            } else if e.is_timeout() {
                "timeout".to_string()
            } else if e.is_decode() {
                "decode error".to_string()
            } else {
                "request failed".to_string()
            };
            let tls = msg.contains("certificate");
            (
                false,
                if tls { "ssl/certificate error".into() } else { detail },
                start.elapsed().as_millis(),
            )
        }
    }
}

fn check_ping(ip: &str, work_dir: &Path, tag: &str) -> (bool, String, u128) {
    let start = Instant::now();
    let args: Vec<String> = vec!["-n".into(), "1".into(), "-w".into(), "1000".into(), ip.into()];
    let outcome = run_command(
        "ping",
        &args,
        None,
        None,
        Duration::from_secs(5),
        work_dir,
        tag,
    );
    // The console output of ping is localized, so rely on the exit code
    // instead of looking for the English "TTL=" marker.
    let ok = outcome.code == Some(0);
    (
        ok,
        if ok { "reply received".into() } else { "timeout".into() },
        start.elapsed().as_millis(),
    )
}

fn test_strategies(
    entries: &[TestEntry],
    targets: &[TestTarget],
    per_strategy_secs: u64,
    stop_on_first_pass: bool,
    progress_path: Option<&str>,
    cancel_path: Option<&str>,
    work_dir: &Path,
) -> Vec<serde_json::Value> {
    let cancelled = || cancel_path.map(|p| Path::new(p).exists()).unwrap_or(false);
    // One blocking client per DoH-resolved address: ISP DNS poisoning is
    // bypassed, and a flaky address can be retried over another one.
    let mut url_clients: HashMap<String, Vec<reqwest::blocking::Client>> = HashMap::new();
    for target in targets {
        let Some(url) = &target.url else { continue };
        let host = crate::doh::host_from_url(url);
        let mut clients = Vec::new();
        for ip in target.ips.iter().take(3) {
            if let (Some(host), Ok(ip)) = (host.as_deref(), ip.parse::<std::net::IpAddr>()) {
                if let Ok(client) = reqwest::blocking::Client::builder()
                    .timeout(Duration::from_secs(5))
                    .connect_timeout(Duration::from_secs(3))
                    .no_proxy()
                    .user_agent("curl/8.0")
                    .use_native_tls()
                    .resolve(host, std::net::SocketAddr::new(ip, 443))
                    .build()
                {
                    clients.push(client);
                }
            }
        }
        if clients.is_empty() {
            if let Ok(client) = reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(5))
                .connect_timeout(Duration::from_secs(3))
                .no_proxy()
                .user_agent("curl/8.0")
                .use_native_tls()
                .build()
            {
                clients.push(client);
            }
        }
        url_clients.insert(url.clone(), clients);
    }

    let mut results = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        if cancelled() {
            break;
        }
        write_progress(
            progress_path,
            json!({ "index": index, "total": entries.len(), "name": entry.name, "phase": "testing" }),
        );
        let budget = Duration::from_secs(per_strategy_secs.max(15));
        let started_at = Instant::now();

        // Clean up any leftover bypass processes before starting this strategy.
        for image in ["winws.exe", "winws2.exe"] {
            let args: Vec<String> = vec!["/F".into(), "/IM".into(), image.into()];
            let _ = run_command(
                "taskkill",
                &args,
                None,
                None,
                Duration::from_secs(10),
                work_dir,
                &format!("kill{index}"),
            );
        }
        // Give Windows a moment to release the previous WinDivert handle.
        std::thread::sleep(Duration::from_millis(200));

        let err_path = work_dir.join(format!("winws{index}.err"));
        let err_file = std::fs::File::create(&err_path).ok();
        let mut spawn = Command::new(&entry.exe);
        spawn
            .args(&entry.args)
            .current_dir(&entry.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        if let Some(file) = err_file {
            spawn.stderr(Stdio::from(file));
        }

        let mut child = match spawn.spawn() {
            Ok(c) => c,
            Err(e) => {
                results.push(json!({
                    "name": entry.name,
                    "started": false,
                    "passed": false,
                    "error": format!("spawn failed: {e}"),
                    "targets": [],
                }));
                write_progress(
                    progress_path,
                    json!({ "index": index, "total": entries.len(), "name": entry.name, "phase": "done", "passed": false }),
                );
                continue;
            }
        };

        // Wait for the engine to come up, but notice an immediate crash.
        let startup_deadline = Instant::now() + Duration::from_millis(1600);
        let mut exited_early = None;
        while Instant::now() < startup_deadline {
            match child.try_wait() {
                Ok(Some(status)) => {
                    exited_early = Some(status);
                    break;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                Err(_) => break,
            }
        }
        if let Some(status) = exited_early {
            let stderr = std::fs::read_to_string(&err_path).unwrap_or_default();
            results.push(json!({
                "name": entry.name,
                "started": false,
                "passed": false,
                "error": format!("winws2 exited immediately (code {:?}): {}", status.code(), truncate(stderr.trim(), 500)),
                "targets": [],
            }));
            write_progress(
                progress_path,
                json!({ "index": index, "total": entries.len(), "name": entry.name, "phase": "done", "passed": false }),
            );
            continue;
        }

        let mut target_results = Vec::new();
        let mut dns_blocked = false;
        let mut url_ok_count = 0usize;
        let mut url_count = 0usize;
        for (t_index, target) in targets.iter().enumerate() {
            let engine_dead = child.try_wait().ok().flatten().is_some();
            if engine_dead || cancelled() || started_at.elapsed() >= budget {
                target_results.push(json!({
                    "name": target.name,
                    "kind": if target.url.is_some() { "https" } else { "ping" },
                    "ok": false,
                    "detail": if engine_dead { "winws2 exited" } else { "skipped (budget)" },
                    "ms": 0,
                }));
                if target.url.is_some() {
                    url_count += 1;
                }
                continue;
            }
            let tag = format!("t{index}_{t_index}");
            let (ok, detail, ms) = if let Some(url) = &target.url {
                url_count += 1;
                let empty = Vec::new();
                let clients = url_clients.get(url).unwrap_or(&empty);
                let mut result = match clients.first() {
                    Some(client) => check_url(client, url),
                    None => (false, "http client unavailable".to_string(), 0),
                };
                // Transient resets/timeouts right after startup are common.
                // Retry over the other resolved addresses before declaring
                // the target unavailable.
                let mut attempt = 0;
                let max_attempts = clients.len().max(1) + 1;
                while !result.0
                    && attempt + 1 < max_attempts
                    && !cancelled()
                    && started_at.elapsed() + Duration::from_secs(6) < budget
                {
                    if child.try_wait().ok().flatten().is_some() {
                        break;
                    }
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(350));
                    result = check_url(&clients[attempt % clients.len()], url);
                }
                result
            } else if let Some(ip) = &target.ping {
                check_ping(ip, work_dir, &tag)
            } else {
                (false, "invalid target".to_string(), 0)
            };
            if ok && target.url.is_some() {
                url_ok_count += 1;
            }
            if (target.name == "DiscordMain" || target.name == "YouTubeWeb")
                && detail.starts_with("dns")
            {
                // ISP DNS poisoning is an environment issue (Secure DNS/DoH
                // needed), not necessarily a strategy failure.
                dns_blocked = true;
            }
            target_results.push(json!({
                "name": target.name,
                "kind": if target.url.is_some() { "https" } else { "ping" },
                "ok": ok,
                "detail": detail,
                "ms": ms,
            }));
        }

        let _ = child.kill();
        let _ = child.wait();

        // A strategy counts as working when it started and at least half of
        // the HTTPS targets answered. Requiring every single endpoint made
        // healthy strategies look broken (one reset or DNS-poisoned host was
        // enough to mark the whole strategy as failed), which in turn made
        // auto selection report "no working strategy".
        let passed = crate::tester::is_working_native(url_ok_count as u32, url_count as u32);
        results.push(json!({
            "name": entry.name,
            "started": true,
            "passed": passed,
            "dnsBlocked": dns_blocked,
            "urlOk": url_ok_count,
            "urlTotal": url_count,
            "targets": target_results,
        }));
        write_progress(
            progress_path,
            json!({ "index": index, "total": entries.len(), "name": entry.name, "phase": "done", "passed": passed }),
        );
        if passed && stop_on_first_pass {
            break;
        }
    }
    results
}

pub fn run(req_dir: &Path) -> i32 {
    let request_path = req_dir.join("request.json");
    let request: HelperRequest = match std::fs::read_to_string(&request_path)
        .map_err(|e| e.to_string())
        .and_then(|text| {
            serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())
        })
    {
        Ok(r) => r,
        Err(e) => {
            let response = HelperResponse {
                id: "unknown".into(),
                results: vec![OpResult {
                    ok: false,
                    command: "read request".into(),
                    value: json!({}),
                    error: Some(e),
                }],
            };
            let _ = std::fs::write(
                req_dir.join("response.json"),
                serde_json::to_vec(&response).unwrap_or_default(),
            );
            return 1;
        }
    };

    log_line(
        &request.log_path,
        &format!("=== helper request {} ({} ops) ===", request.id, request.ops.len()),
    );

    let mut results = Vec::new();
    for (idx, call) in request.ops.iter().enumerate() {
        if request
            .cancel_path
            .as_deref()
            .map(|p| Path::new(p).exists())
            .unwrap_or(false)
        {
            results.push(OpResult {
                ok: false,
                command: format!("op{idx}"),
                value: json!({}),
                error: Some("cancelled".into()),
            });
            break;
        }
        let result = execute_op(&call.op, req_dir, idx, request.progress_path.as_deref(), request.cancel_path.as_deref());
        log_line(
            &request.log_path,
            &format!(
                "[{}] {} => {}{}",
                request.id,
                result.command,
                if result.ok { "OK" } else { "FAIL" },
                result
                    .error
                    .as_ref()
                    .map(|e| format!(": {e}"))
                    .unwrap_or_default()
            ),
        );
        results.push(result);
    }

    let response = HelperResponse {
        id: request.id.clone(),
        results,
    };
    let tmp = req_dir.join("response.tmp");
    let final_path = req_dir.join("response.json");
    match serde_json::to_vec(&response) {
        Ok(bytes) => {
            if std::fs::write(&tmp, bytes).is_ok() {
                let _ = std::fs::rename(&tmp, &final_path);
            }
        }
        Err(e) => {
            log_line(&request.log_path, &format!("failed to serialize response: {e}"));
            return 1;
        }
    }
    log_line(&request.log_path, &format!("=== helper request {} done ===", request.id));
    0
}
