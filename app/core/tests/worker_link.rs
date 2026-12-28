//! A real supervisor with a keyed child, including the peer check on Windows. The client side uses plain
//! loopback so Linux can exercise the same worker link without the bridge's named pipe.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use kafka_app_core::launch::VOICE_WORKER_ARG;
use kafka_app_core::server::{
    cli::Programs,
    frames::FrameEnd,
    http,
    log::Log,
    piper::{Piper, Program},
    proc::Spawner,
    supervisor::Supervisor,
    textnorm::LexiconFile,
    timings::Timings,
    worker::{Worker, fresh_key},
};

fn ready(worker: &Worker) {
    let began = Instant::now();
    while !worker.ready() {
        assert!(began.elapsed() < Duration::from_secs(30), "{:?}", worker.health());
        worker.tick();
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn exchange(server: &Arc<Supervisor>, text: &str) -> Vec<u8> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    client.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let (stream, _) = listener.accept().unwrap();
    let server = server.clone();
    let handler = std::thread::spawn(move || http::serve_conn(Box::new(stream), &|conn| server.handle(conn)));
    let body = serde_json::json!({"text": text}).to_string();
    write!(
        client,
        "POST /speak HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut reply = Vec::new();
    client.read_to_end(&mut reply).unwrap();
    handler.join().unwrap().unwrap();
    reply
}

fn speak(server: &Arc<Supervisor>, text: &str) -> Vec<u8> {
    let mut reply = exchange(server, text);
    assert!(reply.starts_with(b"HTTP/1.1 200 OK\r\n"));
    let at = reply.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&reply[..at]);
    assert!(head.contains("X-Kafka-Voice: qwen") && head.contains("Connection: close"));
    let pcm = reply.split_off(at + 4);
    let mut end = FrameEnd::default();
    assert_eq!(end.feed(&pcm), pcm.len());
    assert!(end.done && pcm.len() > 4);
    // A cache hit can frame the same samples in larger pieces than live synthesis.
    let mut audio = Vec::new();
    let mut frames = pcm.as_slice();
    while !frames.is_empty() {
        let length = u32::from_le_bytes(frames[..4].try_into().unwrap()) as usize;
        assert!(length <= 24_000 && length.is_multiple_of(2));
        audio.extend_from_slice(&frames[4..4 + length]);
        frames = &frames[4 + length..];
    }
    audio
}

fn server(speed: &str, t: Timings) -> (Arc<Supervisor>, std::path::PathBuf) {
    let exe = env!("CARGO_BIN_EXE_kafka_supervisor");
    let dir = std::env::temp_dir().join(format!("kafka-link-{}", fresh_key().unwrap()));
    std::fs::create_dir(&dir).unwrap();
    let args = vec![
        exe.into(),
        VOICE_WORKER_ARG.into(),
        "--stub-speed".into(),
        speed.into(),
        "--log".into(),
        dir.join("qwen.log").display().to_string(),
    ];
    let log = Arc::new(Log::none());
    let spawner = Arc::new(Spawner::new().0);
    let worker = Worker::new(
        args,
        Some(dir.clone()),
        None,
        None,
        t.clone(),
        log.clone(),
        spawner.clone(),
    );
    let worker = Arc::new(worker.with_key(Some(fresh_key().unwrap())));
    let programs = Programs::Native(exe.into());
    let piper = Piper::new(
        None,
        Program::Native(exe.into()),
        dir.clone(),
        None,
        log.clone(),
        spawner,
        &t,
    );
    let server = Arc::new(Supervisor::new(
        worker.clone(),
        programs,
        Arc::new(piper),
        LexiconFile::new(None, Box::new(|_| {})),
        None,
        None,
        "",
        1234,
        None,
        log,
        t,
    ));

    ready(&worker);
    (server, dir)
}

#[test]
fn a_first_sample_after_the_deadline_does_not_commit_the_main_voice() {
    // The stub gives its first 40 ms of sound after 200 ms, inside a single look but too late.
    // With no backup installed the supervisor must return 503, never a partial 200.
    let (server, dir) = server("0.2", Timings::default().with("first_audio=0.05,look=1"));
    let answer = exchange(&server, "a");
    let health = server.health();
    server.worker.stop();
    std::fs::remove_dir_all(dir).unwrap();
    assert!(answer.starts_with(b"HTTP/1.1 503 "));
    assert_eq!(
        health.get("lines_by_voice").unwrap().get("qwen").unwrap().py_int(),
        Some(0)
    );
}

#[test]
fn another_sample_after_the_stall_deadline_cannot_complete_a_started_line() {
    // Each token takes 200 ms. The first may take that long, the next may not.
    let (server, dir) = server("0.2", Timings::default().with("stall=0.05,look=1"));
    let answer = exchange(&server, "a");
    let health = server.health();
    server.worker.stop();
    std::fs::remove_dir_all(dir).unwrap();
    assert!(answer.starts_with(b"HTTP/1.1 200 OK\r\n"));
    let at = answer.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let body = &answer[at + 4..];
    let mut end = FrameEnd::default();
    assert_eq!(end.feed(body), body.len());
    assert!(body.len() >= 6 && !end.done, "no made-up end after partial sound");
    assert_eq!(
        health.get("lines_by_voice").unwrap().get("qwen").unwrap().py_int(),
        Some(0)
    );
}

#[test]
fn a_kept_worker_connection_does_not_follow_a_swap_or_a_rest() {
    let (server, dir) = server("50", Timings::default());
    let worker = &server.worker;
    let first = speak(&server, "A short line.");
    let other = speak(&server, "This one is longer.");
    assert_ne!(first, other);
    assert_eq!(speak(&server, "A short line."), first);
    worker.tick();
    assert_eq!(worker.health().get("lines").unwrap().py_int(), Some(3));
    assert_eq!(worker.health().get("cache_hits").unwrap().py_int(), Some(1));

    worker.replace_argv(worker.argv(), true);
    ready(worker);
    assert_eq!(speak(&server, "This one is longer."), other);
    assert!(worker.park("test", None).is_some());
    assert!(worker.unpark("test"));
    ready(worker);
    assert_eq!(speak(&server, "A short line."), first);
    assert_eq!(worker.starts(), 3);
    worker.stop();
    std::fs::remove_dir_all(dir).unwrap();
}
