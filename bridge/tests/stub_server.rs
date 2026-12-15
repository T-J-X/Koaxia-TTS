//! The client against the real Python server in --stub mode (a test tone, no model): the
//! protocol as both sides implement it. Skipped when no Python is found.

use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use kafka_sapi::client::{self, AudioSink, Outcome, ServerConfig};

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn python() -> Option<String> {
    let candidates = std::env::var("KAFKA_TTS_PYTHON")
        .ok()
        .into_iter()
        .chain(["python3".into(), "python".into()]);
    candidates.into_iter().find(|exe| {
        Command::new(exe)
            .arg("-c")
            .arg("import numpy")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

/// The stub server on a free port: None when there is no Python to run it (then the test is
/// skipped, unless KAFKA_TTS_REQUIRE_STUB is set, as in CI). A Python that cannot start it is a
/// failure, with the server's log.
fn start() -> Option<(Server, ServerConfig)> {
    let Some(python) = python() else {
        assert!(
            std::env::var_os("KAFKA_TTS_REQUIRE_STUB").is_none(),
            "KAFKA_TTS_REQUIRE_STUB is set but no Python with numpy was found"
        );
        return None;
    };
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("server");
    let log = std::env::temp_dir().join(format!("kafka_stub_{port}.log"));
    let child = Command::new(&python)
        .arg(root.join("kafka_server.py"))
        .args(["--stub", "--stub-speed", "20", "--port", &port.to_string(), "--log"])
        .arg(&log)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("starting the stub server");
    let mut server = Server(child);
    let cfg = ServerConfig {
        port,
        ..ServerConfig::default()
    };
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if client::reachable(&cfg) {
            return Some((server, cfg));
        }
        if let Ok(Some(status)) = server.0.try_wait() {
            let mut stderr = String::new();
            if let Some(mut pipe) = server.0.stderr.take() {
                let _ = std::io::Read::read_to_string(&mut pipe, &mut stderr);
            }
            panic!(
                "the stub server exited ({status}) with {python}:\n{stderr}\n{}",
                std::fs::read_to_string(&log).unwrap_or_default()
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!(
        "the stub server did not answer in 20 s; log:\n{}",
        std::fs::read_to_string(&log).unwrap_or_default()
    );
}

struct Collect(Vec<i16>, Option<usize>);

impl AudioSink for Collect {
    fn aborted(&mut self) -> bool {
        self.1.is_some_and(|n| self.0.len() >= n)
    }
    fn write(&mut self, samples: &[i16]) -> bool {
        self.0.extend_from_slice(samples);
        true
    }
}

#[test]
fn speaks_through_the_stub_server() {
    let Some((_server, cfg)) = start() else {
        eprintln!("skipped: no Python with numpy (set KAFKA_TTS_PYTHON)");
        return;
    };
    // The stub loads at once, but give it a moment to report ready.
    let mut outcome = Outcome::Aborted;
    let text = "Hi Yourname, this is the stub voice speaking.";
    for _ in 0..20 {
        let mut sink = Collect(Vec::new(), None);
        outcome = client::speak(&cfg, text, 0, &mut sink);
        if let Outcome::Completed { samples, first_audio } = outcome {
            let expected = 24000.0 * "Hi Yourname, this is the stub voice speaking.".len() as f64 / 14.0;
            assert!(
                (samples as f64 - expected).abs() < expected * 0.2,
                "{samples} samples, expected ~{expected}"
            );
            assert!(first_audio < Duration::from_secs(2));
            assert!(sink.0.iter().any(|&s| s.abs() > 1000), "it is silent");
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(matches!(outcome, Outcome::Completed { .. }), "{outcome:?}");

    // Faster rate: shorter audio.
    let mut fast = Collect(Vec::new(), None);
    let Outcome::Completed {
        samples: fast_samples, ..
    } = client::speak(&cfg, text, 10, &mut fast)
    else {
        panic!()
    };
    let mut normal = Collect(Vec::new(), None);
    let Outcome::Completed {
        samples: normal_samples,
        ..
    } = client::speak(&cfg, text, 0, &mut normal)
    else {
        panic!()
    };
    assert!((fast_samples as f64 / normal_samples as f64 - 0.4).abs() < 0.03);

    // Stopping a line part way, then the next line still works.
    let mut stopped = Collect(Vec::new(), Some(5000));
    assert_eq!(client::speak(&cfg, text, 0, &mut stopped), Outcome::Aborted);
    let mut again = Collect(Vec::new(), None);
    assert!(matches!(
        client::speak(&cfg, "And again.", 0, &mut again),
        Outcome::Completed { .. }
    ));

    // Nothing sayable: an empty, complete line.
    let mut empty = Collect(Vec::new(), None);
    assert!(matches!(
        client::speak(&cfg, ":) !!!", 0, &mut empty),
        Outcome::Completed { samples: 0, .. }
    ));
}
