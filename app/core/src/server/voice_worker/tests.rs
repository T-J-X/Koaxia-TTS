//! The worker over a real socket: the cases of `server/tests/test_httpd.py` that are about the process and not about
//! Python's classes. Loading again, resting and the record of failed loads come with those parts.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::mpsc::{self, Receiver};

use super::super::frames::{END, FrameEnd};
use super::*;

type Line = Box<dyn FnMut(&str, &AtomicBool, &mut dyn FnMut(&[f32])) -> Result<(), SayError> + Send>;

/// A voice that says a line as the test wants it.
struct Scripted(Line);

impl Voice for Scripted {
    fn device(&self) -> String {
        "test".into()
    }
    fn say(&mut self, text: &str, over: &Arc<AtomicBool>, sound: &mut dyn FnMut(&[f32])) -> Result<(), SayError> {
        (self.0)(text, over, sound)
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
    let args: Vec<String> = args.split_whitespace().map(str::to_string).collect();
    let t = Timings::default().with("exit_after_failure=0.3");
    let key = key.map(str::to_string);
    let mut service = Service::new(Options::read(&args), load, key, Arc::new(Log::none()), t);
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

    fn state(&self) -> String {
        self.health().get("state").unwrap().py_str()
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
