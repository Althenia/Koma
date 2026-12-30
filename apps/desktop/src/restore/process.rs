//! Starting and stopping the runtime's process tree, and nothing else.
//!
//! On macOS the runtime leads its own process group, which Koma signals as a whole. On
//! Windows it runs in a job object that kills every member when Koma closes the job or
//! exits for any reason. A process from an earlier run is stopped only if it is still
//! the interpreter inside Koma's runtime folder.

use serde::{Deserialize, Serialize};
#[cfg(unix)]
use std::time::Instant;
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Child, Command},
    time::Duration,
};

/// What Koma writes to `runtime.json` while its runtime runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub pid: u32,
    pub program: PathBuf,
    pub port: u16,
}

pub struct Owned {
    child: Child,
    #[cfg(windows)]
    job: windows_sys::Win32::Foundation::HANDLE,
}

// The job handle is used only through &mut self or on drop.
unsafe impl Send for Owned {}

impl Owned {
    /// Spawns `command` as the head of a new process group (macOS) or job (Windows).
    pub fn spawn(mut command: Command) -> io::Result<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
            let child = command.spawn()?;
            Ok(Self { child })
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const CREATE_SUSPENDED: u32 = 0x0000_0004;
            let job = windows::job()?;
            command.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
            let child = match command.spawn() {
                Ok(child) => child,
                Err(e) => {
                    windows::close(job);
                    return Err(e);
                }
            };
            let mut owned = Self { child, job };
            windows::assign(owned.job, &owned.child)?;
            windows::resume(owned.child.id())?;
            let _ = &mut owned;
            Ok(owned)
        }
    }

    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Whether the head process is still running.
    pub fn running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Asks the tree to stop, waits up to `grace`, then kills what is left.
    pub fn stop(&mut self, grace: Duration) {
        #[cfg(unix)]
        {
            let group = self.child.id() as libc::pid_t;
            unsafe { libc::kill(-group, libc::SIGTERM) };
            let deadline = Instant::now() + grace;
            while Instant::now() < deadline && group_alive(group) {
                let _ = self.child.try_wait();
                std::thread::sleep(Duration::from_millis(50));
            }
            if group_alive(group) {
                unsafe { libc::kill(-group, libc::SIGKILL) };
            }
            let _ = self.child.wait();
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline && group_alive(group) {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        #[cfg(windows)]
        {
            let _ = grace;
            windows::terminate_job(self.job);
            let _ = self.child.wait();
        }
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        if self.running() {
            self.stop(Duration::from_secs(3));
        }
        #[cfg(unix)]
        {
            let group = self.child.id() as libc::pid_t;
            if group_alive(group) {
                unsafe { libc::kill(-group, libc::SIGKILL) };
            }
        }
        #[cfg(windows)]
        windows::close(self.job);
    }
}

#[cfg(unix)]
fn group_alive(group: libc::pid_t) -> bool {
    unsafe { libc::kill(-group, 0) == 0 }
}

/// The executable of a running process, if the OS reports it.
pub fn program_of(pid: u32) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        let length = unsafe {
            libc::proc_pidpath(pid as i32, buffer.as_mut_ptr().cast(), buffer.len() as u32)
        };
        if length <= 0 {
            return None;
        }
        buffer.truncate(length as usize);
        Some(PathBuf::from(String::from_utf8(buffer).ok()?))
    }
    #[cfg(windows)]
    {
        windows::program_of(pid)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        fs::read_link(format!("/proc/{pid}/exe")).ok()
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Stops the process a crashed Koma left behind, only if `record` names a process that
/// still runs the interpreter at `record.program` and that program lies inside `root`.
/// Returns whether a process was stopped.
pub fn reconcile(record: &Record, root: &Path) -> bool {
    let Ok(root) = fs::canonicalize(root) else {
        return false;
    };
    let Ok(program) = fs::canonicalize(&record.program) else {
        return false;
    };
    if !program.starts_with(&root) {
        return false;
    }
    let Some(running) = program_of(record.pid) else {
        return false;
    };
    if !same_file(&running, &program) {
        return false;
    }
    #[cfg(unix)]
    {
        let pid = record.pid as libc::pid_t;
        let group = unsafe { libc::getpgid(pid) };
        // Signal the group only if the runtime leads it, as Koma starts it.
        let target = if group == pid { -pid } else { pid };
        unsafe { libc::kill(target, libc::SIGTERM) };
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && unsafe { libc::kill(target, 0) } == 0 {
            std::thread::sleep(Duration::from_millis(50));
        }
        if unsafe { libc::kill(target, 0) } == 0 {
            unsafe { libc::kill(target, libc::SIGKILL) };
        }
        true
    }
    #[cfg(windows)]
    {
        windows::terminate(record.pid)
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

#[cfg(windows)]
mod windows {
    use std::{io, os::windows::io::AsRawHandle, path::PathBuf, process::Child};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First,
                Thread32Next,
            },
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
                SetInformationJobObject, TerminateJobObject,
            },
            Threading::{
                OpenProcess, OpenThread, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                PROCESS_TERMINATE, QueryFullProcessImageNameW, ResumeThread, THREAD_SUSPEND_RESUME,
                TerminateProcess,
            },
        },
    };

    pub fn job() -> io::Result<HANDLE> {
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            ) == 0
            {
                let error = io::Error::last_os_error();
                CloseHandle(job);
                return Err(error);
            }
            Ok(job)
        }
    }

    pub fn assign(job: HANDLE, child: &Child) -> io::Result<()> {
        if unsafe { AssignProcessToJobObject(job, child.as_raw_handle() as HANDLE) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// Resumes the threads of a process created suspended.
    pub fn resume(pid: u32) -> io::Result<()> {
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            if snapshot as isize == -1 {
                return Err(io::Error::last_os_error());
            }
            let mut entry: THREADENTRY32 = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
            let mut resumed = false;
            let mut more = Thread32First(snapshot, &mut entry) != 0;
            while more {
                if entry.th32OwnerProcessID == pid {
                    let thread = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID);
                    if !thread.is_null() {
                        ResumeThread(thread);
                        CloseHandle(thread);
                        resumed = true;
                    }
                }
                more = Thread32Next(snapshot, &mut entry) != 0;
            }
            CloseHandle(snapshot);
            if resumed {
                Ok(())
            } else {
                Err(io::Error::other(format!(
                    "process {pid} has no thread to resume"
                )))
            }
        }
    }

    pub fn terminate_job(job: HANDLE) {
        unsafe { TerminateJobObject(job, 1) };
    }

    pub fn close(job: HANDLE) {
        unsafe { CloseHandle(job) };
    }

    pub fn program_of(pid: u32) -> Option<PathBuf> {
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return None;
            }
            let mut buffer = vec![0u16; 32768];
            let mut length = buffer.len() as u32;
            let ok = QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                buffer.as_mut_ptr(),
                &mut length,
            );
            CloseHandle(process);
            if ok == 0 {
                return None;
            }
            buffer.truncate(length as usize);
            Some(PathBuf::from(String::from_utf16_lossy(&buffer)))
        }
    }

    pub fn terminate(pid: u32) -> bool {
        unsafe {
            let process = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if process.is_null() {
                return false;
            }
            let ok = TerminateProcess(process, 1) != 0;
            CloseHandle(process);
            ok
        }
    }
}
