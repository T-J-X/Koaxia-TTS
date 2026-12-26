//! A process that speaks for the server (`Koaxia TTS.exe --voice-worker`): the same small HTTP server as the Python
//! worker's (`server/kafkatts/httpd.py`), so `worker.rs` starts, asks and replaces either in the same way. Why a process
//! of its own: a driver that crashes, a model that hangs or a card that is reset is cured only by ending the process.
//!
//! The voice itself comes from outside, behind [`Voice`]: this crate never links ONNX Runtime. [`hum`] is a stand-in
//! for the tests. The contract, field by field: `docs/skills/kafka-voice-worker/SKILL.md`.

use std::net::{Shutdown, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::cli::Options;
use super::frames::{KEY_ENV, KEY_HEADER, MAX_FRAME_SAMPLES, SAMPLE_RATE, Writer, pcm16, watch_hangup};
use super::guard::{self, RefusalLog};
use super::http::{self, Conn};
use super::load_tries::{LoadTries, Session, unix_now, wait_after};
use super::log::{self, Log};
use super::phrase_cache::{Key, LONGEST, PhraseCache, Unsaved, content_of};
use super::pyjson::{Json, float_repr, py_round};
use super::settings;
use super::stretch::{Wsola, speed_of};
use super::supervisor::{first_chars, py_repr, read_speak};
use super::textnorm::{self, LexiconFile};
use super::timings::Timings;
use super::tuning::{Tuning, TuningFile};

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

/// How a sentence ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spoken {
    Whole,
    /// At the voice's limit for its length and not by itself: it is played, and not kept to be played again.
    Cut,
}

/// A voice that is loaded and has said a line on the device it will use. Dropping it frees the device.
pub trait Voice: Send {
    /// Where it runs, for people ("DirectML").
    fn device(&self) -> String;

    /// Whether it holds memory of a graphics card, which games want back after a while without a line.
    fn on_card(&self) -> bool;

    /// Why it runs on the processor when a graphics card was tried first, for people.
    fn device_reason(&self) -> Option<String>;

    /// Whether the next load may get the graphics card that this one did not, because it was full or busy.
    fn card_refused(&self) -> bool;

    /// Seconds of speech for a second of work in the line it said while it loaded, when that was timed.
    fn speed(&self) -> Option<f64>;

    /// Everything its sound depends on besides the line: which model file runs, its settings (speed, pause, seed), what
    /// is in its files ([`content_of`](super::phrase_cache::content_of); one that cannot be read fails the load), and
    /// something that changes when an update changes the engine's sound. A line said before is played again only while
    /// this is the same.
    fn identity(&self) -> String;

    /// How it speaks from the next sentence on. Told before the first line, and again whenever the player changes it.
    fn tune(&mut self, tuning: Tuning);

    /// Says one sentence and gives `sound` its samples as they are made: 24 kHz mono, -1..1, with the pause that this
    /// voice wants after it. One without a word is no error and has no sound. `over` turns true once nobody wants the
    /// line: look at it at every token and return [`SayError::Stopped`], because the next line waits behind this one.
    /// `playback` is the rate at which the worker will consume samples. Allow for it when buffering
    /// an early piece. The worker applies the speed change itself, once, after synthesis.
    fn say(
        &mut self,
        text: &str,
        playback: f64,
        over: &Arc<AtomicBool>,
        sound: &mut dyn FnMut(&[f32]),
    ) -> Result<Spoken, SayError>;
}

/// Loads the voice that the options name and warms it up, or says why not. It may take minutes.
pub type Load = Box<dyn Fn(&Options) -> Result<Box<dyn Voice>, String> + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Loading,
    Ready,
    /// Not needed for a while: the server may end this process, which frees all it holds. Until then the voice stays
    /// loaded, and a line that comes first is simply said.
    Idle,
    Error,
}

impl State {
    fn name(self) -> &'static str {
        match self {
            State::Loading => "loading",
            State::Ready => "ready",
            State::Idle => "idle",
            State::Error => "error",
        }
    }
}

struct Status {
    state: State,
    error: Option<String>,
    device: Option<String>,
    device_reason: Option<String>,
    /// Whether it rests when nobody chose a time.
    rests: Option<bool>,
    loading_since: Instant,
    /// How long the last good load took, this process's or an earlier one's.
    last_load_s: Option<f64>,
    lines: u64,
    /// How many lines are being said or wait their turn, and when the last of them ended (or the voice was ready).
    busy: usize,
    last_used: Instant,
    /// The line the voice is saying: its number, and the flag that says that nobody wants it any more.
    saying: Option<(u64, Arc<AtomicBool>)>,
    begun: u64,
    /// Seconds of speech for a second of work, averaged over the lines (`SpeedMeter` in pacing.py).
    speed: Option<f64>,
    /// What the player chose; `None`: see [`Status::rest_minutes`].
    chosen_rest: Option<f64>,
}

impl Status {
    /// How many minutes without a line until the voice may rest; 0 is never. Unless somebody chose: on a card the usual
    /// time, on the processor never, where it takes nothing from a game and long to load. But one that a card refused
    /// rests too: the next load tries the card again, and the game that filled it may be over by then.
    fn rest_minutes(&self) -> f64 {
        self.chosen_rest.unwrap_or(match self.rests {
            Some(false) => 0.0,
            _ => settings::GPU_IDLE_UNLOAD_MINUTES,
        })
    }
}

/// What the watch counts from one look to the next. It counts looks and not time: a PC that sleeps does not look, so its
/// sleep is no part of a load or of a line.
#[derive(Default)]
struct Looks {
    loading: u32,
    /// The line that nobody wants, and how often it was still being said.
    unwanted: Option<(u64, u32)>,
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
    tries: Option<LoadTries>,
    /// The voice's own word list, `lexicon.txt` in its folder: read again when it changes.
    words: LexiconFile,
    /// How fast the player wants the voice, and what the loaded one was told.
    tuning: TuningFile,
    tuned: Mutex<Tuning>,
    cache: Arc<PhraseCache>,
    /// A kept connection must be able to read the next line even when the disk is slow.
    saves: Option<SyncSender<Unsaved>>,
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
    /// `state_dir`: where the logs, the settings and the record of failed loads are.
    fn new(
        options: Options,
        load: Load,
        key: Option<String>,
        state_dir: Option<&Path>,
        log: Arc<Log>,
        t: Timings,
    ) -> Service {
        let chosen_rest = options
            .number("--idle-unload-minutes")
            .filter(|v: &f64| v.is_finite() && *v >= 0.0)
            .or_else(|| settings::load(state_dir?).idle_unload_minutes);
        let tries = state_dir.map(LoadTries::in_folder);
        let words = options
            .get("--checkpoint")
            .map(|dir| Path::new(dir).join("lexicon.txt"));
        let cache = PhraseCache::new(
            options.number::<u64>("--cache-mb").unwrap_or(64) << 20,
            state_dir.map(|dir| dir.join("phrase_cache")),
        );
        let cache = Arc::new(cache);
        let saves = if key.is_some() && state_dir.is_some() {
            let (tx, rx) = sync_channel(4);
            let disk = cache.clone();
            std::thread::Builder::new()
                .name("kafkatts-cache".into())
                .spawn(move || {
                    for line in rx {
                        disk.save(line);
                    }
                })
                .ok()
                .map(|_| tx)
        } else {
            None
        };
        let ansi = log.clone();
        let words = LexiconFile::new(
            words,
            Box::new(move |_| ansi.warning("the voice's lexicon.txt is not UTF-8: read as Windows-1252")),
        );
        Service {
            options,
            load,
            voice: Mutex::new(None),
            st: Mutex::new(Status {
                state: State::Loading,
                error: None,
                device: None,
                device_reason: None,
                rests: None,
                loading_since: Instant::now(),
                last_load_s: tries.as_ref().and_then(LoadTries::last_load),
                lines: 0,
                busy: 0,
                last_used: Instant::now(),
                saying: None,
                begun: 0,
                speed: None,
                chosen_rest,
            }),
            key,
            refusals: RefusalLog::default(),
            tries,
            words,
            tuning: TuningFile::new(state_dir),
            tuned: Mutex::new(Tuning::RECIPE),
            cache,
            saves,
            log,
            t,
            leave: Box::new(leave),
        }
    }

    /// The first part of `backend` in /health: the model's id.
    fn model(&self) -> &str {
        self.options.get("--backend").unwrap_or("voice")
    }

    /// Loads the voice on a thread of its own: at once, or after a wait when earlier loads did not end well. The port
    /// answers meanwhile and /health says why, so nobody starts another worker.
    fn start_loading(self: &Arc<Self>) {
        let session = Session::now();
        let failed = self.tries.as_ref().map_or(0, |t| t.failed(unix_now(), &session));
        let wait = wait_after(failed, self.t.retry_first, self.t.retry_max);
        if !wait.is_zero() {
            let tries = if failed == 1 { "try" } else { "tries" };
            let why = format!(
                "{failed} earlier {tries} did not load (a crash, a hang or an error: see qwen.log); trying again at {}",
                crate::paths::clock_in(wait)
            );
            self.log.warning(&why);
            self.failed(&why);
        }
        let me = self.clone();
        self.thread("kafkatts-load", move || {
            std::thread::sleep(wait);
            // Not before the wait: a worker that is ended while it waits tried nothing.
            if let Some(tries) = &me.tries {
                tries.note(failed, unix_now(), &session);
            }
            me.load();
        });
        let me = self.clone();
        self.thread("kafkatts-watch", move || me.watch());
    }

    /// Starts a thread this process cannot do without.
    fn thread(&self, name: &str, run: impl FnOnce() + Send + 'static) {
        if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(run) {
            self.log.error(&format!("cannot start the thread {name}: {e}"));
            (self.leave)(FRESH);
        }
    }

    /// When it fails the process ends a little later, because only a fresh one can cure a driver that broke; until then
    /// /health says why.
    fn load(&self) {
        let since = Instant::now();
        {
            let mut st = lock(&self.st);
            (st.state, st.error, st.loading_since) = (State::Loading, None, since);
        }
        // The load too; a card gets more once it is known to work.
        #[cfg(windows)]
        crate::win::process::set_priority(false);
        match (self.load)(&self.options) {
            Ok(mut voice) => {
                let tuning = self.tuning.get();
                voice.tune(tuning);
                *lock(&self.tuned) = tuning;
                let (device, on_card, reason) = (voice.device(), voice.on_card(), voice.device_reason());
                #[cfg(windows)]
                crate::win::process::set_priority(on_card);
                let (rests, speed) = (on_card || voice.card_refused(), voice.speed());
                self.cache.set_voice(voice.identity());
                *lock(&self.voice) = Some(voice);
                let took = since.elapsed();
                // Before anyone is told: the server may end a worker it knows to be ready, and then leaves the record as
                // it is.
                if let Some(tries) = &self.tries {
                    tries.loaded(took);
                }
                let mut st = lock(&self.st);
                st.state = State::Ready;
                st.device = Some(device.clone());
                st.rests = Some(rests);
                st.speed = speed;
                st.device_reason = reason.clone();
                st.last_load_s = Some(took.as_secs_f64());
                st.last_used = Instant::now();
                drop(st);
                if let Some(why) = reason {
                    self.log
                        .warning(&format!("{} does not run on a graphics card: {why}", self.model()));
                }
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

    /// Ends the process when a load or a line hangs, and lets the voice rest. A driver that never answers cannot be left
    /// from inside: only the end of the process helps.
    fn watch(&self) {
        let mut looks = Looks::default();
        loop {
            std::thread::sleep(self.t.watch);
            if let Some(hung) = self.look(&mut looks) {
                self.log.error(&format!("{hung}: this process ends for a fresh one"));
                (self.leave)(FRESH);
                return;
            }
        }
    }

    /// One look of the watch; says what hangs.
    fn look(&self, looks: &mut Looks) -> Option<&'static str> {
        // The first look may come right after the start: only what lies between two looks has surely passed.
        let over = |looks: u32, limit: Duration| self.t.watch.saturating_mul(looks.saturating_sub(1)) >= limit;
        let mut st = lock(&self.st);
        looks.loading = if st.state == State::Loading {
            looks.loading + 1
        } else {
            0
        };
        if over(looks.loading, self.t.load_limit) {
            return Some("the load has taken too long");
        }
        let unwanted = st.saying.as_ref().filter(|(_, over)| over.load(Ordering::SeqCst));
        looks.unwanted = unwanted.map(|(line, _)| match looks.unwanted {
            Some((same, n)) if same == *line => (same, n + 1),
            _ => (*line, 1),
        });
        if looks.unwanted.is_some_and(|(_, n)| over(n, self.t.unwanted_limit)) {
            return Some("the voice does not stop a line that nobody wants");
        }
        let rest = st.rest_minutes();
        if st.state == State::Ready && st.busy == 0 && rest > 0.0 && st.last_used.elapsed().as_secs_f64() > rest * 60.0
        {
            st.state = State::Idle;
            self.log
                .info(&format!("no line for {} min: the voice may rest", float_repr(rest)));
        }
        None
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
        let (cached_lines, cache_hits) = self.cache.counts();
        let seconds = |s: f64| s.round() as i64;
        let loading = (st.state == State::Loading).then(|| seconds(st.loading_since.elapsed().as_secs_f64()));
        let mut health = Json::obj()
            .with("state", st.state.name())
            .with("error", st.error.clone())
            .with("backend", backend)
            .with("sample_rate", SAMPLE_RATE)
            .with("loading_s", loading)
            .with("last_load_s", st.last_load_s.map(seconds))
            .with("speed", Json::Float(py_round(st.speed.unwrap_or(1.0), 3)))
            .with("lines", st.lines)
            .with("cached_lines", cached_lines as i64)
            .with("cache_hits", cache_hits as i64)
            .with("consistency", self.consistency())
            .with("seed", self.seed())
            .with("idle_unload_minutes", Json::Float(py_round(st.rest_minutes(), 2)));
        // For the server, which shows it as `worker.status`: no key of the public /health.
        if let Some(why) = &st.device_reason {
            health.set("device_reason", why.as_str().into());
        }
        health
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
        if !conn.keep {
            let _ = conn.stream.shutdown(Shutdown::Both);
        }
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
            st.chosen_rest = minutes.or(st.chosen_rest);
            st.rest_minutes()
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
        let (text, rate) = match read_speak(conn) {
            Ok(line) => line,
            Err(e) => {
                conn.send_json(400, &Json::obj().with("error", e));
                return;
            }
        };
        let state = {
            let mut st = lock(&self.st);
            if st.state == State::Idle {
                st.state = State::Ready;
            }
            if st.state == State::Ready {
                st.busy += 1;
            }
            st.state
        };
        if state != State::Ready {
            let mut body = Json::obj().with("error", format!("model {}", state.name()));
            body.merge(&self.health());
            conn.send_json(503, &body);
            return;
        }
        let busy = Busy(&self.st);
        // Only our server in pipe mode opts in. Each request, including every later one on the same socket,
        // has passed both the guard and the worker key check in `answer`.
        let keep = self.key.is_some()
            && conn.request.version == "HTTP/1.1"
            && conn.request.headers.get("Connection") == Some("keep-alive")
            && conn.request.headers.get("X-Kafka-Relay") == Some("1")
            && conn.reader.buffer().is_empty();
        let sample_rate = SAMPLE_RATE.to_string();
        let head = http::head(
            200,
            &[
                ("Content-Type", "application/x-kafka-pcm"),
                ("X-Sample-Rate", &sample_rate),
                ("Cache-Control", "no-store"),
                ("Connection", if keep { "keep-alive" } else { "close" }),
            ],
        );
        if conn.send(&head).is_err() {
            return;
        }
        let watch;
        let (gone, next) = if keep {
            let Ok(waiting) = conn.watch_next_request() else {
                return;
            };
            (waiting.gone.clone(), Some(waiting))
        } else {
            watch = watch_hangup(conn);
            (watch.gone.clone(), None)
        };
        let Ok(mut writer) = Writer::new(&*conn.stream, gone.clone()) else {
            return;
        };
        let asked = Instant::now();
        let mut said = self.say(&text, rate, &gone, &writer);
        let shown = py_repr(&first_chars(&text, 80));
        let ms = asked.elapsed().as_millis();
        match said.as_mut() {
            Ok(line) => {
                // Counted before the end frame goes out: whoever has read it finds the line in /health.
                lock(&self.st).lines += 1;
                if let Some(next) = &next {
                    next.ending();
                }
                let _ = writer.end();
                self.log.info(&format!(
                    "line {shown}: {:.1} s of speech in {ms} ms, the first after {}",
                    seconds_of(line.sent),
                    line.first.map_or("none".into(), |d| format!("{} ms", d.as_millis()))
                ));
                if let Some(unsaved) = line.unsaved.take() {
                    if keep && let Some(saves) = &self.saves {
                        // Never wait for room on a stalled disk. The line is already in the memory cache.
                        match saves.try_send(unsaved) {
                            Ok(()) => {}
                            Err(TrySendError::Full(_)) => {
                                self.log.debug("the phrase cache is busy, kept the line in memory")
                            }
                            Err(TrySendError::Disconnected(line)) => self.cache.save(line),
                        }
                    } else {
                        self.cache.save(unsaved);
                    }
                }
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
        drop(busy);
        if let Some(next) = next
            && said.is_ok()
            && writer.alive()
        {
            next.accept(conn);
        }
        if matches!(said, Err(SayError::CardLost(_))) {
            // The server must see this line fail before the process goes: the backup voice then has it at once.
            let _ = conn.stream.shutdown(Shutdown::Both);
            (self.leave)(FRESH);
        }
    }

    /// Says `text` at WoW's speed `rate`: at once when it was said before, else when the line before it is done.
    fn say(&self, text: &str, rate: i64, over: &Arc<AtomicBool>, writer: &Writer) -> Result<Said, SayError> {
        let asked = Instant::now();
        let sentences = textnorm::for_own_voice(text, &self.words.get());
        let key = Key::of(&sentences, rate);
        let said_before = |tuning: Tuning| {
            if *lock(&self.tuned) != tuning {
                return None; // said at another speed or pause
            }
            let sound = self.cache.get(key.as_ref()?)?;
            let mut line = Said::default();
            line.send(&sound, asked, writer);
            Some(line)
        };
        if key.is_some()
            && let Some(line) = said_before(self.tuning.get())
        {
            return Ok(line);
        }
        let pace = speed_of(rate);
        let mut voice = lock(&self.voice);
        if over.load(Ordering::SeqCst) {
            return Err(SayError::Stopped); // while it waited its turn
        }
        // Read again after waiting for the voice. Use this same pair to
        // tune it and to look for the line that just finished.
        let tuning = self.tuning.get();
        if let Some(voice) = voice.as_mut().filter(|_| *lock(&self.tuned) != tuning) {
            voice.tune(tuning);
            self.cache.set_voice(voice.identity());
            *lock(&self.tuned) = tuning;
        }
        if let Some(line) = said_before(tuning) {
            return Ok(line); // by the line it waited for
        }
        let voice = voice
            .as_mut()
            .ok_or_else(|| SayError::Failed("the voice is not loaded".into()))?;
        {
            let mut st = lock(&self.st);
            st.begun += 1;
            st.saying = Some((st.begun, over.clone()));
        }
        let started = Instant::now();
        let mut line = Said {
            keep: Some(Vec::new()),
            ..Said::default()
        };
        let mut said = Ok(Spoken::Whole);
        for sentence in sentences {
            if over.load(Ordering::SeqCst) {
                said = Err(SayError::Stopped);
                break;
            }
            // WoW's normal rate is a pass-through. Avoid a WSOLA window and a sentence-sized copy there.
            let mut stretch = (rate != 0).then(|| Wsola::new(pace));
            said = voice.say(&sentence, pace, over, &mut |samples| {
                line.made += samples.len();
                if let Some(stretch) = &mut stretch {
                    line.made_and_send(&stretch.push(samples), started, writer);
                } else {
                    line.made_and_send(samples, started, writer);
                }
            });
            match said {
                Ok(Spoken::Whole) => {}
                Ok(Spoken::Cut) => line.keep = None,
                Err(_) => break,
            }
            if let Some(mut stretch) = stretch {
                line.made_and_send(&stretch.flush(), started, writer);
            }
        }
        lock(&self.st).saying = None;
        said?;
        // Whatever the voice says of a line that nobody wanted any more, it may be cut.
        let keep = line.keep.take().filter(|_| !over.load(Ordering::SeqCst));
        if let Some((key, sound)) = key.zip(keep) {
            line.unsaved = self.cache.put(key, sound);
        }
        let (made, took) = (seconds_of(line.made), started.elapsed().as_secs_f64());
        if made >= 0.32 && took > 0.0 {
            let speed = made / took;
            let mut st = lock(&self.st);
            st.speed = Some(st.speed.map_or(speed, |before| 0.7 * before + 0.3 * speed));
        }
        Ok(line)
    }
}

/// A line that was let in: counted until it is dropped.
struct Busy<'a>(&'a Mutex<Status>);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        let mut st = lock(self.0);
        st.busy -= 1;
        st.last_used = Instant::now();
    }
}

/// What a line came to.
#[derive(Default)]
struct Said {
    /// Samples the voice made, and those that went out at WoW's speed.
    made: usize,
    sent: usize,
    first: Option<Duration>,
    /// What went out so far, while it may be played again.
    keep: Option<Vec<i16>>,
    unsaved: Option<Unsaved>,
}

impl Said {
    fn send(&mut self, samples: &[i16], since: Instant, writer: &Writer) {
        if samples.is_empty() {
            return;
        }
        self.first.get_or_insert_with(|| since.elapsed());
        self.sent += samples.len();
        let _ = writer.sound(samples);
    }

    fn made_and_send(&mut self, samples: &[f32], since: Instant, writer: &Writer) {
        // Let the writer start on the first frame while the rest of a long sentence is converted. Splitting
        // exactly on that boundary gives the same bytes, including the lengths, as framing it all at once.
        let at = if self.sent == 0 {
            MAX_FRAME_SAMPLES.min(samples.len())
        } else {
            samples.len()
        };
        let (first, rest) = samples.split_at(at);
        for part in [first, rest].into_iter().filter(|part| !part.is_empty()) {
            self.keep = self.keep.take().filter(|so_far| {
                part.len() <= LONGEST.saturating_sub(so_far.len()) && part.iter().all(|s| s.is_finite())
            });
            let sound = pcm16(part);
            if let Some(so_far) = &mut self.keep {
                so_far.extend_from_slice(&sound);
            }
            self.send(&sound, since, writer);
        }
    }
}

fn seconds_of(samples: usize) -> f64 {
    samples as f64 / f64::from(SAMPLE_RATE)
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
    let service = Arc::new(Service::new(options, load, key, log_path.parent(), log.clone(), t));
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
/// (`StubBackend` in backends.py). `--stub-fail` and `--stub-load-s`, or `stub_load_s` in its `voice.json`, say how it
/// loads. `--device`, unless it is `cpu`, says that it holds a graphics card; `cpu: ...` is the processor and why.
pub fn hum(options: &Options) -> Result<Box<dyn Voice>, String> {
    let voice_file = options.get("--checkpoint").map(|dir| Path::new(dir).join("voice.json"));
    let load = voice_file.as_ref().and_then(|f| {
        Json::parse(&std::fs::read_to_string(f).ok()?)
            .ok()?
            .get("stub_load_s")?
            .py_float()
    });
    std::thread::sleep(seconds(load.or(options.number("--stub-load-s")).unwrap_or(0.0)));
    if options.has("--stub-fail") {
        return Err("the stub was told to fail (--stub-fail)".into());
    }
    let device = options.get("--device");
    Ok(Box::new(Hum {
        speed: options.number("--stub-speed").unwrap_or(4.0),
        tuning: Tuning::RECIPE,
        on_card: device.is_some_and(|d| !d.starts_with("cpu")),
        device_reason: device.and_then(|d| d.strip_prefix("cpu: ")).map(String::from),
        card_refused: false,
        measured: None,
        files: voice_file.and_then(|f| content_of(&[f]).ok()).unwrap_or_default(),
    }))
}

fn seconds(s: f64) -> Duration {
    Duration::try_from_secs_f64(s).unwrap_or_default()
}

struct Hum {
    speed: f64,
    tuning: Tuning,
    on_card: bool,
    device_reason: Option<String>,
    card_refused: bool,
    measured: Option<f64>,
    /// What is in its `voice.json`, when it has one.
    files: String,
}

impl Voice for Hum {
    fn device(&self) -> String {
        "stub".into()
    }

    fn on_card(&self) -> bool {
        self.on_card
    }

    fn device_reason(&self) -> Option<String> {
        self.device_reason.clone()
    }

    fn card_refused(&self) -> bool {
        self.card_refused
    }

    fn speed(&self) -> Option<f64> {
        self.measured
    }

    fn identity(&self) -> String {
        format!("hum {} {} {:?}", self.speed, self.files, self.tuning)
    }

    fn tune(&mut self, tuning: Tuning) {
        self.tuning = tuning;
    }

    fn say(
        &mut self,
        text: &str,
        _: f64,
        over: &Arc<AtomicBool>,
        sound: &mut dyn FnMut(&[f32]),
    ) -> Result<Spoken, SayError> {
        use std::f64::consts::TAU;
        if !text.chars().any(char::is_alphanumeric) {
            return Ok(Spoken::Whole);
        }
        let rate = f64::from(SAMPLE_RATE);
        // A tone has no pace of its own: the recipe's speed is the one it hums at.
        let pace = f64::from(self.tuning.speed) / f64::from(Tuning::RECIPE.speed);
        let total = ((text.chars().count() as f64 / 14.0).max(0.4) * rate / pace) as usize;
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
        Ok(Spoken::Whole)
    }
}

#[cfg(test)]
mod tests;
