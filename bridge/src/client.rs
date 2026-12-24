//! The bridge's side of the server protocol (server/kafkatts/httpd.py): one HTTP request per
//! run of text, audio streamed back as length-prefixed 16-bit PCM frames, written to SAPI as it
//! arrives. Over TCP (plain std networking, so it builds and is tested anywhere), a connection per
//! run; or (R2, Windows) over the TTS server's named pipe, kept open between runs (`pipe.rs`).

use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How the bridge reaches the server: the `Transport` setting under `HKCU`, then `HKLM`
/// `SOFTWARE\KafkaTTS`; the pipe unless it says `http` or `ServerEngine` says `python` (the app reads
/// them the same way).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    /// HTTP on the port, as before R2 and always with the Python server; no pipe is looked for.
    Http,
    /// The TTS server's pipe, the default; without one, the port if the server there runs as this
    /// user, else the fallback voice. Never a server of another account.
    Pipe,
}

/// What the two switches are when they are not set, or say something else: `Transport`, and whether
/// `ServerEngine` is `rust`. The Rust server and its pipe since task B2.12. The app (`app/core/src/launch.rs`) and the server's launcher
/// (`server/kafka_server.py`) have these defaults too, and must change with them:
/// `server/tests/switch_vectors.txt`, which all three test against, holds them equal.
pub const DEFAULT_TRANSPORT: Transport = Transport::Pipe;
pub const DEFAULT_ENGINE_IS_RUST: bool = true;

/// A switch as the registry has it: the player's value (`HKCU`) and the machine's (`HKLM`).
pub type Switch<'a> = (Option<&'a str>, Option<&'a str>);

/// The value that counts: the player's unless it is empty, else the machine's.
fn chosen<'a>((user, machine): Switch<'a>) -> &'a str {
    user.map(str::trim)
        .filter(|v| !v.is_empty())
        .or(machine.map(str::trim))
        .unwrap_or("")
}

/// Whether `ServerEngine` chooses the Rust server, as `launch::engine` in the app.
pub fn engine_is_rust(engine: Switch) -> bool {
    match chosen(engine) {
        v if v.eq_ignore_ascii_case("rust") => true,
        v if v.eq_ignore_ascii_case("python") => false,
        _ => DEFAULT_ENGINE_IS_RUST,
    }
}

/// The transport the two switches choose, as `launch::transport` in the app: any case, spaces around
/// allowed; the pipe only with the Rust server, the one that serves it.
pub fn transport_for(transport: Switch, engine: Switch) -> Transport {
    match chosen(transport) {
        _ if !engine_is_rust(engine) => Transport::Http,
        v if v.eq_ignore_ascii_case("pipe") => Transport::Pipe,
        v if v.eq_ignore_ascii_case("http") => Transport::Http,
        _ => DEFAULT_TRANSPORT,
    }
}

/// The TTS server's named pipe, up to the user's SID: each account on the PC has its own
/// (`owner::my_pipe_name`).
pub const PIPE_PREFIX: &str = r"\\.\pipe\KafkaTTS-";

/// Where the server is and how long to wait for it.
#[derive(Clone, Debug)]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
    pub transport: Transport,
    /// The pipe's name (`owner::my_pipe_name`; another in the tests).
    pub pipe: String,
    /// Connecting to 127.0.0.1 is refused at once when nothing listens; this only bounds odd cases.
    pub connect_timeout: Duration,
    /// No audio by then: the line goes to the fallback voice instead.
    pub first_audio_timeout: Duration,
    /// Audio started, then nothing for this long: the line is given up.
    pub stall_timeout: Duration,
    /// How often a wait checks whether SAPI wants the line stopped.
    pub poll: Duration,
}

impl Default for ServerConfig {
    fn default() -> Self {
        ServerConfig {
            host: "127.0.0.1".into(),
            port: DEFAULT_PORT,
            transport: DEFAULT_TRANSPORT,
            #[cfg(windows)]
            pipe: crate::owner::my_pipe_name().into(),
            #[cfg(not(windows))]
            pipe: PIPE_PREFIX.into(),
            connect_timeout: Duration::from_millis(500),
            first_audio_timeout: Duration::from_millis(6000),
            stall_timeout: Duration::from_millis(10000),
            poll: Duration::from_millis(50),
        }
    }
}

pub const DEFAULT_PORT: u16 = 41729;
pub const SAMPLE_RATE: u32 = 24000;

/// Where the audio goes: SAPI's site in the DLL, a Vec in the tests.
pub trait AudioSink {
    /// True when the line should stop (SAPI's SPVES_ABORT).
    fn aborted(&mut self) -> bool;
    /// Writes samples; false when the output takes no more.
    fn write(&mut self, samples: &[i16]) -> bool;
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// The whole run was spoken.
    Completed { samples: usize, first_audio: Duration },
    /// SAPI stopped the line (skip, or the program stopped speaking).
    Aborted,
    /// Nothing was played: the server is not running, still loading, or too slow. The caller
    /// speaks the run with the fallback voice.
    Unavailable(String),
    /// Some audio was played, then the line broke off.
    Failed(String),
}

/// JSON string escaping for the request body (the only JSON the bridge writes).
pub fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn speak_request(cfg: &ServerConfig, text: &str, rate: i32) -> Vec<u8> {
    request_with(cfg, text, rate, "close")
}

/// The request with its `Connection` header: `close` on TCP, `keep-alive` on the pipe.
pub(crate) fn request_with(cfg: &ServerConfig, text: &str, rate: i32, connection: &str) -> Vec<u8> {
    let body = format!("{{\"text\":{},\"rate\":{}}}", json_string(text), rate.clamp(-10, 10));
    let mut request = format!(
        "POST /speak HTTP/1.1\r\nHost: {}:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: {connection}\r\n\r\n",
        cfg.host, cfg.port, body.len()
    )
    .into_bytes();
    request.extend_from_slice(body.as_bytes());
    request
}

/// The largest frame the server sends is a few hundred ms of audio; anything near this means
/// the stream lost its place.
const MAX_FRAME: u32 = 4 << 20;

/// Splits the response body into samples: `u32` little-endian byte count, then that many bytes of
/// PCM; a count of 0 ends the line. Bytes may arrive split anywhere. A count that is odd or
/// absurdly large marks the stream corrupt (rather than playing noise).
#[derive(Default)]
pub struct FrameParser {
    header: Vec<u8>,
    remaining: u32,
    odd: Option<u8>,
    pub ended: bool,
    pub corrupt: bool,
}

impl FrameParser {
    /// Feeds bytes; returns the whole samples they complete.
    pub fn feed(&mut self, mut bytes: &[u8], samples: &mut Vec<i16>) {
        while !bytes.is_empty() && !self.ended && !self.corrupt {
            if self.remaining == 0 {
                let need = 4 - self.header.len();
                let take = need.min(bytes.len());
                self.header.extend_from_slice(&bytes[..take]);
                bytes = &bytes[take..];
                if self.header.len() == 4 {
                    let length = u32::from_le_bytes([self.header[0], self.header[1], self.header[2], self.header[3]]);
                    self.header.clear();
                    if length == 0 {
                        self.ended = true;
                    } else if length % 2 == 1 || length > MAX_FRAME {
                        self.corrupt = true;
                        return;
                    }
                    self.remaining = length;
                }
                continue;
            }
            let take = (self.remaining as usize).min(bytes.len());
            let mut chunk = &bytes[..take];
            bytes = &bytes[take..];
            self.remaining -= take as u32;
            if let Some(low) = self.odd.take()
                && let Some((&high, rest)) = chunk.split_first()
            {
                samples.push(i16::from_le_bytes([low, high]));
                chunk = rest;
            }
            let (pairs, rest) = chunk.as_chunks::<2>();
            if let [last] = rest {
                self.odd = Some(*last);
            }
            samples.extend(pairs.iter().map(|&p| i16::from_le_bytes(p)));
        }
    }
}

/// The status line and headers: (status, sample rate if given, whether the server keeps the
/// connection for the next run).
fn parse_head(head: &[u8]) -> Option<(u16, Option<u32>, bool)> {
    let text = std::str::from_utf8(head).ok()?;
    let mut lines = text.split("\r\n");
    let status = lines.next()?.split_whitespace().nth(1)?.parse().ok()?;
    let headers: Vec<(&str, &str)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim(), value.trim()))
        .collect();
    let get = |want: &str| {
        headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(want))
            .map(|(_, v)| *v)
    };
    let rate = get("x-sample-rate").and_then(|value| value.parse().ok());
    let keep = get("connection").is_some_and(|v| v.eq_ignore_ascii_case("keep-alive"));
    Some((status, rate, keep))
}

fn connect(cfg: &ServerConfig) -> std::io::Result<TcpStream> {
    let addrs: Vec<SocketAddr> = (cfg.host.as_str(), cfg.port).to_socket_addrs()?.collect();
    let mut last = std::io::Error::new(ErrorKind::NotFound, "no address");
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, cfg.connect_timeout) {
            Ok(stream) => return Ok(stream),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Closes the connection when the line is done, however it ends: the server sees the hang-up
/// (and stops generating), and the reader thread's blocking read returns.
struct Hangup(TcpStream);

impl Drop for Hangup {
    fn drop(&mut self) {
        let _ = self.0.shutdown(Shutdown::Both);
    }
}

pub(crate) enum Chunk {
    Data(Vec<u8>),
    End,
    Error(std::io::Error),
    /// Nothing within the wait.
    Timeout,
}

/// Reads the reply on a thread of its own with plain blocking reads (Windows warns that a
/// socket whose receive timed out may lose data, so no read timeouts), handing chunks over a
/// channel the caller can wait on with a timeout.
fn spawn_reader(mut stream: TcpStream) -> std::io::Result<mpsc::Receiver<Chunk>> {
    let (tx, rx) = mpsc::sync_channel::<Chunk>(256);
    std::thread::Builder::new()
        .name("kafka reply reader".into())
        .spawn(move || {
            let mut buffer = vec![0u8; 32 * 1024];
            loop {
                match stream.read(&mut buffer) {
                    Ok(0) => {
                        let _ = tx.send(Chunk::End);
                        return;
                    }
                    Ok(n) => {
                        if tx.send(Chunk::Data(buffer[..n].to_vec())).is_err() {
                            return;
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(e) => {
                        let _ = tx.send(Chunk::Error(e));
                        return;
                    }
                }
            }
        })?;
    Ok(rx)
}

/// Asks the server to speak `text` at SAPI rate `rate` and writes the audio to `sink`.
pub fn speak(cfg: &ServerConfig, text: &str, rate: i32, sink: &mut dyn AudioSink) -> Outcome {
    #[cfg(windows)]
    let no_pipe = match crate::pipe::speak(cfg, text, rate, sink) {
        crate::pipe::Run::Said(outcome) => return outcome,
        crate::pipe::Run::OverPort => None,
        crate::pipe::Run::NoPipe(why) => Some(why),
    };
    #[cfg(not(windows))]
    let no_pipe = None;
    speak_tcp(cfg, text, rate, sink, no_pipe)
}

/// One run over a connection of its own on the port. `no_pipe`: the run should have gone over the TTS server's
/// pipe, and this is why it could not; then the port is the way only when the server there runs as this user.
fn speak_tcp(cfg: &ServerConfig, text: &str, rate: i32, sink: &mut dyn AudioSink, no_pipe: Option<String>) -> Outcome {
    let started = Instant::now();
    let and = no_pipe.as_ref().map(|why| format!("{why}, and ")).unwrap_or_default();
    let mut stream = match connect(cfg) {
        Ok(stream) => stream,
        Err(e) => return Outcome::Unavailable(format!("{and}cannot connect to {}:{}: {e}", cfg.host, cfg.port)),
    };
    #[cfg(windows)]
    if no_pipe.is_some()
        && let Err(e) = crate::owner::peer_is_mine(&stream)
    {
        return Outcome::Unavailable(format!("{and}the server on port {} is not this user's: {e}", cfg.port));
    }
    let _ = stream.set_nodelay(true);
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    if let Err(e) = stream.write_all(&speak_request(cfg, text, rate)) {
        return Outcome::Unavailable(format!("request not sent: {e}"));
    }
    let receiver = match stream.try_clone().and_then(spawn_reader) {
        Ok(receiver) => receiver,
        Err(e) => return Outcome::Unavailable(format!("cannot read the reply: {e}")),
    };
    let _hangup = Hangup(stream);
    let mut next = |wait: Duration| match receiver.recv_timeout(wait) {
        Ok(chunk) => chunk,
        Err(mpsc::RecvTimeoutError::Timeout) => Chunk::Timeout,
        Err(mpsc::RecvTimeoutError::Disconnected) => Chunk::End,
    };
    play(cfg, started, &mut next, sink).0
}

/// Reads the reply from `next` (its chunks as they come, waiting at most the given time for each)
/// and plays its audio. Returns the outcome, and whether the connection may take the next run (the
/// line completed and the server said `keep-alive`).
pub(crate) fn play(
    cfg: &ServerConfig,
    started: Instant,
    next: &mut dyn FnMut(Duration) -> Chunk,
    sink: &mut dyn AudioSink,
) -> (Outcome, bool) {
    let mut head: Vec<u8> = Vec::new();
    let mut in_body = false;
    let mut keep = false;
    let mut parser = FrameParser::default();
    let mut samples: Vec<i16> = Vec::new();
    let mut written = 0usize;
    let mut first_audio: Option<Duration> = None;
    let mut last_data = Instant::now();
    let broken = |written: usize, why: String| {
        if written == 0 {
            Outcome::Unavailable(why)
        } else {
            Outcome::Failed(why)
        }
    };

    loop {
        if sink.aborted() {
            return (Outcome::Aborted, false);
        }
        let bytes = match next(cfg.poll) {
            Chunk::Data(bytes) => bytes,
            Chunk::End => {
                let outcome = if parser.ended {
                    Outcome::Completed {
                        samples: written,
                        first_audio: first_audio.unwrap_or_default(),
                    }
                } else if written == 0 {
                    Outcome::Unavailable("the server closed the line before any audio".into())
                } else {
                    Outcome::Failed("the server ended the line part way".into())
                };
                return (outcome, false);
            }
            Chunk::Error(e) => return (broken(written, format!("reading the reply: {e}")), false),
            Chunk::Timeout => {
                if written == 0 && started.elapsed() > cfg.first_audio_timeout {
                    return (
                        Outcome::Unavailable(format!("no audio after {:?}", cfg.first_audio_timeout)),
                        false,
                    );
                }
                if written > 0 && last_data.elapsed() > cfg.stall_timeout {
                    return (Outcome::Failed(format!("no audio for {:?}", cfg.stall_timeout)), false);
                }
                continue;
            }
        };
        last_data = Instant::now();
        let mut body: &[u8] = &bytes;
        if !in_body {
            head.extend_from_slice(&bytes);
            let Some(end) = head.windows(4).position(|w| w == b"\r\n\r\n") else {
                if head.len() > 16 * 1024 {
                    return (Outcome::Unavailable("reply headers too long".into()), false);
                }
                continue;
            };
            let Some((status, rate, keep_alive)) = parse_head(&head[..end]) else {
                return (Outcome::Unavailable("unreadable reply".into()), false);
            };
            if status != 200 {
                return (Outcome::Unavailable(format!("server answered {status}")), false);
            }
            if rate.is_some_and(|r| r != SAMPLE_RATE) {
                return (
                    Outcome::Unavailable(format!("server speaks at {} Hz, not {SAMPLE_RATE}", rate.unwrap_or(0))),
                    false,
                );
            }
            in_body = true;
            keep = keep_alive;
            let rest = head.split_off(end + 4);
            parser.feed(&rest, &mut samples);
            body = &[];
        }
        parser.feed(body, &mut samples);
        if !samples.is_empty() {
            if first_audio.is_none() {
                first_audio = Some(started.elapsed());
            }
            if !sink.write(&samples) {
                return (Outcome::Aborted, false);
            }
            written += samples.len();
            samples.clear();
        }
        if parser.corrupt {
            return (broken(written, "the reply's audio framing is corrupt".into()), false);
        }
        if parser.ended {
            let outcome = Outcome::Completed {
                samples: written,
                first_audio: first_audio.unwrap_or_default(),
            };
            return (outcome, keep);
        }
    }
}

/// Whether the server answers, where a run would find it: its pipe or its port.
pub fn reachable(cfg: &ServerConfig) -> bool {
    #[cfg(windows)]
    if let Some(on_pipe) = crate::pipe::reachable(cfg) {
        return on_pipe || connect(cfg).is_ok_and(|stream| crate::owner::peer_is_mine(&stream).is_ok());
    }
    connect(cfg).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    struct VecSink {
        samples: Vec<i16>,
        abort_after: Option<usize>,
    }

    impl AudioSink for VecSink {
        fn aborted(&mut self) -> bool {
            self.abort_after.is_some_and(|n| self.samples.len() >= n)
        }
        fn write(&mut self, samples: &[i16]) -> bool {
            self.samples.extend_from_slice(samples);
            true
        }
    }

    fn sink() -> VecSink {
        VecSink {
            samples: Vec::new(),
            abort_after: None,
        }
    }

    fn frames(chunks: &[&[i16]], end: bool) -> Vec<u8> {
        let mut out = Vec::new();
        for chunk in chunks {
            out.extend_from_slice(&((chunk.len() * 2) as u32).to_le_bytes());
            for s in *chunk {
                out.extend_from_slice(&s.to_le_bytes());
            }
        }
        if end {
            out.extend_from_slice(&0u32.to_le_bytes());
        }
        out
    }

    #[test]
    fn parser_handles_any_split() {
        let data = frames(&[&[1, -2, 300], &[i16::MIN, i16::MAX], &[7]], true);
        for step in 1..data.len() {
            let mut parser = FrameParser::default();
            let mut out = Vec::new();
            for piece in data.chunks(step) {
                parser.feed(piece, &mut out);
            }
            assert!(parser.ended, "step {step}");
            assert_eq!(out, vec![1, -2, 300, i16::MIN, i16::MAX, 7], "step {step}");
        }
    }

    #[test]
    fn parser_ignores_bytes_after_the_end() {
        let mut data = frames(&[&[5]], true);
        data.extend_from_slice(&frames(&[&[9]], false));
        let mut parser = FrameParser::default();
        let mut out = Vec::new();
        parser.feed(&data, &mut out);
        assert_eq!(out, vec![5]);
    }

    #[test]
    fn parser_flags_corrupt_lengths() {
        for length in [3u32, MAX_FRAME + 2] {
            let mut parser = FrameParser::default();
            let mut out = Vec::new();
            let mut data = length.to_le_bytes().to_vec();
            data.extend_from_slice(&[1, 2, 3, 4]);
            parser.feed(&data, &mut out);
            assert!(parser.corrupt && out.is_empty(), "length {length}");
        }
    }

    #[test]
    fn corrupt_stream_fails() {
        let mut reply = ok_head();
        reply.extend(frames(&[&[1, 2]], false));
        reply.extend_from_slice(&7u32.to_le_bytes());
        reply.extend_from_slice(&[0; 7]);
        let (cfg, handle) = server(reply, 100, 0);
        let mut out = sink();
        assert!(matches!(speak(&cfg, "hi", 0, &mut out), Outcome::Failed(ref why) if why.contains("corrupt")));
        assert_eq!(out.samples, vec![1, 2]);
        handle.join().unwrap();
    }

    #[test]
    fn json_escapes() {
        assert_eq!(json_string("a\"b\\c\nd\u{1}é"), "\"a\\\"b\\\\c\\nd\\u0001é\"");
        let request = String::from_utf8(speak_request(&ServerConfig::default(), "hi", 42)).unwrap();
        assert!(request.ends_with("{\"text\":\"hi\",\"rate\":10}"));
        assert!(request.contains("Content-Length: 23\r\n"));
    }

    /// A one-shot server: reads the request, then sends `reply` in pieces with pauses.
    fn server(reply: Vec<u8>, piece: usize, pause_ms: u64) -> (ServerConfig, thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 4096];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") || !request.ends_with(b"}") {
                let n = sock.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..n]);
            }
            for chunk in reply.chunks(piece.max(1)) {
                if sock.write_all(chunk).is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(pause_ms));
            }
            String::from_utf8_lossy(&request).into_owned()
        });
        let cfg = ServerConfig {
            port,
            pipe: no_pipe(),
            first_audio_timeout: Duration::from_millis(800),
            ..ServerConfig::default()
        };
        (cfg, handle)
    }

    /// A pipe name nothing serves: the TCP tests never meet a real server's pipe.
    fn no_pipe() -> String {
        format!(r"\\.\pipe\KafkaTTS-none-{}", std::process::id())
    }

    /// The table the app's and the launcher's tests read as well, so that none of the three changes alone.
    #[test]
    fn the_switches_mean_what_they_mean_everywhere() {
        let mut cases = 0;
        for line in include_str!("../../server/tests/switch_vectors.txt").lines() {
            if line.trim_start().starts_with('#') || line.trim().is_empty() {
                continue;
            }
            let cells: Vec<Option<&str>> = line
                .split('|')
                .map(str::trim)
                .map(|cell| (cell != "-").then(|| cell.trim_matches('"')))
                .collect();
            let [user_engine, engine, user_transport, transport, want_engine, want] = cells[..] else {
                panic!("not six cells: {line}");
            };
            let rust = engine_is_rust((user_engine, engine));
            assert_eq!(Some(if rust { "rust" } else { "python" }), want_engine, "{line}");
            let name = match transport_for((user_transport, transport), (user_engine, engine)) {
                Transport::Pipe => "pipe",
                Transport::Http => "http",
            };
            assert_eq!(Some(name), want, "{line}");
            cases += 1;
        }
        assert!(cases >= 29, "{cases}");
        assert_eq!(
            ServerConfig::default().transport,
            transport_for((None, None), (None, None))
        );
    }

    #[test]
    fn heads_say_whether_the_connection_is_kept() {
        let head = b"HTTP/1.1 200 OK\r\nX-Sample-Rate: 24000\r\nConnection: Keep-Alive";
        assert_eq!(parse_head(head), Some((200, Some(24000), true)));
        assert_eq!(
            parse_head(b"HTTP/1.1 503 X\r\nConnection: close"),
            Some((503, None, false))
        );
        let request = String::from_utf8(request_with(&ServerConfig::default(), "hi", 0, "keep-alive")).unwrap();
        assert!(request.contains("\r\nConnection: keep-alive\r\n"));
    }

    fn ok_head() -> Vec<u8> {
        b"HTTP/1.1 200 OK\r\nContent-Type: application/x-kafka-pcm\r\nX-Sample-Rate: 24000\r\nConnection: close\r\n\r\n"
            .to_vec()
    }

    #[test]
    fn streams_a_line() {
        let mut reply = ok_head();
        reply.extend(frames(&[&[1, 2, 3], &[4, 5]], true));
        let (cfg, handle) = server(reply, 3, 1);
        let mut out = sink();
        let outcome = speak(&cfg, "Hello \"Yourname\"", 2, &mut out);
        assert!(matches!(outcome, Outcome::Completed { samples: 5, .. }), "{outcome:?}");
        assert_eq!(out.samples, vec![1, 2, 3, 4, 5]);
        let request = handle.join().unwrap();
        assert!(request.starts_with("POST /speak HTTP/1.1\r\n"));
        assert!(request.ends_with("{\"text\":\"Hello \\\"Yourname\\\"\",\"rate\":2}"));
    }

    #[test]
    fn busy_server_is_unavailable() {
        let reply = b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 2\r\n\r\n{}".to_vec();
        let (cfg, handle) = server(reply, 100, 0);
        let outcome = speak(&cfg, "hi", 0, &mut sink());
        assert_eq!(outcome, Outcome::Unavailable("server answered 503".into()));
        handle.join().unwrap();
    }

    #[test]
    fn nobody_listening_is_unavailable_quickly() {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let cfg = ServerConfig {
            port,
            pipe: no_pipe(),
            ..ServerConfig::default()
        };
        let started = Instant::now();
        assert!(matches!(speak(&cfg, "hi", 0, &mut sink()), Outcome::Unavailable(_)));
        assert!(started.elapsed() < Duration::from_millis(600));
        assert!(!reachable(&cfg));
    }

    #[test]
    fn line_cut_short_fails() {
        let mut reply = ok_head();
        reply.extend(frames(&[&[1, 2]], false));
        let (cfg, handle) = server(reply, 100, 0);
        let mut out = sink();
        assert!(matches!(speak(&cfg, "hi", 0, &mut out), Outcome::Failed(_)));
        assert_eq!(out.samples, vec![1, 2]);
        handle.join().unwrap();
    }

    #[test]
    fn slow_first_audio_falls_back() {
        let (cfg, handle) = server(ok_head(), 1000, 1500);
        let started = Instant::now();
        let outcome = speak(&cfg, "hi", 0, &mut sink());
        assert!(
            matches!(outcome, Outcome::Unavailable(ref why) if why.starts_with("no audio")),
            "{outcome:?}"
        );
        assert!(started.elapsed() < Duration::from_millis(1400));
        handle.join().unwrap();
    }

    #[test]
    fn abort_stops_reading() {
        let mut reply = ok_head();
        let chunk: Vec<i16> = (0..100).collect();
        let many: Vec<&[i16]> = (0..50).map(|_| chunk.as_slice()).collect();
        reply.extend(frames(&many, true));
        let (cfg, handle) = server(reply, 300, 5);
        let mut out = VecSink {
            samples: Vec::new(),
            abort_after: Some(250),
        };
        assert_eq!(speak(&cfg, "hi", 0, &mut out), Outcome::Aborted);
        assert!(out.samples.len() < 5000);
        handle.join().unwrap();
    }

    #[test]
    fn wrong_sample_rate_is_refused() {
        let reply = b"HTTP/1.1 200 OK\r\nX-Sample-Rate: 22050\r\n\r\n".to_vec();
        let (cfg, handle) = server(reply, 100, 0);
        assert!(matches!(speak(&cfg, "hi", 0, &mut sink()), Outcome::Unavailable(_)));
        handle.join().unwrap();
    }
}
