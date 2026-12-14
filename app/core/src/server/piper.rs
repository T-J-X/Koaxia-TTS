//! Kafka's Piper voice, which speaks whenever the model worker cannot: run in a process of its own
//! (`python -m kafkatts.piper_proc`, which is supervisor.py's `PiperFallback` unchanged), because Piper and
//! espeak-ng are GPL-3.0 and never linked into the exe. Lines go over its stdin as JSON, frames come back on its
//! stdout (the protocol is in `server/kafkatts/piper_proc.py`).

use std::io::{self, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};

use super::log::Log;
use super::proc::{self, Spawner};
use super::pyjson::Json;

/// What a line in Piper came to.
#[derive(Debug, PartialEq)]
pub enum Said {
    /// Said whole: this many 24 kHz samples.
    Samples(u64),
    /// The caller hung up (`Cancelled`).
    Cancelled,
    /// It failed; the caller's line ends without its end frame.
    Failed(String),
}

struct Running {
    child: Arc<Mutex<Child>>,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Drop for Running {
    fn drop(&mut self) {
        let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Running {
    fn exit_code(&self) -> Option<i64> {
        let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
        child.try_wait().ok().flatten().map(proc::exit_code)
    }
}

/// Ends the Piper process if what is asked of it takes longer than `limit` (a process that hangs, or a stream
/// out of step, would otherwise hold the voice for ever). Dropping the guard in time keeps it.
struct Deadline(Option<mpsc::Sender<()>>);

impl Deadline {
    fn new(child: &Arc<Mutex<Child>>, limit: Duration) -> Deadline {
        let (tx, rx) = mpsc::channel::<()>();
        let child = child.clone();
        let _ = std::thread::Builder::new()
            .name("kafkatts-piper-deadline".into())
            .spawn(move || {
                if let Err(mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(limit) {
                    let _ = child.lock().unwrap_or_else(|e| e.into_inner()).kill();
                }
            });
        Deadline(Some(tx))
    }
}

impl Drop for Deadline {
    fn drop(&mut self) {
        if let Some(tx) = self.0.take() {
            let _ = tx.send(());
        }
    }
}

/// The longest a line may take in Piper (many times real time: a 600-character line takes a few seconds).
const LINE_LIMIT: Duration = Duration::from_secs(60);
/// The longest Piper may take to load and say its warm-up line.
const LOAD_LIMIT: Duration = Duration::from_secs(180);

pub struct Piper {
    model: Option<PathBuf>,
    python: String,
    cwd: PathBuf,
    console: Option<PathBuf>,
    /// "off", "idle", "loading", "ready" or "error", and the error.
    state: Mutex<(&'static str, Option<String>)>,
    /// The process, one line at a time.
    proc: Mutex<Option<Running>>,
    next_id: Mutex<u64>,
    /// A load is under way (one at a time: a second would end the process the first just started).
    loading: std::sync::atomic::AtomicBool,
    log: Arc<Log>,
    spawner: Arc<Spawner>,
}

/// The longest message the process may send (a frame of a sentence is far smaller).
const MAX_MESSAGE: u32 = 16 << 20;

fn read_message(r: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len);
    if len > MAX_MESSAGE {
        return Err(io::Error::other("a message from Piper is too long"));
    }
    let mut buf = vec![0u8; len as usize];
    r.read_exact(&mut buf)?;
    Ok(buf)
}

impl Piper {
    pub fn new(
        model: Option<PathBuf>,
        python: String,
        cwd: PathBuf,
        console: Option<PathBuf>,
        log: Arc<Log>,
        spawner: Arc<Spawner>,
    ) -> Piper {
        let state = match model {
            Some(_) => ("idle", None),
            None => ("off", Some("no Piper voice given (--piper)".to_string())),
        };
        Piper {
            model,
            python,
            cwd,
            console,
            state: Mutex::new(state),
            proc: Mutex::new(None),
            next_id: Mutex::new(0),
            loading: std::sync::atomic::AtomicBool::new(false),
            log,
            spawner,
        }
    }

    fn lock_state(&self) -> MutexGuard<'_, (&'static str, Option<String>)> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Its state. A process that ended while idle is seen here (not only at the next line): the state goes back
    /// to "loading" and [`Piper::needs_restart`] says so.
    pub fn state(&self) -> &'static str {
        let state = self.lock_state().0;
        if state != "ready" {
            return state;
        }
        // Busy saying a line: it runs.
        let Ok(mut slot) = self.proc.try_lock() else {
            return state;
        };
        let Some(code) = slot.as_ref().and_then(Running::exit_code) else {
            return state;
        };
        *slot = None;
        let why = format!("the Piper process stopped (exit code {code})");
        self.log.error(&format!("{why}: starting it again"));
        self.set_state("loading", Some(why));
        "loading"
    }

    pub fn error(&self) -> Option<String> {
        self.lock_state().1.clone()
    }

    fn set_state(&self, state: &'static str, error: Option<String>) {
        *self.lock_state() = (state, error);
    }

    /// Starts the process and waits for it to say it is ready, which it says only after its warm-up line
    /// (so the first real line never queues behind the warm-up).
    pub fn load(&self) {
        let Some(model) = &self.model else {
            return;
        };
        self.loading
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.load_now(model);
        self.loading
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }

    fn load_now(&self, model: &std::path::Path) {
        self.set_state("loading", self.error());
        let started = Instant::now();
        let mut slot = self.proc.lock().unwrap_or_else(|e| e.into_inner());
        *slot = None;
        match self.start(model) {
            Ok(running) => {
                *slot = Some(running);
                self.set_state("ready", None);
                self.log.info(&format!(
                    "Piper fallback voice ready in {:.1} s ({})",
                    started.elapsed().as_secs_f64(),
                    model.display()
                ));
            }
            Err(e) => {
                self.log
                    .error(&format!("the Piper fallback voice did not load: {e}"));
                self.set_state("error", Some(e));
            }
        }
    }

    fn start(&self, model: &std::path::Path) -> Result<Running, String> {
        let argv = vec![
            self.python.clone(),
            "-m".to_string(),
            "kafkatts.piper_proc".to_string(),
            "--piper".to_string(),
            model.display().to_string(),
        ];
        let (argv, venv) = proc::direct_python(argv);
        let mut cmd = proc::command(&argv, venv.as_deref());
        cmd.current_dir(&self.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        match self.console.as_deref().and_then(proc::console_file) {
            Some(f) => cmd.stderr(Stdio::from(f)),
            None => cmd.stderr(Stdio::null()),
        };
        let (mut child, refused) = self
            .spawner
            .spawn(&mut cmd)
            .map_err(|e| format!("OSError: could not start {}: {e}", argv[0]))?;
        if let Some(e) = refused {
            self.log.error(&format!(
                "could not tie the Piper voice to this process: {e}"
            ));
        }
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            return Err("OSError: no pipes to the Piper process".into());
        };
        let mut running = Running {
            child: Arc::new(Mutex::new(child)),
            stdin,
            stdout: BufReader::new(stdout),
        };
        let deadline = Deadline::new(&running.child, LOAD_LIMIT);
        let hello = read_message(&mut running.stdout);
        drop(deadline);
        let hello = hello.map_err(|e| {
            let code = running.exit_code();
            match code {
                Some(c) => format!("the Piper process stopped (exit code {c}) before it was ready"),
                None => format!("OSError: {e}"),
            }
        })?;
        let hello = Json::parse(&String::from_utf8_lossy(&hello))
            .map_err(|e| format!("ValueError: {e}"))?;
        match hello.get("state").and_then(Json::as_str) {
            Some("ready") => Ok(running),
            _ => Err(hello
                .get("error")
                .map(Json::py_str)
                .unwrap_or_else(|| "the Piper voice did not load".into())),
        }
    }

    /// Says cleaned `text` at `speed`, a sentence at a time, passing each frame (length and samples, as the
    /// bridge reads them) to `write`. Between frames `alive` is asked whether the caller is still there.
    pub fn say(
        &self,
        text: &str,
        speed: f64,
        write: &mut dyn FnMut(&[u8]) -> io::Result<()>,
        alive: &dyn Fn() -> bool,
    ) -> Said {
        let mut slot = self.proc.lock().unwrap_or_else(|e| e.into_inner());
        let Some(running) = slot.as_mut() else {
            return Said::Failed("the Piper voice is not running".into());
        };
        let id = {
            let mut n = self.next_id.lock().unwrap_or_else(|e| e.into_inner());
            *n += 1;
            *n
        };
        let request = Json::obj()
            .with("id", id)
            .with("text", text)
            .with("speed", speed);
        let deadline = Deadline::new(&running.child, LINE_LIMIT);
        let outcome = (|| -> io::Result<Said> {
            running
                .stdin
                .write_all(format!("{}\n", request.dumps()).as_bytes())?;
            running.stdin.flush()?;
            let mut hung_up = false;
            let mut sent: u64 = 0;
            loop {
                let mut len = [0u8; 4];
                running.stdout.read_exact(&mut len)?;
                let n = u32::from_le_bytes(len);
                if n == 0 {
                    break;
                }
                if n > MAX_MESSAGE {
                    return Err(io::Error::other("a frame from Piper is too long"));
                }
                let mut frame = Vec::with_capacity(4 + n as usize);
                frame.extend_from_slice(&len);
                frame.resize(4 + n as usize, 0);
                running.stdout.read_exact(&mut frame[4..])?;
                if hung_up {
                    continue; // asked to stop: what was already on its way is dropped
                }
                if !alive() || write(&frame).is_err() {
                    hung_up = true;
                    let cancel = Json::obj().with("cancel", id);
                    running
                        .stdin
                        .write_all(format!("{}\n", cancel.dumps()).as_bytes())?;
                    running.stdin.flush()?;
                    continue;
                }
                sent += u64::from(n / 2);
            }
            let status = read_message(&mut running.stdout)?;
            let status =
                Json::parse(&String::from_utf8_lossy(&status)).map_err(io::Error::other)?;
            Ok(
                if hung_up || status.get("cancelled").is_some_and(Json::truthy) {
                    Said::Cancelled
                } else if status.get("ok").is_some_and(Json::truthy) {
                    Said::Samples(sent)
                } else {
                    Said::Failed(status.get("error").map(Json::py_str).unwrap_or_default())
                },
            )
        })();
        drop(deadline);
        match outcome {
            Ok(said) => said,
            Err(e) => {
                // The process is gone or out of step: end it and start a fresh one for the next line.
                let code = running.exit_code();
                *slot = None;
                drop(slot);
                let why = match code {
                    Some(c) => format!("the Piper process stopped (exit code {c})"),
                    None => format!("the Piper process failed: {e}"),
                };
                self.log.error(&format!("{why}: starting it again"));
                self.set_state("loading", Some(why.clone()));
                Said::Failed(why)
            }
        }
    }

    /// After a failed line: whether the process must be started again (`say` left it down).
    pub fn needs_restart(&self) -> bool {
        self.model.is_some()
            && self.state() == "loading"
            && self.proc.try_lock().is_ok_and(|slot| slot.is_none())
            && !self.loading.swap(true, std::sync::atomic::Ordering::SeqCst)
    }

    pub fn stop(&self) {
        *self.proc.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}
