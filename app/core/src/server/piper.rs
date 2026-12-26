//! The backup process speaks whenever the model worker cannot. Both programs use the same protocol
//! (server/kafkatts/piper_proc.py and [`super::backup`]). The GPL phonemizer is never linked into the app.

use std::io::{self, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};

use super::frames::MAX_FRAME_SAMPLES;
use super::log::Log;
use super::proc::{self, Spawner};
use super::pyjson::Json;
use super::timings::Timings;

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

fn start_thread(name: &str, run: impl FnOnce() + Send + 'static) -> io::Result<()> {
    #[cfg(all(test, unix))]
    if tests::REFUSE_THREAD.replace(false) {
        return Err(io::Error::other("thread unavailable"));
    }
    std::thread::Builder::new().name(name.into()).spawn(run)?;
    Ok(())
}

/// Ends the Piper process if what is asked of it takes longer than `limit` (a process that hangs, or a stream
/// out of step, would otherwise hold the voice for ever). Dropping the guard in time keeps it.
struct Deadline(Option<mpsc::Sender<()>>);

impl Deadline {
    fn new(child: &Arc<Mutex<Child>>, limit: Duration) -> io::Result<Deadline> {
        let (tx, rx) = mpsc::channel::<()>();
        let child = child.clone();
        start_thread("kafkatts-piper-deadline", move || {
            if let Err(mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(limit) {
                let _ = child.lock().unwrap_or_else(|e| e.into_inner()).kill();
            }
        })?;
        Ok(Deadline(Some(tx)))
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

struct State {
    /// "off", "idle", "loading", "ready" or "error".
    name: &'static str,
    error: Option<String>,
    /// How many starts in a row came to nothing (it did not load, or ended soon after), and when the next is due.
    failures: u32,
    retry_at: Option<Instant>,
    /// Since when it is ready (the last time it was).
    ready_at: Option<Instant>,
}

/// The program and fixed arguments for the kit's backup voice. Only the interpreter needs
/// the venv launcher adjustment. Neither path goes through a shell.
pub enum Program {
    Python(String),
    Native(PathBuf),
}

impl Program {
    fn command(&self, model: &std::path::Path) -> std::process::Command {
        let mut cmd = match self {
            Self::Python(python) => {
                let (argv, venv) = proc::direct_python(vec![python.clone(), "-m".into(), "kafkatts.piper_proc".into()]);
                proc::command(&argv, venv.as_deref())
            }
            Self::Native(exe) => {
                let mut cmd = std::process::Command::new(exe);
                cmd.arg(crate::launch::BACKUP_VOICE_ARG);
                cmd
            }
        };
        cmd.arg("--piper").arg(model);
        cmd
    }
}

pub struct Piper {
    model: Option<PathBuf>,
    program: Program,
    cwd: PathBuf,
    console: Option<PathBuf>,
    state: Mutex<State>,
    /// The process, one line at a time.
    proc: Mutex<Option<Running>>,
    /// The same process from the moment it runs, for [`Piper::stop`]: a load or a line holds `proc` until it is done.
    current: Mutex<Option<Arc<Mutex<Child>>>>,
    stopping: AtomicBool,
    next_id: Mutex<u64>,
    /// A load is under way (one at a time: a second would end the process the first just started).
    loading: AtomicBool,
    /// After a failed load the next try waits this long, doubling up to the second (as the model worker's restarts).
    restart: (Duration, Duration),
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

/// Read one reply through its status, even when the caller left. A late cancellation can
/// cross a successful reply, so compare the child's count with all samples received.
fn read_reply(
    stdout: &mut impl Read,
    stdin: &mut impl Write,
    id: u64,
    write: &mut dyn FnMut(&[u8]) -> io::Result<()>,
    alive: &dyn Fn() -> bool,
) -> io::Result<Said> {
    let mut hung_up = false;
    let mut samples = 0u64;
    let mut frame = Vec::new();
    loop {
        let mut len = [0u8; 4];
        stdout.read_exact(&mut len)?;
        let n = u32::from_le_bytes(len);
        if n == 0 {
            break;
        }
        if !n.is_multiple_of(2) || n as usize > MAX_FRAME_SAMPLES * 2 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid Piper frame length"));
        }
        frame.resize(4 + n as usize, 0);
        frame[..4].copy_from_slice(&len);
        stdout.read_exact(&mut frame[4..])?;
        samples += u64::from(n / 2);
        if !hung_up && (!alive() || write(&frame).is_err()) {
            hung_up = true;
            let cancel = Json::obj().with("cancel", id);
            writeln!(stdin, "{}", cancel.dumps())?;
            stdin.flush()?;
        }
    }
    let status = read_message(stdout)?;
    let status = Json::parse(std::str::from_utf8(&status).map_err(io::Error::other)?).map_err(io::Error::other)?;
    let said = match (
        status.get("ok"),
        status.get("samples"),
        status.get("cancelled"),
        status.get("error"),
    ) {
        (Some(Json::Bool(true)), Some(Json::Int(n)), None, None) if u64::try_from(*n) == Ok(samples) => {
            Said::Samples(samples)
        }
        (Some(Json::Bool(false)), None, Some(Json::Bool(true)), None) => Said::Cancelled,
        (Some(Json::Bool(false)), None, None, Some(Json::Str(why))) => Said::Failed(why.clone()),
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid Piper line status or sample count",
            ));
        }
    };
    Ok(if hung_up { Said::Cancelled } else { said })
}

impl Piper {
    pub fn new(
        model: Option<PathBuf>,
        program: Program,
        cwd: PathBuf,
        console: Option<PathBuf>,
        log: Arc<Log>,
        spawner: Arc<Spawner>,
        t: &Timings,
    ) -> Piper {
        let (name, error) = match model {
            Some(_) => ("idle", None),
            None => ("off", Some("no Piper voice given (--piper)".to_string())),
        };
        Piper {
            model,
            program,
            cwd,
            console,
            state: Mutex::new(State {
                name,
                error,
                failures: 0,
                retry_at: None,
                ready_at: None,
            }),
            proc: Mutex::new(None),
            current: Mutex::new(None),
            stopping: AtomicBool::new(false),
            next_id: Mutex::new(0),
            loading: AtomicBool::new(false),
            restart: (t.restart_first, t.restart_max),
            log,
            spawner,
        }
    }

    fn lock_state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn lock_current(&self) -> MutexGuard<'_, Option<Arc<Mutex<Child>>>> {
        self.current.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    /// Its state. A process that ended while idle is seen here (not only at the next line): the state goes back
    /// to "loading", or to "error" until its next start is due ([`Piper::needs_restart`]).
    pub fn state(&self) -> &'static str {
        let state = self.lock_state().name;
        if state != "ready" || self.stopping() {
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
        self.ended(format!("the Piper process stopped (exit code {code})"))
    }

    /// It ended by itself, and `why`: it is started again at once. But one that ends soon after each start (sooner than
    /// the first wait) waits longer and longer, as one that does not load: every start takes a second or two of the CPU.
    /// Returns its state.
    fn ended(&self, why: String) -> &'static str {
        let (first, max) = self.restart;
        let mut state = self.lock_state();
        let wait = if state.ready_at.is_none_or(|at| at.elapsed() >= first) {
            state.failures = 0;
            Duration::ZERO
        } else {
            state.failures += 1;
            match state.failures {
                1 => Duration::ZERO,
                n => first.saturating_mul(1 << (n - 2).min(16)).min(max),
            }
        };
        let when = if wait.is_zero() {
            String::new()
        } else {
            format!(" in {} s", wait.as_secs_f64())
        };
        state.name = if wait.is_zero() { "loading" } else { "error" };
        state.retry_at = (!wait.is_zero()).then(|| Instant::now() + wait);
        state.error = Some(why.clone());
        let name = state.name;
        drop(state);
        self.log.error(&format!("{why}: starting it again{when}"));
        name
    }

    pub fn error(&self) -> Option<String> {
        self.lock_state().error.clone()
    }

    fn set_state(&self, name: &'static str, error: Option<String>) {
        let mut state = self.lock_state();
        (state.name, state.error) = (name, error);
    }

    /// The initial load and every retry use the same backoff, even if no thread could be started.
    pub(super) fn load_in_background(self: &Arc<Self>) {
        if self.model.is_none() {
            return;
        }
        let piper = self.clone();
        if let Err(e) = start_thread("kafkatts-piper", move || piper.load()) {
            self.load_failed(format!("could not start the Piper loading thread: {e}"));
        }
    }

    /// Starts the process and waits for it to say it is ready, which it says only after its warm-up line
    /// (so the first real line never queues behind the warm-up).
    pub fn load(&self) {
        let Some(model) = &self.model else {
            return;
        };
        self.loading.store(true, Ordering::SeqCst);
        if !self.stopping()
            && let Err(e) = self.load_now(model)
        {
            self.load_failed(e);
            return;
        }
        self.loading.store(false, Ordering::SeqCst);
    }

    fn load_failed(&self, why: String) {
        if !self.stopping() {
            let (first, max) = self.restart;
            let mut state = self.lock_state();
            let wait = first.saturating_mul(1 << state.failures.min(16)).min(max);
            state.failures += 1;
            state.retry_at = Some(Instant::now() + wait);
            (state.name, state.error) = ("error", Some(why.clone()));
            drop(state);
            self.log.error(&format!(
                "the Piper fallback voice did not load: {why}; trying again in {} s",
                wait.as_secs_f64()
            ));
        }
        // needs_restart reserved this turn before spawning the thread.
        self.loading.store(false, Ordering::SeqCst);
    }

    fn load_now(&self, model: &std::path::Path) -> Result<(), String> {
        self.set_state("loading", self.error());
        let started = Instant::now();
        let mut slot = self.proc.lock().unwrap_or_else(|e| e.into_inner());
        *slot = None;
        *slot = Some(self.start(model)?);
        let mut state = self.lock_state();
        (state.name, state.error, state.retry_at) = ("ready", None, None);
        state.ready_at = Some(Instant::now()); // whether this start came to something shows when it ends
        drop(state);
        self.log.info(&format!(
            "Piper fallback voice ready in {:.1} s ({})",
            started.elapsed().as_secs_f64(),
            model.display()
        ));
        Ok(())
    }

    fn start(&self, model: &std::path::Path) -> Result<Running, String> {
        let mut cmd = self.program.command(model);
        cmd.current_dir(&self.cwd).stdin(Stdio::piped()).stdout(Stdio::piped());
        match self.console.as_deref().and_then(proc::console_file) {
            Some(f) => cmd.stderr(Stdio::from(f)),
            None => cmd.stderr(Stdio::null()),
        };
        let (mut child, refused) = self
            .spawner
            .spawn(&mut cmd)
            .map_err(|e| format!("OSError: could not start {}: {e}", cmd.get_program().to_string_lossy()))?;
        if let Some(e) = refused {
            self.log
                .error(&format!("could not tie the Piper voice to this process: {e}"));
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
        *self.lock_current() = Some(running.child.clone());
        // A stop that came before this process could be seen has not ended it
        if self.stopping() {
            return Err("the server stops".into());
        }
        let deadline = Deadline::new(&running.child, LOAD_LIMIT)
            .map_err(|e| format!("could not start the Piper load deadline: {e}"))?;
        let hello = read_message(&mut running.stdout);
        drop(deadline);
        let hello = hello.map_err(|e| {
            let code = running.exit_code();
            match code {
                Some(c) => format!("the Piper process stopped (exit code {c}) before it was ready"),
                None => format!("OSError: {e}"),
            }
        })?;
        let hello = Json::parse(&String::from_utf8_lossy(&hello)).map_err(|e| format!("ValueError: {e}"))?;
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
    /// `hurry`: the bridge has waited long already, so a long first sentence is said in two parts (`in_a_hurry` in
    /// supervisor.py).
    pub fn say(
        &self,
        text: &str,
        speed: f64,
        hurry: bool,
        write: &mut dyn FnMut(&[u8]) -> io::Result<()>,
        alive: &dyn Fn() -> bool,
    ) -> Said {
        let mut slot = self.proc.lock().unwrap_or_else(|e| e.into_inner());
        // Another line may have held the voice until after this caller left.
        // Recheck here, before asking the child to render its first sentence.
        if !alive() {
            return Said::Cancelled;
        }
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
            .with("speed", speed)
            .with("hurry", hurry);
        let outcome = (|| -> io::Result<Said> {
            let _deadline = Deadline::new(&running.child, LINE_LIMIT)?;
            running.stdin.write_all(format!("{}\n", request.dumps()).as_bytes())?;
            running.stdin.flush()?;
            read_reply(&mut running.stdout, &mut running.stdin, id, write, alive)
        })();
        match outcome {
            Ok(said) => said,
            Err(_) if self.stopping() => Said::Failed("the server stops".into()),
            Err(e) => {
                // The process is gone or out of step: end it and start a fresh one for the next line.
                let code = running.exit_code();
                *slot = None;
                drop(slot);
                let why = match code {
                    Some(c) => format!("the Piper process stopped (exit code {c})"),
                    None => format!("the Piper process failed: {e}"),
                };
                self.ended(why.clone());
                Said::Failed(why)
            }
        }
    }

    /// Whether the process must be started again: it ended (a failed line left it down, or [`Piper::state`] saw it) or
    /// did not load, and its next start is due. The caller who is told so has the start to itself.
    pub fn needs_restart(&self) -> bool {
        let due = match self.state() {
            "loading" => true,
            "error" => self.lock_state().retry_at.is_some_and(|at| Instant::now() >= at),
            _ => false,
        };
        due && !self.stopping()
            && self.proc.try_lock().is_ok_and(|slot| slot.is_none())
            && !self.loading.swap(true, Ordering::SeqCst)
    }

    /// Ends the process, and with it a load or a line that is under way; none is started after this.
    pub fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        if let Some(child) = self.lock_current().take() {
            let _ = child.lock().unwrap_or_else(|e| e.into_inner()).kill();
        }
        *self.proc.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

#[test]
fn the_native_voice_has_no_interpreter_or_script() {
    let exe = PathBuf::from("Koaxia TTS.exe");
    let model = std::path::Path::new("a voice in 日本語.onnx");
    let cmd = Program::Native(exe.clone()).command(model);
    assert_eq!(cmd.get_program(), exe);
    assert_eq!(
        cmd.get_args().collect::<Vec<_>>(),
        ["--backup-voice", "--piper", "a voice in 日本語.onnx"]
    );
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    // Refuse a single start on the test's own thread without exhausting the machine.
    thread_local! {
        pub(super) static REFUSE_THREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// A Piper whose interpreter is a shell script (it gets `-m kafkatts.piper_proc --piper <model>`), in a folder of
    /// its own. A failed load is tried again after 50 ms, then 100 ms.
    fn piper(tag: &str, script: &str) -> (Arc<Piper>, PathBuf) {
        piper_waiting(tag, script, 50)
    }

    /// The same with another first wait; the longest is twice that.
    fn piper_waiting(tag: &str, script: &str, first_ms: u64) -> (Arc<Piper>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("kafka-piper-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let python = dir.join("python");
        std::fs::write(&python, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755)).unwrap();
        let t = Timings {
            restart_first: Duration::from_millis(first_ms),
            restart_max: Duration::from_millis(2 * first_ms),
            ..Timings::default()
        };
        let piper = Piper::new(
            Some(dir.join("voice.onnx")),
            Program::Python(python.display().to_string()),
            dir.clone(),
            None,
            Arc::new(Log::open(&dir.join("server.log"), false)),
            Arc::new(Spawner::new().0),
            &t,
        );
        (Arc::new(piper), dir)
    }

    /// The process's hello, and then it waits for lines that do not come.
    const READY: &str = r#"printf '\022\000\000\000{"state": "ready"}'; cat > /dev/null"#;

    #[test]
    fn a_caller_lost_while_queued_never_starts_a_sentence() {
        let (piper, dir) = piper(
            "queued",
            r#"
printf '\022\000\000\000{"state": "ready"}'
while IFS= read -r line; do
    printf '%s\n' "$line" >> requests
    printf '\002\000\000\000\001\000\000\000\000\000\027\000\000\000{"ok":true,"samples":1}'
done"#,
        );
        piper.load();
        assert_eq!(piper.state(), "ready");
        let gone = || {
            assert!(piper.proc.try_lock().is_err(), "check after taking the turn");
            false
        };
        assert_eq!(
            piper.say("gone", 1.0, true, &mut |_| panic!("unexpected sound"), &gone),
            Said::Cancelled
        );
        let requests = dir.join("requests");
        assert!(!requests.exists());
        assert_eq!(
            piper.say("next", 1.0, false, &mut |_| Ok(()), &|| true),
            Said::Samples(1)
        );
        let line = Json::parse(&std::fs::read_to_string(requests).unwrap()).unwrap();
        assert_eq!(line.get("id").and_then(Json::py_int), Some(1));
        assert_eq!(line.get("text").and_then(Json::as_str), Some("next"));
        piper.stop();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_load_that_fails_is_tried_again_and_again() {
        // Three starts fail (the PC is out of memory while a game loads, say), the fourth works
        let (piper, dir) = piper(
            "retry",
            &format!("echo x >> runs; [ $(wc -l < runs) -lt 4 ] && exit 1; {READY}"),
        );
        assert!(!piper.needs_restart(), "nothing has been started yet");
        piper.load();
        assert_eq!(piper.state(), "error");
        assert!(!piper.needs_restart(), "not at once");
        let until = Instant::now() + Duration::from_secs(10);
        while piper.state() != "ready" {
            assert!(Instant::now() < until, "{:?}", piper.error());
            if piper.needs_restart() {
                assert!(!piper.needs_restart(), "one start at a time");
                piper.load();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(piper.error(), None);
        assert!(!piper.needs_restart());
        let log = std::fs::read_to_string(dir.join("server.log")).unwrap();
        for wait in ["0.05 s", "0.1 s", "0.1 s"] {
            assert!(log.contains(&format!("trying again in {wait}")), "{wait}: {log}");
        }
        piper.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Looks after it as the server does (`run.rs`, `watch`), only faster, until it was started `most` times or `time` is
    /// over; how often it was.
    fn starts(piper: &Piper, dir: &std::path::Path, most: usize, time: Duration) -> usize {
        let runs = || std::fs::read_to_string(dir.join("runs")).unwrap().lines().count();
        let until = Instant::now() + time;
        while Instant::now() < until && runs() < most {
            if piper.needs_restart() {
                piper.load();
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        runs()
    }

    #[test]
    fn one_that_ends_soon_after_every_start_is_left_alone_for_longer_and_longer() {
        // It loads each time, which takes a second or two of the CPU, and is gone again
        let (piper, dir) = piper_waiting(
            "dies",
            r#"echo x >> runs; printf '\022\000\000\000{"state": "ready"}'"#,
            400,
        );
        piper.load();
        // Once more at once, then after 0.4 s, 0.8 s, 0.8 s ...
        let starts = starts(&piper, &dir, 100, Duration::from_secs(2));
        assert!((3..=6).contains(&starts), "{starts}");
        let log = std::fs::read_to_string(dir.join("server.log")).unwrap();
        for next in [
            ": starting it again\n",
            ": starting it again in 0.4 s\n",
            ": starting it again in 0.8 s\n",
        ] {
            assert!(log.contains(next), "{next}: {log}");
        }
        piper.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_that_ran_for_a_while_is_started_again_at_once_each_time() {
        let (piper, dir) = piper(
            "lives",
            r#"echo x >> runs; printf '\022\000\000\000{"state": "ready"}'; exec sleep 0.1"#,
        );
        piper.load();
        assert_eq!(starts(&piper, &dir, 5, Duration::from_secs(20)), 5);
        let log = std::fs::read_to_string(dir.join("server.log")).unwrap();
        assert!(!log.contains("again in"), "{log}");
        piper.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_loading_thread_releases_the_retry_reservation() {
        let (piper, dir) = piper_waiting("thread", READY, 60_000);
        for failures in 1..=2 {
            REFUSE_THREAD.set(true);
            piper.load_in_background();
            assert_eq!(piper.state(), "error");
            assert_eq!(piper.lock_state().failures, failures);
            assert!(!piper.needs_restart(), "respect the backoff");
            piper.lock_state().retry_at = Some(Instant::now());
            assert!(piper.needs_restart());
            assert!(!piper.needs_restart(), "one start at a time");
        }
        piper.load();
        assert_eq!(piper.state(), "ready");
        piper.stop();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn never_load_or_send_a_line_without_a_deadline() {
        let (piper, dir) = piper_waiting(
            "deadline",
            r#"
printf '\022\000\000\000{"state": "ready"}'
while IFS= read -r line; do
    printf '%s\n' "$line" >> requests
    printf '\000\000\000\000\027\000\000\000{"ok":true,"samples":0}'
done"#,
            60_000,
        );
        REFUSE_THREAD.set(true);
        piper.load();
        assert_eq!(piper.state(), "error");
        assert!(piper.error().unwrap().contains("thread unavailable"));
        piper.lock_state().retry_at = Some(Instant::now());
        assert!(piper.needs_restart());
        piper.load();
        assert_eq!(piper.state(), "ready");
        REFUSE_THREAD.set(true);
        let said = piper.say("Hello.", 1.0, false, &mut |_| Ok(()), &|| true);
        assert!(matches!(said, Said::Failed(why) if why.contains("thread unavailable")));
        assert!(!dir.join("requests").exists());
        assert!(piper.proc.lock().unwrap().is_none());
        piper.stop();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_wrong_sample_count_restarts_the_child_before_the_next_line() {
        let (piper, dir) = piper(
            "count",
            r#"
if [ -f tried ]; then samples=1; else samples=2; : > tried; fi
printf '\022\000\000\000{"state": "ready"}'
while IFS= read -r line; do
    printf '\002\000\000\000\001\000\000\000\000\000\027\000\000\000{"ok":true,"samples":%s}' "$samples"
done"#,
        );
        let say = || piper.say("Hello.", 1.0, false, &mut |_| Ok(()), &|| true);
        piper.load();
        assert_eq!(piper.state(), "ready");
        assert!(matches!(say(), Said::Failed(_)));
        assert!(piper.needs_restart());
        piper.load();
        assert_eq!(say(), Said::Samples(1));
        piper.stop();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stop_does_not_wait_for_a_load() {
        let (piper, dir) = piper("stop", "echo x > running; exec sleep 30");
        let loading = piper.clone();
        let load = std::thread::spawn(move || loading.load());
        let until = Instant::now() + Duration::from_secs(10);
        while !dir.join("running").exists() {
            assert!(Instant::now() < until, "it did not start");
            std::thread::sleep(Duration::from_millis(5));
        }
        let started = Instant::now();
        piper.stop();
        load.join().unwrap();
        assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
        // Nothing is started after a stop, and a stop is no trouble worth a line in the log
        assert!(!piper.needs_restart());
        piper.load();
        let log = std::fs::read_to_string(dir.join("server.log")).unwrap_or_default();
        assert!(!log.contains("ERROR"), "{log}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod protocol {
    use super::super::frames::{END, frames};
    use super::*;

    fn reply(samples: &[i16], status: &str) -> Vec<u8> {
        let mut bytes = frames(samples);
        bytes.extend(END);
        bytes.extend((status.len() as u32).to_le_bytes());
        bytes.extend(status.as_bytes());
        bytes
    }

    #[test]
    fn rejects_a_bad_frame_header_before_reading_or_forwarding_any_payload() {
        for n in [1u32, 3, MAX_FRAME_SAMPLES as u32 * 2 + 2, u32::MAX] {
            let err = read_reply(
                &mut &n.to_le_bytes()[..],
                &mut io::sink(),
                1,
                &mut |_| panic!("unexpected sound"),
                &|| true,
            )
            .unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    fn success_requires_a_matching_sample_count_including_for_an_empty_line() {
        for n in [0, 1, MAX_FRAME_SAMPLES, MAX_FRAME_SAMPLES + 1] {
            let samples = vec![7; n];
            let mut received = Vec::new();
            let reply = reply(&samples, &format!(r#"{{"ok":true,"samples":{n}}}"#));
            let said = read_reply(
                &mut &reply[..],
                &mut io::sink(),
                1,
                &mut |frame| received.write_all(frame),
                &|| true,
            );
            assert_eq!(said.unwrap(), Said::Samples(n as u64));
            assert_eq!(received, frames(&samples));
        }
        for status in [
            r#"{"ok":true}"#,
            r#"{"ok":true,"samples":1}"#,
            r#"{"ok":true,"samples":-1}"#,
            r#"{"ok":true,"samples":"0"}"#,
            r#"{"ok":"false","samples":0}"#,
            r#"{"ok":true,"samples":0,"cancelled":true}"#,
        ] {
            let bytes = reply(&[], status);
            assert!(read_reply(&mut &bytes[..], &mut io::sink(), 1, &mut |_| Ok(()), &|| true).is_err());
        }
    }

    #[test]
    fn a_late_cancel_drains_the_reply_and_leaves_the_next_one_in_step() {
        let samples = vec![1; MAX_FRAME_SAMPLES + 1];
        let success = format!(r#"{{"ok":true,"samples":{}}}"#, samples.len());
        for status in [r#"{"ok":false,"cancelled":true}"#, &success] {
            let mut bytes = reply(&samples, status);
            bytes.extend(reply(&[], r#"{"ok":false,"error":"voice failed"}"#));
            let mut rx = &bytes[..];
            let mut tx = Vec::new();
            let mut write = |_: &[u8]| panic!("unexpected sound");
            assert_eq!(
                read_reply(&mut rx, &mut tx, 42, &mut write, &|| false).unwrap(),
                Said::Cancelled
            );
            assert_eq!(tx, b"{\"cancel\": 42}\n");
            assert_eq!(
                read_reply(&mut rx, &mut tx, 43, &mut write, &|| true).unwrap(),
                Said::Failed("voice failed".into())
            );
            assert!(rx.is_empty());
        }
    }
}
