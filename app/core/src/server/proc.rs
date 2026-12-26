//! Starting the supervisor's children (the model worker and the Piper voice): hidden, in a job that ends them
//! when the supervisor ends however it ends (`KillWithMe` in supervisor.py), and on Windows past a venv's
//! launcher (`direct_python` in launch.py: one process in Task Manager, not two).

use std::io;
use std::process::{Child, Command, ExitStatus};

use crate::launch::PYVENV_LAUNCHER;

// Simulate one failed spawn on the test's thread without exhausting the machine.
// Even a build with test-hooks has no switch for this.
#[cfg(test)]
thread_local! {
    pub(super) static REFUSE_THREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(super) fn start_thread(name: &str, run: impl FnOnce() + Send + 'static) -> io::Result<std::thread::JoinHandle<()>> {
    #[cfg(test)]
    if REFUSE_THREAD.replace(false) {
        return Err(io::Error::other(format!("{name} thread unavailable")));
    }
    std::thread::Builder::new()
        .name(name.into())
        .spawn(run)
        .map_err(|e| io::Error::new(e.kind(), format!("could not start {name}: {e}")))
}

/// Starts processes; on Windows each goes into one kill-on-close job.
pub struct Spawner {
    #[cfg(windows)]
    job: Option<crate::win::job::Job>,
}

impl Spawner {
    pub fn new() -> (Spawner, Option<String>) {
        #[cfg(windows)]
        {
            match crate::win::job::Job::kill_on_close() {
                Ok(job) => (Spawner { job: Some(job) }, None),
                Err(e) => (
                    Spawner { job: None },
                    Some(format!("no job object for the worker: {e}")),
                ),
            }
        }
        #[cfg(not(windows))]
        {
            (Spawner {}, None)
        }
    }

    /// Starts `cmd` hidden (and in the job). Returns the child and, when it could not be put in the job, why.
    pub fn spawn(&self, cmd: &mut Command) -> io::Result<(Child, Option<io::Error>)> {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            match &self.job {
                Some(job) => job.spawn(cmd, crate::win::CREATE_NO_WINDOW),
                None => Ok((cmd.creation_flags(crate::win::CREATE_NO_WINDOW).spawn()?, None)),
            }
        }
        #[cfg(not(windows))]
        {
            Ok((cmd.spawn()?, None))
        }
    }
}

/// `command` (whose first item is a Python interpreter) and the `__PYVENV_LAUNCHER__` value to start it with.
/// On Windows a venv's `Scripts\pythonw.exe` is swapped for the base interpreter its `pyvenv.cfg` names, with
/// the variable naming the venv's executable, so it runs as that venv. Elsewhere, outside a venv, or when the
/// base interpreter cannot be found, the command is unchanged.
pub fn direct_python(command: Vec<String>) -> (Vec<String>, Option<String>) {
    if !cfg!(windows) || command.is_empty() {
        return (command, None);
    }
    direct_python_with(command, &crate::launch::RealFiles)
}

pub fn direct_python_with(mut command: Vec<String>, fs: &impl crate::launch::Files) -> (Vec<String>, Option<String>) {
    let Some(first) = command.first().cloned() else {
        return (command, None);
    };
    match crate::launch::base_pythonw(&first, fs) {
        Some(base) if !base.eq_ignore_ascii_case(&first) => {
            command[0] = base;
            (command, Some(first))
        }
        _ => (command, None),
    }
}

/// A `Command` for `argv` (`argv[0]` the program), with the venv variable set or removed.
pub fn command(argv: &[String], venv: Option<&str>) -> Command {
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    match venv {
        Some(v) => cmd.env(PYVENV_LAUNCHER, v),
        None => cmd.env_remove(PYVENV_LAUNCHER),
    };
    cmd
}

/// The exit code as Python's `Popen.returncode` gives it: negative for a signal elsewhere than Windows.
pub fn exit_code(status: ExitStatus) -> i64 {
    if let Some(code) = status.code() {
        return i64::from(code);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            return -i64::from(sig);
        }
    }
    -1
}

/// A free port on 127.0.0.1 for the worker (`free_port`).
pub fn free_port() -> io::Result<u16> {
    Ok(std::net::TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port())
}

/// Opens a console file for a child's output (append), removing it first when it has grown past 2 MB.
pub fn console_file(path: &std::path::Path) -> Option<std::fs::File> {
    if std::fs::metadata(path).is_ok_and(|m| m.len() > 2_000_000) {
        let _ = std::fs::remove_file(path);
    }
    std::fs::OpenOptions::new().create(true).append(true).open(path).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    struct Fake(BTreeMap<String, String>);
    impl crate::launch::Files for Fake {
        fn exists(&self, path: &str) -> bool {
            self.0.contains_key(&path.replace('/', "\\"))
        }
        fn read(&self, path: &str) -> Option<String> {
            self.0.get(&path.replace('/', "\\")).cloned()
        }
    }

    #[test]
    fn a_venvs_launcher_is_skipped() {
        let fs = Fake(BTreeMap::from([
            (r"C:\K\venv\Scripts\pythonw.exe".to_string(), String::new()),
            (r"C:\K\venv\pyvenv.cfg".to_string(), "home = C:\\Py312\r\n".to_string()),
            (r"C:\Py312\pythonw.exe".to_string(), String::new()),
        ]));
        let (cmd, venv) = direct_python_with(vec![r"C:\K\venv\Scripts\pythonw.exe".into(), "k.py".into()], &fs);
        assert_eq!(cmd, vec![r"C:\Py312\pythonw.exe".to_string(), "k.py".into()]);
        assert_eq!(venv.as_deref(), Some(r"C:\K\venv\Scripts\pythonw.exe"));
        let (cmd, venv) = direct_python_with(vec![r"C:\Py312\pythonw.exe".into()], &fs);
        assert_eq!((cmd[0].as_str(), venv), (r"C:\Py312\pythonw.exe", None));
    }
}
