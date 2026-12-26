// SPDX-License-Identifier: GPL-3.0-or-later
//! Drive the actual helper through pipes, with only the English data beside it.

use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(5);
const PROGRAM: &str = env!("CARGO_BIN_EXE_koaxia-phonemes");
const DATA: &str = env!("ENGLISH_DATA");

struct Install(PathBuf);

impl Install {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let name = format!(
            "Koaxia 音 {}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let dir = std::env::temp_dir().join(name);
        fs::create_dir(&dir).unwrap();
        let install = Self(dir);
        fs::copy(PROGRAM, install.program()).unwrap();
        let data = install.data();
        fs::create_dir(&data).unwrap();
        for entry in fs::read_dir(DATA).unwrap() {
            let entry = entry.unwrap();
            fs::copy(entry.path(), data.join(entry.file_name())).unwrap();
        }
        install
    }

    fn program(&self) -> PathBuf {
        self.0.join(Path::new(PROGRAM).file_name().unwrap())
    }

    fn data(&self) -> PathBuf {
        self.0.join("espeak-ng-data")
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(self.program());
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        cmd
    }

    fn start(&self) -> Helper {
        Helper::spawn(&mut self.command())
    }
}

impl Drop for Install {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

struct Helper {
    child: Child,
    lines: Receiver<Vec<u8>>,
}

impl Helper {
    fn spawn(command: &mut Command) -> Self {
        let mut child = command.spawn().unwrap();
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        let (send, lines) = mpsc::channel();
        thread::spawn(move || {
            loop {
                let mut line = Vec::new();
                if reader.read_until(b'\n', &mut line).unwrap() == 0 || send.send(line).is_err() {
                    break;
                }
            }
        });
        Self { child, lines }
    }

    fn send(&mut self, request: &[u8]) {
        self.child.stdin.as_mut().unwrap().write_all(request).unwrap();
    }

    fn reply(&self) -> Value {
        let line = self.lines.recv_timeout(TIMEOUT).expect("no reply");
        assert_eq!(line.last(), Some(&b'\n'), "missing newline on stdout");
        assert!(!line.contains(&b'\r'), "unexpected carriage return on stdout");
        serde_json::from_slice(&line).expect("stdout must contain JSON answers only")
    }

    fn ask(&mut self, request: &[u8]) -> Value {
        self.send(request);
        self.send(b"\n");
        self.reply()
    }

    fn close(mut self) {
        drop(self.child.stdin.take());
        assert!(wait(&mut self.child).success());
        assert_eq!(self.lines.recv_timeout(TIMEOUT), Err(RecvTimeoutError::Disconnected));
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn wait(child: &mut Child) -> ExitStatus {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("helper stayed alive");
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn refusal(reply: &Value, id: Value) {
    assert_eq!(reply.get("id"), Some(&id));
    assert!(reply["error"].as_str().is_some_and(|s| !s.is_empty()), "{reply}");
    assert_eq!(reply.as_object().unwrap().len(), 2);
}

#[test]
fn every_piper_1_9_0_pair_in_one_process() {
    let install = Install::new();
    let mut helper = install.start();
    let pairs = include_str!("data/pairs.jsonl");
    assert!(pairs.lines().count() >= 1295);
    // Only the test oracle varies. The Windows wheel is checked independently
    // in CI. Each platform gets exactly one answer per input, never a choice.
    let mut variants: Vec<Value> = if cfg!(all(windows, target_env = "msvc")) {
        include_str!("data/piper-windows.jsonl")
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    } else {
        Vec::new()
    };
    for (i, row) in pairs.lines().enumerate() {
        let mut row: Value = serde_json::from_str(row).unwrap();
        let id = i + 1;
        if let Some(index) = variants.iter().position(|v| v["text"] == row["text"]) {
            let variant = variants.swap_remove(index);
            assert_eq!(variant["kind"], row["kind"]);
            assert_ne!(variant["phonemes"], row["phonemes"]);
            row = variant;
        }
        let request = json!({"id": id, "text": row["text"]});
        let reply = helper.ask(&serde_json::to_vec(&request).unwrap());
        if row.get("error").is_some() {
            refusal(&reply, json!(id));
        } else {
            let expected = json!({"id": id, "phonemes": row["phonemes"], "sentences": row["sentences"]});
            assert_eq!(reply, expected, "pairs.jsonl:{id} ({})", row["kind"]);
        }
    }
    assert!(variants.is_empty(), "Windows fixture has an unknown or repeated line");
    helper.close();
}

#[test]
fn malformed_lines_get_one_error_each_then_the_next_line_still_works() {
    let install = Install::new();
    let mut helper = install.start();
    helper.send(b"\r\n\n \t\n");
    for line in [
        b"not json".as_slice(),
        b"\xff",
        b"null",
        b"[]",
        b"{}",
        br#"{"id":-1,"text":"hi"}"#,
    ] {
        refusal(&helper.ask(line), Value::Null);
    }
    for line in [r#"{"id":7}"#, r#"{"id":7,"text":23}"#, r#"{"id":7,"text":"a\u0000b"}"#] {
        refusal(&helper.ask(line.as_bytes()), json!(7));
    }
    let mut limit = br#"{"id":18446744073709551615,"text":"hi"}"#.to_vec();
    limit.resize(64 * 1024, b' ');
    let reply = helper.ask(&limit);
    assert_eq!(reply, json!({"id":u64::MAX, "phonemes":"hˈaɪ", "sentences":["hˈaɪ"]}));
    limit.push(b' ');
    refusal(&helper.ask(&limit), Value::Null);
    let mut long = vec![b'x'; 128 * 1024];
    long.extend_from_slice(br#"{"id":8,"text":"hi"}"#);
    refusal(&helper.ask(&long), Value::Null);
    let reply = helper.ask(b"{\"id\":9,\"text\":\"hi\"}\r");
    assert_eq!(reply, json!({"id":9, "phonemes":"hˈaɪ", "sentences":["hˈaɪ"]}));
    helper.close();
}

#[test]
fn eof_even_without_a_final_newline() {
    let install = Install::new();
    install.start().close();
    let mut helper = install.start();
    helper.send(br#"{"id":1,"text":"hi"}"#);
    drop(helper.child.stdin.take());
    assert_eq!(helper.reply(), json!({"id":1, "phonemes":"hˈaɪ", "sentences":["hˈaɪ"]}));
    helper.close();
}

#[test]
fn a_broken_reply_pipe_ends_the_process() {
    let install = Install::new();
    let mut child = install.command().spawn().unwrap();
    drop(child.stdout.take());
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"{\"id\":1,\"text\":\"hi\"}\n")
        .unwrap();
    assert!(!wait(&mut child).success());
}

#[test]
fn damaged_or_missing_data_never_falls_back_to_another_copy() {
    let install = Install::new();
    let good = std::env::current_dir().unwrap().join(DATA);
    let mut cmd = install.command();
    cmd.current_dir(good.parent().unwrap()).env("ESPEAK_DATA_PATH", &good);
    let mut check = || {
        let mut helper = Helper::spawn(&mut cmd);
        for id in [2, 3] {
            let request = json!({"id":id, "text":"hi"});
            refusal(&helper.ask(&serde_json::to_vec(&request).unwrap()), json!(id));
        }
        helper.close();
    };
    let unexpected = install.data().join("config");
    fs::write(&unexpected, b"").unwrap();
    check();
    fs::remove_file(&unexpected).unwrap();
    let file = install.data().join("te_dict");
    let mut bytes = fs::read(&file).unwrap();
    bytes[0] ^= 1;
    fs::write(&file, bytes).unwrap();
    check();
    fs::remove_file(&file).unwrap();
    check();
}
