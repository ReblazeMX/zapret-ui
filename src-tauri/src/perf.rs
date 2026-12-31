//! Process-level performance tuning for `winws2.exe`.
//!
//! These adjustments only affect how Windows schedules the zapret process:
//! they never modify packets, filters or strategies. The helper process runs
//! elevated, so it can adjust the LocalSystem service process.

use std::ffi::c_void;

use serde::{Deserialize, Serialize};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, LUID};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows::Win32::System::SystemInformation::{
    GetLogicalProcessorInformationEx, RelationProcessorCore,
    SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessAffinityMask, OpenProcess, OpenProcessToken, OpenThread,
    SetPriorityClass, SetProcessAffinityMask, SetProcessInformation, SetThreadPriority,
    ABOVE_NORMAL_PRIORITY_CLASS, HIGH_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION, ProcessPowerThrottling,
    THREAD_PRIORITY_ABOVE_NORMAL, THREAD_SET_INFORMATION,
};

use crate::config::AppConfig;

/// User-selected scheduler tuning. All fields are process-level only.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerfOptions {
    pub enabled: bool,
    /// `normal`, `aboveNormal` or `high`.
    pub priority: String,
    pub eco_qos_off: bool,
    pub p_cores_only: bool,
    pub threads: bool,
    pub io: bool,
    pub skip_core0: bool,
}

impl Default for PerfOptions {
    fn default() -> Self {
        Self {
            enabled: true,
            priority: "high".into(),
            eco_qos_off: true,
            p_cores_only: false,
            threads: false,
            io: false,
            skip_core0: false,
        }
    }
}

impl PerfOptions {
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            priority: "normal".into(),
            eco_qos_off: false,
            p_cores_only: false,
            threads: false,
            io: false,
            skip_core0: false,
        }
    }

    /// Build the effective options from persisted config. Disabling the
    /// master switch turns every sub-option into "restore default".
    pub fn from_config(config: &AppConfig) -> Self {
        if !config.perf_boost {
            return Self::disabled();
        }
        Self {
            enabled: true,
            priority: match config.perf_priority.as_str() {
                "normal" | "aboveNormal" | "high" => config.perf_priority.clone(),
                _ => "high".into(),
            },
            eco_qos_off: config.perf_eco_qos,
            p_cores_only: config.perf_p_cores,
            threads: config.perf_threads,
            io: config.perf_io,
            skip_core0: config.perf_skip_core0,
        }
    }
}

fn enable_debug_privilege() {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
        .is_err()
        {
            return;
        }
        let mut luid = LUID::default();
        let name: Vec<u16> = "SeDebugPrivilege"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let ok = LookupPrivilegeValueW(PCWSTR::null(), PCWSTR(name.as_ptr()), &mut luid).is_ok();
        if ok {
            let privileges = TOKEN_PRIVILEGES {
                PrivilegeCount: 1,
                Privileges: [LUID_AND_ATTRIBUTES {
                    Luid: luid,
                    Attributes: SE_PRIVILEGE_ENABLED,
                }],
            };
            let _ = AdjustTokenPrivileges(token, false, Some(&privileges), 0, None, None);
        }
        let _ = CloseHandle(token);
    }
}

/// Returns a mask of performance cores (lower EfficiencyClass) on hybrid CPUs.
fn performance_core_mask() -> Option<usize> {
    unsafe {
        let mut len: u32 = 0;
        let _ = GetLogicalProcessorInformationEx(RelationProcessorCore, None, &mut len);
        if len == 0 {
            return None;
        }
        let mut buf = vec![0u8; len as usize];
        GetLogicalProcessorInformationEx(
            RelationProcessorCore,
            Some(buf.as_mut_ptr() as *mut SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX),
            &mut len,
        )
        .ok()?;
        let mut cores: Vec<(u8, usize)> = Vec::new();
        let mut offset = 0usize;
        while offset + 8 <= buf.len() {
            let entry = std::ptr::read_unaligned(
                buf.as_ptr().add(offset) as *const SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
            );
            let size = entry.Size as usize;
            if size < 8 || offset + size > buf.len() {
                break;
            }
            if entry.Relationship == RelationProcessorCore {
                let processor = entry.Anonymous.Processor;
                if processor.GroupCount > 0 {
                    cores.push((
                        processor.EfficiencyClass,
                        processor.GroupMask[0].Mask as usize,
                    ));
                }
            }
            offset += size;
        }
        if cores.is_empty() {
            return None;
        }
        let min_class = cores.iter().map(|(c, _)| *c).min().unwrap_or(0);
        let max_class = cores.iter().map(|(c, _)| *c).max().unwrap_or(0);
        if min_class == max_class {
            // Not a hybrid CPU: affinity pinning would have no benefit.
            return None;
        }
        let mut mask = 0usize;
        for (class, core_mask) in cores {
            if class == min_class {
                mask |= core_mask;
            }
        }
        if mask == 0 {
            None
        } else {
            Some(mask)
        }
    }
}

fn system_affinity_mask() -> usize {
    unsafe {
        let mut process_mask = 0usize;
        let mut system_mask = 0usize;
        if GetProcessAffinityMask(GetCurrentProcess(), &mut process_mask, &mut system_mask).is_ok()
        {
            system_mask
        } else {
            0
        }
    }
}

fn set_threads_priority(pid: u32, priority: windows::Win32::System::Threading::THREAD_PRIORITY) -> usize {
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) else {
            return 0;
        };
        let mut entry = THREADENTRY32 {
            dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
            ..THREADENTRY32::default()
        };
        let mut changed = 0usize;
        if Thread32First(snapshot, &mut entry).is_ok() {
            loop {
                if entry.th32OwnerProcessID == pid {
                    if let Ok(thread) =
                        OpenThread(THREAD_SET_INFORMATION, false, entry.th32ThreadID)
                    {
                        if SetThreadPriority(thread, priority).is_ok() {
                            changed += 1;
                        }
                        let _ = CloseHandle(thread);
                    }
                }
                if Thread32Next(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
        changed
    }
}

/// Set the Windows I/O priority hint with the native process API. This is the
/// same value Task Manager exposes as "I/O priority"; failure is non-fatal
/// because older Windows builds may not expose this class.
fn set_io_priority(handle: HANDLE, high: bool) -> Result<(), String> {
    type NtSetInformationProcess =
        unsafe extern "system" fn(*mut c_void, u32, *mut c_void, u32) -> i32;
    // ProcessIoPriority (PROCESSINFOCLASS = 33). IoPriorityHigh = 3,
    // IoPriorityNormal = 2.
    let mut priority: i32 = if high { 3 } else { 2 };
    unsafe {
        let ntdll = libloading::Library::new("ntdll.dll").map_err(|e| e.to_string())?;
        let function: libloading::Symbol<NtSetInformationProcess> = ntdll
            .get(b"NtSetInformationProcess\0")
            .map_err(|e| e.to_string())?;
        let status = function(
            handle.0,
            33,
            &mut priority as *mut i32 as *mut c_void,
            std::mem::size_of::<i32>() as u32,
        );
        if status < 0 {
            Err(format!("NtSetInformationProcess status=0x{:08x}", status as u32))
        } else {
            Ok(())
        }
    }
}

/// Apply the selected tuning to the running `winws2.exe`/`winws.exe`.
///
/// A disabled master switch is not a no-op: it restores normal CPU/I/O/thread
/// priority and the full CPU affinity mask so turning options off takes effect
/// immediately on the already-running process.
pub fn optimize_winws(options: &PerfOptions) -> Result<String, String> {
    let mut found = None;
    for _ in 0..30 {
        found = crate::service::find_process("winws2.exe")
            .or_else(|| crate::service::find_process("winws.exe"));
        if found.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let Some(process) = found else {
        if !options.enabled {
            return Ok("not running".into());
        }
        return Err("winws2 process not found".to_string());
    };
    enable_debug_privilege();
    let mut detail = format!("pid={}", process.pid);
    unsafe {
        let handle = OpenProcess(
            PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            process.pid,
        )
        .map_err(|e| format!("OpenProcess: {e}"))?;
        let result = (|| -> Result<(), String> {
            let class = if options.enabled {
                match options.priority.as_str() {
                    "high" => HIGH_PRIORITY_CLASS,
                    "aboveNormal" => ABOVE_NORMAL_PRIORITY_CLASS,
                    _ => NORMAL_PRIORITY_CLASS,
                }
            } else {
                NORMAL_PRIORITY_CLASS
            };
            SetPriorityClass(handle, class)
                .map_err(|e| format!("SetPriorityClass: {e}"))?;
            detail.push_str(&format!(
                " priority={}",
                if options.enabled {
                    options.priority.as_str()
                } else {
                    "normal"
                }
            ));

            let state = PROCESS_POWER_THROTTLING_STATE {
                Version: 1,
                ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
                StateMask: if options.enabled && options.eco_qos_off {
                    0
                } else {
                    PROCESS_POWER_THROTTLING_EXECUTION_SPEED
                },
            };
            let _ = SetProcessInformation(
                handle,
                ProcessPowerThrottling,
                &state as *const PROCESS_POWER_THROTTLING_STATE as *const c_void,
                std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            );
            detail.push_str(if options.enabled && options.eco_qos_off {
                " ecoqos=off"
            } else {
                " ecoqos=on"
            });

            let mut mask = system_affinity_mask();
            if options.enabled && options.p_cores_only {
                if let Some(performance_mask) = performance_core_mask() {
                    mask = performance_mask;
                    detail.push_str(" pcores=only");
                } else {
                    detail.push_str(" pcores=unavailable");
                }
            }
            if options.enabled && options.skip_core0 {
                let without_core0 = mask & !1usize;
                if without_core0 != 0 {
                    mask = without_core0;
                    detail.push_str(" cpu0=reserved");
                } else {
                    detail.push_str(" cpu0=unavailable");
                }
            }
            if mask != 0 {
                SetProcessAffinityMask(handle, mask)
                    .map_err(|e| format!("SetProcessAffinityMask: {e}"))?;
                detail.push_str(&format!(" affinity=0x{mask:x}"));
            }

            // Do not lower threads that winws2 itself created with an elevated
            // base priority. The option only raises threads; disabling it takes
            // effect on the next winws2 start.
            if options.enabled && options.threads {
                let threads = set_threads_priority(process.pid, THREAD_PRIORITY_ABOVE_NORMAL);
                detail.push_str(&format!(" threads=boosted({threads})"));
            } else {
                detail.push_str(" threads=unchanged");
            }

            match set_io_priority(handle, options.enabled && options.io) {
                Ok(()) => detail.push_str(if options.enabled && options.io {
                    " io=high"
                } else {
                    " io=normal"
                }),
                Err(error) => detail.push_str(&format!(" io=unavailable({error})")),
            }
            Ok(())
        })();
        let _ = CloseHandle(handle);
        result?;
    }
    if !options.enabled {
        detail.push_str(" enabled=false");
    }
    Ok(detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn master_switch_disables_all_scheduler_tuning() {
        let mut config = AppConfig::default();
        config.perf_boost = false;
        config.perf_priority = "high".into();
        config.perf_eco_qos = true;
        config.perf_p_cores = true;
        config.perf_threads = true;
        config.perf_io = true;
        config.perf_skip_core0 = true;
        let options = PerfOptions::from_config(&config);
        assert!(!options.enabled);
        assert!(!options.eco_qos_off);
        assert!(!options.p_cores_only);
        assert!(!options.threads);
        assert!(!options.io);
        assert!(!options.skip_core0);
        assert_eq!(options.priority, "normal");
    }

    #[test]
    fn invalid_priority_falls_back_to_high() {
        let mut config = AppConfig::default();
        config.perf_boost = true;
        config.perf_priority = "realtime".into();
        assert_eq!(PerfOptions::from_config(&config).priority, "high");
    }

    #[test]
    fn enabled_options_are_preserved() {
        let mut config = AppConfig::default();
        config.perf_boost = true;
        config.perf_priority = "aboveNormal".into();
        config.perf_eco_qos = false;
        config.perf_p_cores = true;
        config.perf_threads = true;
        config.perf_io = true;
        config.perf_skip_core0 = true;
        let options = PerfOptions::from_config(&config);
        assert!(options.enabled);
        assert_eq!(options.priority, "aboveNormal");
        assert!(!options.eco_qos_off);
        assert!(options.p_cores_only);
        assert!(options.threads);
        assert!(options.io);
        assert!(options.skip_core0);
    }
}
