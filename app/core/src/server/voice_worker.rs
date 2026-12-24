//! A process that speaks for the server (`Koaxia TTS.exe --voice-worker`): the same small HTTP server as the Python
//! worker's (`server/kafkatts/httpd.py`), so `worker.rs` starts, asks and replaces either in the same way. Why a process
//! of its own: a driver that crashes, a model that hangs or a card that is reset is cured only by ending the process.
//!
//! The voice itself comes from outside, behind [`Voice`]: this crate never links ONNX Runtime. [`hum`] is a stand-in
//! for the tests. The contract, field by field: `docs/skills/kafka-voice-worker/SKILL.md`.

use std::net::{Shutdown, TcpListener};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::cli::Options;
use super::frames::{KEY_ENV, KEY_HEADER, SAMPLE_RATE, Writer, pcm16, watch_hangup};
use super::guard::{self, RefusalLog};
use super::http::{self, Conn};
use super::log::{self, Log};
use super::pyjson::{Json, float_repr, py_round};
use super::settings;
use super::supervisor::{first_chars, py_repr, read_speak};
use super::timings::Timings;

/// "Start me again fresh": a load that failed, a card that was lost, or a server that is gone.
const FRESH: i32 = 3;
/// Bad options, or a port that cannot be had.
const REFUSED: i32 = 2;

/// Why a line got no sound, or no more of it.
#[derive(Debug, Clone, PartialEq)]
pub enum SayError {
    /// Nobody wants it any more.
    Stopped,
    /// The device is gone: no line will work in this process again.
    CardLost(String),
    /// This line failed; the next may work.
    Failed(String),
}

/// A voice that is loaded and has said a line on the device it will use. Dropping it frees the device.
pub trait Voice: Send {
    /// Where it runs, for people ("DirectML").
    fn device(&self) -> String;

    /// Says one line, cleaned already, and gives `sound` its samples as they are made: 24 kHz mono, -1..1. A line
    /// without a word in it is no error and has no sound. `over` turns true once nobody wants the line: look at it at
    /// every token and return [`SayError::Stopped`], because the next line waits behind this one.
    fn say(&mut self, text: &str, over: &Arc<AtomicBool>, sound: &mut dyn FnMut(&[f32])) -> Result<(), SayError>;
}

/// Loads the voice that the options name and warms it up, or says why not. It may take minutes.
pub type Load = Box<dyn Fn(&Options) -> Result<Box<dyn Voice>, String> + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Loading,
    Ready,
    Error,
}

impl State {
    fn name(self) -> &'static str {
        match self {
            State::Loading => "loading",
            State::Ready => "ready",
            State::Error => "error",
        }
    }
}

struct Status {
    state: State,
    error: Option<String>,
    device: Option<String>,
    loading_since: Instant,
    loaded_in: Option<Duration>,
    lines: u64,
    /// Seconds of speech for a second of work, averaged over the lines (`SpeedMeter` in pacing.py).
    speed: Option<f64>,
    idle_unload_minutes: f64,
}

struct Service {
    options: Options,
    load: Load,
    /// Held while a line is said: one at a time.
    voice: Mutex<Option<Box<dyn Voice>>>,
    st: Mutex<Status>,
    /// What every call has to carry, in pipe mode.
    key: Option<String>,
    refusals: RefusalLog,
    log: Arc<Log>,
    t: Timings,
    /// Ends the process with a code.
    leave: Box<dyn Fn(i32) + Send + Sync>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Compares without telling by the time it takes how much of the key was right (`hmac.compare_digest`).
fn same_key(given: &str, key: &str) -> bool {
    given.len() == key.len() && given.bytes().zip(key.bytes()).fold(0, |diff, (a, b)| diff | (a ^ b)) == 0
}

impl Service {
    fn new(options: Options, load: Load, key: Option<String>, log: Arc<Log>, t: Timings) -> Service {
        let idle = options.number("--idle-unload-minutes").unwrap_or(0.0);
        Service {
            options,
            load,
            voice: Mutex::new(None),
            st: Mutex::new(Status {
                state: State::Loading,
                error: None,
                device: None,
                loading_since: Instant::now(),
                loaded_in: None,
                lines: 0,
                speed: None,
                idle_unload_minutes: idle,
            }),
            key,
            refusals: RefusalLog::default(),
            log,
            t,
            leave: Box::new(leave),
        }
    }

    /// The first part of `backend` in /health: the model's id.
    fn model(&self) -> &str {
        self.options.get("--backend").unwrap_or("voice")
    }

    /// Loads the voice on a thread of its own. When that fails the process ends a little later, because only a fresh
    /// one can cure a driver that broke; until then /health says why.
    fn start_loading(self: &Arc<Self>) {
        let me = self.clone();
        let started = std::thread::Builder::new()
            .name("kafkatts-load".into())
            .spawn(move || me.load());
        if let Err(e) = started {
            self.log.error(&format!("cannot start loading: {e}"));
            (self.leave)(FRESH);
        }
    }

    fn load(&self) {
        let since = lock(&self.st).loading_since;
        match (self.load)(&self.options) {
            Ok(voice) => {
                let device = voice.device();
                *lock(&self.voice) = Some(voice);
                let took = since.elapsed();
                let mut st = lock(&self.st);
                st.state = State::Ready;
                st.device = Some(device.clone());
                st.loaded_in = Some(took);
                drop(st);
                self.log.info(&format!(
                    "{} is ready on {device} after {:.1} s",
                    self.model(),
                    took.as_secs_f64()
                ));
            }
            Err(why) => {
                self.failed(&why);
                self.log
                    .error(&format!("{} did not load, so this process ends: {why}", self.model()));
                std::thread::sleep(self.t.exit_after_failure);
                (self.leave)(FRESH);
            }
        }
    }

    fn failed(&self, why: &str) {
        let mut st = lock(&self.st);
        st.state = State::Error;
        st.error = Some(why.to_string());
    }

    fn health(&self) -> Json {
        let st = lock(&self.st);
        let backend = match &st.device {
            Some(device) => format!("{} ({device})", self.model()),
            None => self.model().to_string(),
        };
        let seconds = |d: Duration| d.as_secs_f64().round() as i64;
        let loading = (st.state == State::Loading).then(|| seconds(st.loading_since.elapsed()));
        Json::obj()
            .with("state", st.state.name())
            .with("error", st.error.clone())
            .with("backend", backend)
            .with("sample_rate", SAMPLE_RATE)
            .with("loading_s", loading)
            .with("last_load_s", st.loaded_in.map(seconds))
            .with("speed", Json::Float(py_round(st.speed.unwrap_or(1.0), 3)))
            .with("lines", st.lines)
            .with("cached_lines", 0)
            .with("cache_hits", 0)
            .with("consistency", self.consistency())
            .with("seed", self.seed())
            .with("idle_unload_minutes", Json::Float(py_round(st.idle_unload_minutes, 2)))
    }

    /// These two mean nothing to this voice. The server put them on the command line, and asks for them back.
    fn consistency(&self) -> &str {
        self.options
            .get("--consistency")
            .unwrap_or(settings::DEFAULT_CONSISTENCY)
    }

    fn seed(&self) -> i64 {
        self.options.number("--seed").unwrap_or(settings::DEFAULT_SEED)
    }

    fn handle(&self, conn: &mut Conn) {
        self.answer(conn);
        // The hang-up watch holds a second handle to the connection: without this it stays open.
        let _ = conn.stream.shutdown(Shutdown::Both);
    }

    fn answer(&self, conn: &mut Conn) {
        let (method, route) = (conn.request.method.clone(), conn.request.route());
        let refused = guard::refusal(&method, &route, &conn.request.headers).or_else(|| {
            let key = self.key.as_deref()?;
            let given = conn.request.headers.get(KEY_HEADER).unwrap_or("");
            (!same_key(given, key)).then_some((403, "only the TTS server that started this worker may call it"))
        });
        if let Some((status, reason)) = refused {
            guard::turn_away(conn, &self.log, &self.refusals, status, reason);
            return;
        }
        match (method.as_str(), route.as_str()) {
            ("GET", "/health") if guard::from_browser(&conn.request.headers) => {
                let page = guard::health_for_page(&self.health());
                let _ = conn.send(&http::json_response(200, &page, true));
            }
            ("GET", "/health") => conn.send_json(200, &self.health()),
            ("POST", "/speak") => self.speak(conn),
            ("POST", "/voice-settings") => self.set_voice_settings(conn),
            _ => {
                conn.skip_body(64 * 1024);
                conn.send_json(404, &Json::obj().with("error", "not found"));
            }
        }
    }

    /// Only the rest time can change here. For anything else the server starts a new worker.
    fn set_voice_settings(&self, conn: &mut Conn) {
        let minutes = conn.json_body(false).and_then(|body| {
            let given = body.get_some("idle_unload_minutes").map(Json::py_float);
            match given {
                None => Ok(None),
                Some(Some(v)) if v.is_finite() && v >= 0.0 => Ok(Some(v)),
                Some(_) => Err("invalid idle_unload_minutes"),
            }
        });
        let minutes = match minutes {
            Ok(minutes) => minutes,
            Err(e) => {
                conn.send_json(400, &Json::obj().with("ok", false).with("error", e));
                return;
            }
        };
        let now = {
            let mut st = lock(&self.st);
            st.idle_unload_minutes = minutes.unwrap_or(st.idle_unload_minutes);
            st.idle_unload_minutes
        };
        if minutes.is_some() {
            self.log
                .info(&format!("the voice rests after {} min now", float_repr(now)));
        }
        conn.send_json(
            200,
            &Json::obj()
                .with("ok", true)
                .with("consistency", self.consistency())
                .with("seed", self.seed())
                .with("idle_unload_minutes", Json::Float(now))
                .with("restarting", false),
        );
    }

    fn speak(&self, conn: &mut Conn) {
        // The rate is checked and not followed yet.
        let (text, _rate) = match read_speak(conn) {
            Ok(line) => line,
            Err(e) => {
                conn.send_json(400, &Json::obj().with("error", e));
                return;
            }
        };
        let state = lock(&self.st).state;
        if state != State::Ready {
            let mut body = Json::obj().with("error", format!("model {}", state.name()));
            body.merge(&self.health());
            conn.send_json(503, &body);
            return;
        }
        let rate = SAMPLE_RATE.to_string();
        let head = http::head(
            200,
            &[
                ("Content-Type", "application/x-kafka-pcm"),
                ("X-Sample-Rate", &rate),
                ("Cache-Control", "no-store"),
                ("Connection", "close"),
            ],
        );
        if conn.send(&head).is_err() {
            return;
        }
        let watch = watch_hangup(conn);
        let Ok(mut writer) = Writer::new(&*conn.stream, watch.gone.clone()) else {
            return;
        };
        let asked = Instant::now();
        let said = self.say(&text, &watch.gone, &writer);
        let shown = py_repr(&first_chars(&text, 80));
        let ms = asked.elapsed().as_millis();
        match &said {
            Ok(line) => {
                // Counted before the end frame goes out: whoever has read it finds the line in /health.
                lock(&self.st).lines += 1;
                let _ = writer.end();
                self.log.info(&format!(
                    "line {shown}: {:.1} s of speech in {ms} ms, the first after {}",
                    line.seconds(),
                    line.first.map_or("none".into(), |d| format!("{} ms", d.as_millis()))
                ));
            }
            Err(SayError::Stopped) => self
                .log
                .info(&format!("line {shown} stopped by the client after {ms} ms")),
            Err(SayError::Failed(why)) => self.log.error(&format!("line {shown} failed: {why}")),
            Err(SayError::CardLost(why)) => {
                // /health would go on saying "ready" while every line fails.
                self.failed(why);
                self.log.error(&format!(
                    "line {shown} failed, and so would the next: this process ends for a fresh one ({why})"
                ));
            }
        }
        writer.finish();
        if matches!(said, Err(SayError::CardLost(_))) {
            // The server must see this line fail before the process goes: the backup voice then has it at once.
            let _ = conn.stream.shutdown(Shutdown::Both);
            (self.leave)(FRESH);
        }
    }

    /// Says `text` once the line before it is done.
    fn say(&self, text: &str, over: &Arc<AtomicBool>, writer: &Writer) -> Result<Said, SayError> {
        let mut voice = lock(&self.voice);
        if over.load(Ordering::SeqCst) {
            return Err(SayError::Stopped); // while it waited its turn
        }
        let voice = voice
            .as_mut()
            .ok_or_else(|| SayError::Failed("the voice is not loaded".into()))?;
        let started = Instant::now();
        let mut line = Said::default();
        voice.say(text, over, &mut |samples| {
            if samples.is_empty() {
                return;
            }
            line.first.get_or_insert_with(|| started.elapsed());
            line.samples += samples.len();
            let _ = writer.sound(&pcm16(samples));
        })?;
        let took = started.elapsed().as_secs_f64();
        if line.seconds() >= 0.32 && took > 0.0 {
            let speed = line.seconds() / took;
            let mut st = lock(&self.st);
            st.speed = Some(st.speed.map_or(speed, |before| 0.7 * before + 0.3 * speed));
        }
        Ok(line)
    }
}

/// What a line came to.
#[derive(Default)]
struct Said {
    samples: usize,
    first: Option<Duration>,
}

impl Said {
    fn seconds(&self) -> f64 {
        self.samples as f64 / f64::from(SAMPLE_RATE)
    }
}

/// Ends the process.
fn leave(code: i32) {
    #[cfg(windows)]
    crate::win::process::leave(code);
    #[cfg(not(windows))]
    std::process::exit(code);
}

/// Returns once the process `pid` is gone: the server that started this one. On Windows the server's job ends its
/// children as well.
fn wait_for_end(pid: u32, look: Duration) {
    #[cfg(windows)]
    {
        let _ = look;
        crate::win::process::wait_for_end(pid);
    }
    #[cfg(not(windows))]
    {
        // One that ended and was not waited for yet ("Z") is gone as well.
        let there = || {
            std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .is_ok_and(|s| !s.rsplit(')').next().unwrap_or("").trim_start().starts_with('Z'))
        };
        while there() {
            std::thread::sleep(look);
        }
    }
}

/// The key of this start, taken out of the environment so that nothing started from here gets it.
fn take_key() -> Option<String> {
    let key = std::env::var_os(KEY_ENV)?;
    // SAFETY: the first thing `main` does, and `main` is called before the process starts any thread.
    unsafe { std::env::remove_var(KEY_ENV) };
    let key = key.to_string_lossy().into_owned();
    (!key.is_empty()).then_some(key)
}

/// Runs the worker until it is ended, with the arguments after `--voice-worker`. Call it before anything has started a
/// thread. Returns the process's exit code.
pub fn main(args: &[String], load: Load) -> i32 {
    let key = take_key();
    let options = Options::read(args);
    let log_path = options.get("--log").map_or_else(
        || super::run::default_log_path().with_file_name("qwen.log"),
        PathBuf::from,
    );
    log::note_panics(&log_path);
    #[cfg(windows)]
    crate::win::no_crash_boxes();
    let log = Arc::new(Log::open(&log_path, options.has("--verbose")));
    let Some(port) = options.number::<u16>("--port") else {
        log.error("the voice worker was started without a port");
        return REFUSED;
    };
    let listener = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(l) => l,
        Err(e) => {
            log.error(&format!("cannot listen on 127.0.0.1:{port}: {e}"));
            return REFUSED;
        }
    };
    let t = Timings::from_env();
    if let Some(parent) = options.number::<u32>("--parent-pid") {
        let (log, look) = (log.clone(), t.parent_look);
        let watching = std::thread::Builder::new()
            .name("kafkatts-parent".into())
            .spawn(move || {
                wait_for_end(parent, look);
                log.error("the server that started this worker has gone: the worker ends");
                leave(FRESH);
            });
        if watching.is_err() {
            return FRESH;
        }
    }
    let service = Arc::new(Service::new(options, load, key, log.clone(), t));
    log.info(&format!(
        "listening on http://127.0.0.1:{port} ({}, pid {})",
        service.model(),
        std::process::id()
    ));
    // The port answers before the voice is there: /health tells how far it is.
    service.start_loading();
    http::serve(
        listener,
        Arc::new(move |conn: &mut Conn| service.handle(conn)),
        Arc::new(AtomicBool::new(false)),
    );
    0
}

/// A stand-in for the voice: a hummed tone shaped like speech, `--stub-speed` times as fast as it plays
/// (`StubBackend` in backends.py). `--stub-load-s` and `--stub-fail` say how it loads.
pub fn hum(options: &Options) -> Result<Box<dyn Voice>, String> {
    std::thread::sleep(seconds(options.number("--stub-load-s").unwrap_or(0.0)));
    if options.has("--stub-fail") {
        return Err("the stub was told to fail (--stub-fail)".into());
    }
    Ok(Box::new(Hum {
        speed: options.number("--stub-speed").unwrap_or(4.0),
    }))
}

fn seconds(s: f64) -> Duration {
    Duration::try_from_secs_f64(s).unwrap_or_default()
}

struct Hum {
    speed: f64,
}

impl Voice for Hum {
    fn device(&self) -> String {
        "stub".into()
    }

    fn say(&mut self, text: &str, over: &Arc<AtomicBool>, sound: &mut dyn FnMut(&[f32])) -> Result<(), SayError> {
        use std::f64::consts::TAU;
        if !text.chars().any(char::is_alphanumeric) {
            return Ok(());
        }
        let rate = f64::from(SAMPLE_RATE);
        let total = ((text.chars().count() as f64 / 14.0).max(0.4) * rate) as usize;
        // As much at a time as a token of the real voice makes: it stops between two of them.
        const TOKEN: usize = SAMPLE_RATE as usize / 25;
        let mut phase = 0.0;
        for start in (0..total).step_by(TOKEN) {
            if over.load(Ordering::SeqCst) {
                return Err(SayError::Stopped);
            }
            let samples: Vec<f32> = (start..total.min(start + TOKEN))
                .map(|i| {
                    let t = i as f64 / rate;
                    phase += TAU * (200.0 + 25.0 * (TAU * 0.7 * t).sin()) / rate;
                    (0.25 * (0.55 + 0.45 * (TAU * 4.0 * t).sin()).powi(2) * phase.sin()) as f32
                })
                .collect();
            std::thread::sleep(seconds(samples.len() as f64 / rate / self.speed));
            sound(&samples);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
