//! The worker over a real socket: the cases of `server/tests/test_httpd.py` that are about the process and not about
//! Python's classes. The record of failed loads by itself: load_tries.rs.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::mpsc::{self, Receiver};

use super::super::frames::{END, FrameEnd};
use super::super::tuning;
use super::*;

mod link;

type Line = Box<dyn FnMut(&str, &AtomicBool, &mut dyn FnMut(&[f32])) -> Result<(), SayError> + Send>;

/// A voice that says a line as the test wants it.
struct Scripted(Line);

impl Voice for Scripted {
    fn device(&self) -> String {
        "test".into()
    }
    fn on_card(&self) -> bool {
        true
    }
    fn device_reason(&self) -> Option<String> {
        None
    }
    fn card_refused(&self) -> bool {
        false
    }
    fn speed(&self) -> Option<f64> {
        None
    }
    fn identity(&self) -> String {
        "test".into()
    }
    fn tune(&mut self, _: Tuning) {}
    fn say(
        &mut self,
        text: &str,
        _: f64,
        over: &Arc<AtomicBool>,
        sound: &mut dyn FnMut(&[f32]),
    ) -> Result<Spoken, SayError> {
        (self.0)(text, over, sound)?;
        Ok(if text == "runaway." { Spoken::Cut } else { Spoken::Whole })
    }
}

fn scripted(
    line: impl FnMut(&str, &AtomicBool, &mut dyn FnMut(&[f32])) -> Result<(), SayError> + Send + 'static,
) -> Load {
    let line = Mutex::new(Some(Box::new(line) as Line));
    Box::new(move |_| Ok(Box::new(Scripted(lock(&line).take().expect("loaded once")))))
}

/// A worker on a port of its own. The codes it would have ended with come out of `left`.
struct Running {
    port: u16,
    left: Receiver<i32>,
}

fn serve(args: &str, load: Load, key: Option<&str>) -> Running {
    serve_in(None, "", args, load, key)
}

/// `dir`: the state folder. `timings`: as in `KAFKA_TTS_TEST_TIMINGS`.
fn serve_in(dir: Option<&Path>, timings: &str, args: &str, load: Load, key: Option<&str>) -> Running {
    let mut service = service(dir, timings, args, load, key);
    let (tx, left) = mpsc::channel();
    service.leave = Box::new(move |code| {
        let _ = tx.send(code);
    });
    let service = Arc::new(service);
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    service.start_loading();
    std::thread::spawn(move || {
        http::serve(
            listener,
            Arc::new(move |conn: &mut Conn| service.handle(conn)),
            Arc::new(AtomicBool::new(false)),
        );
    });
    Running { port, left }
}

fn service(dir: Option<&Path>, timings: &str, args: &str, load: Load, key: Option<&str>) -> Service {
    let args: Vec<String> = args.split_whitespace().map(str::to_string).collect();
    let t = Timings::default().with("exit_after_failure=0.3").with(timings);
    let key = key.map(str::to_string);
    Service::new(Options::read(&args), load, key, dir, Arc::new(Log::none()), t)
}

/// An empty state folder.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kafka-voice-worker-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

impl Running {
    fn send(&self, method: &str, path: &str, headers: &str, body: &str) -> TcpStream {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        write!(
            s,
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{headers}\r\n{body}",
            body.len()
        )
        .unwrap();
        s
    }

    /// The status and the body of a whole answer.
    fn ask(&self, method: &str, path: &str, headers: &str, body: &str) -> (u16, Vec<u8>) {
        let mut data = Vec::new();
        self.send(method, path, headers, body).read_to_end(&mut data).unwrap();
        let at = data.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&data[..at]).into_owned();
        (
            head.split(' ').nth(1).unwrap().parse().unwrap(),
            data[at + 4..].to_vec(),
        )
    }

    /// The samples of a line, and whether its end frame came.
    fn speak(&self, text: &str) -> (Vec<i16>, bool) {
        let body = Json::obj()
            .with("text", text)
            .with("rate", 0)
            .with("clean", true)
            .dumps();
        let (status, body) = self.ask("POST", "/speak", "", &body);
        assert_eq!(status, 200);
        unframe(&body)
    }

    fn health(&self) -> Json {
        let (status, body) = self.ask("GET", "/health", "", "");
        assert_eq!(status, 200);
        Json::parse(&String::from_utf8(body).unwrap()).unwrap()
    }

    fn told(&self, key: &str) -> String {
        self.health().get(key).unwrap().py_str()
    }

    fn state(&self) -> String {
        self.told("state")
    }

    fn ready(self) -> Running {
        wait_until("the voice", || self.state() == "ready");
        self
    }
}

fn wait_until(what: &str, f: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(20);
    while !f() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn unframe(body: &[u8]) -> (Vec<i16>, bool) {
    let (mut at, mut samples) = (0, Vec::new());
    while at + 4 <= body.len() {
        let n = u32::from_le_bytes(body[at..at + 4].try_into().unwrap()) as usize;
        at += 4;
        if n == 0 {
            assert_eq!(at, body.len(), "bytes after the end frame");
            return (samples, true);
        }
        assert!(n.is_multiple_of(2) && n <= 24_000, "a frame of {n} bytes");
        samples.extend(body[at..at + n].chunks(2).map(|b| i16::from_le_bytes([b[0], b[1]])));
        at += n;
    }
    (samples, false)
}

#[test]
fn a_line_is_said_and_counted() {
    let w = serve(
        "--backend sovits-v2pro --stub-speed 50 --seed 7 --consistency expressive --idle-unload-minutes 2.504",
        Box::new(hum),
        None,
    )
    .ready();
    let (samples, ended) = w.speak("Hello there, this is a line.");
    assert!(ended && samples.len() == 2 * 24_000, "{}", samples.len());
    assert!(samples.iter().any(|s| s.abs() > 3000));
    let health = w.health();
    let keys: Vec<&str> = health.as_object().unwrap().iter().map(|(k, _)| k.as_str()).collect();
    // `Service.health` in httpd.py: no key more, none less, none renamed.
    assert_eq!(
        keys,
        [
            "state",
            "error",
            "backend",
            "sample_rate",
            "loading_s",
            "last_load_s",
            "speed",
            "lines",
            "cached_lines",
            "cache_hits",
            "consistency",
            "seed",
            "idle_unload_minutes"
        ]
    );
    let is = |key: &str, value: &str| assert_eq!(health.get(key).unwrap().py_str(), value, "{key}");
    is("backend", "sovits-v2pro (stub)");
    is("error", "None");
    is("lines", "1");
    is("seed", "7");
    is("consistency", "expressive");
    is("idle_unload_minutes", "2.5");
    assert!(health.get("speed").unwrap().py_float().unwrap() > 1.0);
}

#[test]
fn a_changed_speed_is_heard_on_the_next_line() {
    let dir = std::env::temp_dir().join(format!("kafka-tuned-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let w = serve_in(Some(&dir), "", "--stub-speed 50", Box::new(hum), None).ready();
    let line = "Hello there, this is a line.";
    let long = |w: &Running| w.speak(line).0.len();
    let recipe = long(&w);
    tuning::save(&dir, Tuning::of(1.25, 0.3)).unwrap();
    let fast = long(&w);
    assert!(
        (fast as f64 - recipe as f64 * 0.95 / 1.25).abs() < 2.0,
        "{recipe} {fast}"
    );
    assert_eq!(long(&w), fast); // and from the cache
    // A quick second write may have the same timestamp and byte count.
    let path = dir.join(tuning::FILE_NAME);
    let when = path.metadata().unwrap().modified().unwrap();
    tuning::save(&dir, Tuning::of(1.05, 0.3)).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(when)
        .unwrap();
    assert_eq!(path.metadata().unwrap().modified().unwrap(), when);
    let changed = long(&w);
    assert!(
        (changed as f64 - recipe as f64 * 0.95 / 1.05).abs() < 2.0,
        "{recipe} {fast} {changed}"
    );
    // Back to the recipe: the line said first is good again, and it is no other one.
    tuning::save(&dir, Tuning::RECIPE).unwrap();
    assert_eq!(long(&w), recipe);
    let hits = w.health().get("cache_hits").unwrap().py_str();
    assert_eq!(hits, "2");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_line_without_a_word_is_only_its_end() {
    let w = serve("--stub-speed 50", Box::new(hum), None).ready();
    for text in ["", " ... "] {
        assert_eq!(w.speak(text), (vec![], true), "{text:?}");
    }
}

#[test]
fn a_sentence_that_comes_at_once_goes_out_in_small_frames() {
    let w = serve(
        "",
        scripted(|_, _, sound| {
            sound(&[]); // no sound yet: that must not end the line
            sound(&vec![0.5; 100_001]);
            Ok(())
        }),
        None,
    )
    .ready();
    let (samples, ended) = w.speak("x");
    assert_eq!((samples.len(), ended), (100_001, true));
}

#[test]
fn it_answers_while_it_loads_and_says_no_line_yet() {
    let (go, told) = mpsc::channel::<()>();
    let told = Mutex::new(told);
    let load: Load = Box::new(move |options| {
        let _ = lock(&told).recv();
        hum(options)
    });
    let w = serve("", load, None);
    let health = w.health();
    assert_eq!(health.get("state").unwrap().py_str(), "loading");
    assert!(health.get("loading_s").unwrap().py_int().is_some());
    let (status, body) = w.ask("POST", "/speak", "", r#"{"text": "hi"}"#);
    assert_eq!(status, 503);
    assert!(String::from_utf8(body).unwrap().contains("\"state\": \"loading\""));
    go.send(()).unwrap();
    w.ready();
}

#[test]
fn bad_requests_are_told_so() {
    let w = serve("", Box::new(hum), None).ready();
    for (path, body, status) in [
        ("/speak", "", 400),
        ("/speak", "not json", 400),
        ("/speak", "[1]", 400),
        ("/speak", r#"{"text": "x", "rate": "fast"}"#, 400),
        ("/voice-settings", r#"{"idle_unload_minutes": -1}"#, 400),
        ("/voice-settings", r#"{"idle_unload_minutes": "soon"}"#, 400),
        ("/nope", "{}", 404),
    ] {
        assert_eq!(w.ask("POST", path, "", body).0, status, "{path} {body}");
    }
    assert_eq!(w.ask("GET", "/speak", "", "").0, 404);
    // The guard: a web page may read /health, and nothing in it that names a path.
    assert_eq!(
        w.ask("POST", "/speak", "Origin: http://x\r\n", r#"{"text": "x"}"#).0,
        403
    );
    let (status, page) = w.ask("GET", "/health", "Origin: null\r\n", "");
    assert!(status == 200 && !String::from_utf8(page).unwrap().contains("seed"));
}

#[test]
fn the_rest_time_is_taken_while_it_runs() {
    let w = serve("", Box::new(hum), None).ready();
    let (status, body) = w.ask("POST", "/voice-settings", "", r#"{"idle_unload_minutes": 5}"#);
    let said = Json::parse(&String::from_utf8(body).unwrap()).unwrap();
    assert_eq!(
        (status, said.get("idle_unload_minutes").unwrap().py_float()),
        (200, Some(5.0))
    );
    assert_eq!(w.health().get("idle_unload_minutes").unwrap().py_float(), Some(5.0));
}

#[test]
fn a_line_that_fails_ends_without_its_end_frame() {
    let w = serve(
        "",
        scripted(|text, _, sound| {
            if text == "late" {
                sound(&[0.5; 100]);
            }
            Err(SayError::Failed("no".into()))
        }),
        None,
    )
    .ready();
    // Before the first sound: nothing at all, and the backup voice takes it. After it: the line stops there.
    assert_eq!(w.speak("early"), (vec![], false));
    let (samples, ended) = w.speak("late");
    assert_eq!((samples.len(), ended), (100, false));
    assert_eq!(w.state(), "ready");
    assert!(w.left.try_recv().is_err());
}

#[test]
fn a_line_that_nobody_wants_stops_and_one_that_waited_is_never_begun() {
    let (tx, begun) = mpsc::channel();
    let w = serve(
        "",
        scripted(move |text, over, sound| {
            tx.send(text.to_string()).unwrap();
            for _ in 0..if text == "long" { 2000 } else { 1 } {
                if over.load(Ordering::SeqCst) {
                    return Err(SayError::Stopped);
                }
                sound(&[0.5; 240]);
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(())
        }),
        None,
    )
    .ready();
    let long = w.send("POST", "/speak", "", r#"{"text": "long"}"#);
    assert_eq!(begun.recv().unwrap(), "long");
    let mut waiting = w.send("POST", "/speak", "", r#"{"text": "waiting"}"#);
    // Its answer has begun, so it stands in line behind the long one.
    waiting.read_exact(&mut [0; 12]).unwrap();
    drop(waiting);
    std::thread::sleep(Duration::from_millis(500));
    let hung_up = Instant::now();
    drop(long);
    let (samples, ended) = w.speak("next");
    // The long one had 17 s to go.
    assert!(hung_up.elapsed() < Duration::from_secs(5), "{:?}", hung_up.elapsed());
    assert_eq!((samples.len(), ended), (240, true));
    assert_eq!(begun.recv().unwrap(), "next");
    assert_eq!(w.health().get("lines").unwrap().py_int(), Some(1));
}

#[test]
fn a_lost_card_ends_the_process_for_a_fresh_one() {
    let w = serve("", scripted(|_, _, _| Err(SayError::CardLost("887A0005".into()))), None).ready();
    assert_eq!(w.speak("x"), (vec![], false));
    assert_eq!(w.left.recv_timeout(Duration::from_secs(10)), Ok(FRESH));
    let health = w.health();
    assert_eq!(health.get("state").unwrap().py_str(), "error");
    assert_eq!(health.get("error").unwrap().py_str(), "887A0005");
}

#[test]
fn a_load_that_failed_is_told_and_then_the_process_ends() {
    let w = serve("--stub-fail", Box::new(hum), None);
    wait_until("the load to fail", || w.state() == "error");
    assert!(w.health().get("error").unwrap().py_str().contains("told to fail"));
    assert_eq!(w.left.recv_timeout(Duration::from_secs(10)), Ok(FRESH));
}

#[test]
fn with_a_key_only_its_server_is_answered() {
    let key = "k".repeat(32);
    let w = serve("", Box::new(hum), Some(&key));
    let with = |k: &str| format!("{KEY_HEADER}: {k}\r\n");
    for wrong in [
        "",
        &with(""),
        &with(&"k".repeat(31)),
        &with(&"k".repeat(33)),
        &with(&"j".repeat(32)),
    ] {
        for (method, path, body) in [
            ("GET", "/health", ""),
            ("GET", "/nope", ""),
            ("POST", "/speak", r#"{"text": "x"}"#),
            ("POST", "/voice-settings", r#"{"idle_unload_minutes": 5}"#),
        ] {
            let (status, body) = w.ask(method, path, wrong, body);
            assert_eq!(status, 403, "{wrong:?} {path}");
            assert!(!String::from_utf8(body).unwrap().contains("state"));
        }
    }
    wait_until("the voice", || {
        let (status, body) = w.ask("GET", "/health", &with(&key), "");
        status == 200 && String::from_utf8(body).unwrap().contains("\"ready\"")
    });
    let (status, body) = w.ask("POST", "/speak", &with(&key), r#"{"text": "Hello."}"#);
    let mut end = FrameEnd::default();
    assert_eq!((status, end.feed(&body), end.done), (200, body.len(), true));
    assert!(body.len() > 1000 && body.ends_with(&END));
}

// test_a_failed_load_ends_the_server_for_a_fresh_one
#[test]
fn lines_after_a_failed_load_do_not_load_again_and_the_next_worker_waits() {
    let dir = folder("failed");
    let (tx, loads) = mpsc::channel();
    let load: Load = Box::new(move |_| {
        tx.send(()).unwrap();
        Err("no memory".into())
    });
    let w = serve_in(Some(&dir), "", "", load, None);
    wait_until("the load to fail", || w.state() == "error");
    for _ in 0..3 {
        assert_eq!(w.ask("POST", "/speak", "", r#"{"text": "hi"}"#).0, 503);
    }
    assert_eq!(w.left.recv_timeout(Duration::from_secs(10)), Ok(FRESH));
    assert_eq!(loads.try_iter().count(), 1);
    assert!(
        std::fs::read_to_string(dir.join("restarts.txt"))
            .unwrap()
            .starts_with("1 ")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// test_after_failed_tries_a_fresh_server_waits_before_loading, test_the_last_good_load_time_is_kept_for_the_next_server
#[test]
fn after_failed_tries_it_waits_and_a_good_load_forgets_them() {
    let dir = folder("waits");
    let tries = LoadTries::in_folder(&dir);
    tries.note(1, unix_now(), &Session::now());
    let w = serve_in(Some(&dir), "retry_first=1", "", Box::new(hum), None);
    let error = w.told("error");
    assert_eq!(w.state(), "error");
    assert!(
        error.starts_with("2 earlier tries did not load") && error.contains("see qwen.log"),
        "{error}"
    );
    assert!(
        error.contains("; trying again at ") && error.as_bytes()[error.len() - 3] == b':',
        "{error}"
    );
    // A line does not cut the wait short.
    assert_eq!(w.ask("POST", "/speak", "", r#"{"text": "hi"}"#).0, 503);
    assert_eq!(w.state(), "error");
    let w = w.ready();
    assert_eq!(w.told("error"), "None");
    assert!(!dir.join("restarts.txt").exists());
    std::fs::write(dir.join("last-load.txt"), "41.7\n").unwrap();
    let load: Load = Box::new(|_| Err("no".into()));
    assert_eq!(serve_in(Some(&dir), "", "", load, None).told("last_load_s"), "42");
    let _ = std::fs::remove_dir_all(&dir);
}

// test_a_server_stopped_while_it_waits_tried_nothing
#[test]
fn one_that_is_ended_while_it_waits_tried_nothing() {
    let dir = folder("nothing");
    let line = format!("1 {:.0} {}", unix_now(), Session::now().logon);
    std::fs::write(dir.join("restarts.txt"), &line).unwrap();
    let w = serve_in(Some(&dir), "", "", Box::new(hum), None);
    assert!(w.told("error").starts_with("1 earlier try did not load"));
    assert_eq!(std::fs::read_to_string(dir.join("restarts.txt")).unwrap(), line);
    let _ = std::fs::remove_dir_all(&dir);
}

// test_a_hung_load_ends_the_server
#[test]
fn a_load_that_hangs_ends_the_process() {
    let load: Load = Box::new(|_| {
        std::thread::sleep(Duration::from_secs(30));
        Err("too late".into())
    });
    let w = serve_in(None, "watch=0.02,load_limit=0.1", "", load, None);
    assert_eq!(w.left.recv_timeout(Duration::from_secs(10)), Ok(FRESH));
    assert_eq!(w.state(), "loading");
}

#[test]
fn a_voice_that_does_not_stop_ends_the_process() {
    let (tx, begun) = mpsc::channel();
    let w = serve_in(
        None,
        "watch=0.02,unwanted_limit=0.1",
        "",
        scripted(move |text, _, sound| {
            tx.send(()).unwrap();
            // A driver that does not answer: it never comes to its next token.
            let stuck = if text == "stuck" { 30_000 } else { 400 };
            sound(&[0.5; 240]);
            std::thread::sleep(Duration::from_millis(stuck));
            Ok(())
        }),
        None,
    )
    .ready();
    // As long as somebody listens a line may take its time.
    assert!(w.speak("slow").1);
    begun.recv().unwrap();
    // Nor is one that has been said, whose client is gone, still being said.
    assert!(w.left.recv_timeout(Duration::from_millis(500)).is_err());
    let stuck = w.send("POST", "/speak", "", r#"{"text": "stuck"}"#);
    begun.recv().unwrap();
    drop(stuck);
    assert_eq!(w.left.recv_timeout(Duration::from_secs(10)), Ok(FRESH));
}

// test_time_asleep_is_not_load_time, test_a_load_started_on_waking_still_has_a_deadline
#[test]
fn a_limit_is_reached_by_looks_and_not_by_the_clock() {
    let s = service(None, "", "", Box::new(hum), None);
    let hour = Duration::from_secs(3600);
    // An hour asleep during the load, or before it began: the clock says so, and nobody looked.
    lock(&s.st).loading_since = Instant::now().checked_sub(hour).unwrap_or_else(Instant::now);
    let mut looks = Looks::default();
    // 20 minutes are 80 times 15 s, so the 81st look is the first that is sure of them.
    assert!((0..80).all(|_| s.look(&mut looks).is_none()));
    assert!(s.look(&mut looks).is_some());
    // The next load starts from nothing.
    lock(&s.st).state = State::Ready;
    assert!(s.look(&mut looks).is_none() && looks.loading == 0);
    // Each line that nobody wants has its own time, and one that is wanted has all it needs.
    let over = Arc::new(AtomicBool::new(true));
    for line in 1..=5 {
        lock(&s.st).saying = Some((line, over.clone()));
        assert!((0..2).all(|_| s.look(&mut looks).is_none()));
    }
    assert!(s.look(&mut looks).is_some());
    over.store(false, Ordering::SeqCst);
    assert!((0..100).all(|_| s.look(&mut looks).is_none()));
}

// test_idle_backend_loads_on_first_request: this one has not let go of its voice yet, so it says the line.
#[test]
fn it_rests_after_its_time_and_a_line_wakes_it() {
    let w = serve_in(
        None,
        "watch=0.02",
        "--device card --stub-speed 5 --idle-unload-minutes 0.005", // 0.3 s
        Box::new(hum),
        None,
    )
    .ready();
    wait_until("the rest", || w.state() == "idle");
    // It does not rest during a line, however long that is.
    let long = w.send("POST", "/speak", "", &format!(r#"{{"text": "{}"}}"#, "a".repeat(400)));
    let until = Instant::now() + Duration::from_millis(900);
    wait_until("the line to begin", || w.state() == "ready");
    while Instant::now() < until {
        assert_eq!(w.state(), "ready");
    }
    drop(long);
    wait_until("the next rest", || w.state() == "idle");
    assert!(w.speak("Hello there.").1);
    assert!(w.left.try_recv().is_err());
}

#[test]
fn a_long_load_is_not_rest() {
    let load: Load = Box::new(|options| {
        std::thread::sleep(Duration::from_millis(1500)); // longer than the rest time
        hum(options)
    });
    let w = serve_in(
        None,
        "watch=0.02",
        "--device card --idle-unload-minutes 0.02",
        load,
        None,
    )
    .ready(); // 1.2 s
    let until = Instant::now() + Duration::from_millis(300);
    while Instant::now() < until {
        assert_eq!(w.state(), "ready");
    }
}

#[test]
fn only_a_voice_on_a_card_rests_unless_somebody_chose() {
    let dir = folder("rest");
    let rest = |args: &str| {
        serve_in(Some(&dir), "", args, Box::new(hum), None)
            .ready()
            .told("idle_unload_minutes")
    };
    assert_eq!((rest("--device card"), rest("")), ("10.0".into(), "0.0".into()));
    // What the player chose is on the command line only when it is not 0: the file has it as well.
    settings::save(&dir, "consistent", 1, Some(0.0));
    assert_eq!(
        (rest("--device card"), rest("--idle-unload-minutes 3")),
        ("0.0".into(), "3.0".into())
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The hummed voice as the engine says it came out: where it runs, and what its load found.
fn loaded_as(found: fn(&mut Hum)) -> Load {
    Box::new(move |_| {
        let mut voice = Hum {
            speed: 50.0,
            tuning: Tuning::RECIPE,
            on_card: false,
            device_reason: None,
            card_refused: false,
            measured: None,
            files: String::new(),
        };
        found(&mut voice);
        Ok(Box::new(voice))
    })
}

#[test]
fn a_voice_that_a_card_refused_rests_so_that_the_next_load_tries_the_card_again() {
    // The game had filled the card when she was loaded. With a rest time of "never" she would stay on the processor for
    // as long as the server runs, also when the game is long over.
    let full = |v: &mut Hum| {
        v.device_reason = Some("DirectML: not enough memory".into());
        v.card_refused = true;
    };
    let w = serve("", loaded_as(full), None).ready();
    assert_eq!(w.told("idle_unload_minutes"), "10.0");
    // What the player chose stands.
    let w = serve("--idle-unload-minutes 0.5", loaded_as(full), None).ready();
    assert_eq!(w.told("idle_unload_minutes"), "0.5");
    // A PC without a card has nothing to try again: loading takes long there, and she takes nothing from a game.
    let no_card = |v: &mut Hum| v.device_reason = Some("DirectML: no device".into());
    let w = serve("", loaded_as(no_card), None).ready();
    assert_eq!(w.told("idle_unload_minutes"), "0.0");
}

#[test]
fn her_speed_is_the_one_of_her_test_line_until_she_has_said_more() {
    // Kafka Doctor and the installers call a card that makes speech at less than 1.3 times real time too slow. They ask
    // before she has said a line, or after one that was only played again.
    let speed = |w: &Running| w.health().get("speed").unwrap().py_float().unwrap();
    let w = serve("", loaded_as(|v| v.measured = Some(8.0)), None).ready();
    assert_eq!(speed(&w), 8.0);
    // From then on her lines count as well: this one is hummed 50 times as fast as it plays, at most.
    assert!(w.speak("Hello there, this is a line.").1);
    let after = speed(&w);
    assert!(after != 8.0 && after < 0.7 * 8.0 + 0.3 * 51.0, "{after}");
}

#[test]
fn the_voice_gets_sentences_with_its_own_words_and_stops_between_them() {
    let dir = folder("words");
    std::fs::write(dir.join("lexicon.txt"), "breakroom = break room\n").unwrap();
    let (tx, asked) = mpsc::channel();
    let voice = scripted(move |text, _, sound| {
        tx.send(text.to_string()).unwrap();
        sound(&[0.5; 240]);
        match text {
            "long." => std::thread::sleep(Duration::from_millis(500)), // and does not look whether it is wanted
            "bad." => return Err(SayError::Failed("no".into())),
            _ => {}
        }
        Ok(())
    });
    let w = serve(&format!("--checkpoint {}", dir.display()), voice, None).ready();
    let (samples, ended) = w.speak("LGD: meet in the breakroom! At 3:30.");
    assert_eq!((samples.len(), ended), (480, true));
    assert_eq!(
        asked.try_iter().collect::<Vec<_>>(),
        ["L G D, meet in the break room.", "At 3:30."]
    );
    // A sentence that fails ends the line, and so does nobody listening.
    assert_eq!(w.speak("bad. never.").0.len(), 240);
    let long = w.send("POST", "/speak", "", r#"{"text": "long. never."}"#);
    assert_eq!(
        (asked.recv().unwrap(), asked.recv().unwrap()),
        ("bad.".into(), "long.".into())
    );
    drop(long);
    assert!(w.speak("Next.").1);
    assert_eq!(asked.recv().unwrap(), "Next.");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn wows_speed_changes_the_pace() {
    let w = serve("--stub-speed 100", Box::new(hum), None).ready();
    for (rate, samples) in [(0, 48_000), (10, 19_200), (-10, 120_000), (99, 19_200)] {
        let line = format!(r#"{{"text": "Hello there this is a line x", "rate": {rate}}}"#); // 28 letters: 2 s
        let (status, body) = w.ask("POST", "/speak", "", &line);
        let (said, ended) = unframe(&body);
        assert_eq!((status, said.len(), ended), (200, samples, true), "{rate}");
    }
}

// test_repeated_line_comes_from_the_cache
#[test]
fn a_line_said_before_plays_without_the_voice() {
    let dir = folder("cache");
    let (tx, asked) = mpsc::channel();
    let voice = |tx: mpsc::Sender<String>| {
        scripted(move |text, over, sound| {
            tx.send(text.to_string()).unwrap();
            sound(&[0.25; 4800]);
            match text {
                "noise." => sound(&[f32::NAN]),
                "long." => {
                    (0..16).for_each(|_| sound(&[0.5; 24_000]));
                    sound(&[0.5; 10]); // would fit again
                }
                "bad." => return Err(SayError::Failed("no".into())),
                "busy." | "cut." => {
                    while !over.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    if text == "busy." {
                        return Err(SayError::Stopped);
                    }
                }
                _ => {}
            }
            Ok(())
        })
    };
    let w = serve_in(Some(&dir), "", "", voice(tx.clone()), None).ready();
    let first = w.speak("Pull in three!");
    assert_eq!((first.0.len(), first.1), (4800, true));
    // The same line once it is made ready for the voice; also while the voice says another one.
    let busy = w.send("POST", "/speak", "", r#"{"text": "busy."}"#);
    assert_eq!(
        (asked.recv().unwrap(), asked.recv().unwrap()),
        ("Pull in three.".into(), "busy.".into())
    );
    assert_eq!(w.speak("Pull  in three."), first);
    drop(busy);
    assert_eq!(
        (w.told("lines"), w.told("cached_lines"), w.told("cache_hits")),
        ("2".into(), "1".into(), "1".into())
    );
    // Another speed is another sound, and a line that broke is never played again.
    let fast = w.ask("POST", "/speak", "", r#"{"text": "Pull in three!", "rate": 10}"#);
    assert_eq!(unframe(&fast.1).0.len(), 1920);
    for _ in 0..2 {
        assert_eq!((w.speak("bad.").0.len(), w.speak("busy").1), (4800, true));
    }
    let said: Vec<String> = asked.try_iter().collect();
    assert_eq!(said, ["Pull in three.", "bad.", "busy", "bad."]);
    // Nor one that was cut though the voice calls it said, that ran into the voice's limit, that was no sound, or that is
    // longer than 15 s.
    for _ in 0..2 {
        let lines: u32 = w.told("lines").parse().unwrap();
        let cut = w.send("POST", "/speak", "", r#"{"text": "cut."}"#);
        assert_eq!(asked.recv_timeout(Duration::from_secs(10)).unwrap(), "cut.");
        drop(cut);
        wait_until("the cut line", || w.told("lines") == (lines + 1).to_string());
    }
    for (text, samples) in [("runaway.", 4800), ("noise.", 4801), ("long.", 388_810)] {
        for _ in 0..2 {
            assert_eq!(w.speak(text).0.len(), samples, "{text}");
            assert_eq!(asked.try_recv().as_deref(), Ok(text));
        }
    }
    // The same line several times at once is said once.
    let busy = w.send("POST", "/speak", "", r#"{"text": "busy."}"#);
    assert_eq!(asked.recv().unwrap(), "busy.");
    let mut same = [0; 3].map(|_| w.send("POST", "/speak", "", r#"{"text": "Inc!"}"#));
    std::thread::sleep(Duration::from_millis(300)); // they wait behind it by now
    drop(busy);
    for conn in &mut same {
        let mut reply = Vec::new();
        conn.read_to_end(&mut reply).unwrap();
        assert!(reply.len() > 9600 && reply.ends_with(&END));
    }
    assert_eq!(asked.try_iter().collect::<Vec<_>>(), ["Inc."]);
    // A fresh worker finds it on the disk.
    let again = serve_in(Some(&dir), "", "", voice(tx), None).ready();
    assert_eq!(again.speak("Pull in three!"), first);
    assert!(asked.try_recv().is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
