//! The model worker (`--voice-worker`, or `kafka_server.py --worker` for an Alpha model): started,
//! watched, started again when it stops, parked to free all its memory, swapped on a model pick. A port of
//! `Worker` in supervisor.py.
//!
//! Why a child process: a failed or hung load, or a lost GPU, is cured only by a fresh process (a new CUDA
//! context). The worker keeps its own rules (it exits after a failed load, a hung load, a lost GPU; it waits
//! before loading while earlier tries keep failing); this side starts it again, backing off when it dies at once.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::frames::{KEY_ENV, KEY_HEADER};
use super::log::Log;
use super::proc::{self, Spawner};
use super::pyjson::Json;
use super::relay::{Line, Socket};
use super::timings::Timings;
use crate::launch::VOICE_WORKER_ARG;

/// Only the Alpha interpreter can be a venv launcher. A stray pyvenv.cfg
/// above an installed exe must never be allowed to redirect that exe.
fn worker_program(
    argv: Vec<String>,
    interpreter: impl FnOnce(Vec<String>) -> (Vec<String>, Option<String>),
) -> (Vec<String>, Option<String>) {
    if argv.get(1).is_some_and(|arg| arg == VOICE_WORKER_ARG) {
        (argv, None)
    } else {
        interpreter(argv)
    }
}

/// A key nobody can guess: 128 random bits, as hex.
pub fn fresh_key() -> std::io::Result<String> {
    let mut bits = [0u8; 16];
    #[cfg(windows)]
    crate::win::random(&mut bits)?;
    #[cfg(not(windows))]
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bits)?;
    Ok(bits.iter().map(|b| format!("{b:02x}")).collect())
}

/// The header line that carries `key`, or nothing without one.
pub(super) fn key_line(key: Option<&str>) -> String {
    key.map_or(String::new(), |k| format!("{KEY_HEADER}: {k}\r\n"))
}

/// A connection to the worker's port. With a key (pipe mode) the program there must also run as this user before
/// anything is sent to it: the port was free for a moment before the worker took it, and another account's program may
/// have been quicker.
pub(super) fn connect(
    port: u16,
    key: Option<&str>,
    timeout: Duration,
    connected: impl FnOnce(),
) -> std::io::Result<TcpStream> {
    let stream = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), timeout)?;
    connected();
    #[cfg(windows)]
    if key.is_some() {
        crate::win::owner::peer_is_mine(&stream).map_err(|why| {
            std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("port {port} is not the model worker's: {why}"),
            )
        })?;
    }
    #[cfg(not(windows))]
    let _ = key;
    Ok(stream)
}

/// One call to a server on 127.0.0.1 (the worker): the status and the body, or `None` when it did not answer.
fn call(
    port: u16,
    key: Option<&str>,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    timeout: Duration,
) -> Option<(u16, Vec<u8>)> {
    let mut s = connect(port, key, timeout, || {}).ok()?;
    s.set_read_timeout(Some(timeout)).ok()?;
    s.set_write_timeout(Some(timeout)).ok()?;
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept-Encoding: identity\r\n");
    if let Some(b) = body {
        req.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            b.len()
        ));
    }
    req.push_str(&key_line(key));
    req.push_str("Connection: close\r\n\r\n");
    let mut out = req.into_bytes();
    if let Some(b) = body {
        out.extend_from_slice(b);
    }
    s.write_all(&out).ok()?;
    let mut data = Vec::new();
    s.take(8 << 20).read_to_end(&mut data).ok()?;
    let at = data.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&data[..at]);
    let status: u16 = head.split(' ').nth(1)?.parse().ok()?;
    let mut rest = data[at + 4..].to_vec();
    if let Some(len) = head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim()
            .eq_ignore_ascii_case("content-length")
            .then(|| v.trim().parse::<usize>().ok())?
    }) {
        if rest.len() < len {
            return None;
        }
        rest.truncate(len);
    }
    Some((status, rest))
}

/// `get_health`: the worker's /health, when it answers 200 with JSON.
fn get_health(port: u16, key: Option<&str>, timeout: Duration) -> Option<Json> {
    let (status, body) = call(port, key, "GET", "/health", None, timeout)?;
    if status != 200 {
        return None;
    }
    Json::parse(&String::from_utf8_lossy(&body)).ok()
}

struct State {
    /// The command, without `--port` and `--parent-pid`.
    argv: Vec<String>,
    proc: Option<Child>,
    port: u16,
    /// One checked, idle connection for this worker's next line, never shared between requests.
    socket: Option<Socket>,
    started_at: Instant,
    answered_at: Instant,
    /// Its last /health.
    snapshot: Option<Json>,
    /// The last error it reported, or how it stopped.
    last_error: Option<String>,
    /// The last error it reported itself.
    last_cause: Option<String>,
    /// Lines in a row it gave no audio for in time.
    slow_lines: u32,
    /// When it is started next, while it is down (None: at the next look).
    next_start: Option<Instant>,
    quick_deaths: u32,
    starts: u64,
    ever_ready: bool,
    /// Ended on purpose to free all its memory; the next line starts it.
    parked: bool,
    /// When the voice that this exe speaks itself was woken from its rest, until it is ready again.
    woken: Option<Instant>,
    /// How long its last load took, from the start of the process until lines could go to it.
    load_took: Option<Duration>,
    /// How long its last lines took to their first sound, the newest last.
    first_sounds: VecDeque<Duration>,
    /// A model swap is ending the old worker: the new one starts once it has gone.
    swapping: bool,
    /// When the last line came.
    line_at: Option<Instant>,
    stopping: bool,
    /// The restarts record as it was before this worker started (see [`Worker::end_on_purpose`]).
    tries_before: Option<Vec<u8>>,
    /// How often another model was picked: a record from before the last time is never written back.
    picks: u64,
}

impl State {
    /// Between taking the old child out and starting the new one the start count is still the old one.
    fn current(&self, starts: u64) -> bool {
        self.proc.is_some() && self.starts == starts
    }

    /// A line answered at once was not made for this line (it was said before, or has no words).
    fn first_sound_after(&mut self, took: Duration) {
        if took < Duration::from_millis(50) {
            return;
        }
        if self.first_sounds.len() == 8 {
            self.first_sounds.pop_front();
        }
        self.first_sounds.push_back(took);
    }
}

pub struct Worker {
    st: Mutex<State>,
    wake: (Mutex<bool>, Condvar),
    cwd: Option<PathBuf>,
    /// What the worker and its libraries print, and where it crashed (`qwen_console.log`).
    console: Option<PathBuf>,
    /// The worker's own record of loads that did not end well (`restarts.txt`).
    restarts_file: Option<PathBuf>,
    /// What every call to the worker carries in pipe mode ([`KEY_ENV`]).
    key: Option<String>,
    t: Timings,
    log: Arc<Log>,
    spawner: Arc<Spawner>,
}

/// Whether a child still runs (`proc.poll() is None`).
fn running(child: &mut Child) -> bool {
    matches!(child.try_wait(), Ok(None))
}

impl Worker {
    pub fn new(
        argv: Vec<String>,
        cwd: Option<PathBuf>,
        console: Option<PathBuf>,
        restarts_file: Option<PathBuf>,
        t: Timings,
        log: Arc<Log>,
        spawner: Arc<Spawner>,
    ) -> Worker {
        let now = Instant::now();
        Worker {
            st: Mutex::new(State {
                argv,
                proc: None,
                port: 0,
                socket: None,
                started_at: now,
                answered_at: now,
                snapshot: None,
                last_error: None,
                last_cause: None,
                slow_lines: 0,
                next_start: None,
                quick_deaths: 0,
                starts: 0,
                ever_ready: false,
                parked: false,
                woken: None,
                load_took: None,
                first_sounds: VecDeque::new(),
                swapping: false,
                line_at: None,
                stopping: false,
                tries_before: None,
                picks: 0,
            }),
            wake: (Mutex::new(false), Condvar::new()),
            cwd,
            console,
            restarts_file,
            key: None,
            t,
            log,
            spawner,
        }
    }

    /// The worker answers only calls that carry `key` (pipe mode, [`fresh_key`]).
    pub fn with_key(mut self, key: Option<String>) -> Worker {
        self.key = key;
        self
    }

    /// A connection to the running worker, for a line (which carries [`Worker::key_line`]).
    pub fn connect(&self, timeout: Duration) -> std::io::Result<TcpStream> {
        let port = self
            .live_port()
            .ok_or_else(|| std::io::Error::other("the worker is not running"))?;
        connect(port, self.key.as_deref(), timeout, || {})
    }

    /// Take the one idle link, if any. Concurrent lines (including a cache hit during synthesis) have their
    /// own sockets, so a cancellation stops exactly one line. No network calls under the state lock.
    pub(super) fn request_line(&self, body: &[u8], by: Instant) -> std::io::Result<Line> {
        let (port, starts, native, socket) = {
            let mut st = self.lock();
            if st.port == 0 || !st.proc.as_mut().is_some_and(running) {
                return Err(std::io::Error::other("the worker is not running"));
            }
            let native = st.argv.get(1).is_some_and(|a| a == VOICE_WORKER_ARG);
            (st.port, st.starts, native, st.socket.take())
        };
        Line::request(port, self.key.as_deref(), starts, native, socket, body, by)
    }

    /// The old process can finish speaking while a model switch or a restart is in progress.
    pub(super) fn keep_socket(&self, socket: Socket) {
        let mut st = self.lock();
        if st.current(socket.starts) && st.socket.is_none() {
            st.socket = Some(socket);
        }
    }

    pub(super) fn line_current(&self, starts: u64) -> bool {
        self.lock().current(starts)
    }

    /// One call to the running worker, with its key.
    pub fn call(&self, method: &str, path: &str, body: Option<&[u8]>, timeout: Duration) -> Option<(u16, Vec<u8>)> {
        call(self.live_port()?, self.key.as_deref(), method, path, body, timeout)
    }

    /// The header line a request to the worker carries in pipe mode, for the one that is not made with [`Worker::call`]
    /// (the relay's `/speak`).
    pub fn key_line(&self) -> String {
        key_line(self.key.as_deref())
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wake_up(&self) {
        let (m, cv) = &self.wake;
        *m.lock().unwrap_or_else(|e| e.into_inner()) = true;
        cv.notify_all();
    }

    pub fn argv(&self) -> Vec<String> {
        self.lock().argv.clone()
    }

    pub fn set_argv(&self, argv: Vec<String>) {
        self.lock().argv = argv;
    }

    /// The running worker's port, when there is one (lines go there).
    pub fn live_port(&self) -> Option<u16> {
        let mut st = self.lock();
        let port = st.port;
        let alive = st.proc.as_mut().is_some_and(running);
        (alive && port != 0).then_some(port)
    }

    pub fn parked(&self) -> bool {
        self.lock().parked
    }

    pub fn starts(&self) -> u64 {
        self.lock().starts
    }

    /// Lines go to it: loaded, or unloaded after idle time (the line loads it again, and Piper says that one).
    pub fn ready(&self) -> bool {
        let mut st = self.lock();
        let state = st
            .snapshot
            .as_ref()
            .and_then(|s| s.get("state"))
            .and_then(Json::as_str)
            .map(str::to_string);
        st.proc.as_mut().is_some_and(running) && matches!(state.as_deref(), Some("ready" | "idle"))
    }

    /// Whether the voice, woken from its rest, should give its first sound before `by`: as fast as its last load and the
    /// slowest of its last lines. A load that already takes longer may still come, until its first sound no longer fits.
    /// Never for a voice in Python, whose loads take far longer than a line can wait.
    pub fn back_before(&self, by: Instant) -> bool {
        let st = self.lock();
        let (Some(woken), Some(load), Some(sound)) = (st.woken, st.load_took, st.first_sounds.iter().max()) else {
            return false;
        };
        (woken + load).max(Instant::now()) + *sound <= by
    }

    /// A line waited and she was not back: this load is no measure any more, and the next lines do not wait for it.
    pub fn waited_in_vain(&self) {
        self.lock().woken = None;
    }

    /// A line had its first sound after `took`, or none until then.
    pub fn first_sound_after(&self, took: Duration) {
        self.lock().first_sound_after(took);
    }

    pub fn line_was_slow(&self, slow: bool) {
        self.line_was_slow_locked(&mut self.lock(), slow);
    }

    /// Check the worker and update both records together, so a timeout cannot end a replacement.
    /// A line that timed out while waiting for a load counts for timing but not towards a restart.
    pub(super) fn record_first_sound(&self, starts: u64, took: Duration, slow: Option<bool>) -> bool {
        let mut st = self.lock();
        if !st.current(starts) {
            return false;
        }
        st.first_sound_after(took);
        if let Some(slow) = slow {
            self.line_was_slow_locked(&mut st, slow);
        }
        true
    }

    fn line_was_slow_locked(&self, st: &mut State, slow: bool) {
        st.slow_lines = if slow { st.slow_lines + 1 } else { 0 };
        if st.slow_lines >= self.t.slow_lines_to_restart {
            self.log.error(&format!(
                "Qwen3-TTS gave no audio in time for {} lines in a row: ending it",
                st.slow_lines
            ));
            st.slow_lines = 0;
            if let Some(child) = st.proc.as_mut()
                && running(child)
            {
                let _ = child.kill();
            }
        }
    }

    fn start(&self, st: &mut State) {
        let port = match proc::free_port() {
            Ok(p) => p,
            Err(e) => {
                self.could_not_start(st, &format!("no free port: {e}"));
                return;
            }
        };
        let mut argv = st.argv.clone();
        argv.extend([
            "--port".into(),
            port.to_string(),
            "--parent-pid".into(),
            std::process::id().to_string(),
        ]);
        let (argv, venv) = worker_program(argv, proc::direct_python);
        st.tries_before = self.restarts_file.as_ref().and_then(|f| std::fs::read(f).ok());
        let mut cmd = proc::command(&argv, venv.as_deref());
        if let Some(dir) = &self.cwd {
            cmd.current_dir(dir);
        }
        match &self.key {
            Some(key) => cmd.env(KEY_ENV, key),
            None => cmd.env_remove(KEY_ENV),
        };
        cmd.stdin(Stdio::null());
        match self.console.as_deref().and_then(proc::console_file) {
            Some(out) => {
                let err = out.try_clone().map(Stdio::from).unwrap_or_else(|_| Stdio::null());
                cmd.stdout(Stdio::from(out)).stderr(err);
            }
            None => {
                cmd.stdout(Stdio::null()).stderr(Stdio::null());
            }
        }
        match self.spawner.spawn(&mut cmd) {
            Ok((child, refused)) => {
                if let Some(e) = refused {
                    self.log
                        .error(&format!("could not tie the worker to this process: {e}"));
                }
                let now = Instant::now();
                self.log.info(&format!(
                    "started the primary voice worker (pid {}, port {port})",
                    child.id()
                ));
                st.proc = Some(child);
                st.port = port;
                st.started_at = now;
                st.answered_at = now;
                st.snapshot = None;
                st.slow_lines = 0;
                st.ever_ready = false;
                st.starts += 1;
            }
            Err(e) => self.could_not_start(
                st,
                &format!("could not start the voice model's process ({}): {e}", argv[0]),
            ),
        }
    }

    /// The worker's program could not even be started: said in /health, tried again later and later.
    fn could_not_start(&self, st: &mut State, why: &str) {
        let wait = self.backoff(st);
        self.log
            .error(&format!("{why}: trying again in {:.0} s", wait.as_secs_f64()));
        st.last_error = Some(why.to_string());
        st.woken = None;
        st.next_start = Some(Instant::now() + wait);
    }

    fn backoff(&self, st: &mut State) -> Duration {
        let factor = 2f64.powi(st.quick_deaths.min(30) as i32);
        st.quick_deaths += 1;
        self.t.restart_first.mul_f64(factor).min(self.t.restart_max)
    }

    /// End a worker this side chose to end (a model swap, Free VRAM now, idle time). One ended while it loaded
    /// did not fail to load: its try comes off the record, or the next worker would wait minutes first.
    /// `before`: the record from before that try, and [`State::picks`] when the worker was taken out of the state.
    fn end_on_purpose(&self, mut child: Child, was_ready: bool, before: (Option<Vec<u8>>, u64)) {
        let _ = child.kill();
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
                // Still going: it may yet write the record, so leave it be.
                _ => return,
            }
        }
        let Some(record) = &self.restarts_file else {
            return;
        };
        if was_ready {
            return; // a good load already cleared the record
        }
        let (tries_before, picks) = before;
        let st = self.lock(); // no pick between the look and the write
        if st.picks != picks {
            return; // that cleared the record, and what is in it by now is the new model's
        }
        let _ = match tries_before {
            None => std::fs::remove_file(record),
            Some(bytes) => std::fs::write(record, bytes),
        };
    }

    /// Swaps the command line and ends the running worker at once, so all its VRAM and RAM is free before the
    /// new model starts. `another_model`: the old one's failed loads say nothing about it, so it does not wait for them.
    pub fn replace_argv(&self, argv: Vec<String>, another_model: bool) {
        let forget = || {
            if let Some(record) = self.restarts_file.as_deref().filter(|_| another_model) {
                let _ = std::fs::remove_file(record);
            }
        };
        let (child, was_ready, before) = {
            let mut st = self.lock();
            st.argv = argv;
            st.picks += u64::from(another_model);
            let was_ready = st.ever_ready;
            st.snapshot = None;
            st.last_error = None;
            st.last_cause = None;
            st.ever_ready = false;
            st.quick_deaths = 0;
            st.next_start = None;
            (st.woken, st.load_took) = (None, None);
            st.first_sounds.clear();
            st.socket = None;
            let child = st.proc.take();
            // With the old worker out of the state, the watch would start the new one on its next tick, while
            // the old one may still hold its VRAM (ending a CUDA process can take seconds): held off until it
            // has gone.
            if child.is_some() {
                st.swapping = true;
            } else {
                forget();
            }
            (child, was_ready, (st.tries_before.clone(), st.picks))
        };
        if let Some(mut child) = child {
            if running(&mut child) {
                self.log.info(&format!(
                    "offloading previous worker (pid {}) for model switch",
                    child.id()
                ));
                self.end_on_purpose(child, was_ready, before);
            }
            forget();
            self.lock().swapping = false;
        }
        self.wake_up();
    }

    /// Ends the worker and leaves it down until [`Worker::unpark`]: its model, CUDA context and PyTorch all go.
    /// Returns the pid it ended. `idle`: the pid the watch found idle; nothing is done if, since, it was
    /// replaced, parked or sent a line.
    pub fn park(&self, why: &str, idle: Option<u32>) -> Option<u32> {
        let (child, was_ready, before) = {
            let mut st = self.lock();
            if let Some(pid) = idle {
                let same = st.proc.as_ref().is_some_and(|c| c.id() == pid);
                let lined = st.line_at.is_some_and(|at| at.elapsed() <= self.t.line_wakes);
                if !same || st.parked || lined {
                    return None;
                }
            }
            let was_ready = st.ever_ready;
            st.snapshot = None;
            st.parked = true;
            st.socket = None;
            st.woken = None;
            st.slow_lines = 0;
            (st.proc.take(), was_ready, (st.tries_before.clone(), st.picks))
        };
        let mut child = child?;
        if !running(&mut child) {
            return None;
        }
        let pid = child.id();
        self.log.info(&format!(
            "ending the primary voice worker (pid {pid}) to free all of its memory ({why}); the next line starts it again"
        ));
        self.end_on_purpose(child, was_ready, before);
        Some(pid)
    }

    /// Every line: an idle worker it reaches starts loading again, so it is not ended for being idle a while
    /// after; a parked one is started again (Piper says this line).
    pub fn line_came(&self) {
        self.lock().line_at = Some(Instant::now());
        self.unpark("a line came");
    }

    /// Starts a parked worker again. False when it was not parked.
    pub fn unpark(&self, why: &str) -> bool {
        {
            let mut st = self.lock();
            if !st.parked {
                return false;
            }
            st.parked = false;
            st.woken = st.argv.iter().any(|a| a == VOICE_WORKER_ARG).then(Instant::now);
            st.next_start = None;
            st.quick_deaths = 0;
            // A fresh start on purpose: old trouble is not news.
            st.last_error = None;
            st.last_cause = None;
        }
        self.log
            .info(&format!("starting the primary voice worker again: {why}"));
        self.wake_up();
        true
    }

    pub fn stop(&self) {
        let child = {
            let mut st = self.lock();
            st.stopping = true;
            st.socket = None;
            st.proc.take()
        };
        self.wake_up();
        if let Some(mut child) = child {
            let _ = child.kill();
            let until = Instant::now() + Duration::from_secs(10);
            while matches!(child.try_wait(), Ok(None)) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    /// The watch loop (a thread of its own).
    pub fn run(&self) {
        loop {
            if self.lock().stopping {
                return;
            }
            self.tick();
            // A line may be waiting for it.
            let pause = if self.lock().woken.is_some() {
                self.t.poll.min(self.t.look)
            } else {
                self.t.poll
            };
            let (m, cv) = &self.wake;
            let woken = m.lock().unwrap_or_else(|e| e.into_inner());
            let (mut woken, _) = cv
                .wait_timeout_while(woken, pause, |w| !*w)
                .unwrap_or_else(|e| e.into_inner());
            *woken = false;
        }
    }

    pub fn tick(&self) {
        let now = Instant::now();
        let (pid, port) = {
            let mut st = self.lock();
            if st.stopping {
                return;
            }
            let Some(child) = st.proc.as_mut() else {
                if !st.parked && !st.swapping && st.next_start.is_none_or(|at| now >= at) {
                    self.start(&mut st);
                }
                return;
            };
            match child.try_wait() {
                Ok(None) => {}
                Ok(Some(status)) => {
                    let code = proc::exit_code(status);
                    let lived = now.saturating_duration_since(st.started_at);
                    let wait = if !st.ever_ready && lived < self.t.died_at_once {
                        self.backoff(&mut st)
                    } else {
                        self.t.restart_again
                    };
                    let why = st
                        .snapshot
                        .as_ref()
                        .and_then(|s| s.get("error"))
                        .filter(|e| e.truthy())
                        .map(Json::py_str)
                        .or_else(|| st.last_cause.clone());
                    let error = format!(
                        "{}the voice model's process stopped (exit code {code})",
                        why.map(|w| format!("{w}; ")).unwrap_or_default()
                    );
                    self.log.warning(&format!(
                        "{error} after {:.0} s: starting it again in {:.0} s",
                        lived.as_secs_f64(),
                        wait.as_secs_f64()
                    ));
                    st.last_error = Some(error);
                    st.woken = None;
                    st.proc = None;
                    st.socket = None;
                    st.snapshot = None;
                    st.next_start = Some(now + wait);
                    return;
                }
                Err(_) => {}
            }
            (child.id(), st.port)
        };
        let health = get_health(port, self.key.as_deref(), Duration::from_secs(2));
        let idled = {
            let mut st = self.lock();
            if st.proc.as_ref().map(Child::id) != Some(pid) {
                return;
            }
            match health {
                Some(health) => {
                    let state = health.get("state").and_then(Json::as_str).unwrap_or("").to_string();
                    if state == "ready" {
                        if !st.ever_ready {
                            self.log.info("neural worker is ready: lines go to it now");
                            // After an error it also waited before it loaded.
                            if st.last_error.is_none() {
                                st.load_took = Some(st.started_at.elapsed());
                            }
                            st.woken = None;
                        }
                        st.ever_ready = true;
                        st.quick_deaths = 0;
                    }
                    if let Some(e) = health.get("error").filter(|e| e.truthy()) {
                        let text: String = e.py_str().chars().take(300).collect();
                        st.woken = None;
                        st.last_error = Some(text.clone());
                        st.last_cause = Some(text);
                    }
                    st.snapshot = Some(health);
                    st.answered_at = now;
                    // It loaded, then let its model go after the idle time: end it too, so its CUDA context
                    // and PyTorch's RAM go as well. (Not before its first load: "idle" then means it waits to
                    // try loading again.)
                    st.ever_ready
                        && state == "idle"
                        && st
                            .line_at
                            .is_none_or(|at| now.saturating_duration_since(at) > self.t.line_wakes)
                }
                None => {
                    let silent = now.saturating_duration_since(st.answered_at);
                    if silent > self.t.unanswered {
                        self.log.error(&format!(
                            "the worker process has not answered for {:.0} s: ending it",
                            silent.as_secs_f64()
                        ));
                        if let Some(child) = st.proc.as_mut() {
                            let _ = child.kill();
                        }
                    }
                    false
                }
            }
        };
        if idled {
            self.park("its model was unloaded after the idle time", Some(pid));
        }
    }

    /// The worker's part of /health.
    pub fn health(&self) -> Json {
        let now = Instant::now();
        let mut st = self.lock();
        let pid = st.proc.as_ref().map(Child::id);
        let info = Json::obj().with("pid", pid).with("starts", st.starts);
        if st.proc.is_none() && st.parked {
            return Json::obj()
                .with("state", "idle")
                .with("error", Json::Null)
                .with("parked", true)
                .with(
                    "worker",
                    info.with("status", "ended to free memory; the next line starts it"),
                );
        }
        let due = st.next_start.is_none_or(|at| at <= now);
        if st.proc.is_none() && due && st.last_error.is_none() {
            // About to start (the next watch tick): not an error
            return Json::obj()
                .with("state", "loading")
                .with("error", Json::Null)
                .with("loading_s", 0)
                .with("worker", info.with("status", "starting"));
        }
        if st.proc.is_none() {
            let wait = st
                .next_start
                .map_or(0, |at| at.saturating_duration_since(now).as_secs());
            let error = st.last_error.clone().unwrap_or_else(|| "not started yet".into());
            return Json::obj()
                .with("state", "error")
                .with("error", format!("{error}; starting it again in {wait} s"))
                .with("worker", info);
        }
        let _ = st.proc.as_mut().map(running);
        match &st.snapshot {
            None => {
                let loading = now
                    .saturating_duration_since(st.started_at)
                    .as_secs_f64()
                    .round_ties_even() as i64;
                Json::obj()
                    .with("state", "loading")
                    .with("error", Json::Null)
                    .with("loading_s", loading)
                    .with("worker", info.with("status", "starting"))
            }
            Some(snap) => {
                let mut out = snap.clone();
                // Why it speaks on the processor. The child's own key: it does not go out.
                let info = match out.remove("device_reason") {
                    Some(why @ Json::Str(_)) => info.with("status", why),
                    _ => info,
                };
                out.set("worker", info);
                out
            }
        }
    }

    // ---- for tests: the state Python's tests read and set directly ----

    #[cfg(test)]
    fn peek<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.lock())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_voice_worker_cannot_be_redirected_by_a_venv() {
        let native = vec![r"D:\Kit\Koaxia TTS.exe".to_string(), VOICE_WORKER_ARG.to_string()];
        let script = vec!["pythonw.exe".into(), "kafka_server.py".into(), "--worker".into()];
        let interpreter = |_: Vec<String>| (vec!["base.exe".to_string()], Some("pythonw.exe".to_string()));
        assert_eq!(worker_program(native.clone(), interpreter), (native, None));
        assert_eq!(worker_program(script, interpreter), interpreter(Vec::new()));
    }

    fn python() -> String {
        std::env::var("PYTHON").unwrap_or_else(|_| {
            if cfg!(windows) {
                "python".into()
            } else {
                "python3".into()
            }
        })
    }

    fn worker(argv: Vec<String>, restarts: Option<PathBuf>, t: Timings) -> Worker {
        Worker::new(
            argv,
            None,
            None,
            restarts,
            t,
            Arc::new(Log::none()),
            Arc::new(Spawner::new().0),
        )
    }

    fn quit_at_once(code: i32) -> Vec<String> {
        vec![python(), "-c".into(), format!("raise SystemExit({code})")]
    }

    fn wait_exit(w: &Worker) {
        let until = Instant::now() + Duration::from_secs(20);
        while w.peek(|s| s.proc.as_mut().is_some_and(running)) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// A worker that answers only calls with the key from its environment, as httpd.py does.
    const KEYED: &str = r#"
import http.server, os, sys
key = os.environ.get("KAFKA_TTS_WORKER_KEY")
class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        ok = key is not None and self.headers.get("X-Kafka-Key") == key
        body = b'{"state": "ready"}'
        self.send_response(200 if ok else 403)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def log_message(self, *args):
        pass
http.server.HTTPServer(("127.0.0.1", int(sys.argv[sys.argv.index("--port") + 1])), Handler).serve_forever()
"#;

    #[test]
    fn a_line_waits_for_a_voice_that_is_back_in_time_with_its_first_sound() {
        let s = Duration::from_secs;
        let voice = || vec!["exe".to_string(), VOICE_WORKER_ARG.to_string()];
        let w = worker(voice(), None, Timings::default());
        let back_in = |secs| w.back_before(Instant::now() + s(secs));
        assert!(!back_in(100), "nothing is known yet");
        w.lock().load_took = Some(s(20));
        w.first_sound_after(s(10));
        assert!(!back_in(100), "it does not rest");
        w.lock().parked = true;
        w.unpark("a line came");
        assert!(back_in(31) && !back_in(29));
        w.first_sound_after(s(1));
        assert!(!back_in(29), "the slowest of the last lines counts");
        for _ in 0..8 {
            w.first_sound_after(Duration::from_millis(1));
        }
        assert!(!back_in(29), "lines from the cache tell nothing");
        for _ in 0..7 {
            w.first_sound_after(s(1));
        }
        assert!(back_in(22) && !back_in(20));
        // It takes longer than last time.
        w.lock().woken = Instant::now().checked_sub(s(60));
        assert!(back_in(2) && !back_in(0));
        w.waited_in_vain();
        assert!(!back_in(100), "one line has waited for this load, and that is enough");
        w.replace_argv(voice(), true);
        assert!(!back_in(100), "another model");
        // A voice in Python is never waited for.
        let w = worker(vec!["python".into()], None, Timings::default());
        w.lock().load_took = Some(s(1));
        w.first_sound_after(s(1));
        w.lock().parked = true;
        w.unpark("a line came");
        assert!(!w.back_before(Instant::now() + s(100)));
    }

    #[test]
    fn a_worker_with_a_key_answers_its_supervisor_and_nobody_else() {
        let key = fresh_key().unwrap();
        assert!(key.len() == 32 && key != fresh_key().unwrap(), "{key}");
        let argv = vec![python(), "-c".into(), KEYED.into()];
        let w = worker(argv, None, Timings::default()).with_key(Some(key.clone()));
        let until = Instant::now() + Duration::from_secs(20);
        while !w.ready() {
            assert!(Instant::now() < until, "{}", w.health().dumps());
            w.tick(); // starts it, then reads its /health with the key
            std::thread::sleep(Duration::from_millis(50));
        }
        let (port, t) = (w.live_port().unwrap(), Duration::from_secs(2));
        assert_eq!(w.call("GET", "/health", None, t).unwrap().0, 200);
        assert_eq!(call(port, None, "GET", "/health", None, t).unwrap().0, 403);
        assert_eq!(call(port, Some("guessed"), "GET", "/health", None, t).unwrap().0, 403);
        assert_eq!(w.key_line(), format!("X-Kafka-Key: {key}\r\n"));
        w.stop();
        // Without a key (Transport http) nothing changes on the wire
        assert_eq!(worker(quit_at_once(0), None, Timings::default()).key_line(), "");
    }

    // test_supervisor.py: test_a_worker_that_dies_at_once_is_started_again_later_and_later
    #[test]
    fn a_worker_that_dies_at_once_is_started_again_later_and_later() {
        let w = worker(quit_at_once(7), None, Timings::default());
        w.tick(); // starts it
        wait_exit(&w);
        w.tick();
        let first = w.peek(|s| s.next_start.unwrap().saturating_duration_since(Instant::now()));
        assert!(
            first > Duration::from_secs(8) && first <= Duration::from_secs(10),
            "{first:?}"
        );
        let h = w.health();
        assert_eq!(h.get("state").unwrap().as_str(), Some("error"));
        let err = h.get("error").unwrap().as_str().unwrap();
        assert!(
            err.contains("exit code 7") && err.contains("starting it again in"),
            "{err}"
        );
        w.peek(|s| s.next_start = Some(Instant::now()));
        w.tick(); // starts it
        wait_exit(&w);
        w.tick();
        let second = w.peek(|s| s.next_start.unwrap().saturating_duration_since(Instant::now()));
        assert!(
            second > Duration::from_secs(18) && second <= Duration::from_secs(20),
            "{second:?}"
        );
        assert_eq!(w.starts(), 2);
    }

    // test_a_parked_worker_starts_again_for_a_new_model_but_not_for_new_voice_settings
    #[test]
    fn a_parked_worker_stays_down_until_unparked() {
        let w = worker(vec![python(), "-c".into(), "pass".into()], None, Timings::default());
        w.park("test", None);
        w.replace_argv(
            vec![python(), "-c".into(), "pass".into(), "--seed".into(), "7".into()],
            false,
        );
        assert!(w.parked() && w.peek(|s| s.next_start.is_none()));
        w.tick();
        assert!(w.peek(|s| s.proc.is_none()));
        assert_eq!(w.health().get("state").unwrap().as_str(), Some("idle"));
        assert!(w.unpark("a model was picked") && !w.parked());
        assert!(!w.unpark("again"));
    }

    /// A model swap holds the watch off until the old worker has gone (its VRAM free), then lets it start the
    /// new one.
    #[test]
    fn a_swap_starts_the_new_worker_only_once_the_old_one_has_gone() {
        let w = worker(vec![python(), "-c".into(), "pass".into()], None, Timings::default());
        w.peek(|s| s.swapping = true);
        w.tick();
        assert!(
            w.peek(|s| s.proc.is_none()),
            "started while the old worker was still ending"
        );
        assert_eq!(w.health().get("state").unwrap().as_str(), Some("loading"));
        w.peek(|s| {
            s.swapping = false;
            s.proc = Some(sleeper());
        });
        w.replace_argv(
            vec![python(), "-c".into(), "pass".into(), "--seed".into(), "7".into()],
            false,
        );
        assert!(w.peek(|s| s.proc.is_none() && !s.swapping));
        w.tick();
        assert!(
            w.peek(|s| s.proc.is_some()),
            "the new worker starts once the old one has gone"
        );
        w.stop();
    }

    fn sleeper() -> Child {
        let mut cmd = std::process::Command::new(python());
        cmd.args(["-c", "import time; time.sleep(60)"]);
        cmd.spawn().unwrap()
    }

    // test_a_worker_ended_on_purpose_while_it_loads_leaves_no_failed_try (both cases)
    #[test]
    fn a_worker_ended_on_purpose_while_it_loads_leaves_no_failed_try() {
        let dir = std::env::temp_dir().join(format!("kafka-worker-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for before in [None, Some(b"2 1700000000 logon\n".to_vec())] {
            let record = dir.join("restarts.txt");
            let _ = std::fs::remove_file(&record);
            if let Some(b) = &before {
                std::fs::write(&record, b).unwrap();
            }
            let w = worker(vec!["unused".into()], Some(record.clone()), Timings::default());
            let child = sleeper();
            let pid = child.id();
            w.peek(|s| {
                s.tries_before = before.clone();
                s.proc = Some(child);
            });
            std::fs::write(&record, "3 1700000100 logon\n").unwrap(); // it started loading: one more try noted
            assert_eq!(w.park("Free VRAM now", None), Some(pid));
            assert_eq!(std::fs::read(&record).ok(), before);
        }
        // Another model does not wait for the tries of the one before, whether that one still ran or not.
        for (another, left) in [(false, true), (true, false)] {
            for runs in [true, false] {
                let record = dir.join("restarts.txt");
                std::fs::write(&record, "3 1700000100 logon\n").unwrap();
                let w = worker(vec!["unused".into()], Some(record.clone()), Timings::default());
                w.peek(|s| {
                    s.tries_before = Some(b"2 1700000000 logon\n".to_vec());
                    s.proc = runs.then(sleeper);
                });
                w.replace_argv(vec!["unused".into()], another);
                assert_eq!(record.exists(), left, "another model: {another}, runs: {runs}");
            }
        }
        // Nor when it is picked while another call (new voice settings, Free VRAM now) is still ending the old one.
        let record = dir.join("restarts.txt");
        let w = worker(vec!["unused".into()], Some(record.clone()), Timings::default());
        let taken_out = (Some(b"2 1700000000 logon\n".to_vec()), w.peek(|s| s.picks));
        std::fs::write(&record, "3 1700000100 logon\n").unwrap();
        w.replace_argv(vec!["unused".into()], true);
        assert!(!record.exists());
        w.end_on_purpose(sleeper(), false, taken_out.clone());
        assert!(!record.exists());
        // By then the new model may have begun, and its own try counts.
        std::fs::write(&record, "1 1700000200 logon\n").unwrap();
        w.end_on_purpose(sleeper(), false, taken_out);
        assert!(record.exists());
        // test_a_worker_that_loaded_keeps_its_cleared_record_when_ended
        let record = dir.join("restarts.txt");
        let _ = std::fs::remove_file(&record);
        let w = worker(vec!["unused".into()], Some(record.clone()), Timings::default());
        w.peek(|s| {
            s.tries_before = Some(b"1 1700000000 logon\n".to_vec());
            s.proc = Some(sleeper());
            s.ever_ready = true;
        });
        w.park("Free VRAM now", None);
        assert!(!record.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    // test_the_idle_watch_does_not_park_a_worker_that_was_replaced_or_sent_a_line
    #[test]
    fn the_idle_watch_does_not_park_a_worker_that_was_replaced_or_sent_a_line() {
        let w = worker(vec!["unused".into()], None, Timings::default());
        let old = sleeper();
        let new = sleeper();
        let (old_pid, new_pid) = (old.id(), new.id());
        let mut old = old;
        let _ = old.kill();
        let _ = old.wait();
        w.peek(|s| s.proc = Some(new)); // a model pick swapped it after the watch looked
        assert_eq!(w.park("idle", Some(old_pid)), None);
        assert!(!w.parked() && w.peek(|s| s.proc.as_mut().is_some_and(running)));
        w.line_came(); // a line just came
        assert_eq!(w.park("idle", Some(new_pid)), None);
        assert!(!w.parked());
        w.stop();
    }

    #[test]
    fn a_late_line_cannot_change_the_replacement_workers_timing_or_end_it() {
        let w = worker(vec!["unused".into()], None, Timings::default());
        w.peek(|s| {
            s.proc = Some(sleeper());
            s.starts = 1;
        });
        let old = w.starts();
        assert!(w.line_current(old));
        w.replace_argv(w.argv(), true);
        let took = Duration::from_secs(1);
        assert!(!w.line_current(old));
        assert!(!w.record_first_sound(old, took, Some(false)));
        w.peek(|s| {
            s.starts += 1;
            s.proc = Some(sleeper());
            s.slow_lines = 2;
        });
        assert!(!w.line_current(old));
        assert!(!w.record_first_sound(old, took, Some(true)));
        assert!(!w.record_first_sound(old, took, Some(false)));
        assert!(w.peek(|s| s.first_sounds.is_empty() && s.slow_lines == 2 && s.proc.as_mut().is_some_and(running)));
        let current = w.starts();
        assert!(w.record_first_sound(current, took, None));
        assert!(w.peek(|s| s.first_sounds.len() == 1 && s.slow_lines == 2));
        assert!(w.record_first_sound(current, took, Some(false)));
        assert!(w.peek(|s| s.first_sounds.len() == 2 && s.slow_lines == 0));
        w.stop();
    }

    // test_frame... is in relay; here: three slow lines end the worker
    #[test]
    fn three_slow_lines_in_a_row_end_the_worker() {
        let w = worker(vec!["unused".into()], None, Timings::default());
        w.peek(|s| s.proc = Some(sleeper()));
        w.line_was_slow(true);
        w.line_was_slow(false);
        w.line_was_slow(true);
        w.line_was_slow(true);
        assert!(w.peek(|s| s.proc.as_mut().is_some_and(running)));
        w.line_was_slow(true);
        let until = Instant::now() + Duration::from_secs(5);
        while w.peek(|s| s.proc.as_mut().is_some_and(running)) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!w.peek(|s| s.proc.as_mut().is_some_and(running)));
    }
}
