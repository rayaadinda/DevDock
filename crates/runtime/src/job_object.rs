use std::ffi::c_void;

use thiserror::Error;
use tracing::warn;
use windows::Win32::Foundation::{CloseHandle, HANDLE, STILL_ACTIVE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA,
    PROCESS_TERMINATE,
};
use windows::core::PCWSTR;

/// Errors raised when creating or managing a Windows Job Object.
#[derive(Debug, Error)]
pub enum JobError {
    #[error("failed to create Windows job object: {0}")]
    Create(#[source] windows::core::Error),
    #[error("failed to configure KILL_ON_JOB_CLOSE on job object: {0}")]
    Configure(#[source] windows::core::Error),
    #[error("failed to open process {pid} for job assignment: {source}")]
    OpenProcess {
        pid: u32,
        #[source]
        source: windows::core::Error,
    },
    #[error("failed to assign process {pid} to job object: {source}")]
    Assign {
        pid: u32,
        #[source]
        source: windows::core::Error,
    },
    #[error("failed to terminate job object: {0}")]
    Terminate(#[source] windows::core::Error),
}

/// RAII wrapper around a Win32 Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
///
/// Every process assigned to this job—and every child process it spawns—is
/// terminated automatically when `terminate()` is called or when `ProcessJob` drops.
#[derive(Debug)]
pub struct ProcessJob {
    raw_handle: isize,
}

impl ProcessJob {
    /// Creates an anonymous Win32 Job Object configured to kill all members on close.
    pub fn new() -> Result<Self, JobError> {
        let handle = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.map_err(JobError::Create)?;

        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

        let config_res = unsafe {
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast::<c_void>(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };

        if let Err(err) = config_res {
            unsafe {
                let _ = CloseHandle(handle);
            }
            return Err(JobError::Configure(err));
        }

        Ok(Self {
            raw_handle: handle.0 as isize,
        })
    }

    /// Assigns an existing process by PID into this job object.
    pub fn assign_pid(&self, pid: u32) -> Result<(), JobError> {
        let proc_handle = unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, false, pid) }
            .map_err(|source| JobError::OpenProcess { pid, source })?;

        let assign_res = unsafe { AssignProcessToJobObject(self.handle(), proc_handle) };
        unsafe {
            let _ = CloseHandle(proc_handle);
        }

        assign_res.map_err(|source| JobError::Assign { pid, source })
    }

    /// Immediately terminates all processes and descendants inside the job object.
    pub fn terminate(&self) -> Result<(), JobError> {
        unsafe { TerminateJobObject(self.handle(), 1) }.map_err(JobError::Terminate)
    }

    fn handle(&self) -> HANDLE {
        HANDLE(self.raw_handle as *mut c_void)
    }
}

impl Drop for ProcessJob {
    fn drop(&mut self) {
        if self.raw_handle == 0 {
            return;
        }
        let handle = self.handle();
        unsafe {
            if let Err(err) = CloseHandle(handle) {
                warn!(error = %err, "failed to close Windows job handle");
            }
        }
        self.raw_handle = 0;
    }
}

/// Returns `true` if `pid` still refers to an active Windows process.
pub fn is_pid_alive(pid: u32) -> bool {
    let Ok(proc_handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
    else {
        return false;
    };
    let mut exit_code = 0u32;
    let query_ok = unsafe { GetExitCodeProcess(proc_handle, &raw mut exit_code) }.is_ok();
    unsafe {
        let _ = CloseHandle(proc_handle);
    }

    query_ok && exit_code == STILL_ACTIVE.0 as u32
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::os::windows::process::CommandExt as _;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use windows::Win32::System::Threading::CREATE_NO_WINDOW;

    use super::*;

    #[test]
    fn job_object_kills_nested_child_tree_on_drop() {
        let job = ProcessJob::new().expect("create job object");

        // Spawn PowerShell, which starts a nested hidden PowerShell sleeper and prints its PID.
        let script = "$child = Start-Process powershell -ArgumentList '-NoProfile','-NonInteractive','-Command','Start-Sleep -Seconds 30' -PassThru -WindowStyle Hidden; Write-Output $child.Id; [Console]::Out.Flush(); Start-Sleep -Seconds 30";
        let mut parent = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()
            .expect("spawn parent test process");

        let parent_pid = parent.id();
        job.assign_pid(parent_pid)
            .expect("assign parent pid to job object");

        let stdout = parent.stdout.take().expect("captured stdout");
        let mut reader = BufReader::new(stdout);
        let mut pid_line = String::new();
        reader
            .read_line(&mut pid_line)
            .expect("read grandchild pid from stdout");

        let grandchild_pid: u32 = pid_line
            .trim()
            .parse()
            .expect("valid numeric grandchild PID");

        assert!(is_pid_alive(parent_pid), "parent should still be running");
        assert!(
            is_pid_alive(grandchild_pid),
            "grandchild should still be running"
        );

        // Dropping the Job Object closes the handle -> Windows kills parent AND grandchild.
        drop(job);

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline
            && (is_pid_alive(parent_pid) || is_pid_alive(grandchild_pid))
        {
            std::thread::sleep(Duration::from_millis(25));
        }

        let _ = parent.wait();
        assert!(
            !is_pid_alive(parent_pid),
            "parent PID {parent_pid} leaked after job drop"
        );
        assert!(
            !is_pid_alive(grandchild_pid),
            "grandchild PID {grandchild_pid} leaked after job drop"
        );
    }
}
