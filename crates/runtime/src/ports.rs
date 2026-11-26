use std::collections::HashSet;

use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID, MIB_TCPROW_OWNER_PID,
    MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};

/// Active local TCP listener entry reported by Windows IP Helper.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TcpListenerEntry {
    pub port: u16,
    pub pid: u32,
    pub is_ipv6: bool,
}

impl TcpListenerEntry {
    /// Creates a `TcpListenerEntry` explicitly.
    pub fn new(port: u16, pid: u32, is_ipv6: bool) -> Self {
        Self { port, pid, is_ipv6 }
    }
}

/// Scans IPv4 and IPv6 listening TCP sockets with their owning process IDs.
pub fn list_listening_tcp_ports() -> Vec<TcpListenerEntry> {
    let mut results = Vec::new();
    let mut seen = HashSet::new();

    collect_ipv4_listeners(&mut results, &mut seen);
    collect_ipv6_listeners(&mut results, &mut seen);

    results.sort_by_key(|entry| (entry.port, entry.pid, entry.is_ipv6));
    results
}

fn collect_ipv4_listeners(out: &mut Vec<TcpListenerEntry>, seen: &mut HashSet<(u16, u32, bool)>) {
    let Some((buf, bytes_len)) = fetch_tcp_table_buffer(AF_INET.0 as u32) else {
        return;
    };

    let header_offset = std::mem::offset_of!(MIB_TCPTABLE_OWNER_PID, table);
    let row_size = std::mem::size_of::<MIB_TCPROW_OWNER_PID>();
    if bytes_len < header_offset {
        return;
    }

    let table_ptr = buf.as_ptr().cast::<MIB_TCPTABLE_OWNER_PID>();
    let num_entries =
        unsafe { std::ptr::addr_of!((*table_ptr).dwNumEntries).read_unaligned() } as usize;
    let max_rows = (bytes_len - header_offset) / row_size;
    let count = num_entries.min(max_rows);

    let rows_ptr = unsafe {
        buf.as_ptr()
            .cast::<u8>()
            .add(header_offset)
            .cast::<MIB_TCPROW_OWNER_PID>()
    };
    let rows = unsafe { std::slice::from_raw_parts(rows_ptr, count) };

    for row in rows {
        let port = u16::from_be((row.dwLocalPort & 0xFFFF) as u16);
        let pid = row.dwOwningPid;
        if port != 0 && pid != 0 && seen.insert((port, pid, false)) {
            out.push(TcpListenerEntry::new(port, pid, false));
        }
    }
}

fn collect_ipv6_listeners(out: &mut Vec<TcpListenerEntry>, seen: &mut HashSet<(u16, u32, bool)>) {
    let Some((buf, bytes_len)) = fetch_tcp_table_buffer(AF_INET6.0 as u32) else {
        return;
    };

    let header_offset = std::mem::offset_of!(MIB_TCP6TABLE_OWNER_PID, table);
    let row_size = std::mem::size_of::<MIB_TCP6ROW_OWNER_PID>();
    if bytes_len < header_offset {
        return;
    }

    let table_ptr = buf.as_ptr().cast::<MIB_TCP6TABLE_OWNER_PID>();
    let num_entries =
        unsafe { std::ptr::addr_of!((*table_ptr).dwNumEntries).read_unaligned() } as usize;
    let max_rows = (bytes_len - header_offset) / row_size;
    let count = num_entries.min(max_rows);

    let rows_ptr = unsafe {
        buf.as_ptr()
            .cast::<u8>()
            .add(header_offset)
            .cast::<MIB_TCP6ROW_OWNER_PID>()
    };
    let rows = unsafe { std::slice::from_raw_parts(rows_ptr, count) };

    for row in rows {
        let port = u16::from_be((row.dwLocalPort & 0xFFFF) as u16);
        let pid = row.dwOwningPid;
        if port != 0 && pid != 0 && seen.insert((port, pid, true)) {
            out.push(TcpListenerEntry::new(port, pid, true));
        }
    }
}

fn fetch_tcp_table_buffer(family: u32) -> Option<(Vec<u64>, usize)> {
    let mut size_bytes = 0u32;
    let first = unsafe {
        GetExtendedTcpTable(
            None,
            &raw mut size_bytes,
            false,
            family,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        )
    };
    if first != ERROR_INSUFFICIENT_BUFFER.0 && first != NO_ERROR.0 {
        return None;
    }
    if size_bytes == 0 {
        return None;
    }

    // Retry briefly if new sockets opened between size query and data copy.
    for _ in 0..3 {
        let word_len = (size_bytes as usize).div_ceil(std::mem::size_of::<u64>()) + 16;
        let mut buffer = vec![0u64; word_len];
        let mut actual_bytes = (buffer.len() * std::mem::size_of::<u64>()) as u32;
        let status = unsafe {
            GetExtendedTcpTable(
                Some(buffer.as_mut_ptr().cast()),
                &raw mut actual_bytes,
                false,
                family,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if status == NO_ERROR.0 {
            return Some((buffer, actual_bytes as usize));
        }
        if status == ERROR_INSUFFICIENT_BUFFER.0 {
            size_bytes = actual_bytes.max(size_bytes.saturating_mul(2));
            continue;
        }
        return None;
    }

    None
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    #[test]
    fn detects_ephemeral_tcp_listener_owned_by_current_process() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let port = listener.local_addr().expect("local addr").port();
        let my_pid = std::process::id();

        let entries = list_listening_tcp_ports();
        assert!(
            entries
                .iter()
                .any(|entry| entry.port == port && entry.pid == my_pid),
            "expected listening port {port} for PID {my_pid}"
        );
    }
}
