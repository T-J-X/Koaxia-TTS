//! The supervisor: the HTTP routes on 127.0.0.1:41729, who speaks the next line (the worker, else Piper), the
//! relay of the worker's frames, and the voice settings and model picks. A port of `Supervisor` and
//! `SupervisorHandler` in supervisor.py; every answer is the Python one's, byte for byte where it can be.
//!
//! GET /health answers for both voices: "state" and "error" are the worker's (what the installer and Doctor
//! wait for), "voice" is who speaks the next line ("qwen", "piper" or "none"), "piper" is the fallback's state,
//! and "lines_by_voice" and "last_line" say who spoke.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use super::cli;
use super::guard::{self, RefusalLog};
use super::hardware::detect_hardware;
use super::http::{self, Conn};
use super::log::Log;
use super::models::{self, ModelManager, ModelSpec};
use super::piper::{Piper, Said};
use super::pyjson::Json;
use super::settings;
use super::textnorm::{self, LexiconFile};
use super::timings::Timings;
use super::worker::Worker;

/// The bridge's sample rate.
pub const SAMPLE_RATE: u32 = 24_000;
/// The largest JSON body taken (httpd.MAX_BODY).
pub const MAX_BODY: i64 = 64 * 1024;
/// The end frame: a zero length.
pub const END: [u8; 4] = [0, 0, 0, 0];

/// SAPI rate (-10..10) to a speed factor: 10 is three times as fast, -10 a third (stretch.rate_to_speed).
pub fn rate_to_speed(rate: i64) -> f64 {
    let rate = rate.clamp(-10, 10) as f64;
    3f64.powf(rate / 10.0).clamp(0.4, 2.5)
}

/// Python's `repr()` of a string, for the log.
pub fn py_repr(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(quote);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_control() => {
                let n = c as u32;
                if n < 0x100 {
                    out.push_str(&format!("\\x{n:02x}"));
                } else {
                    out.push_str(&format!("\\u{n:04x}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// The worker's /speak request for a line the supervisor has already cleaned with the lexicon
/// (`speak_body` in supervisor.py).
pub fn speak_body(clean: &str, rate: i64) -> String {
    Json::obj()
        .with("text", clean)
        .with("rate", rate)
        .with("clean", true)
        .dumps()
}

fn first_chars(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

/// Follows the frames a reply carries, to tell whether its end frame came (`FrameEnd`).
#[derive(Default)]
pub struct FrameEnd {
    buf: Vec<u8>,
    left: u64,
    pub done: bool,
}

impl FrameEnd {
    /// Follows `data`; returns how many of its bytes belong to the reply (all, or up to the end frame's last).
    pub fn feed(&mut self, data: &[u8]) -> usize {
        let mut i = 0;
        while i < data.len() && !self.done {
            if self.left > 0 {
                let take = self.left.min((data.len() - i) as u64);
                self.left -= take;
                i += take as usize;
                continue;
            }
            let need = 4 - self.buf.len();
            let end = (i + need).min(data.len());
            self.buf.extend_from_slice(&data[i..end]);
            i = end;
            if self.buf.len() == 4 {
                let length = u32::from_le_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]]);
                self.buf.clear();
                if length == 0 {
                    self.done = true;
                }
                self.left = u64::from(length);
            }
        }
        i
    }
}

/// Writes to the client from a thread of its own, and tells whether the client is still there (`Writer`).
struct Writer {
    tx: Option<Sender<Vec<u8>>>,
    failed: Arc<AtomicBool>,
    gone: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    fn new(stream: &dyn http::Duplex, gone: Arc<AtomicBool>) -> io::Result<Writer> {
        let mut out = stream.try_clone()?;
        let failed = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let f = failed.clone();
        let thread = std::thread::Builder::new()
            .name("kafkatts-writer".into())
            .spawn(move || {
                for data in rx {
                    if f.load(Ordering::SeqCst) {
                        continue;
                    }
                    if out.write_all(&data).and_then(|()| out.flush()).is_err() {
                        f.store(true, Ordering::SeqCst);
                    }
                }
            })?;
        Ok(Writer {
            tx: Some(tx),
            failed,
            gone,
            thread: Some(thread),
        })
    }

    fn write(&self, data: &[u8]) -> io::Result<()> {
        if self.failed.load(Ordering::SeqCst) {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "the client hung up"));
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send(data.to_vec());
        }
        Ok(())
    }

    /// False once the client has closed the connection (it sends nothing after its request).
    fn alive(&self) -> bool {
        !self.failed.load(Ordering::SeqCst) && !self.gone.load(Ordering::SeqCst)
    }

    fn finish(&mut self) {
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.finish();
    }
}

/// Reads `sock` to its end on a thread of its own: each chunk as it comes, an empty one at the end, or the error.
fn read_on_a_thread(mut sock: TcpStream) -> mpsc::Receiver<io::Result<Vec<u8>>> {
    let (tx, rx) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("kafkatts-relay".into())
        .spawn(move || {
            let mut buf = vec![0u8; 65536];
            loop {
                match sock.read(&mut buf) {
                    Ok(n) => {
                        if tx.send(Ok(buf[..n].to_vec())).is_err() || n == 0 {
                            return;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        return;
                    }
                }
            }
        });
    rx
}

/// Watches the client's side of the connection: the bridge sends nothing after its request, so input ending
/// (or failing) means it hung up. The watch ends when the line does.
fn watch_hangup(conn: &Conn) -> http::Watch {
    conn.end_of_request();
    conn.stream.watch_hangup()
}

/// Whether the connection may take another request after a clean line: only the pipe, and only for an
/// HTTP/1.1 request that did not ask to close (a client that reads to the close must get one).
fn may_keep(conn: &Conn) -> bool {
    conn.stream.is_pipe()
        && conn.request.version == "HTTP/1.1"
        && !conn
            .request
            .headers
            .get("Connection")
            .is_some_and(|c| c.eq_ignore_ascii_case("close"))
}

struct Lines {
    lines_by_voice: Json,
    last_line: Json,
}

struct Voice {
    consistency: String,
    seed: i64,
    idle_auto: bool,
    idle_minutes: f64,
}

pub struct Supervisor {
    pub worker: Arc<Worker>,
    pub piper: Arc<Piper>,
    lexicon: LexiconFile,
    pub models: Option<Arc<ModelManager>>,
    state_dir: Option<PathBuf>,
    voice: Mutex<Voice>,
    started: SystemTime,
    said: Mutex<Lines>,
    refusals: RefusalLog,
    /// R2, `Transport` pipe: TCP answers only `GET /health`, everything else comes over the pipe.
    pipe_only: AtomicBool,
    pub log: Arc<Log>,
    t: Timings,
}

/// What `_read_json_body` gives: the object, or why not.
type Body = Result<Json, &'static str>;

impl Supervisor {
    /// `idle_unload_minutes` None: nobody chose one, so each model gets its own default, also after a swap.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        worker: Arc<Worker>,
        piper: Arc<Piper>,
        lexicon: LexiconFile,
        models: Option<Arc<ModelManager>>,
        state_dir: Option<PathBuf>,
        consistency: &str,
        seed: i64,
        idle_unload_minutes: Option<f64>,
        log: Arc<Log>,
        t: Timings,
    ) -> Supervisor {
        let consistency = consistency.trim().to_lowercase();
        Supervisor {
            worker,
            piper,
            lexicon,
            models,
            state_dir,
            voice: Mutex::new(Voice {
                consistency: if consistency.is_empty() {
                    settings::DEFAULT_CONSISTENCY.into()
                } else {
                    consistency
                },
                seed,
                idle_auto: idle_unload_minutes.is_none(),
                idle_minutes: idle_unload_minutes.unwrap_or(0.0),
            }),
            started: SystemTime::now(),
            said: Mutex::new(Lines {
                lines_by_voice: Json::obj().with("qwen", 0).with("piper", 0),
                last_line: Json::Null,
            }),
            refusals: RefusalLog::default(),
            pipe_only: AtomicBool::new(false),
            log,
            t,
        }
    }

    fn voice_lock(&self) -> MutexGuard<'_, Voice> {
        self.voice.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts Piper's load and the worker's watch, each on a thread of its own.
    pub fn start(self: &Arc<Self>) {
        let piper = self.piper.clone();
        let _ = std::thread::Builder::new()
            .name("kafkatts-piper".into())
            .spawn(move || piper.load());
        let w = self.worker.clone();
        let _ = std::thread::Builder::new()
            .name("kafkatts-worker".into())
            .spawn(move || w.run());
    }

    pub fn voice(&self) -> &'static str {
        // A Piper process that ended is started again even while Qwen3-TTS speaks: otherwise it stays down until a
        // line Qwen3-TTS cannot say (an idle reload, a stall) gets a 503 instead of Piper. supervisor.py runs Piper
        // in its own process, so it has no such step.
        self.restart_piper_if_needed();
        if self.worker.ready() {
            "qwen"
        } else if self.piper.state() == "ready" {
            "piper"
        } else {
            "none"
        }
    }

    /// A Piper process that ended (between lines, or in one) is started again, one start at a time.
    fn restart_piper_if_needed(&self) {
        if self.piper.needs_restart() {
            let piper = self.piper.clone();
            let _ = std::thread::Builder::new()
                .name("kafkatts-piper".into())
                .spawn(move || piper.load());
        }
    }

    pub fn health(&self) -> Json {
        let qwen = self.worker.health();
        let mut out = qwen.clone();
        if let Some(mm) = &self.models {
            let spec = mm.active_spec();
            out.set("model_id", Json::from(spec.id.as_str()));
            out.set("model_name", Json::from(spec.name.as_str()));
            out.set("downloading_model", mm.downloading_summary().unwrap_or(Json::Null));
        }
        let (lines, last) = {
            let s = self.said.lock().unwrap_or_else(|e| e.into_inner());
            (s.lines_by_voice.clone(), s.last_line.clone())
        };
        let since = self
            .started
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let (consistency, seed) = {
            let v = self.voice_lock();
            (v.consistency.clone(), v.seed)
        };
        out.set("sample_rate", Json::from(SAMPLE_RATE));
        out.set("voice", Json::from(self.voice()));
        out.set(
            "piper",
            Json::obj()
                .with("state", self.piper.state())
                .with("error", self.piper.error()),
        );
        out.set("lines_by_voice", lines);
        out.set("last_line", last);
        out.set(
            "supervisor",
            Json::obj().with("pid", std::process::id()).with("since", since),
        );
        out.set(
            "consistency",
            qwen.get("consistency").cloned().unwrap_or(Json::Str(consistency)),
        );
        out.set("seed", qwen.get("seed").cloned().unwrap_or(Json::Int(seed)));
        out.set(
            "idle_unload_minutes",
            qwen.get("idle_unload_minutes")
                .cloned()
                .unwrap_or(Json::Float(self.effective_idle_unload_minutes())),
        );
        out
    }

    /// What the worker uses: the chosen value, or (automatic) its model's default.
    pub fn effective_idle_unload_minutes(&self) -> f64 {
        let (auto, minutes) = {
            let v = self.voice_lock();
            (v.idle_auto, v.idle_minutes)
        };
        if auto {
            settings::default_idle_unload_minutes(&cli::active_backend(&self.worker.argv()))
        } else {
            minutes
        }
    }

    pub fn voice_settings(&self) -> Json {
        let idle = self.effective_idle_unload_minutes();
        let v = self.voice_lock();
        Json::obj()
            .with("consistency", v.consistency.as_str())
            .with("seed", v.seed)
            .with("idle_unload_minutes", Json::Float(idle))
            .with("idle_unload_auto", v.idle_auto)
            .with(
                "presets",
                Json::Array(
                    settings::CONSISTENCY_PRESET_ORDER
                        .iter()
                        .map(|p| Json::from(*p))
                        .collect(),
                ),
            )
    }

    fn post_worker_json(&self, path: &str, body: &Json) -> Option<Json> {
        let (status, data) = self
            .worker
            .call("POST", path, Some(body.dumps().as_bytes()), Duration::from_secs(5))?;
        (status == 200)
            .then(|| Json::parse(&String::from_utf8_lossy(&data)).ok())
            .flatten()
    }

    pub fn set_voice_settings(
        &self,
        consistency: Option<&Json>,
        seed: Option<&Json>,
        idle: Option<&Json>,
    ) -> (u16, Json) {
        let (cur_cons, cur_seed) = {
            let v = self.voice_lock();
            (v.consistency.clone(), v.seed)
        };
        let cons = consistency.map_or(cur_cons.clone(), Json::py_str).trim().to_lowercase();
        if !settings::is_preset(&cons) {
            let given = consistency.map_or(cur_cons.clone(), Json::py_str);
            return (
                400,
                Json::obj().with("ok", false).with(
                    "error",
                    format!(
                        "unknown consistency '{given}'; expected one of {}",
                        settings::CONSISTENCY_PRESET_ORDER.join(", ")
                    ),
                ),
            );
        }
        let seed_val = match seed {
            None => cur_seed,
            Some(s) => match s.py_int() {
                Some(v) => v,
                None => {
                    return (
                        400,
                        Json::obj()
                            .with("ok", false)
                            .with("error", format!("invalid seed '{}'", s.py_str())),
                    );
                }
            },
        };
        // None: not chosen in this request. An automatic idle unload stays automatic (not saved, not put on the
        // worker's command line), so a later model swap still gets that model's default.
        let chosen = match idle {
            None => None,
            Some(v) => match v.py_float() {
                Some(f) if f >= 0.0 => Some(f),
                _ => {
                    return (
                        400,
                        Json::obj()
                            .with("ok", false)
                            .with("error", format!("invalid idle_unload_minutes '{}'", v.py_str())),
                    );
                }
            },
        };
        let need_restart = cons != cur_cons || seed_val != cur_seed;
        let (auto, minutes) = {
            let mut v = self.voice_lock();
            v.consistency = cons.clone();
            v.seed = seed_val;
            if let Some(c) = chosen {
                v.idle_minutes = c;
                v.idle_auto = false;
            }
            (v.idle_auto, v.idle_minutes)
        };
        let idle_val = self.effective_idle_unload_minutes();
        if let Some(dir) = &self.state_dir {
            settings::save(dir, &cons, seed_val, chosen);
        }
        let new_argv = cli::replace_worker_voice_args(
            &self.worker.argv(),
            &cons,
            seed_val,
            if auto { None } else { Some(minutes) },
            !need_restart,
        );
        if need_restart {
            self.worker.replace_argv(new_argv);
            self.log.info(&format!(
                "updated voice settings (consistency={cons}, seed={seed_val}, idle_unload={idle_val:.2} min), restarting worker"
            ));
        } else {
            self.worker.set_argv(new_argv);
            if let Some(c) = chosen {
                self.post_worker_json(
                    "/voice-settings",
                    &Json::obj().with("idle_unload_minutes", Json::Float(c)),
                );
                self.log
                    .info(&format!("updated idle_unload_minutes={c:.2} min on worker"));
            }
        }
        let parked = self.worker.parked();
        (
            200,
            Json::obj()
                .with("ok", true)
                .with("consistency", cons)
                .with("seed", seed_val)
                .with("idle_unload_minutes", Json::Float(idle_val))
                // Resting (parked), it stays down: the new settings apply when the next line wakes it
                .with("restarting", need_restart && !parked)
                .with("resting", parked),
        )
    }

    /// Free VRAM now: end the worker, not just its model (its CUDA context and PyTorch's RAM go too).
    pub fn unload_vram(&self) -> (u16, Json) {
        let pid = self.worker.park("Free VRAM now", None);
        (
            200,
            Json::obj()
                .with("ok", true)
                .with("state", "unloaded")
                .with("ended_pid", pid),
        )
    }

    /// Start a resting worker without a line (Kafka Doctor checks that the voice loads).
    pub fn wake(&self) -> (u16, Json) {
        let woke = self.worker.unpark("asked to wake");
        (200, Json::obj().with("ok", true).with("woke", woke))
    }

    /// Persists `spec` as active and offloads and restarts the worker on it.
    pub fn switch_to_model(&self, spec: &ModelSpec) -> Result<(), String> {
        let Some(mm) = &self.models else {
            return Ok(());
        };
        let Some(local) = mm.resolve_path(spec) else {
            return Err(format!("model {} is not installed yet", spec.id));
        };
        mm.save_active_id(&spec.id);
        let argv = cli::replace_worker_model_args(&self.worker.argv(), &local.display().to_string(), &spec.backend);
        self.worker.replace_argv(argv);
        self.worker.unpark(&format!("{} was picked", spec.id));
        self.log.info(&format!(
            "switched active model to {} ({} -> {})",
            spec.id,
            spec.backend,
            local.display()
        ));
        Ok(())
    }

    pub fn select_model(self: &Arc<Self>, model_id: &str) -> (u16, Json) {
        let Some(mm) = &self.models else {
            return (
                400,
                Json::obj()
                    .with("ok", false)
                    .with("error", "model switching is not enabled in this mode"),
            );
        };
        let Some(spec) = mm.resolve_spec_by_id(model_id) else {
            return (
                400,
                Json::obj()
                    .with("ok", false)
                    .with("error", format!("unknown model '{model_id}'")),
            );
        };
        if mm.resolve_path(&spec).is_some() {
            let (ok, reason) = mm.check_activatable(&spec);
            if !ok {
                return (
                    400,
                    Json::obj()
                        .with("ok", false)
                        .with("error", reason)
                        .with("models", Json::Array(mm.list_models())),
                );
            }
            if mm.active_id().to_lowercase() == spec.id.to_lowercase() && self.worker.ready() {
                return (
                    200,
                    Json::obj()
                        .with("ok", true)
                        .with("action", "already_active")
                        .with("model", spec.id.as_str())
                        .with("models", Json::Array(mm.list_models())),
                );
            }
            if let Err(e) = self.switch_to_model(&spec) {
                self.log.error(&e);
            }
            return (
                200,
                Json::obj()
                    .with("ok", true)
                    .with("action", "switched")
                    .with("model", spec.id.as_str())
                    .with("models", Json::Array(mm.list_models())),
            );
        }
        if spec.id.starts_with("hf:") {
            return (
                400,
                Json::obj()
                    .with("ok", false)
                    .with(
                        "error",
                        format!("model {} is not downloaded yet; use /hf/download first", spec.repo),
                    )
                    .with("models", Json::Array(mm.list_models())),
            );
        }
        let me = Arc::downgrade(self);
        let (ok, msg) = mm.start_download(
            spec.clone(),
            Some(Box::new(move |ready: ModelSpec| {
                if let Some(sup) = me.upgrade()
                    && let Err(e) = sup.switch_to_model(&ready)
                {
                    sup.log.error(&e);
                }
            })),
        );
        if !ok {
            return (
                409,
                Json::obj()
                    .with("ok", false)
                    .with("error", msg)
                    .with("models", Json::Array(mm.list_models())),
            );
        }
        (
            202,
            Json::obj()
                .with("ok", true)
                .with("action", "downloading")
                .with("message", msg)
                .with("model", spec.id.as_str())
                .with("models", Json::Array(mm.list_models())),
        )
    }

    pub fn delete_model(&self, model_id: &str) -> (u16, Json) {
        let Some(mm) = &self.models else {
            return (
                400,
                Json::obj()
                    .with("ok", false)
                    .with("error", "model management is not enabled in this mode"),
            );
        };
        let (ok, msg) = mm.delete_model(model_id);
        (
            if ok { 200 } else { 400 },
            Json::obj()
                .with("ok", ok)
                .with("message", msg)
                .with("models", Json::Array(mm.list_models())),
        )
    }

    pub fn said(&self, voice: &str, text: &str) {
        let mut s = self.said.lock().unwrap_or_else(|e| e.into_inner());
        let n = s.lines_by_voice.get(voice).and_then(Json::py_int).unwrap_or(0);
        s.lines_by_voice.set(voice, Json::Int(n + 1));
        let at = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64());
        s.last_line = Json::obj()
            .with("voice", voice)
            .with("at", Json::Float(super::pyjson::py_round(at, 1)))
            .with("text", first_chars(text, 60));
    }

    fn models_dir(&self) -> Option<PathBuf> {
        self.models.as_ref().map(|m| m.models_dir().to_path_buf())
    }

    // ---- the HTTP side ----

    /// R2: the pipe serves every route and TCP only `GET /health` (what the Setup Guide reads).
    pub fn set_pipe_only(&self, on: bool) {
        self.pipe_only.store(on, Ordering::SeqCst);
    }

    /// One connection's request. `conn.keep` comes back set when the connection may take the next one.
    pub fn handle(self: &Arc<Self>, conn: &mut Conn) {
        conn.keep = false;
        let method = conn.request.method.clone();
        let route = conn.request.route();
        match method.as_str() {
            "GET" | "POST" => {}
            other => {
                let _ = conn.send(&http::error_response(
                    501,
                    &format!("Unsupported method ({})", py_repr(other)),
                ));
                let _ = conn.stream.shutdown(Shutdown::Write);
                return;
            }
        }
        if self.refused(conn, &method, &route) || self.pipe_only_refused(conn, &method, &route) {
        } else if method == "GET" {
            self.get(conn, &route);
        } else {
            self.post(conn, &route);
        }
        if !conn.keep {
            let _ = conn.stream.shutdown(Shutdown::Both);
        }
    }

    /// With `Transport` pipe, a TCP request for anything but `GET /health` is refused (403): port 41729 is open
    /// to every account on the PC, the pipe only to the signed-in user.
    fn pipe_only_refused(&self, conn: &mut Conn, method: &str, route: &str) -> bool {
        if !self.pipe_only.load(Ordering::SeqCst) || conn.stream.is_pipe() || (method == "GET" && route == "/health") {
            return false;
        }
        if let Some(held) = self.refusals.to_log(Instant::now()) {
            let more = if held > 0 {
                format!(" ({held} more refused since the last note)")
            } else {
                String::new()
            };
            self.log.warning(&format!(
                "refused {method} {route} over TCP: the TTS server takes it over its pipe{more}"
            ));
        }
        conn.skip_body(64 * 1024);
        conn.send_json(
            403,
            &Json::obj().with("ok", false).with(
                "error",
                "over TCP only GET /health is served; the rest goes over the TTS server's pipe",
            ),
        );
        true
    }

    fn refused(&self, conn: &mut Conn, method: &str, route: &str) -> bool {
        let Some((status, reason)) = guard::refusal(method, route, &conn.request.headers) else {
            return false;
        };
        if let Some(held) = self.refusals.to_log(Instant::now()) {
            let h = &conn.request.headers;
            let opt = |v: Option<&str>| v.map_or("None".to_string(), py_repr);
            let more = if held > 0 {
                format!(" ({held} more refused since the last note)")
            } else {
                String::new()
            };
            self.log.warning(&format!(
                "refused {method} {route} (Host {}, Origin {}): {reason}{more}",
                opt(h.get("Host")),
                opt(h.get("Origin"))
            ));
        }
        // Read what the refused request sent before answering it: closing a socket with unread data makes
        // Windows reset the connection, and the caller then never sees the refusal.
        conn.skip_body(64 * 1024);
        conn.send_json(status, &Json::obj().with("ok", false).with("error", reason));
        true
    }

    fn get(self: &Arc<Self>, conn: &mut Conn, route: &str) {
        match route {
            "/health" => {
                let mut health = self.health();
                if self.pipe_only.load(Ordering::SeqCst) && !conn.stream.is_pipe() {
                    // The port answers every account on the PC: how the server is, not what was said.
                    health.set("last_line", Json::Null);
                }
                if guard::from_browser(&conn.request.headers) {
                    let _ = conn.send(&http::json_response(200, &guard::health_for_page(&health), true));
                } else {
                    conn.send_json(200, &health);
                }
            }
            "/hardware" => conn.send_json(200, &detect_hardware(self.models_dir().as_deref())),
            "/models" => {
                let hw = detect_hardware(self.models_dir().as_deref());
                let body = match &self.models {
                    None => Json::obj()
                        .with("models", Json::Array(vec![]))
                        .with("active_id", Json::Null)
                        .with("hardware", hw),
                    Some(mm) => Json::obj()
                        .with("models", Json::Array(mm.list_models()))
                        .with("active_id", mm.active_id())
                        .with("hardware", hw),
                };
                conn.send_json(200, &body);
            }
            "/hf/search" => {
                let qs = http::parse_qs(conn.request.query());
                let first = |name: &str| qs.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
                let q = first("q").unwrap_or_default();
                let limit = first("limit").and_then(|l| Json::Str(l).py_int()).unwrap_or(15);
                let mm = self.models.as_ref();
                let hw = detect_hardware(self.models_dir().as_deref());
                let installed = mm.map(|m| m.installed_hf_repos()).unwrap_or_default();
                let active_repo = mm.map(|m| m.active_spec().repo.clone());
                let dl = mm.and_then(|m| m.downloading_summary());
                let dl_repo = dl
                    .as_ref()
                    .and_then(|d| d.get("repo"))
                    .and_then(Json::as_str)
                    .map(str::to_string);
                let dl_pct = dl
                    .as_ref()
                    .and_then(|d| d.get("pct"))
                    .filter(|p| p.truthy())
                    .and_then(Json::py_int)
                    .unwrap_or(0);
                match models::search_hf_models(
                    &q,
                    &hw,
                    limit,
                    &installed,
                    active_repo.as_deref(),
                    dl_repo.as_deref(),
                    dl_pct,
                ) {
                    Ok(results) => conn.send_json(
                        200,
                        &Json::obj()
                            .with("ok", true)
                            .with("query", q)
                            .with("hardware", hw)
                            .with("results", Json::Array(results)),
                    ),
                    Err(e) => conn.send_json(
                        502,
                        &Json::obj()
                            .with("ok", false)
                            .with("query", q)
                            .with("hardware", hw)
                            .with("results", Json::Array(vec![]))
                            .with("error", format!("Hugging Face search failed: {e}")),
                    ),
                }
            }
            "/hf/status" => match &self.models {
                None => conn.send_json(
                    200,
                    &Json::obj()
                        .with("downloading", false)
                        .with("repo", Json::Null)
                        .with("pct", 0)
                        .with("status", "")
                        .with("error", "")
                        .with("installed_hf", Json::Array(vec![])),
                ),
                Some(mm) => conn.send_json(200, &mm.hf_status()),
            },
            "/voice-settings" => conn.send_json(200, &self.voice_settings()),
            _ => conn.send_json(404, &Json::obj().with("error", "not found")),
        }
    }

    /// `_read_json_body`.
    fn read_json_body(conn: &mut Conn, allow_empty: bool) -> Body {
        let Some(length) = conn.content_length() else {
            return Err("bad Content-Length");
        };
        if length == 0 && allow_empty {
            return Ok(Json::obj());
        }
        if !(0 < length && length <= MAX_BODY) {
            return Err("bad Content-Length");
        }
        let raw = conn.read_body(length as usize);
        let Ok(text) = String::from_utf8(raw) else {
            return Err("bad JSON");
        };
        match Json::parse(&text) {
            Ok(v @ Json::Object(_)) => Ok(v),
            _ => Err("bad JSON"),
        }
    }

    fn bad(conn: &mut Conn, err: &str) {
        conn.send_json(400, &Json::obj().with("ok", false).with("error", err));
    }

    fn post(self: &Arc<Self>, conn: &mut Conn, route: &str) {
        let id_of = |req: &Json, key: &str| {
            req.get(key)
                .filter(|v| v.truthy())
                .map(Json::py_str)
                .unwrap_or_default()
        };
        match route {
            "/model" | "/model/delete" => match Self::read_json_body(conn, false) {
                Err(e) => Self::bad(conn, e),
                Ok(req) => {
                    let id = id_of(&req, "id");
                    let (status, body) = if route == "/model" {
                        self.select_model(&id)
                    } else {
                        self.delete_model(&id)
                    };
                    conn.send_json(status, &body);
                }
            },
            "/hf/download" => match Self::read_json_body(conn, false) {
                Err(e) => Self::bad(conn, e),
                Ok(req) => match &self.models {
                    None => Self::bad(conn, "model management is not enabled in this mode"),
                    Some(mm) => {
                        let (status, body) = mm.start_hf_download(&id_of(&req, "repo"));
                        conn.send_json(status, &body);
                    }
                },
            },
            "/hf/cancel" => match Self::read_json_body(conn, true) {
                Err(e) => Self::bad(conn, e),
                Ok(_) => {
                    let cancelled = self.models.as_ref().is_some_and(|m| m.cancel_download());
                    conn.send_json(200, &Json::obj().with("ok", true).with("cancelled", cancelled));
                }
            },
            "/voice-settings" => match Self::read_json_body(conn, false) {
                Err(e) => Self::bad(conn, e),
                Ok(req) => {
                    let (status, body) = self.set_voice_settings(
                        req.get_some("consistency"),
                        req.get_some("seed"),
                        req.get_some("idle_unload_minutes"),
                    );
                    conn.send_json(status, &body);
                }
            },
            "/unload" | "/wake" => match Self::read_json_body(conn, true) {
                Err(e) => Self::bad(conn, e),
                Ok(_) => {
                    let (status, body) = if route == "/unload" {
                        self.unload_vram()
                    } else {
                        self.wake()
                    };
                    conn.send_json(status, &body);
                }
            },
            "/speak" => self.speak(conn),
            _ => conn.send_json(404, &Json::obj().with("error", "not found")),
        }
    }

    fn audio_headers(conn: &mut Conn, voice: &str) -> io::Result<()> {
        let rate = SAMPLE_RATE.to_string();
        // The pipe stays open after a clean line, for the bridge's next one.
        let connection = if may_keep(conn) { "keep-alive" } else { "close" };
        conn.send(&http::head(
            200,
            &[
                ("Content-Type", "application/x-kafka-pcm"),
                ("X-Sample-Rate", &rate),
                ("X-Kafka-Voice", voice),
                ("Cache-Control", "no-store"),
                ("Connection", connection),
            ],
        ))
    }

    fn speak(self: &Arc<Self>, conn: &mut Conn) {
        let length = conn.content_length().unwrap_or(-1);
        if !(0 < length && length <= MAX_BODY) {
            conn.send_json(400, &Json::obj().with("error", "bad Content-Length"));
            return;
        }
        let body = conn.read_body(length as usize);
        let request = String::from_utf8(body.clone()).ok().and_then(|t| Json::parse(&t).ok());
        let parsed = request.as_ref().filter(|r| r.as_object().is_some()).and_then(|r| {
            let text = r.get("text").map_or(String::new(), Json::py_str);
            let rate = match r.get("rate") {
                None => Some(0),
                Some(v) => v.py_int(),
            }?;
            Some((text, rate))
        });
        let Some((text, rate)) = parsed else {
            conn.send_json(400, &Json::obj().with("error", "bad JSON"));
            return;
        };
        // One lexicon for every voice: the line is cleaned here, once (WoW markup, then lexicon.txt), and the same
        // text goes to whichever voice says it: the worker (Qwen3-TTS, LuxTTS or an engine added by hand), which
        // is told not to clean it again, or Piper. As supervisor.py does.
        let clean = textnorm::normalize(&text, Some(&self.lexicon.get()));
        let said_as = if clean == text {
            String::new()
        } else {
            format!(", said as {}", py_repr(&first_chars(&clean, 80)))
        };
        self.worker.line_came();
        let voice = self.voice();
        if voice == "none" {
            let mut body = Json::obj().with("error", "no voice ready yet");
            body.merge(&self.health());
            conn.send_json(503, &body);
            return;
        }
        let started = Instant::now();
        let watch = watch_hangup(conn);
        let gone = watch.gone.clone();
        let mut headers_sent = false;
        if voice == "qwen" {
            let (outcome, sent) = self.relay(conn, &gone, speak_body(&clean, rate).as_bytes(), &text);
            headers_sent = sent;
            match outcome.as_str() {
                "said" => {
                    self.log.info(&format!(
                        "line {}: qwen, {:.0} ms{said_as}",
                        py_repr(&first_chars(&text, 80)),
                        started.elapsed().as_secs_f64() * 1000.0
                    ));
                    return;
                }
                // Nothing more will be written: close, so a caller still listening is never left waiting
                "stopped" | "broken" => return,
                _ => {}
            }
            if self.piper.state() != "ready" {
                // Qwen failed before any audio, and no Piper to take it
                if !headers_sent {
                    let mut body = Json::obj().with("error", "Qwen3-TTS failed and the Piper voice is not ready");
                    body.merge(&self.health());
                    conn.send_json(503, &body);
                }
                return;
            }
            self.log.warning(&format!(
                "line {}: Qwen3-TTS failed before its first audio ({outcome}): Piper says it",
                py_repr(&first_chars(&text, 80))
            ));
        }
        if !headers_sent && Self::audio_headers(conn, "piper").is_err() {
            return;
        }
        let Ok(mut writer) = Writer::new(&*conn.stream, gone.clone()) else {
            return;
        };
        let said = if clean.is_empty() {
            Said::Samples(0)
        } else {
            let w = &writer;
            let speed = rate_to_speed(rate);
            // From the model worker, which had it first and gave no audio: little of the bridge's wait is left
            let hurry = voice == "qwen";
            self.piper
                .say(&clean, speed, hurry, &mut |frame| w.write(frame), &|| w.alive())
        };
        let shown = py_repr(&first_chars(&text, 80));
        match said {
            Said::Samples(n) => {
                // Counted before the end frame goes out: once the bridge has it, /health already names the line
                self.said("piper", &text);
                let _ = writer.write(&END);
                conn.keep = may_keep(conn);
                self.log.info(&format!(
                    "line {shown}: piper, {:.1} s of speech in {:.0} ms{said_as}",
                    n as f64 / f64::from(SAMPLE_RATE),
                    started.elapsed().as_secs_f64() * 1000.0
                ));
            }
            Said::Cancelled => self.log.info(&format!("line {shown} stopped by the client")),
            Said::Failed(why) => {
                self.log.error(&format!("line {shown} failed in Piper: {why}"));
                self.restart_piper_if_needed();
            }
        }
        writer.finish();
        // Only a line whose every byte went out leaves the pipe fit for the next.
        conn.keep &= writer.alive();
        drop(watch);
    }

    /// Passes the line to the worker and its audio back as it comes. Our reply's headers go out with the first
    /// audio, so until then Piper can still take the line. Returns (outcome, whether the headers went out):
    /// "said"; "stopped" (the bridge hung up); "broken" (the worker failed after audio had gone out); or why it
    /// failed before any audio. The line is put on record just before the end frame goes on to the bridge.
    fn relay(&self, conn: &mut Conn, gone: &Arc<AtomicBool>, body: &[u8], text: &str) -> (String, bool) {
        let started = Instant::now();
        let Some(port) = self.worker.live_port() else {
            return ("no answer: the worker is not running".into(), false);
        };
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let mut sock = match TcpStream::connect_timeout(&addr, Duration::from_secs(2)) {
            Ok(s) => s,
            Err(e) => return (format!("no answer: {e}"), false),
        };
        let _ = sock.set_nodelay(true);
        let mut request = format!(
            "POST /speak HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n",
            body.len(),
            self.worker.key_line()
        )
        .into_bytes();
        request.extend_from_slice(body);
        // The worker, not the bridge: on Windows one killed a moment ago can accept and then reset
        if let Err(e) = sock.write_all(&request) {
            return (format!("no answer: {e}"), false);
        }
        // The worker's answer is read on a thread of its own with plain blocking reads (no socket timeouts, which
        // leave a socket undefined on Windows); this loop waits on it at most `look` at a time.
        let chunks = match sock.try_clone() {
            Ok(r) => read_on_a_thread(r),
            Err(e) => return (format!("no answer: {e}"), false),
        };
        let mut writer: Option<Writer> = None;
        let mut head_done = false;
        let mut data: Vec<u8> = Vec::new();
        let mut end = FrameEnd::default();
        let mut last = Instant::now();
        let outcome = loop {
            let now = Instant::now();
            if writer.is_none() && now.duration_since(started) > self.t.first_audio {
                self.worker.line_was_slow(true);
                break format!("no audio within {:.0} s", self.t.first_audio.as_secs_f64());
            }
            if writer.is_some() && now.duration_since(last) > self.t.stall {
                self.log.error(&format!(
                    "Qwen3-TTS stalled for {:.0} s in a line",
                    self.t.stall.as_secs_f64()
                ));
                break "broken".into();
            }
            let alive = writer.as_ref().map_or(!gone.load(Ordering::SeqCst), Writer::alive);
            if !alive {
                break "stopped".into();
            }
            let (chunk, why): (Vec<u8>, String) = match chunks.recv_timeout(self.t.look) {
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => (Vec::new(), "it closed the line".into()),
                Ok(Ok(c)) => (c, "it closed the line".into()),
                Ok(Err(e)) => (Vec::new(), e.to_string()),
            };
            if chunk.is_empty() {
                if writer.is_some() {
                    self.log
                        .error(&format!("Qwen3-TTS ended a line without its end ({why})"));
                    break "broken".into();
                }
                break format!("no audio: {why}");
            }
            last = Instant::now();
            let chunk: Vec<u8> = if head_done {
                chunk
            } else {
                data.extend_from_slice(&chunk);
                let Some(at) = data.windows(4).position(|w| w == b"\r\n\r\n") else {
                    continue;
                };
                head_done = true;
                let head = String::from_utf8_lossy(&data[..at]).to_string();
                let rest = data[at + 4..].to_vec();
                let status = head.split(' ').nth(1).unwrap_or("?").to_string();
                if status != "200" {
                    break format!("it answered {status}");
                }
                if rest.is_empty() {
                    continue;
                }
                rest
            };
            if writer.is_none() {
                if Self::audio_headers(conn, "qwen").is_err() {
                    break "stopped".into();
                }
                match Writer::new(&*conn.stream, gone.clone()) {
                    Ok(w) => writer = Some(w),
                    Err(_) => break "stopped".into(),
                }
                self.worker.line_was_slow(false);
            }
            // Nothing after the end frame goes on over the pipe: there it would read as the start of the next
            // answer. TCP passes the worker's bytes on as they come, as before.
            let used = end.feed(&chunk);
            let used = if conn.stream.is_pipe() { used } else { chunk.len() };
            if end.done {
                self.said("qwen", text);
            }
            if let Some(w) = &writer
                && w.write(&chunk[..used]).is_err()
            {
                break "stopped".into();
            }
            if end.done {
                break "said".into();
            }
        };
        // Ends the reading thread's blocked read.
        let _ = sock.shutdown(Shutdown::Both);
        let headers_sent = writer.is_some();
        if let Some(mut w) = writer {
            w.finish();
            // Only a line whose every byte went out leaves the pipe fit for the next.
            conn.keep = outcome == "said" && may_keep(conn) && w.alive();
        }
        (outcome, headers_sent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// A supervisor whose worker never starts and that has no Piper: enough for its routes.
    fn supervisor(name: &str) -> Arc<Supervisor> {
        let dir = std::env::temp_dir().join(format!("kafka-sup-{name}-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let log = Arc::new(Log::open(&dir.join("server.log"), false));
        let t = Timings::default();
        let spawner = Arc::new(super::super::proc::Spawner::new().0);
        let worker = Worker::new(Vec::new(), None, None, None, t.clone(), log.clone(), spawner.clone());
        let piper = Piper::new(None, String::new(), dir.clone(), None, log.clone(), spawner, &t);
        let lexicon = LexiconFile::new(None, Box::new(|_| {}));
        let (consistency, seed) = (settings::DEFAULT_CONSISTENCY, settings::DEFAULT_SEED);
        Arc::new(Supervisor::new(
            Arc::new(worker),
            Arc::new(piper),
            lexicon,
            None,
            None,
            consistency,
            seed,
            None,
            log,
            t,
        ))
    }

    /// A TCP connection that says it is the pipe, which itself is Windows only.
    struct AsPipe(TcpStream);

    impl Read for AsPipe {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0.read(buf)
        }
    }

    impl Write for AsPipe {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }

    impl http::Duplex for AsPipe {
        fn try_clone(&self) -> io::Result<Box<dyn http::Duplex>> {
            Ok(Box::new(AsPipe(self.0.try_clone()?)))
        }
        fn shutdown(&self, how: Shutdown) -> io::Result<()> {
            self.0.shutdown(how)
        }
        fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
            self.0.set_read_timeout(timeout)
        }
        fn set_write_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
            self.0.set_write_timeout(timeout)
        }
        fn is_pipe(&self) -> bool {
            true
        }
        fn watch_hangup(&self) -> http::Watch {
            http::Watch::new().0
        }
    }

    /// One request on a connection of its own, over TCP or as over the pipe: the whole answer.
    fn ask(sup: &Arc<Supervisor>, pipe: bool, request: &str) -> String {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (server, _) = listener.accept().unwrap();
        let sup = sup.clone();
        let served = std::thread::spawn(move || {
            let stream: Box<dyn http::Duplex> = if pipe {
                Box::new(AsPipe(server))
            } else {
                Box::new(server)
            };
            http::serve_conn(stream, &|conn: &mut Conn| sup.handle(conn))
        });
        client.write_all(request.as_bytes()).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut answer = String::new();
        client.read_to_string(&mut answer).unwrap();
        let _ = served.join().unwrap();
        answer
    }

    #[test]
    fn in_pipe_mode_tcp_says_how_the_server_is_but_not_what_was_said() {
        let sup = supervisor("health");
        sup.said("piper", "a word to a friend");
        let health = "GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
        let models = "GET /models HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
        // The default: as the Python server answers
        assert!(ask(&sup, false, health).contains("a word to a friend"));
        assert!(ask(&sup, false, models).starts_with("HTTP/1.1 200"));

        sup.set_pipe_only(true);
        let tcp = ask(&sup, false, health);
        assert!(tcp.starts_with("HTTP/1.1 200"), "{tcp}");
        assert!(
            !tcp.contains("a word to a friend"),
            "every account on the PC can read this: {tcp}"
        );
        // What the installer, Kafka Doctor, the test voice and the Setup Guide read stays
        let counts = "\"lines_by_voice\": {\"qwen\": 0, \"piper\": 1}";
        for field in ["\"state\": ", "\"voice\": ", "\"piper\": {\"state\": ", counts] {
            assert!(tcp.contains(field), "{field}: {tcp}");
        }
        assert!(ask(&sup, false, models).starts_with("HTTP/1.1 403"));
        assert!(ask(&sup, true, health).contains("a word to a friend"));
        assert!(ask(&sup, true, models).starts_with("HTTP/1.1 200"));
    }

    #[test]
    fn frame_end_is_found_across_chunks() {
        let mut data = 3u32.to_le_bytes().to_vec();
        data.extend_from_slice(b"abc");
        data.extend_from_slice(&2u32.to_le_bytes());
        data.extend_from_slice(b"de");
        data.extend_from_slice(&END);
        for cut in 0..data.len() {
            let mut end = FrameEnd::default();
            end.feed(&data[..cut]);
            assert!(!end.done);
            end.feed(&data[cut..]);
            assert!(end.done);
        }
    }

    #[test]
    fn rate_is_speed() {
        assert_eq!(rate_to_speed(0), 1.0);
        assert_eq!(rate_to_speed(10), 2.5);
        assert_eq!(rate_to_speed(-10), 0.4);
        assert_eq!(rate_to_speed(99), 2.5);
        assert!((rate_to_speed(5) - 3f64.sqrt()).abs() < 1e-12);
    }

    #[test]
    fn repr_is_pythons() {
        assert_eq!(py_repr("hello"), "'hello'");
        assert_eq!(py_repr("it's"), "\"it's\"");
        assert_eq!(py_repr("a\nb\\"), "'a\\nb\\\\'");
        assert_eq!(py_repr("'\""), "'\\'\"'");
    }
}
