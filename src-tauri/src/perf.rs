//! Process-level performance tuning for `winws2.exe`.
//!
//! These adjustments only affect how Windows schedules the zapret process:
//! they never modify packets, filters or strategies. The helper process runs
//! elevated, so it can adjust the LocalSystem service process.

use std::ffi::c_void;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, LUID};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::SystemInformation::{
    GetLogicalProcessorInformationEx, RelationProcessorCore,
    SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, SetPriorityClass, SetProcessAffinityMask,
    SetProcessInformation, HIGH_PRIORITY_CLASS, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_STATE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION,
    ProcessPowerThrottling,
};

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

/// Apply the selected tuning to the running `winws2.exe`/`winws.exe`.
/// `priority` raises CPU priority and disables EcoQoS; `p_cores_only` limits
/// the process to performance cores on hybrid CPUs.
pub fn optimize_winws(priority: bool, p_cores_only: bool) -> Result<String, String> {
    if !priority && !p_cores_only {
        return Ok("disabled".to_string());
    }
    let mut found = None;
    for _ in 0..30 {
        found = crate::service::find_process("winws2.exe")
            .or_else(|| crate::service::find_process("winws.exe"));
        if found.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let process = found.ok_or_else(|| "winws2 process not found".to_string())?;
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
            if priority {
                SetPriorityClass(handle, HIGH_PRIORITY_CLASS)
                    .map_err(|e| format!("SetPriorityClass: {e}"))?;
                let state = PROCESS_POWER_THROTTLING_STATE {
                    Version: 1,
                    ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
                    StateMask: 0,
                };
                let _ = SetProcessInformation(
                    handle,
                    ProcessPowerThrottling,
                    &state as *const PROCESS_POWER_THROTTLING_STATE as *const c_void,
                    std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
                );
                detail.push_str(" priority=high ecoqos=off");
            }
            if p_cores_only {
                if let Some(mask) = performance_core_mask() {
                    SetProcessAffinityMask(handle, mask)
                        .map_err(|e| format!("SetProcessAffinityMask: {e}"))?;
                    detail.push_str(&format!(" affinity=0x{mask:x}"));
                }
            }
            Ok(())
        })();
        let _ = CloseHandle(handle);
        result?;
    }
    Ok(detail)
}
