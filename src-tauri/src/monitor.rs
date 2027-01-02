//! Aggregate network traffic monitor.
//!
//! Runs inside the elevated helper process. Opens a second WinDivert handle in
//! read-only sniff mode (packets are not dropped or modified) and counts the
//! total TCP/UDP traffic sent and received. A snapshot is written to a JSON
//! file twice per second for the GUI to display.

use std::ffi::c_void;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetUnicastIpAddressTable, MIB_UNICASTIPADDRESS_TABLE,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC};

type WdOpen = unsafe extern "system" fn(*const std::os::raw::c_char, i32, i16, u64) -> isize;
type WdRecv =
    unsafe extern "system" fn(isize, *mut u8, u32, *mut u8, *mut u32) -> i32;
type WdClose = unsafe extern "system" fn(isize) -> i32;

static MONITOR_RUNNING: AtomicBool = AtomicBool::new(false);
static MONITOR_HANDLE: AtomicIsize = AtomicIsize::new(0);
static MONITOR_CLOSE: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrafficSnapshot {
    pub timestamp_ms: i64,
    pub uptime_secs: u64,
    pub total_up: u64,
    pub total_down: u64,
    pub rate_up: f64,
    pub rate_down: f64,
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
    let mut local_ips: Vec<IpAddr> = Vec::new();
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
        if last_refresh.elapsed() >= Duration::from_secs(5) {
            local_ips = local_addresses();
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
        if packet_direction(&packet[..len], &address, &local_ips) {
            total_up += len as u64;
        } else {
            total_down += len as u64;
        }

        if last_write.elapsed() >= Duration::from_millis(500) {
            let now = Instant::now();
            let dt = now.duration_since(prev_write).as_secs_f64().max(0.001);
            let rate_up = total_up.saturating_sub(prev_total_up) as f64 / dt;
            let rate_down = total_down.saturating_sub(prev_total_down) as f64 / dt;
            let snapshot = TrafficSnapshot {
                timestamp_ms: chrono::Utc::now().timestamp_millis(),
                uptime_secs: start.elapsed().as_secs(),
                total_up,
                total_down,
                rate_up,
                rate_down,
            };
            if let Ok(json) = serde_json::to_vec(&snapshot) {
                let tmp = format!("{out_path}.tmp");
                if std::fs::write(&tmp, &json).is_ok() {
                    let _ = std::fs::rename(&tmp, out_path);
                }
            }
            prev_total_up = total_up;
            prev_total_down = total_down;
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

/// Enumerate the machine's unicast IPv4/IPv6 addresses. Direction is derived
/// from these addresses: a packet whose source is local is upload, a packet
/// whose destination is local is download. This is independent of WinDivert's
/// Outbound flag, which can be lost when another handle re-injects traffic.
fn local_addresses() -> Vec<IpAddr> {
    let mut table: *mut MIB_UNICASTIPADDRESS_TABLE = std::ptr::null_mut();
    let ret = unsafe { GetUnicastIpAddressTable(AF_UNSPEC, &mut table) };
    if ret.0 != 0 || table.is_null() {
        return Vec::new();
    }
    let mut addresses = Vec::new();
    unsafe {
        let table_ref = &*table;
        let base = table_ref.Table.as_ptr();
        for index in 0..table_ref.NumEntries as usize {
            let row = &*base.add(index);
            let socket_address = row.Address;
            match socket_address.si_family {
                AF_INET => {
                    let raw = socket_address.Ipv4.sin_addr.S_un.S_addr;
                    addresses.push(IpAddr::V4(Ipv4Addr::from(u32::from_be(raw))));
                }
                AF_INET6 => {
                    let bytes = socket_address.Ipv6.sin6_addr.u.Byte;
                    addresses.push(IpAddr::V6(Ipv6Addr::from(bytes)));
                }
                _ => {}
            }
        }
        FreeMibTable(table as *const c_void);
    }
    addresses
}

fn parse_addresses(packet: &[u8]) -> Option<(IpAddr, IpAddr)> {
    if packet.is_empty() {
        return None;
    }
    match packet[0] >> 4 {
        4 if packet.len() >= 20 => {
            let src = Ipv4Addr::new(packet[12], packet[13], packet[14], packet[15]);
            let dst = Ipv4Addr::new(packet[16], packet[17], packet[18], packet[19]);
            Some((IpAddr::V4(src), IpAddr::V4(dst)))
        }
        6 if packet.len() >= 40 => {
            let mut src = [0u8; 16];
            let mut dst = [0u8; 16];
            src.copy_from_slice(&packet[8..24]);
            dst.copy_from_slice(&packet[24..40]);
            Some((
                IpAddr::V6(Ipv6Addr::from(src)),
                IpAddr::V6(Ipv6Addr::from(dst)),
            ))
        }
        _ => None,
    }
}

/// Prefer the local-address classification. The WinDivert Outbound flag is
/// only a fallback for unusual packets (e.g. forwarded traffic).
fn packet_direction(packet: &[u8], address: &[u8; 256], local_ips: &[IpAddr]) -> bool {
    if let Some((src, dst)) = parse_addresses(packet) {
        let src_local = local_ips.contains(&src);
        let dst_local = local_ips.contains(&dst);
        if src_local != dst_local {
            return src_local;
        }
    }
    packet_is_outbound(address)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ipv4_packet(src: [u8; 4], dst: [u8; 4]) -> Vec<u8> {
        let mut packet = vec![0u8; 20];
        packet[0] = 0x45; // IPv4, IHL 5
        packet[12..16].copy_from_slice(&src);
        packet[16..20].copy_from_slice(&dst);
        packet
    }

    #[test]
    fn upload_direction_uses_local_source_address() {
        let local = vec![IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2))];
        let address = [0u8; 256];
        assert!(packet_direction(
            &ipv4_packet([10, 0, 0, 2], [8, 8, 8, 8]),
            &address,
            &local
        ));
    }

    #[test]
    fn download_direction_uses_local_destination_address() {
        let local = vec![IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2))];
        let address = [0u8; 256];
        assert!(!packet_direction(
            &ipv4_packet([8, 8, 8, 8], [10, 0, 0, 2]),
            &address,
            &local
        ));
    }

    #[test]
    fn win_divert_flag_is_used_when_addresses_are_unknown() {
        let mut address = [0u8; 256];
        address[8..12].copy_from_slice(&(1u32 << 17).to_le_bytes());
        assert!(packet_direction(
            &ipv4_packet([10, 0, 0, 2], [8, 8, 8, 8]),
            &address,
            &[]
        ));
    }
}
