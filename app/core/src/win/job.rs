//! The Job Object the server runs in: `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, so that when the app ends however
//! it ends (Quit, a crash, Task Manager) the server it started ends with it, and with it everything the server
//! started (the model worker and Piper). The supervisor puts its worker in a job of its own (`KillWithMe` in
//! `server/kafkatts/supervisor.py`): jobs nest (Windows 8 and later), so the worker is in both.

use std::io;
use std::os::windows::io::AsRawHandle;

use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
    QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
};

use super::OwnedHandle;

/// A job whose processes end when it is closed (unless [`Job::release`]d first).
pub struct Job(OwnedHandle);

impl Job {
    pub fn kill_on_close() -> io::Result<Job> {
        // SAFETY: an unnamed job with default security; the handle is owned below and not inheritable.
        let job = Job(OwnedHandle::new(unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) }).ok_or_else(io::Error::last_os_error)?);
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
        if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    /// Puts a process just started into the job. What it starts from then on is in the job too.
    pub fn assign(&self, child: &std::process::Child) -> io::Result<()> {
        // SAFETY: both handles are open; the child's has PROCESS_ALL_ACCESS (we created it).
        let ok = unsafe { AssignProcessToJobObject(self.0.raw(), child.as_raw_handle()) };
        if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    /// Ends every process in the job now.
    pub fn terminate(&self) -> io::Result<()> {
        // SAFETY: an open job handle.
        if unsafe { TerminateJobObject(self.0.raw(), 1) } == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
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
            if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(info.ActiveProcesses) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command};
    use std::time::{Duration, Instant};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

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
    fn terminate_ends_them_and_release_keeps_them() {
        let job = Job::kill_on_close().unwrap();
        let mut child = long_runner();
        job.assign(&child).unwrap();
        job.terminate().unwrap();
        assert!(wait_gone(&mut child));

        let job = Job::kill_on_close().unwrap();
        let mut child = Command::new("ping.exe").args(["-n", "60", "127.0.0.1"]).creation_flags(CREATE_NO_WINDOW).spawn().unwrap();
        job.assign(&child).unwrap();
        job.release().unwrap();
        drop(job);
        std::thread::sleep(Duration::from_millis(500));
        assert!(child.try_wait().unwrap().is_none(), "a released job leaves its processes running");
        child.kill().unwrap();
        let _ = child.wait();
    }
}
