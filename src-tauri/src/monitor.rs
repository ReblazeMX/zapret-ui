//! Per-process network traffic monitor.
//!
//! Runs inside the elevated helper process. Opens a second WinDivert handle in
//! read-only sniff mode (packets are not dropped or modified) and attributes
//! TCP/UDP packets to processes by mapping local ports from the Windows TCP/UDP
//! endpoint tables. A snapshot is written to a JSON file a few times per second
//! for the GUI to display.

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::BOOL;
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID,
    MIB_UDP6ROW_OWNER_PID, MIB_UDPROW_OWNER_PID, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
};

use crate::service;

type WdOpen = unsafe extern "system" fn(*const std::os::raw::c_char, i32, i16, u64) -> isize;
type WdRecv =
    unsafe extern "system" fn(isize, *mut u8, u32, *mut u8, *mut u32) -> i32;
type WdClose = unsafe extern "system" fn(isize) -> i32;

static MONITOR_RUNNING: AtomicBool = AtomicBool::new(false);
static MONITOR_HANDLE: AtomicIsize = AtomicIsize::new(0);
static MONITOR_CLOSE: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrafficProcess {
    pub pid: u32,
    pub name: String,
    pub up: u64,
    pub down: u64,
    pub rate_up: f64,
    pub rate_down: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrafficSnapshot {
    pub timestamp_ms: i64,
    pub uptime_secs: u64,
    pub total_up: u64,
    pub total_down: u64,
    pub rate_up: f64,
    pub rate_down: f64,
    pub processes: Vec<TrafficProcess>,
}

fn close_monitor_handle() {
    let handle = MONITOR_HANDLE.swap(0, Ordering::SeqCst);
    if handle != 0 {
        let addr = MONITOR_CLOSE.load(Ordering::SeqCst);
        if addr != 0 {
            let close: WdClose = unsafe { std::mem::transmute(addr) };
            unsafe {
                close(handle);
            }
        }
    }
}

/// Start the traffic monitor thread in the current (elevated) process.
pub fn start(dll_path: &str, out_path: &str, stop_path: &str) -> Result<(), String> {
    // Restart cleanly if an old monitor is still alive.
    if MONITOR_RUNNING.load(Ordering::SeqCst) {
        close_monitor_handle();
        for _ in 0..30 {
            if !MONITOR_RUNNING.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let _ = std::fs::remove_file(stop_path);
    let _ = std::fs::remove_file(out_path);

    let lib = unsafe { libloading::Library::new(dll_path) }.map_err(|e| e.to_string())?;
    let open: WdOpen = unsafe {
        *lib.get::<WdOpen>(b"WinDivertOpen\0")
            .map_err(|e| e.to_string())?
    };
    let recv: WdRecv = unsafe {
        *lib.get::<WdRecv>(b"WinDivertRecv\0")
            .map_err(|e| e.to_string())?
    };
    let close: WdClose = unsafe {
        *lib.get::<WdClose>(b"WinDivertClose\0")
            .map_err(|e| e.to_string())?
    };
    // Keep the DLL loaded for the lifetime of the helper process: the copied
    // function pointers remain valid while the library is loaded.
    std::mem::forget(lib);

    // Sniff-only (WINDIVERT_FLAG_SNIFF = 1) means packets pass through
    // untouched; loopback traffic is ignored to avoid double counting local
    // IPC between applications.
    let filter = b"(tcp or udp) and not loopback\0";
    let handle = unsafe {
        open(
            filter.as_ptr() as *const std::os::raw::c_char,
            0, // WINDIVERT_LAYER_NETWORK
            0, // priority
            1, // WINDIVERT_FLAG_SNIFF
        )
    };
    if handle == 0 || handle == -1 {
        return Err(format!(
            "WinDivertOpen failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    MONITOR_HANDLE.store(handle, Ordering::SeqCst);
    MONITOR_CLOSE.store(close as usize, Ordering::SeqCst);
    MONITOR_RUNNING.store(true, Ordering::SeqCst);

    let out = out_path.to_string();
    let stop = stop_path.to_string();
    std::thread::spawn(move || {
        // Closing a WinDivert handle from another thread unblocks WinDivertRecv.
        let stop_for_watcher = stop.clone();
        std::thread::spawn(move || loop {
            if Path::new(&stop_for_watcher).exists()
                || !MONITOR_RUNNING.load(Ordering::SeqCst)
            {
                close_monitor_handle();
                break;
            }
            std::thread::sleep(Duration::from_millis(150));
        });
        monitor_loop(recv, &out, &stop);
        close_monitor_handle();
        MONITOR_RUNNING.store(false, Ordering::SeqCst);
    });
    Ok(())
}

fn monitor_loop(recv: WdRecv, out_path: &str, stop_path: &str) {
    let mut packet = vec![0u8; 65535];
    let mut address = [0u8; 256];
    let mut port_map: HashMap<(u8, u16), u32> = HashMap::new();
    let mut names: HashMap<u32, String> = HashMap::new();
    let mut stats: HashMap<u32, (u64, u64)> = HashMap::new();
    let mut prev_stats: HashMap<u32, (u64, u64)> = HashMap::new();
    let mut total_up: u64 = 0;
    let mut total_down: u64 = 0;
    let mut prev_total_up: u64 = 0;
    let mut prev_total_down: u64 = 0;
    let start = Instant::now();
    let mut last_refresh = Instant::now() - Duration::from_secs(10);
    let mut last_write = Instant::now();
    let mut prev_write = Instant::now();

    loop {
        if Path::new(stop_path).exists() {
            break;
        }
        if last_refresh.elapsed() >= Duration::from_millis(700) {
            refresh_maps(&mut port_map, &mut names);
            last_refresh = Instant::now();
        }
        let mut read_len: u32 = 0;
        let ok = unsafe {
            recv(
                MONITOR_HANDLE.load(Ordering::SeqCst),
                packet.as_mut_ptr(),
                packet.len() as u32,
                address.as_mut_ptr(),
                &mut read_len,
            )
        };
        if ok == 0 {
            if Path::new(stop_path).exists() || !MONITOR_RUNNING.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        let len = read_len.min(packet.len() as u32) as usize;
        if len == 0 {
            continue;
        }
        let outbound = packet_is_outbound(&address);
        if let Some((proto, local_port)) = parse_local_port(&packet[..len], outbound) {
            let pid = port_map.get(&(proto, local_port)).copied().unwrap_or(0);
            let entry = stats.entry(pid).or_insert((0, 0));
            if outbound {
                entry.0 += len as u64;
                total_up += len as u64;
            } else {
                entry.1 += len as u64;
                total_down += len as u64;
            }
        }

        if last_write.elapsed() >= Duration::from_millis(500) {
            let now = Instant::now();
            let dt = now.duration_since(prev_write).as_secs_f64().max(0.001);
            let rate_up = total_up.saturating_sub(prev_total_up) as f64 / dt;
            let rate_down = total_down.saturating_sub(prev_total_down) as f64 / dt;
            let mut processes: Vec<TrafficProcess> = stats
                .iter()
                .map(|(pid, (up, down))| {
                    let (pu, pd) = prev_stats.get(pid).copied().unwrap_or((0, 0));
                    let name = if *pid == 0 {
                        "unknown".to_string()
                    } else {
                        names
                            .get(pid)
                            .cloned()
                            .unwrap_or_else(|| format!("PID {pid}"))
                    };
                    TrafficProcess {
                        pid: *pid,
                        name,
                        up: *up,
                        down: *down,
                        rate_up: up.saturating_sub(pu) as f64 / dt,
                        rate_down: down.saturating_sub(pd) as f64 / dt,
                    }
                })
                .collect();
            processes.sort_by(|a, b| (b.up + b.down).cmp(&(a.up + a.down)));
            processes.truncate(40);
            let snapshot = TrafficSnapshot {
                timestamp_ms: chrono::Utc::now().timestamp_millis(),
                uptime_secs: start.elapsed().as_secs(),
                total_up,
                total_down,
                rate_up,
                rate_down,
                processes,
            };
            if let Ok(json) = serde_json::to_vec(&snapshot) {
                let tmp = format!("{out_path}.tmp");
                if std::fs::write(&tmp, &json).is_ok() {
                    let _ = std::fs::rename(&tmp, out_path);
                }
            }
            prev_total_up = total_up;
            prev_total_down = total_down;
            prev_stats = stats.clone();
            prev_write = now;
            last_write = now;
        }
    }
}

fn packet_is_outbound(address: &[u8; 256]) -> bool {
    // WINDIVERT_ADDRESS: INT64 Timestamp; then a UINT32 bitfield where
    // Outbound is bit 17 (Layer:8, Event:8, Sniffed:1, Outbound:1, ...).
    let flags = u32::from_le_bytes([address[8], address[9], address[10], address[11]]);
    (flags >> 17) & 1 == 1
}

/// Returns (IP protocol, local port) for TCP/UDP packets.
fn parse_local_port(packet: &[u8], outbound: bool) -> Option<(u8, u16)> {
    if packet.is_empty() {
        return None;
    }
    let version = packet[0] >> 4;
    let (proto, l4_offset) = match version {
        4 => {
            if packet.len() < 20 {
                return None;
            }
            let ihl = ((packet[0] & 0x0F) as usize) * 4;
            if ihl < 20 || packet.len() < ihl + 4 {
                return None;
            }
            (packet[9], ihl)
        }
        6 => {
            if packet.len() < 44 {
                return None;
            }
            // IPv6 extension headers are not handled; such packets are skipped.
            (packet[6], 40usize)
        }
        _ => return None,
    };
    if proto != 6 && proto != 17 {
        return None;
    }
    let src_port = u16::from_be_bytes([packet[l4_offset], packet[l4_offset + 1]]);
    let dst_port = u16::from_be_bytes([packet[l4_offset + 2], packet[l4_offset + 3]]);
    let local_port = if outbound { src_port } else { dst_port };
    Some((proto, local_port))
}

fn refresh_maps(port_map: &mut HashMap<(u8, u16), u32>, names: &mut HashMap<u32, String>) {
    port_map.clear();
    fill_tcp(2, port_map); // AF_INET
    fill_tcp(23, port_map); // AF_INET6
    fill_udp(2, port_map);
    fill_udp(23, port_map);
    names.clear();
    for process in service::process_list() {
        names.insert(process.pid, process.name);
    }
}

fn fill_tcp(af: u32, port_map: &mut HashMap<(u8, u16), u32>) {
    let mut size: u32 = 0;
    unsafe {
        GetExtendedTcpTable(None, &mut size, BOOL(0), af, TCP_TABLE_OWNER_PID_ALL, 0);
        if size == 0 {
            return;
        }
        let mut buf = vec![0u8; size as usize];
        let ret = GetExtendedTcpTable(
            Some(buf.as_mut_ptr() as *mut c_void),
            &mut size,
            BOOL(0),
            af,
            TCP_TABLE_OWNER_PID_ALL,
            0,
        );
        if ret != 0 {
            return;
        }
        let count = *(buf.as_ptr() as *const u32) as usize;
        let mut ptr = buf.as_ptr().add(4);
        if af == 2 {
            for _ in 0..count {
                let row = std::ptr::read_unaligned(ptr as *const MIB_TCPROW_OWNER_PID);
                let port = u16::from_be((row.dwLocalPort & 0xFFFF) as u16);
                port_map.insert((6, port), row.dwOwningPid);
                ptr = ptr.add(std::mem::size_of::<MIB_TCPROW_OWNER_PID>());
            }
        } else {
            for _ in 0..count {
                let row = std::ptr::read_unaligned(ptr as *const MIB_TCP6ROW_OWNER_PID);
                let port = u16::from_be((row.dwLocalPort & 0xFFFF) as u16);
                port_map.insert((6, port), row.dwOwningPid);
                ptr = ptr.add(std::mem::size_of::<MIB_TCP6ROW_OWNER_PID>());
            }
        }
    }
}

fn fill_udp(af: u32, port_map: &mut HashMap<(u8, u16), u32>) {
    let mut size: u32 = 0;
    unsafe {
        GetExtendedUdpTable(None, &mut size, BOOL(0), af, UDP_TABLE_OWNER_PID, 0);
        if size == 0 {
            return;
        }
        let mut buf = vec![0u8; size as usize];
        let ret = GetExtendedUdpTable(
            Some(buf.as_mut_ptr() as *mut c_void),
            &mut size,
            BOOL(0),
            af,
            UDP_TABLE_OWNER_PID,
            0,
        );
        if ret != 0 {
            return;
        }
        let count = *(buf.as_ptr() as *const u32) as usize;
        let mut ptr = buf.as_ptr().add(4);
        if af == 2 {
            for _ in 0..count {
                let row = std::ptr::read_unaligned(ptr as *const MIB_UDPROW_OWNER_PID);
                let port = u16::from_be((row.dwLocalPort & 0xFFFF) as u16);
                port_map.insert((17, port), row.dwOwningPid);
                ptr = ptr.add(std::mem::size_of::<MIB_UDPROW_OWNER_PID>());
            }
        } else {
            for _ in 0..count {
                let row = std::ptr::read_unaligned(ptr as *const MIB_UDP6ROW_OWNER_PID);
                let port = u16::from_be((row.dwLocalPort & 0xFFFF) as u16);
                port_map.insert((17, port), row.dwOwningPid);
                ptr = ptr.add(std::mem::size_of::<MIB_UDP6ROW_OWNER_PID>());
            }
        }
    }
}
