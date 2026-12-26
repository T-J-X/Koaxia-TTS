//! The installed supervisor and its humming voice worker, on an otherwise
//! empty PATH. The stand-in exe has no backup voice or real model.
#![cfg(all(debug_assertions, feature = "test-hooks"))]

use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use kafka_app_core::install::names::APP_EXE;
use kafka_app_core::launch::TEST_ARGS_ENV;
use kafka_app_core::paths;
use kafka_app_core::server::{cli::SOVITS, frames::FrameEnd, proc, settings};
use kafka_app_core::server_api::{Client, Method, build_request};

struct Kit {
    root: PathBuf,
    server: Option<Child>,
}

impl Drop for Kit {
    fn drop(&mut self) {
        if let Some(child) = &mut self.server {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn the_installed_server_answers_and_streams_a_line_with_a_venv_left_over() {
    let root = std::env::temp_dir().join(format!("Koaxia native 音 {}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let mut kit = Kit { root, server: None };
    let exe = kit.root.join(APP_EXE);
    fs::copy(env!("CARGO_BIN_EXE_kafka_supervisor"), &exe).unwrap();
    let public = kit.root.join("voices").join(SOVITS);
    let old = kit.root.join("venv").join("Scripts");
    fs::create_dir_all(&public).unwrap();
    for file in ["sovits-onnx.json", "voice.json"] {
        fs::write(public.join(file), "{}").unwrap();
    }
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join("pythonw.exe"), b"left over").unwrap();
    let state = kit.root.join(paths::DATA_DIR_NAME);
    settings::save(&state, "deterministic", 614, Some(3.0));
    fs::write(state.join("active-model.json"), r#"{"model_id":"qwen-1.7b"}"#).unwrap();

    let port = proc::free_port().unwrap();
    // This stand-in receives the arguments after --server. Give none and
    // let the installed command provide the port. Start outside the install.
    let child = Command::new(&exe)
        .current_dir(&state)
        .env("PATH", "")
        .env("LOCALAPPDATA", &kit.root)
        .env("USERPROFILE", &kit.root)
        .env("HOME", &kit.root)
        .env("KAFKA_TTS_TEST_INSTALL", &kit.root)
        .env(TEST_ARGS_ENV, format!("--port {port}"))
        .env("KAFKA_TTS_TEST_TRANSPORT", "http")
        .env("KAFKA_TTS_TEST_TIMINGS", "poll=0.05,parent_look=0.05")
        .env_remove("KAFKA_TTS_TEST_VOICE")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let server = kit.server.insert(child);
    let client = Client::new(port);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        assert_eq!(server.try_wait().unwrap(), None, "supervisor exited");
        if let Some(health) = client.health() {
            assert_eq!(health["supervisor"]["pid"], server.id());
            assert_eq!(health["model_id"], SOVITS);
            if health["state"] == "ready" {
                assert_eq!(health["consistency"], "deterministic");
                assert_eq!(health["seed"], 614);
                break;
            }
        }
        assert!(Instant::now() < deadline, "worker never became ready");
        thread::sleep(Duration::from_millis(50));
    }

    // The bridge reads length-prefixed PCM up to the final zero-length frame.
    let timeout = Duration::from_secs(10);
    let mut stream = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), timeout).unwrap();
    stream.set_read_timeout(Some(timeout)).unwrap();
    stream.set_write_timeout(Some(timeout)).unwrap();
    let request = build_request(Method::Post, "/speak", Some(br#"{"text":"Ready to go."}"#));
    stream.write_all(&request).unwrap();
    let mut response = Vec::new();
    stream.take(4 * 1024 * 1024).read_to_end(&mut response).unwrap();
    let split = response.windows(4).position(|s| s == b"\r\n\r\n").unwrap();
    let headers = std::str::from_utf8(&response[..split]).unwrap();
    assert!(headers.starts_with("HTTP/1.1 200"), "{headers}");
    assert!(headers.contains("application/x-kafka-pcm"));
    assert!(headers.contains("X-Sample-Rate: 24000"));
    let pcm = &response[split + 4..];
    let mut end = FrameEnd::default();
    assert_eq!(end.feed(pcm), pcm.len());
    assert!(end.done && pcm.len() > 8);
    let first = u32::from_le_bytes(pcm[..4].try_into().unwrap()) as usize;
    assert!(first.is_multiple_of(2) && pcm[4..4 + first].iter().any(|b| *b != 0));

    paths::set_quit_flag(&state, "test").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = server.try_wait().unwrap() {
            assert!(status.success());
            assert_eq!(fs::read(old.join("pythonw.exe")).unwrap(), b"left over");
            break;
        }
        assert!(Instant::now() < deadline, "supervisor ignored Quit");
        thread::sleep(Duration::from_millis(50));
    }
}
