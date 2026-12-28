//! B3.4. Run through tools/tests/native_backup.ps1 -Latency, on a staged release.
//! The test primary advertises ready. It resets each request in the 100-line test.
//! A separate process holds its response open past the normal first-sound limit.
//! The supervisor, its backup process, helper, model and warm-up are the real ones.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use kafka_app_core::install::names::{APP_EXE, PIPER_VOICE};
use kafka_app_core::server::{
    cli::{Programs, SOVITS},
    frames, http,
    log::Log,
    piper::{Piper, Program},
    proc::Spawner,
    settings,
    supervisor::Supervisor,
    textnorm::LexiconFile,
    timings::Timings,
    worker::{Worker, fresh_key},
};
use kafka_app_core::server_api::{Method, build_request};
use serde_json::{Value, json};

const LINES: &str = include_str!("../../sovits/tests/data/lines.txt");
const TIMEOUT: Duration = Duration::from_secs(60);

struct Rig {
    root: PathBuf,
    spawner: Arc<Spawner>,
    supervisor: Arc<Supervisor>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.supervisor.worker.stop();
        self.supervisor.piper.stop();
    }
}

fn backup(root: &Path, log: Arc<Log>, spawner: Arc<Spawner>) -> Piper {
    Piper::new(
        Some(root.join("piper").join(PIPER_VOICE)),
        Program::Native(root.join(APP_EXE)),
        root.to_owned(),
        None,
        log,
        spawner,
        &Timings::default(),
    )
}

impl Rig {
    fn start() -> (Self, Duration) {
        let root = std::env::current_dir().unwrap();
        let log = Arc::new(Log::open(&root.join("server.log"), false));
        let (spawner, warning) = Spawner::new();
        assert!(warning.is_none(), "{warning:?}");
        let spawner = Arc::new(spawner);
        let primary = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../server/tests/fake_worker.py");
        let worker = Worker::new(
            vec![
                std::env::var("BACKUP_BENCH_PYTHON").unwrap(),
                "-I".into(),
                "-B".into(),
                primary.to_str().unwrap().into(),
            ],
            Some(root.clone()),
            None,
            None,
            Timings::default(),
            log.clone(),
            spawner.clone(),
        );
        let supervisor = Arc::new(Supervisor::new(
            Arc::new(worker),
            Programs::Native(root.join(APP_EXE).to_str().unwrap().into()),
            Arc::new(backup(&root, log.clone(), spawner.clone())),
            LexiconFile::new(None, Box::new(|_| {})),
            None,
            None,
            settings::DEFAULT_CONSISTENCY,
            settings::DEFAULT_SEED,
            None,
            log,
            Timings::default(),
        ));
        let rig = Self {
            root,
            spawner,
            supervisor,
        };
        let sup = &rig.supervisor;
        let until = Instant::now() + TIMEOUT;
        while !sup.worker.ready() {
            assert!(Instant::now() < until, "test primary did not become ready");
            sup.worker.tick();
            thread::sleep(Duration::from_millis(25));
        }
        let start = Instant::now();
        sup.piper.load();
        let cold = start.elapsed();
        assert_eq!(sup.piper.state(), "ready", "backup did not load");
        (rig, cold)
    }

    fn rescue(&self, text: &str) -> Timing {
        let sup = &self.supervisor;
        // Check both sides of each request. A failed primary that stayed down
        // would exercise direct fallback instead of a rescued (hurry) line.
        assert_eq!(sup.voice(), "qwen");
        assert_eq!(sup.piper.state(), "ready");
        let body = json!({"text": text, "rate": 0}).to_string();
        let request = build_request(Method::Post, "/speak", Some(body.as_bytes()));
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (server, peer) = listener.accept().unwrap();
        drop(listener);
        assert_eq!(peer, client.local_addr().unwrap());
        server.set_nodelay(true).unwrap();
        client.set_read_timeout(Some(TIMEOUT)).unwrap();
        client.set_write_timeout(Some(TIMEOUT)).unwrap();

        let result = thread::scope(|scope| {
            scope.spawn(|| http::serve_conn(Box::new(server), &|conn| sup.handle(conn)).unwrap());
            let sent = Instant::now();
            client.write_all(&request).unwrap();
            let mut reader = BufReader::new(client);
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") {
                assert!(reader.read_line(&mut head).unwrap() > 0 && head.len() < 8192);
            }
            let headers = Instant::now();
            assert!(head.starts_with("HTTP/1.1 200 OK\r\n"));
            for field in [
                "Content-Type: application/x-kafka-pcm",
                "X-Sample-Rate: 24000",
                "X-Kafka-Voice: piper",
            ] {
                assert!(head.lines().any(|s| s == field), "missing {field}");
            }
            let (sound, signal) = read_audio(&mut reader).unwrap();
            Timing {
                sent,
                headers,
                sound,
                signal,
                end: Instant::now(),
            }
        });
        assert_eq!(sup.voice(), "qwen");
        assert_eq!(sup.worker.starts(), 1);
        result
    }

    // Manual dry build only. Make the installed worker load the public
    // graphs on CPU and observe its actual /health, independent of Piper.
    fn beside_sovits(&self, folder: String) -> Value {
        struct Loading(Worker);
        impl Drop for Loading {
            fn drop(&mut self) {
                self.0.stop();
            }
        }
        let worker = Loading(
            Worker::new(
                vec![
                    self.root.join(APP_EXE).to_str().unwrap().into(),
                    "--voice-worker".into(),
                    "--backend".into(),
                    SOVITS.into(),
                    "--device".into(),
                    "cpu".into(),
                    "--checkpoint".into(),
                    folder,
                    "--log".into(),
                    self.root.join("state").join("public.log").to_str().unwrap().into(),
                ],
                Some(self.root.clone()),
                None,
                None,
                Timings::default(),
                self.supervisor.log.clone(),
                self.spawner.clone(),
            )
            .with_key(Some(fresh_key().unwrap())),
        );
        let start = Instant::now();
        worker.0.tick();
        let until = start + Duration::from_secs(180);
        let status = || loop {
            assert!(Instant::now() < until, "public model load timed out");
            if let Some((200, body)) = worker.0.call("GET", "/health", None, Duration::from_secs(2)) {
                break serde_json::from_slice::<Value>(&body).unwrap();
            }
            thread::sleep(Duration::from_millis(25));
        };
        assert_eq!(status()["state"], "loading");
        thread::scope(|scope| {
            let ready = scope.spawn(|| {
                loop {
                    thread::sleep(Duration::from_millis(25));
                    let health = status();
                    if health["state"] != "loading" {
                        assert_eq!(health["state"], "ready");
                        assert_eq!(health["backend"], format!("{SOVITS} (CPU)"));
                        break Instant::now();
                    }
                }
            });
            let timing = self.rescue(LINES.lines().next().unwrap());
            timing.record(Some((start, ready.join().unwrap())))
        })
    }

    fn beside_load(&self, text: &str) -> Value {
        // Start another real model, one per rescue. Unlike the supervised
        // voice it has no lines to say. After the greeting, give it EOF and
        // let it reap its helper before checking the process exit.
        struct Loading(Child);
        impl Drop for Loading {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let mut cmd = Command::new(self.root.join(APP_EXE));
        cmd.arg("--backup-voice")
            .arg("--piper")
            .arg(self.root.join("piper").join(PIPER_VOICE))
            .current_dir(&self.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        thread::scope(|scope| {
            let start = Instant::now();
            let (child, warning) = self.spawner.spawn(&mut cmd).unwrap();
            let mut other = Loading(child);
            assert!(warning.is_none(), "{warning:?}");
            let stdin = other.0.stdin.take().unwrap();
            let mut stdout = other.0.stdout.take().unwrap();
            let hello = scope.spawn(move || {
                let mut size = [0; 4];
                stdout.read_exact(&mut size).unwrap();
                let n = u32::from_le_bytes(size) as usize;
                assert!(n <= 24_000);
                let mut data = vec![0; n];
                stdout.read_exact(&mut data).unwrap();
                let ready = Instant::now();
                drop(stdin);
                assert_eq!(
                    serde_json::from_slice::<Value>(&data).unwrap(),
                    json!({"state": "ready"})
                );
                assert_eq!(stdout.read(&mut [0]).unwrap(), 0, "output after EOF");
                ready
            });
            let timing = self.rescue(text);
            loop {
                if let Some(status) = other.0.try_wait().unwrap() {
                    assert!(status.success(), "competing load failed");
                    break;
                }
                assert!(start.elapsed() < TIMEOUT, "competing load timed out");
                thread::sleep(Duration::from_millis(10));
            }
            timing.record(Some((start, hello.join().unwrap())))
        })
    }
}

struct Timing {
    sent: Instant,
    headers: Instant,
    sound: Instant,
    signal: Instant,
    end: Instant,
}

impl Timing {
    fn record(&self, load: Option<(Instant, Instant)>) -> Value {
        let mut row = json!({
            "headers": (self.headers - self.sent).as_nanos(),
            "sound": (self.sound - self.sent).as_nanos(),
            "signal": (self.signal - self.sent).as_nanos(),
            "end": (self.end - self.sent).as_nanos(),
        });
        if let Some((start, ready)) = load {
            row["load"] = json!((ready - start).as_nanos());
            // The piper header follows the primary failure. Count only the
            // load time inside the subsequent wait for actual PCM.
            row["overlap"] = json!(
                ready
                    .min(self.sound)
                    .saturating_duration_since(start.max(self.headers))
                    .as_nanos()
            );
            row["before_ready"] = json!(self.sound <= ready);
        }
        row
    }
}

// Preserve the original clock at the first complete nonzero frame. Also check
// the installer trial's 200 ms of PCM and a sample stronger than 64 counts.
fn read_audio(input: &mut impl Read) -> io::Result<(Instant, Instant)> {
    let mut first = None;
    let mut signal = None;
    let mut samples = 0;
    let mut frame = [0; frames::MAX_FRAME_SAMPLES * 2];
    loop {
        let mut size = [0; 4];
        input.read_exact(&mut size)?;
        let n = u32::from_le_bytes(size) as usize;
        if n == 0 {
            break;
        }
        if !n.is_multiple_of(2) || n > frame.len() {
            return Err(io::Error::other("bad PCM frame size"));
        }
        input.read_exact(&mut frame[..n])?;
        if signal.is_none() {
            let received = Instant::now();
            if first.is_none() && frame[..n].iter().any(|&b| b != 0) {
                first = Some(received);
            }
            if frame[..n]
                .as_chunks::<2>()
                .0
                .iter()
                .any(|&b| i16::from_le_bytes(b).unsigned_abs() > 64)
            {
                signal = Some(received);
            }
        }
        samples += n / 2;
    }
    if samples < 4800 || input.read(&mut frame[..1])? != 0 {
        return Err(io::Error::other("short or trailing PCM"));
    }
    first
        .zip(signal)
        .ok_or_else(|| io::Error::other("no rescue signal above 64 PCM counts"))
}

#[test]
fn accepts_only_complete_non_silent_lines() {
    let quiet = frames::frames(&[0; 2400]);
    let sound = frames::frames(&[-65; 2400]);
    let end = frames::END.to_vec();
    assert!(read_audio(&mut [quiet.clone(), sound.clone(), end.clone()].concat().as_slice()).is_ok());
    let strong = frames::frames(&[i16::MIN; 2400]);
    let soft = frames::frames(&[64; 2400]);
    let (first, signal) = read_audio(&mut [soft.clone(), strong, end.clone()].concat().as_slice()).unwrap();
    assert!(signal >= first);
    for bad in [
        [soft.clone(), soft, end.clone()].concat(),
        [sound.clone(), end.clone()].concat(),
        [quiet.clone(), quiet, end.clone()].concat(),
        [sound.clone(), sound.clone(), end, vec![1]].concat(),
        sound,
        vec![3, 0, 0, 0],
        vec![0xff; 4],
    ] {
        assert!(read_audio(&mut bad.as_slice()).is_err());
    }
}

#[test]
#[ignore = "tools/tests/native_backup.ps1 -Latency stages the release kit"]
fn native_backup_latency() {
    if cfg!(debug_assertions) {
        panic!("use the release profile");
    }
    assert_eq!(std::env::var("KAFKA_TTS_FAKE_WORKER").unwrap(), "reset");
    assert!(std::env::var_os("PATH").unwrap_or_default().is_empty());
    assert_eq!(LINES.lines().count(), 6);
    let (rig, cold) = Rig::start();
    let round = || {
        LINES
            .lines()
            .map(|text| rig.rescue(text).record(None))
            .collect::<Vec<_>>()
    };
    let warm = round();
    let idle = round();
    // One busy thread, reported separately. Dropping the sender also stops it on panic.
    let pressure = thread::scope(|scope| {
        let (stop, until) = mpsc::channel::<()>();
        let (begun, started) = mpsc::channel();
        scope.spawn(move || {
            begun.send(()).unwrap();
            while matches!(until.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                std::hint::spin_loop();
            }
        });
        started.recv().unwrap();
        let takes = round();
        drop(stop);
        takes
    });
    let mut loaded = Vec::new();
    for (i, text) in LINES.lines().cycle().take(100).enumerate() {
        let row = rig.beside_load(text);
        println!("Rescue {} (line {}), nanoseconds {row}", i + 1, i % 6 + 1);
        loaded.push(row);
    }
    let sovits = std::env::var("BACKUP_BENCH_SOVITS")
        .ok()
        .map(|folder| rig.beside_sovits(folder));
    let health = rig.supervisor.health();
    let counts = health.get("lines_by_voice").unwrap();
    assert_eq!(counts.get("qwen").unwrap().py_int(), Some(0));
    assert_eq!(
        counts.get("piper").unwrap().py_int(),
        Some(118 + i64::from(sovits.is_some()))
    );
    let report =
        json!({"cold":cold.as_nanos(),"warm":warm,"idle":idle,"pressure":pressure,"loaded":loaded,"sovits":sovits});
    std::fs::write(rig.root.join("latency.json"), report.to_string()).unwrap();
}

/// The real 4.8 s wait is separate from the 100 forced resets. No second
/// model is loaded in this case. Keep the primary and the backup alive until EOF.
#[test]
#[ignore = "tools/tests/native_backup.ps1 -Latency stages the release kit"]
fn native_backup_stall() {
    if cfg!(debug_assertions) {
        panic!("use the release profile");
    }
    assert_eq!(std::env::var("KAFKA_TTS_FAKE_WORKER").unwrap(), "stalled:20");
    assert!(std::env::var_os("PATH").unwrap_or_default().is_empty());
    let (rig, _) = Rig::start();
    let timing = rig.rescue(LINES.lines().next().unwrap());
    let budget = Timings::default().first_audio;
    assert!(
        timing.headers - timing.sent >= budget,
        "the primary failed before its deadline"
    );
    let health = rig.supervisor.health();
    let counts = health.get("lines_by_voice").unwrap();
    assert_eq!(counts.get("qwen").unwrap().py_int(), Some(0));
    assert_eq!(counts.get("piper").unwrap().py_int(), Some(1));
    let mut row = timing.record(None);
    row["budget"] = json!(budget.as_nanos());
    std::fs::write(rig.root.join("stall.json"), row.to_string()).unwrap();
}
