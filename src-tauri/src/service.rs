use serde::Serialize;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, FILETIME};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
use windows::Win32::System::Services::{
    CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceConfigW, QueryServiceStatusEx,
    QUERY_SERVICE_CONFIGW, SC_HANDLE, SC_STATUS_PROCESS_INFO, SERVICE_STATUS_PROCESS,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::error::AppResult;

const SC_MANAGER_CONNECT: u32 = 0x0001;
const SC_MANAGER_ENUMERATE_SERVICE: u32 = 0x0004;
const SERVICE_QUERY_STATUS: u32 = 0x0004;
const SERVICE_QUERY_CONFIG: u32 = 0x0001;
const SERVICE_AUTO_START: u32 = 2;
const SERVICE_DEMAND_START: u32 = 3;

pub const SERVICE_NAME: &str = "zapret";
pub const STRATEGY_REG_SUBKEY: &str = "SYSTEM\\CurrentControlSet\\Services\\zapret";
pub const STRATEGY_REG_VALUE: &str = "zapret-discord-youtube";

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ServiceStatus {
    pub installed: bool,
    pub state: String,
    pub strategy: Option<String>,
    pub start_type: Option<String>,
    pub bin_path: Option<String>,
    pub winws_running: bool,
    pub winws_pid: Option<u32>,
    pub uptime_since: Option<i64>,
    pub windivert_state: Option<String>,
    pub windivert14_state: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessInfo {
    pub name: String,
    pub pid: u32,
}

fn state_name(state: u32) -> &'static str {
    match state {
        1 => "STOPPED",
        2 => "START_PENDING",
        3 => "STOP_PENDING",
        4 => "RUNNING",
        5 => "CONTINUE_PENDING",
        6 => "PAUSE_PENDING",
        7 => "PAUSED",
        _ => "UNKNOWN",
    }
}

struct ScManager(SC_HANDLE);

impl ScManager {
    fn open() -> Option<Self> {
        let handle =
            unsafe { OpenSCManagerW(None, None, SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE) }
                .ok()?;
        if handle.is_invalid() {
            None
        } else {
            Some(Self(handle))
        }
    }
}

impl Drop for ScManager {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}

struct ScService(SC_HANDLE);

impl ScService {
    fn open(manager: &ScManager, name: &str, access: u32) -> Option<Self> {
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let handle =
            unsafe { OpenServiceW(manager.0, PCWSTR(wide.as_ptr()), access) }.ok()?;
        if handle.is_invalid() {
            None
        } else {
            Some(Self(handle))
        }
    }

    fn state(&self) -> Option<u32> {
        let mut status = SERVICE_STATUS_PROCESS::default();
        let mut needed = 0u32;
        let buf = unsafe {
            std::slice::from_raw_parts_mut(
                &mut status as *mut _ as *mut u8,
                std::mem::size_of::<SERVICE_STATUS_PROCESS>(),
            )
        };
        unsafe { QueryServiceStatusEx(self.0, SC_STATUS_PROCESS_INFO, Some(buf), &mut needed) }.ok()?;
        Some(status.dwCurrentState.0)
    }
}

impl Drop for ScService {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}

pub fn service_state(name: &str) -> Option<String> {
    let manager = ScManager::open()?;
    let service = ScService::open(&manager, name, SERVICE_QUERY_STATUS)?;
    Some(state_name(service.state()?).to_string())
}

pub fn read_strategy_registry() -> Option<String> {
    let subkey: Vec<u16> = STRATEGY_REG_SUBKEY
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let value: Vec<u16> = STRATEGY_REG_VALUE
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut buf = [0u16; 512];
    let mut len = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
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
    let s = String::from_utf16_lossy(&buf[..chars.min(buf.len())]);
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

pub fn process_list() -> Vec<ProcessInfo> {
    let mut result = Vec::new();
    let snapshot = match unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) } {
        Ok(h) => h,
        Err(_) => return result,
    };
    let mut entry = PROCESSENTRY32W::default();
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut ok = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
    while ok {
        let len = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
        result.push(ProcessInfo {
            name,
            pid: entry.th32ProcessID,
        });
        ok = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
    }
    unsafe {
        let _ = CloseHandle(snapshot);
    }
    result
}

pub fn find_process(name: &str) -> Option<ProcessInfo> {
    process_list()
        .into_iter()
        .find(|p| p.name.eq_ignore_ascii_case(name))
}

fn filetime_to_unix(ft: FILETIME) -> i64 {
    let ticks = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
    ((ticks.saturating_sub(116444736000000000)) / 10_000_000) as i64
}

pub fn process_creation_time(pid: u32) -> Option<i64> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    if handle.is_invalid() {
        return None;
    }
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let result = unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) };
    unsafe {
        let _ = CloseHandle(handle);
    }
    result.ok()?;
    Some(filetime_to_unix(creation))
}

fn read_service_config(service: &ScService) -> (Option<String>, Option<String>) {
    let mut buf = vec![0u8; 8192];
    let mut needed = 0u32;
    let ok = unsafe {
        QueryServiceConfigW(
            service.0,
            Some(buf.as_mut_ptr() as *mut QUERY_SERVICE_CONFIGW),
            buf.len() as u32,
            &mut needed,
        )
    };
    if ok.is_err() {
        return (None, None);
    }
    let config = unsafe { &*(buf.as_ptr() as *const QUERY_SERVICE_CONFIGW) };
    let start_type = match config.dwStartType.0 {
        SERVICE_AUTO_START => Some("auto".to_string()),
        SERVICE_DEMAND_START => Some("demand".to_string()),
        other => Some(format!("{other}")),
    };
    let bin_path = if config.lpBinaryPathName.is_null() {
        None
    } else {
        let mut len = 0usize;
        unsafe {
            while *config.lpBinaryPathName.0.add(len) != 0 && len < 4096 {
                len += 1;
            }
            Some(String::from_utf16_lossy(std::slice::from_raw_parts(
                config.lpBinaryPathName.0,
                len,
            )))
        }
    };
    (start_type, bin_path)
}

pub fn query_status() -> AppResult<ServiceStatus> {
    let mut status = ServiceStatus {
        state: "NOT_INSTALLED".into(),
        ..Default::default()
    };

    if let Some(manager) = ScManager::open() {
        if let Some(service) = ScService::open(
            &manager,
            SERVICE_NAME,
            SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG,
        ) {
            status.installed = true;
            if let Some(state) = service.state() {
                status.state = state_name(state).to_string();
            }
            let (start_type, bin_path) = read_service_config(&service);
            status.start_type = start_type;
            status.bin_path = bin_path;
        }
        status.windivert_state =
            ScService::open(&manager, "WinDivert", SERVICE_QUERY_STATUS)
                .and_then(|s| s.state())
                .map(|s| state_name(s).to_string());
        status.windivert14_state =
            ScService::open(&manager, "WinDivert14", SERVICE_QUERY_STATUS)
                .and_then(|s| s.state())
                .map(|s| state_name(s).to_string());
    }

    status.strategy = read_strategy_registry();

    let winws = find_process("winws2.exe").or_else(|| find_process("winws.exe"));
    if let Some(proc) = winws {
        status.winws_running = true;
        status.winws_pid = Some(proc.pid);
        status.uptime_since = process_creation_time(proc.pid);
    }

    Ok(status)
}

/// Full service enumeration for diagnostics, via `sc query` (locale-independent
/// field names, same approach as the original service.bat).
pub async fn enumerate_services() -> AppResult<Vec<(String, String)>> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        tokio::process::Command::new("sc")
            .args(["query", "type=", "service", "state=", "all"])
            .creation_flags(CREATE_NO_WINDOW)
            .output(),
    )
    .await
    .map_err(|_| crate::error::AppError::Op("sc query timed out".into()))??;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut result = Vec::new();
    let mut current_name = String::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("SERVICE_NAME:") {
            current_name = rest.trim().to_string();
        } else if line.starts_with("STATE") {
            let state = line
                .split_whitespace()
                .last()
                .unwrap_or("UNKNOWN")
                .to_string();
            if !current_name.is_empty() {
                result.push((current_name.clone(), state));
            }
        }
    }
    Ok(result)
}
