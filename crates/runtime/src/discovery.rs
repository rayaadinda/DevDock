use std::collections::HashMap;
use std::path::Path;

use devdock_core::DiscoveredProcess;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use tracing::warn;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};

use crate::ports::list_listening_tcp_ports;

/// Scans active listening TCP ports across Windows and enriches each owning process.
pub fn discover_running_services() -> Vec<DiscoveredProcess> {
    let entries = list_listening_tcp_ports();
    let self_pid = std::process::id();

    let mut ports_by_pid: HashMap<u32, Vec<u16>> = HashMap::new();
    for entry in entries {
        if entry.pid <= 4 || entry.pid == self_pid {
            continue;
        }
        let list = ports_by_pid.entry(entry.pid).or_default();
        if !list.contains(&entry.port) {
            list.push(entry.port);
        }
    }

    if ports_by_pid.is_empty() {
        return Vec::new();
    }

    let Ok(mut sys) = System::new() else {
        return Vec::new();
    };
    let target_pids: Vec<Pid> = ports_by_pid.keys().copied().map(Pid::from_u32).collect();
    let refresh_kind = ProcessRefreshKind::nothing()
        .with_memory()
        .with_cpu()
        .with_cmd(UpdateKind::OnlyIfNotSet)
        .with_cwd(UpdateKind::OnlyIfNotSet)
        .with_exe(UpdateKind::OnlyIfNotSet);
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&target_pids), true, refresh_kind);

    let mut discovered = Vec::with_capacity(ports_by_pid.len());
    for (pid, mut ports) in ports_by_pid {
        ports.sort_unstable();
        let sys_pid = Pid::from_u32(pid);
        let item = if let Some(proc_info) = sys.process(sys_pid) {
            let name = proc_info.name().to_string_lossy().into_owned();
            let command_line = proc_info
                .cmd()
                .iter()
                .map(|part| part.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" ");
            let exe_path = proc_info.exe().map(Path::to_path_buf);
            let cwd = proc_info.cwd().map(Path::to_path_buf);
            let ram_mb = proc_info.memory() as f32 / (1024.0 * 1024.0);
            let cpu_pct = proc_info.cpu_usage();

            DiscoveredProcess::new(pid, name)
                .with_ports(ports)
                .with_command_line(command_line)
                .with_exe_path(exe_path)
                .with_cwd(cwd)
                .with_ram_mb(ram_mb)
                .with_cpu_pct(cpu_pct)
        } else {
            DiscoveredProcess::new(pid, format!("PID {pid}")).with_ports(ports)
        };
        discovered.push(item);
    }

    discovered.sort_by(|a, b| {
        a.ports
            .first()
            .copied()
            .unwrap_or(u16::MAX)
            .cmp(&b.ports.first().copied().unwrap_or(u16::MAX))
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
            .then_with(|| a.pid.cmp(&b.pid))
    });

    discovered
}

/// Forcefully terminates an external Windows process by PID.
pub fn kill_process_by_pid(pid: u32) -> Result<(), String> {
    if pid <= 4 || pid == std::process::id() {
        return Err(format!("refusing to terminate protected PID {pid}"));
    }

    let handle = match unsafe { OpenProcess(PROCESS_TERMINATE, false, pid) } {
        Ok(h) => h,
        Err(err) => return Err(format!("failed to open PID {pid}: {err}")),
    };

    let res = unsafe { TerminateProcess(handle, 1) };
    unsafe {
        let _ = CloseHandle(handle);
    }

    if let Err(err) = res {
        warn!(pid, error = %err, "TerminateProcess failed");
        return Err(format!("failed to terminate PID {pid}: {err}"));
    }

    Ok(())
}
