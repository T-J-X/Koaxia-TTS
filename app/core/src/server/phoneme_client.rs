//! The backup voice's private connection to koaxia-phonemes (B3.3).
//! The helper speaks the line protocol of server/kafkatts/phonemize_stdio.py
//! with an extra array of NFD sentences. No part of it is linked here.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

const TIMEOUT: Duration = Duration::from_millis(500);
const MAX_REQUEST: usize = 64 * 1024;
const MAX_PHONEMES: usize = 1024 * 1024;
// The helper returns the phonemes twice, once joined and once split, plus JSON framing.
const MAX_REPLY: usize = 3 * MAX_PHONEMES;

/// One helper for the lifetime of the backup voice, replaced on a broken exchange.
pub struct PhonemeClient {
    command: Command,
    running: Option<Running>,
    next_id: u64,
}

impl PhonemeClient {
    /// Start only the executable chosen by the caller, never a name from PATH.
    pub fn start(helper: &Path) -> io::Result<Self> {
        let Some(folder) = helper.parent().filter(|_| helper.is_absolute()) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Expected an absolute helper path",
            ));
        };
        #[cfg(windows)]
        if !helper.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe")) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Expected a helper executable",
            ));
        }
        let mut command = Command::new(helper);
        command.current_dir(folder);
        Self::from_command(command)
    }

    fn from_command(mut command: Command) -> io::Result<Self> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .env_remove(super::frames::KEY_ENV)
            .env_remove(crate::launch::PYVENV_LAUNCHER)
            .env_remove("ESPEAK_DATA_PATH");
        let running = Running::start(&mut command)?;
        Ok(Self {
            command,
            running: Some(running),
            next_id: 1,
        })
    }

    /// Ask once. A late reply must never become the answer to a different line.
    pub fn sentences(&mut self, text: &str) -> io::Result<Vec<String>> {
        let id = self.next_id;
        let request = request(id, text)?;
        self.next_id = id
            .checked_add(1)
            .ok_or_else(|| io::Error::other("No phoneme request ids left"))?;

        // A helper that died between lines can be replaced before we send this one.
        if let Some(running) = &mut self.running
            && running.process.child.try_wait()?.is_some()
        {
            self.running = None;
        }
        if self.running.is_none() {
            self.running = Some(Running::start(&mut self.command)?);
        }
        let running = self.running.as_ref().ok_or_else(disconnected)?;
        match running.ask(id, request) {
            Ok(Answer::Spoken { sentences, .. }) => Ok(sentences),
            Ok(Answer::Refused { error, .. }) => Err(io::Error::other(error)),
            Err(error) => {
                self.running = None; // end and reap the old process first
                // Preserve this line's error. If starting the replacement fails,
                // the next call tries again and can report that failure directly.
                self.running = Running::start(&mut self.command).ok();
                Err(error)
            }
        }
    }
}

// Own the child from the instant it starts, including when taking its pipes
// or starting the I/O thread fails. Windows also ends it if we die without Drop.
struct Process {
    child: Child,
    #[cfg(windows)]
    job: crate::win::job::Job,
}

impl Process {
    fn start(command: &mut Command) -> io::Result<Self> {
        // Check again on a restart. A link at either entry would run a
        // program outside the kit even though the command is absolute.
        let helper = Path::new(command.get_program());
        let folder = helper
            .parent()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Missing helper folder"))?;
        if !folder.symlink_metadata()?.is_dir() || !helper.symlink_metadata()?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Expected an ordinary helper folder and executable",
            ));
        }
        #[cfg(windows)]
        {
            let job = crate::win::job::Job::kill_on_close()?;
            let child = job.spawn_required(command, crate::win::CREATE_NO_WINDOW)?;
            Ok(Self { child, job })
        }
        #[cfg(not(windows))]
        {
            Ok(Self {
                child: command.spawn()?,
            })
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        #[cfg(windows)]
        let _ = self.job.terminate();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Running {
    process: Process,
    requests: Sender<(u64, Vec<u8>)>,
    replies: Receiver<io::Result<Answer>>,
}

impl Running {
    fn start(command: &mut Command) -> io::Result<Self> {
        let mut process = Process::start(command)?;
        let mut input = process.child.stdin.take().ok_or_else(disconnected)?;
        let mut output = BufReader::new(process.child.stdout.take().ok_or_else(disconnected)?);
        #[cfg(test)]
        if command.get_envs().any(|(name, _)| name == tests::CHILD) {
            tests::skip_test_banner(&mut output)?;
        }

        // Either pipe can block, including write_all when the helper stops
        // reading. Only this thread uses the pipes. There is at most one
        // outstanding request and it can only be answered on this child's channel.
        let (requests, incoming) = mpsc::channel::<(u64, Vec<u8>)>();
        let (outgoing, replies) = mpsc::channel();
        std::thread::Builder::new()
            .name("phoneme-pipes".into())
            .spawn(move || {
                for (id, line) in incoming {
                    let answer = input
                        .write_all(&line)
                        .and_then(|()| input.flush())
                        .and_then(|()| read_answer(&mut output, id));
                    if outgoing.send(answer).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            process,
            requests,
            replies,
        })
    }

    fn ask(&self, id: u64, request: Vec<u8>) -> io::Result<Answer> {
        let start = Instant::now();
        self.requests.send((id, request)).map_err(|_| disconnected())?;
        match self.replies.recv_timeout(TIMEOUT.saturating_sub(start.elapsed())) {
            Ok(answer) if start.elapsed() <= TIMEOUT => answer,
            Ok(_) | Err(RecvTimeoutError::Timeout) => {
                Err(io::Error::new(io::ErrorKind::TimedOut, "The phoneme helper timed out"))
            }
            Err(RecvTimeoutError::Disconnected) => Err(disconnected()),
        }
    }
}

fn disconnected() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "The phoneme helper stopped")
}

fn request(id: u64, text: &str) -> io::Result<Vec<u8>> {
    #[derive(Serialize)]
    struct Request<'a> {
        id: u64,
        text: &'a str,
    }
    let too_long = || io::Error::new(io::ErrorKind::InvalidInput, "The phoneme request is too long");
    if text.len() > MAX_REQUEST {
        return Err(too_long());
    }
    let mut bytes = serde_json::to_vec(&Request { id, text })?;
    if bytes.len() > MAX_REQUEST {
        return Err(too_long());
    }
    bytes.push(b'\n');
    Ok(bytes)
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Answer {
    Spoken {
        id: u64,
        phonemes: String,
        sentences: Vec<String>,
    },
    Refused {
        id: u64,
        error: String,
    },
}

fn read_answer(output: &mut impl BufRead, expected: u64) -> io::Result<Answer> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "Invalid phoneme helper response");
    let mut line = Vec::new();
    if output.take(MAX_REPLY as u64 + 1).read_until(b'\n', &mut line)? == 0 {
        return Err(disconnected());
    }
    if line.last() != Some(&b'\n') {
        return Err(invalid());
    }
    let answer: Answer = serde_json::from_slice(&line).map_err(|_| invalid())?;
    let valid = match &answer {
        Answer::Spoken {
            id,
            phonemes,
            sentences,
        } => {
            *id == expected
                && phonemes.len() <= MAX_PHONEMES
                && !phonemes.contains('\0')
                && sentences.len() <= MAX_REQUEST + 1
                && sentences.iter().flat_map(|s| s.bytes()).eq(phonemes.bytes())
        }
        Answer::Refused { id, error } => {
            *id == expected && !error.trim().is_empty() && error.len() <= 512 && !error.chars().any(char::is_control)
        }
    };
    if !valid {
        return Err(invalid());
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::thread;

    const READY: &str = "ready for the phoneme test";
    pub(super) const CHILD: &str = "KAFKA_TTS_TEST_PHONEME_CHILD";

    fn stub_command(name: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.env(CHILD, "yes");
        command.args(["--exact", "--ignored", "--nocapture", "--test-threads=1", name]);
        command
    }

    fn client() -> PhonemeClient {
        PhonemeClient::from_command(stub_command("server::phoneme_client::tests::helper")).unwrap()
    }

    // The child runs one test in this binary. Consume the test harness's
    // greeting only for such a child, before putting any request on its pipe.
    pub(super) fn skip_test_banner(reader: &mut impl BufRead) -> io::Result<()> {
        for line in reader.take(4096).lines() {
            if line? == READY {
                return Ok(());
            }
        }
        Err(disconnected())
    }

    #[test]
    #[ignore = "run as a child by the phoneme client tests"]
    fn helper() {
        if std::env::var_os(CHILD).is_none() {
            return;
        }
        let mut out = io::stdout().lock();
        writeln!(out, "\n{READY}").unwrap();
        out.flush().unwrap();
        for line in io::stdin().lock().lines() {
            let request: Value = serde_json::from_str(&line.unwrap()).unwrap();
            let id = request["id"].as_u64().unwrap();
            let text = request["text"].as_str().unwrap();
            let reply = match text {
                "exit" => std::process::exit(2),
                "partial" => {
                    out.write_all(b"{\"id\":").unwrap();
                    out.flush().unwrap();
                    thread::sleep(Duration::from_secs(30));
                    std::process::exit(3);
                }
                "bad id" => json!({"id":id+1,"phonemes":"x","sentences":["x"]}),
                "refuse" => json!({"id":id,"error":"No voice"}),
                "bad JSON" => {
                    writeln!(out, "unexpected output").unwrap();
                    out.flush().unwrap();
                    continue;
                }
                "too big" => {
                    out.write_all(&vec![b'x'; MAX_REPLY + 1]).unwrap();
                    out.flush().unwrap();
                    continue;
                }
                _ => json!({"id":id,"phonemes":format!("{text}hɛ̃"),"sentences":[text,"hɛ̃"]}),
            };
            writeln!(out, "{reply}").unwrap();
            out.flush().unwrap();
            if text == "stop reading" {
                thread::sleep(Duration::from_secs(30));
                std::process::exit(3);
            }
        }
        std::process::exit(0);
    }

    fn pid(client: &PhonemeClient) -> u32 {
        client.running.as_ref().unwrap().process.child.id()
    }

    fn check_gone(id: u32) {
        #[cfg(target_os = "linux")]
        assert!(!Path::new(&format!("/proc/{id}")).exists(), "helper not reaped");
        #[cfg(windows)]
        {
            let until = Instant::now() + Duration::from_secs(5);
            while crate::win::process::list().iter().any(|p| p.pid == id) {
                assert!(Instant::now() < until, "helper survived its job");
                thread::sleep(Duration::from_millis(20));
            }
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        let _ = id;
    }

    #[test]
    fn only_an_explicit_absolute_program() {
        let result = PhonemeClient::start(Path::new("koaxia-phonemes.exe"));
        assert!(matches!(result, Err(e) if e.kind() == io::ErrorKind::InvalidInput));
        assert!(PhonemeClient::start(&std::env::current_exe().unwrap().join("absent.exe")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_cannot_redirect_the_helper_even_on_restart() {
        use std::fs;
        use std::os::unix::fs::symlink;

        let root = std::env::temp_dir().join(format!("koaxia-helper-links-{}", std::process::id()));
        let folder = root.join("phonemes");
        let exe = folder.join("koaxia-phonemes");
        let other = root.join("other");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&folder).unwrap();
        fs::create_dir(&other).unwrap();
        let file = other.join("koaxia-phonemes");
        fs::write(&file, []).unwrap();
        symlink(&file, &exe).unwrap();
        let result = PhonemeClient::start(&exe);
        assert!(matches!(result, Err(e) if e.kind() == io::ErrorKind::InvalidInput));
        fs::remove_file(&exe).unwrap();
        fs::remove_dir(&folder).unwrap();
        symlink(&other, &folder).unwrap();

        let mut client = client();
        let child = &mut client.running.as_mut().unwrap().process.child;
        child.kill().unwrap();
        child.wait().unwrap();
        client.command = Command::new(&exe);
        let error = client.sentences("next").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(client.running.is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn one_helper_preserves_sentences_and_rejects_bad_input_locally() {
        let mut client = client();
        let id = pid(&client);
        let text = "a\nline, \"é\".";
        assert_eq!(client.sentences(text).unwrap(), [text, "hɛ̃"]);
        for bad in ["x".repeat(MAX_REQUEST + 1), "\n".repeat(MAX_REQUEST / 2)] {
            assert_eq!(client.sentences(&bad).unwrap_err().kind(), io::ErrorKind::InvalidInput);
        }
        assert_eq!(client.sentences("refuse").unwrap_err().to_string(), "No voice");
        assert_eq!(client.sentences("").unwrap(), ["", "hɛ̃"]);
        assert_eq!(pid(&client), id);
        drop(client);
        check_gone(id);
    }

    #[test]
    fn a_dead_or_desynchronized_helper_is_reaped_and_the_next_line_works() {
        let mut client = client();
        for bad in ["exit", "bad id", "bad JSON", "too big"] {
            let id = pid(&client);
            assert!(client.sentences(bad).is_err());
            check_gone(id);
            assert_eq!(client.sentences("next").unwrap(), ["next", "hɛ̃"]);
            assert_ne!(pid(&client), id);
        }
        let child = &mut client.running.as_mut().unwrap().process.child;
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(client.sentences("idle death").unwrap(), ["idle death", "hɛ̃"]);
    }

    #[test]
    fn a_partial_reply_and_a_stalled_writer_share_one_deadline() {
        let mut client = client();
        assert_eq!(TIMEOUT, Duration::from_millis(500));
        for request in ["partial".to_string(), "x".repeat(MAX_REQUEST - 100)] {
            if request != "partial" {
                client.sentences("stop reading").unwrap();
            }
            let id = pid(&client);
            let start = Instant::now();
            assert_eq!(client.sentences(&request).unwrap_err().kind(), io::ErrorKind::TimedOut);
            assert!((Duration::from_millis(450)..Duration::from_secs(5)).contains(&start.elapsed()));
            check_gone(id);
            assert_eq!(client.sentences("next").unwrap(), ["next", "hɛ̃"]);
        }
    }

    #[test]
    fn only_complete_matching_answers_are_used() {
        let good = r#"{"id":2,"phonemes":"abc","sentences":["ab","c"]}"#;
        assert!(read_answer(&mut good.as_bytes(), 2).is_err(), "unterminated");
        let bad = [
            good,
            r#"{"id":1,"phonemes":"ab","sentences":["a"]}"#,
            r#"{"id":1,"phonemes":"ab","sentences":["b","a"]}"#,
            r#"{"id":1,"phonemes":"ab","sentences":["ab"],"error":"no"}"#,
            r#"{"id":1,"phonemes":"ab"}"#,
            r#"{"id":1,"sentences":["a"]}"#,
            r#"{"id":1,"id":1,"error":"twice"}"#,
            r#"{"id":1,"error":""}"#,
            r#"{"id":1,"error":"bad\nlog"}"#,
            r#"{"id":1,"error":"\u001b[2J"}"#,
            r#"{"id":1,"phonemes":"a\u0000","sentences":["a\u0000"]}"#,
        ];
        for line in bad {
            assert!(read_answer(&mut format!("{line}\n").as_bytes(), 1).is_err(), "{line}");
        }
        assert!(read_answer(&mut b"\xff\n".as_slice(), 1).is_err());
        assert!(read_answer(&mut b"".as_slice(), 1).is_err());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "run by a_backup_voice_that_dies_abruptly_leaves_no_helper"]
    fn leave_without_drop() {
        if std::env::var_os(CHILD).is_none() {
            return;
        }
        let mut client = client();
        client.sentences("stop reading").unwrap();
        println!("\nhelper pid {}", pid(&client));
        io::stdout().flush().unwrap();
        std::process::exit(0);
    }

    #[cfg(windows)]
    #[test]
    fn a_backup_voice_that_dies_abruptly_leaves_no_helper() {
        use std::os::windows::process::CommandExt;
        let mut worker = stub_command("server::phoneme_client::tests::leave_without_drop")
            .creation_flags(crate::win::CREATE_NO_WINDOW)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        // Wait for the worker itself. Waiting for EOF on an inherited pipe
        // could give an orphan time to exit by itself, masking a job failure.
        let mut lines = BufReader::new(worker.stdout.take().unwrap()).lines();
        let pid = lines.find_map(|s| s.ok()?.strip_prefix("helper pid ")?.parse().ok());
        assert!(worker.wait().unwrap().success());
        check_gone(pid.expect("the worker reported the helper id"));
    }
}
