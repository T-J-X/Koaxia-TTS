//! The Job Object the server runs in: `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, so that when the app ends however
//! it ends (Quit, a crash, Task Manager) the server it started ends with it, and with it everything the server
//! started (the model worker and Piper). The supervisor puts its worker in a job of its own (`KillWithMe` in
//! `server/kafkatts/supervisor.py`): jobs nest (Windows 8 and later), so the worker is in both.

use std::io;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};

use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::Threading::{CREATE_SUSPENDED, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};

use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicAccountingInformation,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
};

use super::OwnedHandle;

/// A job whose processes end when it is closed (unless [`Job::release`]d first).
pub struct Job(OwnedHandle);

impl Job {
    pub fn kill_on_close() -> io::Result<Job> {
        // SAFETY: an unnamed job with default security; the handle is owned below and not inheritable.
        let job = Job(
            OwnedHandle::new(unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) })
                .ok_or_else(io::Error::last_os_error)?,
        );
        job.set_limits(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)?;
        Ok(job)
    }

    fn set_limits(&self, flags: u32) -> io::Result<()> {
        // SAFETY: a zeroed extended limit struct is valid; the size passed is its own.
        let ok = unsafe {
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = flags;
            SetInformationJobObject(
                self.0.raw(),
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// Puts a process just started into the job. What it starts from then on is in the job too.
    pub fn assign(&self, child: &std::process::Child) -> io::Result<()> {
        // SAFETY: both handles are open; the child's has PROCESS_ALL_ACCESS (we created it).
        let ok = unsafe { AssignProcessToJobObject(self.0.raw(), child.as_raw_handle()) };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// Starts `cmd` already in the job: suspended, put in the job, then resumed, so nothing it starts can
    /// escape the job. If it cannot be put in the job it still runs (the error is returned with it).
    pub fn spawn(&self, cmd: &mut Command, flags: u32) -> io::Result<(Child, Option<io::Error>)> {
        let mut refused = None;
        let child = spawn_suspended(cmd, flags, |child| {
            refused = self.assign(child).err();
            Ok(())
        })?;
        Ok((child, refused))
    }

    /// Like [`Job::spawn`], but a child that cannot join this job never runs.
    pub(crate) fn spawn_required(&self, cmd: &mut Command, flags: u32) -> io::Result<Child> {
        spawn_suspended(cmd, flags, |child| self.assign(child))
    }

    /// Ends every process in the job now.
    pub fn terminate(&self) -> io::Result<()> {
        // SAFETY: an open job handle.
        if unsafe { TerminateJobObject(self.0.raw(), 1) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// Closing the job no longer ends its processes (the installer's exit: the server is left running).
    pub fn release(&self) -> io::Result<()> {
        self.set_limits(0)
    }

    /// How many processes are in the job now.
    pub fn active_processes(&self) -> io::Result<u32> {
        // SAFETY: a zeroed accounting struct is valid; the size passed is its own.
        unsafe {
            let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = std::mem::zeroed();
            let ok = QueryInformationJobObject(
                self.0.raw(),
                JobObjectBasicAccountingInformation,
                (&raw mut info).cast(),
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                std::ptr::null_mut(),
            );
            if ok == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(info.ActiveProcesses)
            }
        }
    }
}

/// Keep the child suspended until the caller has accepted its job assignment.
fn spawn_suspended(cmd: &mut Command, flags: u32, assign: impl FnOnce(&Child) -> io::Result<()>) -> io::Result<Child> {
    let mut child = cmd.creation_flags(flags | CREATE_SUSPENDED).spawn()?;
    if let Err(error) = assign(&child).and_then(|()| resume(child.id())) {
        // Nothing can wait for a process left suspended here.
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    Ok(child)
}

/// Resumes the threads of a process started suspended (it has one, its first).
fn resume(pid: u32) -> io::Result<()> {
    // SAFETY: a thread snapshot read with a correctly sized entry; every handle opened here is owned and closed.
    unsafe {
        let snap =
            OwnedHandle::new(CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)).ok_or_else(io::Error::last_os_error)?;
        let mut entry: THREADENTRY32 = std::mem::zeroed();
        entry.dwSize = size_of::<THREADENTRY32>() as u32;
        let mut resumed = 0;
        let mut more = Thread32First(snap.raw(), &mut entry) != 0;
        while more {
            if entry.th32OwnerProcessID == pid
                && let Some(thread) = OwnedHandle::new(OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID))
                && ResumeThread(thread.raw()) != u32::MAX
            {
                resumed += 1;
            }
            more = Thread32Next(snap.raw(), &mut entry) != 0;
        }
        if resumed == 0 {
            Err(io::Error::other(format!("no thread of process {pid} could be resumed")))
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    use crate::win::CREATE_NO_WINDOW;

    /// A process that runs a while and starts a child of its own (cmd -> ping).
    fn long_runner() -> Child {
        Command::new("cmd.exe")
            .args(["/d", "/c", "ping -n 60 127.0.0.1 >nul"])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .expect("cmd.exe starts")
    }

    fn wait_gone(child: &mut Child) -> bool {
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until {
            if child.try_wait().expect("try_wait").is_some() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    #[test]
    fn closing_the_job_ends_its_processes_and_theirs() {
        let job = Job::kill_on_close().unwrap();
        let mut child = long_runner();
        job.assign(&child).unwrap();
        // cmd and the ping it starts (and the console host Windows gives cmd, which is in the job too).
        let until = Instant::now() + Duration::from_secs(5);
        while job.active_processes().unwrap() < 2 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(job.active_processes().unwrap() >= 2, "cmd and its child are in the job");
        drop(job);
        assert!(wait_gone(&mut child), "closing the job must end the process");
    }

    #[test]
    fn a_process_started_in_the_job_runs_and_ends_with_it() {
        let job = Job::kill_on_close().unwrap();
        let (mut child, refused) = job
            .spawn(
                Command::new("cmd.exe").args(["/d", "/c", "ping -n 60 127.0.0.1 >nul"]),
                CREATE_NO_WINDOW,
            )
            .unwrap();
        assert!(refused.is_none(), "{refused:?}");
        // It runs (resumed): it starts its ping, which is in the job from the start.
        let until = Instant::now() + Duration::from_secs(5);
        while job.active_processes().unwrap() < 2 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(job.active_processes().unwrap() >= 2);
        assert!(child.try_wait().unwrap().is_none());
        drop(job);
        assert!(wait_gone(&mut child));
    }

    #[test]
    fn a_required_job_runs_the_child_only_after_assignment() {
        let job = Job::kill_on_close().unwrap();
        let mut cmd = Command::new("cmd.exe");
        cmd.args(["/d", "/c", "exit 7"]);
        let mut child = job.spawn_required(&mut cmd, CREATE_NO_WINDOW).unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(7));

        let mut pid = None;
        let result = spawn_suspended(&mut cmd, CREATE_NO_WINDOW, |child| {
            pid = Some(child.id());
            Err(io::Error::from(io::ErrorKind::PermissionDenied))
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        let pid = pid.expect("the child was started suspended");
        assert!(!crate::win::process::list().iter().any(|p| p.pid == pid));
    }

    #[test]
    fn terminate_ends_them_and_release_keeps_them() {
        let job = Job::kill_on_close().unwrap();
        let mut child = long_runner();
        job.assign(&child).unwrap();
        job.terminate().unwrap();
        assert!(wait_gone(&mut child));

        let job = Job::kill_on_close().unwrap();
        let mut child = Command::new("ping.exe")
            .args(["-n", "60", "127.0.0.1"])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        job.assign(&child).unwrap();
        job.release().unwrap();
        drop(job);
        std::thread::sleep(Duration::from_millis(500));
        assert!(
            child.try_wait().unwrap().is_none(),
            "a released job leaves its processes running"
        );
        child.kill().unwrap();
        let _ = child.wait();
    }
}
