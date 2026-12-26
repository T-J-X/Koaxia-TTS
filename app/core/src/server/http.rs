//! The supervisor's HTTP/1.1, over TCP (`std::net`) or the named pipe (`win::pipe`, R2): one request per TCP
//! connection on the public server, a thread per connection, request lines and headers read as Python's
//! `BaseHTTPRequestHandler` reads them. The bridge's pipe and the private link to the Rust worker can keep a
//! connection after a clean line. No async runtime: a handful of connections at a time,
//! most of them a `/health` read that is answered at once.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use super::pyjson::Json;

/// What the server says it is (`server_version` in supervisor.py).
pub const SERVER_NAME: &str = "KafkaTTS/2.0";
/// The longest request line or header line (Python's `_MAXLINE`).
const MAX_LINE: usize = 65536;
/// The most headers a request may carry (Python's `_MAXHEADERS`).
const MAX_HEADERS: usize = 100;
/// A client whose request (head and body) has not come whole in this long is dropped.
pub const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// A client that takes nothing of an answer for this long is dropped (Python's `Writer.finish` gave up after
/// 120 s; a socket write that blocks is the same client).
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
/// The largest JSON body taken (httpd.MAX_BODY).
const MAX_BODY: i64 = 64 * 1024;
/// Connections served at once; more are closed at once (nothing of ours opens more than a few).
const MAX_CONNECTIONS: usize = 256;

/// Request headers in the order they came; looked up as `email.message.Message.get` does (first one, any case).
#[derive(Debug, Default, Clone)]
pub struct Headers(Vec<(String, String)>);

impl Headers {
    pub fn push(&mut self, name: &str, value: &str) {
        self.0.push((name.to_string(), value.to_string()));
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// A request's head: its method, target (as sent) and headers.
#[derive(Debug)]
pub struct Request {
    pub method: String,
    pub target: String,
    /// `HTTP/1.1`, or `HTTP/0.9` for a request line without one.
    pub version: String,
    pub headers: Headers,
}

impl Request {
    /// `urllib.parse.urlparse(self.path).path`.
    pub fn route(&self) -> String {
        url_path(&self.target)
    }

    /// `urlparse(self.path).query`.
    pub fn query(&self) -> &str {
        let no_fragment = self.target.split('#').next().unwrap_or("");
        no_fragment.split_once('?').map_or("", |(_, q)| q)
    }
}

/// Why a request could not be read: answered with the status Python's handler sends, or (`None`) not at all.
#[derive(Debug)]
pub struct BadRequest(pub Option<(u16, String)>);

/// Reads one line, CRLF or LF ended, of at most [`MAX_LINE`] bytes. `Ok(None)` at a clean end of input.
fn read_line(reader: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    let n = reader.by_ref().take(MAX_LINE as u64 + 1).read_until(b'\n', &mut line)?;
    if n == 0 {
        return Ok(None);
    }
    Ok(Some(line))
}

/// `BaseHTTPRequestHandler.parse_request`, for what this server needs.
pub fn read_request(reader: &mut impl BufRead) -> Result<Request, BadRequest> {
    let line = match read_line(reader) {
        Ok(Some(line)) => line,
        _ => return Err(BadRequest(None)),
    };
    if line.len() > MAX_LINE {
        return Err(BadRequest(Some((414, "Request-URI Too Long".into()))));
    }
    let text = String::from_utf8_lossy(&line);
    let text = text.trim_end_matches(['\r', '\n']);
    if text.is_empty() {
        return Err(BadRequest(None));
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    let (method, target, version) = match words.as_slice() {
        [method, target, version] => {
            let ok = version
                .strip_prefix("HTTP/")
                .and_then(|v| v.split_once('.'))
                .is_some_and(|(a, b)| {
                    !a.is_empty()
                        && !b.is_empty()
                        && a.bytes().all(|c| c.is_ascii_digit())
                        && b.bytes().all(|c| c.is_ascii_digit())
                });
            if !ok {
                return Err(BadRequest(Some((400, format!("Bad request version ({version:?})")))));
            }
            (*method, *target, *version)
        }
        [method, target] if *method == "GET" => (*method, *target, "HTTP/0.9"),
        _ => {
            return Err(BadRequest(Some((400, format!("Bad request syntax ({text:?})")))));
        }
    };
    let mut headers = Headers::default();
    let mut count = 0;
    loop {
        let line = match read_line(reader) {
            Ok(Some(line)) => line,
            Ok(None) => break,
            Err(_) => return Err(BadRequest(None)),
        };
        if line.len() > MAX_LINE {
            return Err(BadRequest(Some((431, "Line too long".into()))));
        }
        if line == b"\r\n" || line == b"\n" {
            break;
        }
        count += 1;
        if count > MAX_HEADERS {
            return Err(BadRequest(Some((431, "Too many headers".into()))));
        }
        let text = String::from_utf8_lossy(&line);
        let text = text.trim_end_matches(['\r', '\n']);
        if text.starts_with([' ', '\t']) {
            // A folded line continues the header before it.
            if let Some(last) = headers.0.last_mut() {
                last.1.push(' ');
                last.1.push_str(text.trim());
            }
            continue;
        }
        match text.split_once(':') {
            Some((name, value)) => headers.push(name.trim_end(), value.trim()),
            None => return Err(BadRequest(Some((400, "Bad header".into())))),
        }
    }
    Ok(Request {
        method: method.to_string(),
        target: target.to_string(),
        version: version.to_string(),
        headers,
    })
}

/// The path of a request target, as `urllib.parse.urlparse(target).path` gives it.
pub fn url_path(target: &str) -> String {
    let mut rest = target.split('#').next().unwrap_or("");
    rest = rest.split('?').next().unwrap_or("");
    // A scheme: letters first, then letters, digits, "+", "-", "."
    if let Some(colon) = rest.find(':') {
        let scheme = &rest[..colon];
        let mut chars = scheme.chars();
        if chars.next().is_some_and(|c| c.is_ascii_alphabetic())
            && chars.all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
        {
            rest = &rest[colon + 1..];
        }
    }
    if let Some(after) = rest.strip_prefix("//") {
        rest = after.find('/').map_or("", |at| &after[at..]);
    }
    rest.to_string()
}

/// `urllib.parse.parse_qs(query)`: each name's values, in order, blank values left out.
pub fn parse_qs(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|part| !part.is_empty())
        .filter_map(|part| {
            let (name, value) = part.split_once('=')?;
            let value = percent_decode(value);
            (!value.is_empty()).then(|| (percent_decode(name), value))
        })
        .collect()
}

/// `urllib.parse.unquote_plus`: `+` is a space, `%XX` a byte, the bytes read as UTF-8 (bad ones replaced).
pub fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3])
                    .ok()
                    .filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))
                    .and_then(|h| u8::from_str_radix(h, 16).ok());
                match hex {
                    Some(b) => {
                        out.push(b);
                        i += 2;
                    }
                    None => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Python's `http.HTTPStatus` phrase for the statuses this server sends.
pub fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        414 => "Request-URI Too Long",
        415 => "Unsupported Media Type",
        431 => "Request Header Fields Too Large",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "",
    }
}

/// `Date:` as `email.utils.formatdate(usegmt=True)` writes it.
pub fn http_date(now: SystemTime) -> String {
    let secs = now.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let weekday = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][days.rem_euclid(7) as usize];
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let mon = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][(month - 1) as usize];
    format!(
        "{weekday}, {day:02} {mon} {year} {:02}:{:02}:{:02} GMT",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// The status line, `Server`, `Date`, then `headers`, then the blank line (`send_response` + `end_headers`).
pub fn head(status: u16, headers: &[(&str, &str)]) -> Vec<u8> {
    let mut out = format!(
        "HTTP/1.1 {status} {}\r\nServer: {SERVER_NAME}\r\nDate: {}\r\n",
        reason(status),
        http_date(SystemTime::now())
    );
    for (k, v) in headers {
        out.push_str(k);
        out.push_str(": ");
        out.push_str(v);
        out.push_str("\r\n");
    }
    out.push_str("\r\n");
    out.into_bytes()
}

/// A JSON answer (`_json` in supervisor.py): `Access-Control-Allow-Origin: *` only for a page's /health.
pub fn json_response(status: u16, body: &Json, cors: bool) -> Vec<u8> {
    let data = body.dumps();
    let length = data.len().to_string();
    let mut headers = vec![
        ("Content-Type", "application/json"),
        ("Content-Length", length.as_str()),
    ];
    if cors {
        headers.push(("Access-Control-Allow-Origin", "*"));
    }
    headers.push(("Connection", "close"));
    let mut out = head(status, &headers);
    out.extend_from_slice(data.as_bytes());
    out
}

/// `send_error`: the short HTML page Python's handler sends for a request it cannot take.
pub fn error_response(status: u16, message: &str) -> Vec<u8> {
    let explain = match status {
        501 => "Server does not support this operation.",
        _ => "",
    };
    let body = format!(
        "<!DOCTYPE HTML>\n<html lang=\"en\">\n    <head>\n        <meta charset=\"utf-8\">\n        <title>Error response</title>\n    </head>\n    <body>\n        <h1>Error response</h1>\n        <p>Error code: {status}</p>\n        <p>Message: {}.</p>\n        <p>Error code explanation: {status} - {explain}</p>\n    </body>\n</html>\n",
        html_escape(message)
    );
    let length = body.len().to_string();
    let mut out = head(
        status,
        &[
            ("Connection", "close"),
            ("Content-Type", "text/html;charset=utf-8"),
            ("Content-Length", &length),
        ],
    );
    out.extend_from_slice(body.as_bytes());
    out
}

fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

/// A connection the server reads requests from and writes answers to: a TCP socket, or (R2) one instance of the
/// named pipe. Clones share the connection, as `TcpStream::try_clone` does.
pub trait Duplex: Read + Write + Send {
    fn try_clone(&self) -> io::Result<Box<dyn Duplex>>;
    fn shutdown(&self, how: Shutdown) -> io::Result<()>;
    fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()>;
    fn set_write_timeout(&self, timeout: Option<Duration>) -> io::Result<()>;
    /// The pipe: only the signed-in user reaches it, and a clean line keeps it open for the next.
    fn is_pipe(&self) -> bool {
        false
    }
    /// Watches for the client hanging up while an answer goes out (the bridge sends nothing after its
    /// request), until the watch is dropped.
    fn watch_hangup(&self) -> Watch;
}

/// Whether the client hung up (`gone`); dropping it ends the watching.
pub struct Watch {
    pub gone: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
}

impl Watch {
    pub fn new() -> (Watch, Arc<AtomicBool>) {
        let stop = Arc::new(AtomicBool::new(false));
        let watch = Watch {
            gone: Arc::new(AtomicBool::new(false)),
            stop: stop.clone(),
        };
        (watch, stop)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Duplex for TcpStream {
    fn try_clone(&self) -> io::Result<Box<dyn Duplex>> {
        Ok(Box::new(TcpStream::try_clone(self)?))
    }
    fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        TcpStream::shutdown(self, how)
    }
    fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        TcpStream::set_read_timeout(self, timeout)
    }
    fn set_write_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        TcpStream::set_write_timeout(self, timeout)
    }
    /// Plain blocking reads, no timeout: on Windows a receive that times out leaves the socket undefined, and
    /// this one carries the audio. The read ends when the client closes or the line's end shuts the socket.
    /// The private worker uses `watch_next_request` instead when the connection can be kept.
    fn watch_hangup(&self) -> Watch {
        let (watch, _stop) = Watch::new();
        if let Ok(mut s) = TcpStream::try_clone(self) {
            let g = watch.gone.clone();
            let _ = std::thread::Builder::new()
                .name("kafkatts-hangup".into())
                .spawn(move || {
                    let mut buf = [0u8; 512];
                    loop {
                        match s.read(&mut buf) {
                            Ok(0) => break,
                            Ok(_) => continue,
                            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                                continue;
                            }
                            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                            Err(_) => break,
                        }
                    }
                    g.store(true, Ordering::SeqCst);
                });
        }
        watch
    }
}

/// One connection: the request's head, a reader for its body (the bytes after the head), and the connection.
pub struct Conn {
    pub request: Request,
    pub reader: BufReader<TimedRead>,
    pub stream: Box<dyn Duplex>,
    /// Set by the handler after a clean line on the pipe or the private link to the voice worker.
    pub keep: bool,
}

/// Reads a request within one deadline: each read waits at most what is left of it (none: as long as it takes,
/// for a kept pipe waiting for the bridge's next line). Once a read has timed out the connection is not used
/// again for reading (on Windows a socket whose receive timed out is in an undefined state), and the answer that
/// follows is the last thing written to it.
pub struct TimedRead {
    stream: Box<dyn Duplex>,
    until: Option<std::time::Instant>,
}

impl Read for TimedRead {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Some(until) = self.until else {
            self.stream.set_read_timeout(None)?;
            return self.stream.read(buf);
        };
        let left = until.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "the request took too long"));
        }
        self.stream.set_read_timeout(Some(left))?;
        self.stream.read(buf)
    }
}

/// On the private worker connection the next request also ends the hang-up watch. Its reader stays with the
/// watch until the first bytes arrive, so two reads can never race for them.
pub(super) struct NextRequest {
    pub gone: Arc<AtomicBool>,
    ending: Arc<AtomicBool>,
    next: std::sync::mpsc::Receiver<BufReader<TimedRead>>,
}

impl NextRequest {
    /// No pipelining. A new request is valid only once the end frame is on its way.
    pub fn ending(&self) {
        self.ending.store(true, Ordering::SeqCst);
    }

    /// The connection is idle now. On timeout the handler closes it, ending the watch's blocking read too.
    pub fn accept(self, conn: &mut Conn) {
        if let Ok(reader) = self.next.recv_timeout(READ_TIMEOUT) {
            conn.reader = reader;
            conn.keep = true;
        }
    }
}

impl Conn {
    /// The watch reads ahead without a socket timeout. As on a pipe, once bytes arrive the request itself has
    /// READ_TIMEOUT. A disconnect or a second request before the end of the first cancels the line.
    pub(super) fn watch_next_request(&self) -> io::Result<NextRequest> {
        // The caller checks the current reader has no buffered bytes before giving this one the socket.
        let mut reader = BufReader::new(TimedRead {
            stream: self.stream.try_clone()?,
            until: None,
        });
        let (tx, next) = std::sync::mpsc::channel();
        let watch = NextRequest {
            gone: Arc::new(AtomicBool::new(false)),
            ending: Arc::new(AtomicBool::new(false)),
            next,
        };
        let (gone, ending) = (watch.gone.clone(), watch.ending.clone());
        std::thread::Builder::new()
            .name("kafkatts-next".into())
            .spawn(move || {
                if reader.fill_buf().is_ok_and(|buf| !buf.is_empty()) && ending.load(Ordering::SeqCst) {
                    let _ = tx.send(reader);
                } else {
                    gone.store(true, Ordering::SeqCst);
                }
            })?;
        Ok(watch)
    }

    /// The request's `Content-Length` as `int(...)` reads it: `None` when it is not a number.
    pub fn content_length(&self) -> Option<i64> {
        let raw = self.request.headers.get("Content-Length").unwrap_or("0");
        super::pyjson::Json::Str(raw.to_string()).py_int()
    }

    /// Reads up to `n` bytes of the body (fewer if the client stops early).
    pub fn read_body(&mut self, n: usize) -> Vec<u8> {
        let mut body = Vec::with_capacity(n.min(1 << 20));
        let _ = self.reader.by_ref().take(n as u64).read_to_end(&mut body);
        body
    }

    /// The body as a JSON object (`_read_json_body`), or what is wrong with it. `allow_empty`: none at all is `{}`.
    pub fn json_body(&mut self, allow_empty: bool) -> Result<Json, &'static str> {
        let length = self.content_length().ok_or("bad Content-Length")?;
        if length == 0 && allow_empty {
            return Ok(Json::obj());
        }
        if !(0 < length && length <= MAX_BODY) {
            return Err("bad Content-Length");
        }
        let text = String::from_utf8(self.read_body(length as usize)).map_err(|_| "bad JSON")?;
        match Json::parse(&text) {
            Ok(v @ Json::Object(_)) => Ok(v),
            _ => Err("bad JSON"),
        }
    }

    /// `_skip_body`: what a refused request sent is read before it is answered, at most `limit` bytes:
    /// closing a socket with unread data makes Windows reset the connection, and the caller never sees why.
    pub fn skip_body(&mut self, limit: usize) {
        let length = self.content_length().unwrap_or(0).clamp(0, limit as i64) as u64;
        let _ = io::copy(&mut self.reader.by_ref().take(length), &mut io::sink());
    }

    /// After the request is read: no more timed reads on this socket (the hang-up watch reads it plainly).
    pub fn end_of_request(&self) {
        let _ = self.stream.set_read_timeout(None);
    }

    pub fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.stream.write_all(bytes)?;
        self.stream.flush()
    }

    pub fn send_json(&mut self, status: u16, body: &Json) {
        let _ = self.send(&json_response(status, body, false));
    }
}

/// The handler a server hands each request to.
pub type Handler = Arc<dyn Fn(&mut Conn) + Send + Sync>;

/// Counts the connections served at once.
#[derive(Clone, Default)]
pub struct Active(Arc<AtomicUsize>);

impl Active {
    /// Takes a place, or `None` when [`MAX_CONNECTIONS`] are served already.
    pub fn take(&self) -> Option<Place> {
        if self.0.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            self.0.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        Some(Place(self.0.clone()))
    }
}

/// A connection's place among those served at once, given back when dropped.
pub struct Place(Arc<AtomicUsize>);

impl Drop for Place {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Serves the connection on a thread of its own.
pub fn spawn_conn(stream: Box<dyn Duplex>, place: Place, handle: Handler) {
    let _ = std::thread::Builder::new().name("kafkatts-conn".into()).spawn(move || {
        let _ = serve_conn(stream, &*handle);
        drop(place);
    });
}

/// Serves `listener` until `stop` says so: each connection's request is read on a thread of its own and
/// handed to `handle`. A request that cannot be read is answered as Python's handler answers it.
pub fn serve(listener: TcpListener, handle: Handler, stop: Arc<AtomicBool>) {
    let active = Active::default();
    for stream in listener.incoming() {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let Ok(stream) = stream else {
            // A connection that failed before it was taken (reset by the client): nothing to do.
            std::thread::sleep(Duration::from_millis(5));
            continue;
        };
        let Some(place) = active.take() else {
            let _ = stream.shutdown(Shutdown::Both);
            continue;
        };
        let _ = stream.set_nodelay(true);
        spawn_conn(Box::new(stream), place, handle.clone());
    }
}

/// Reads requests from one connection and hands each to `handle` while the handler keeps the connection.
pub fn serve_conn(stream: Box<dyn Duplex>, handle: &(dyn Fn(&mut Conn) + Send + Sync)) -> io::Result<()> {
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    let timed = TimedRead {
        stream: stream.try_clone()?,
        until: None,
    };
    let mut reader = BufReader::new(timed);
    let mut writer = stream;
    loop {
        if writer.is_pipe() {
            // A kept pipe waits as long as it takes for the next line; the request then has READ_TIMEOUT.
            reader.get_mut().until = None;
            if reader.fill_buf()?.is_empty() {
                return Ok(());
            }
        }
        reader.get_mut().until = Some(std::time::Instant::now() + READ_TIMEOUT);
        match read_request(&mut reader) {
            Ok(request) => {
                // `handle_expect_100` in Python's handler: a client that waits to be asked for its body is asked.
                if request.version == "HTTP/1.1"
                    && request
                        .headers
                        .get("Expect")
                        .is_some_and(|e| e.eq_ignore_ascii_case("100-continue"))
                {
                    writer.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
                }
                let mut conn = Conn {
                    request,
                    reader,
                    stream: writer,
                    keep: false,
                };
                handle(&mut conn);
                if !conn.keep {
                    return Ok(());
                }
                reader = conn.reader;
                writer = conn.stream;
            }
            Err(BadRequest(Some((status, message)))) => {
                writer.write_all(&error_response(status, &message))?;
                let _ = writer.shutdown(Shutdown::Write);
                return Ok(());
            }
            Err(BadRequest(None)) => return Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(raw: &str) -> Result<Request, BadRequest> {
        read_request(&mut io::Cursor::new(raw.as_bytes().to_vec()))
    }

    #[test]
    fn requests_are_read_as_python_reads_them() {
        let r = parse("POST /speak HTTP/1.1\r\nHost: 127.0.0.1:41729\r\ncontent-type: application/json\r\nContent-Length: 12\r\nHost: evil\r\n\r\n{}").unwrap();
        assert_eq!((r.method.as_str(), r.target.as_str()), ("POST", "/speak"));
        assert_eq!(r.headers.get("HOST"), Some("127.0.0.1:41729"));
        assert_eq!(r.headers.get("Content-Type"), Some("application/json"));
        assert!(parse("GET /x HTTP/1.1\nHost: a\n\n").is_ok());
        assert_eq!(parse("GET / FTP/1.0\r\n\r\n").unwrap_err().0.unwrap().0, 400);
        assert_eq!(parse("BAD\r\n\r\n").unwrap_err().0.unwrap().0, 400);
        assert!(parse("").unwrap_err().0.is_none());
        let many: String = (0..101).map(|i| format!("X-{i}: y\r\n")).collect();
        assert_eq!(
            parse(&format!("GET / HTTP/1.1\r\n{many}\r\n"))
                .unwrap_err()
                .0
                .unwrap()
                .0,
            431
        );
        let long = "a".repeat(MAX_LINE + 10);
        assert_eq!(
            parse(&format!("GET /{long} HTTP/1.1\r\n\r\n"))
                .unwrap_err()
                .0
                .unwrap()
                .0,
            414
        );
    }

    #[test]
    fn routes_are_urlparse_paths() {
        assert_eq!(url_path("/health"), "/health");
        assert_eq!(url_path("/health?x=1#y"), "/health");
        assert_eq!(url_path("http://127.0.0.1:41729/models?q"), "/models");
        assert_eq!(url_path("//evil/hf/search"), "/hf/search");
        assert_eq!(url_path("/a/b"), "/a/b");
        assert_eq!(url_path("*"), "*");
    }

    #[test]
    fn queries_are_parse_qs() {
        let q = parse_qs("q=qwen+3%20tts&limit=10&empty=&q=second&bad");
        assert_eq!(
            q,
            vec![
                ("q".to_string(), "qwen 3 tts".to_string()),
                ("limit".into(), "10".into()),
                ("q".into(), "second".into())
            ]
        );
        assert_eq!(percent_decode("caf%C3%A9%zz%"), "caf\u{e9}%zz%");
    }

    #[test]
    fn dates_are_http_dates() {
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_765_000_000);
        assert_eq!(http_date(t), "Sat, 06 Dec 2025 05:46:40 GMT");
        assert_eq!(http_date(SystemTime::UNIX_EPOCH), "Thu, 01 Jan 1970 00:00:00 GMT");
    }

    #[test]
    fn json_answers_close() {
        let out = String::from_utf8(json_response(404, &Json::obj().with("error", "not found"), false)).unwrap();
        assert!(out.starts_with("HTTP/1.1 404 Not Found\r\nServer: KafkaTTS/2.0\r\nDate: "));
        assert!(out.ends_with(
            "Content-Type: application/json\r\nContent-Length: 22\r\nConnection: close\r\n\r\n{\"error\": \"not found\"}"
        ));
    }

    #[test]
    fn a_client_that_waits_for_100_continue_is_asked_for_its_body() {
        use std::net::TcpListener;
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle: Handler = Arc::new(|conn: &mut Conn| {
            let body = conn.read_body(2);
            let _ = conn.send(&json_response(
                200,
                &Json::Str(String::from_utf8_lossy(&body).into()),
                false,
            ));
        });
        std::thread::spawn(move || serve(listener, handle, Arc::new(AtomicBool::new(false))));
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(b"POST /x HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 2\r\nExpect: 100-continue\r\n\r\n")
            .unwrap();
        let mut first = [0u8; 25];
        s.read_exact(&mut first).unwrap();
        assert_eq!(&first, b"HTTP/1.1 100 Continue\r\n\r\n");
        s.write_all(b"ok").unwrap();
        let mut rest = String::new();
        s.read_to_string(&mut rest).unwrap();
        assert!(
            rest.starts_with("HTTP/1.1 200 OK") && rest.ends_with("\"ok\""),
            "{rest}"
        );
    }
}
