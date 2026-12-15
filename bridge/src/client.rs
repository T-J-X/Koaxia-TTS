//! The bridge's side of the server protocol (server/kafkatts/httpd.py): one HTTP request per
//! run of text, audio streamed back as length-prefixed 16-bit PCM frames, written to SAPI as it
//! arrives. Plain std networking, so it builds and is tested anywhere.

use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Where the server is and how long to wait for it.
#[derive(Clone, Debug)]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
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
    let body = format!("{{\"text\":{},\"rate\":{}}}", json_string(text), rate.clamp(-10, 10));
    let mut request = format!(
        "POST /speak HTTP/1.1\r\nHost: {}:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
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

/// The status line and headers: (status, sample rate if given, bytes after the headers).
fn parse_head(head: &[u8]) -> Option<(u16, Option<u32>)> {
    let text = std::str::from_utf8(head).ok()?;
    let mut lines = text.split("\r\n");
    let status = lines.next()?.split_whitespace().nth(1)?.parse().ok()?;
    let rate = lines
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("x-sample-rate"))
        .and_then(|(_, value)| value.trim().parse().ok());
    Some((status, rate))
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

enum Chunk {
    Data(Vec<u8>),
    End,
    Error(std::io::Error),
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
    let started = Instant::now();
    let mut stream = match connect(cfg) {
        Ok(stream) => stream,
        Err(e) => return Outcome::Unavailable(format!("cannot connect to {}:{}: {e}", cfg.host, cfg.port)),
    };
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

    let mut head: Vec<u8> = Vec::new();
    let mut in_body = false;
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
            return Outcome::Aborted;
        }
        let bytes = match receiver.recv_timeout(cfg.poll) {
            Ok(Chunk::Data(bytes)) => bytes,
            Ok(Chunk::End) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                return if parser.ended {
                    Outcome::Completed {
                        samples: written,
                        first_audio: first_audio.unwrap_or_default(),
                    }
                } else if written == 0 {
                    Outcome::Unavailable("the server closed the line before any audio".into())
                } else {
                    Outcome::Failed("the server ended the line part way".into())
                };
            }
            Ok(Chunk::Error(e)) => return broken(written, format!("reading the reply: {e}")),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if written == 0 && started.elapsed() > cfg.first_audio_timeout {
                    return Outcome::Unavailable(format!("no audio after {:?}", cfg.first_audio_timeout));
                }
                if written > 0 && last_data.elapsed() > cfg.stall_timeout {
                    return Outcome::Failed(format!("no audio for {:?}", cfg.stall_timeout));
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
                    return Outcome::Unavailable("reply headers too long".into());
                }
                continue;
            };
            let Some((status, rate)) = parse_head(&head[..end]) else {
                return Outcome::Unavailable("unreadable reply".into());
            };
            if status != 200 {
                return Outcome::Unavailable(format!("server answered {status}"));
            }
            if rate.is_some_and(|r| r != SAMPLE_RATE) {
                return Outcome::Unavailable(format!("server speaks at {} Hz, not {SAMPLE_RATE}", rate.unwrap_or(0)));
            }
            in_body = true;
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
                return Outcome::Aborted;
            }
            written += samples.len();
            samples.clear();
        }
        if parser.corrupt {
            return broken(written, "the reply's audio framing is corrupt".into());
        }
        if parser.ended {
            return Outcome::Completed {
                samples: written,
                first_audio: first_audio.unwrap_or_default(),
            };
        }
    }
}

/// Whether something answers on the server's port (for warm-up lines).
pub fn reachable(cfg: &ServerConfig) -> bool {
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
            first_audio_timeout: Duration::from_millis(800),
            ..ServerConfig::default()
        };
        (cfg, handle)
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
