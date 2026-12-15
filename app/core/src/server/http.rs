//! The supervisor's HTTP/1.1 on `std::net`: one request per connection (every answer says `Connection: close`,
//! as the Python one's do), a thread per connection, request lines and headers read as Python's
//! `BaseHTTPRequestHandler` reads them. No async runtime: a handful of connections at a time, most of them a
//! `/health` read that is answered at once.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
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
    let n = reader
        .by_ref()
        .take(MAX_LINE as u64 + 1)
        .read_until(b'\n', &mut line)?;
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
                return Err(BadRequest(Some((
                    400,
                    format!("Bad request version ({version:?})"),
                ))));
            }
            (*method, *target, *version)
        }
        [method, target] if *method == "GET" => (*method, *target, "HTTP/0.9"),
        _ => {
            return Err(BadRequest(Some((
                400,
                format!("Bad request syntax ({text:?})"),
            ))));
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
    let secs = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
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

/// One connection: the request's head, a reader for its body (the bytes after the head), and the socket.
pub struct Conn {
    pub request: Request,
    pub reader: BufReader<TimedRead>,
    pub stream: TcpStream,
}

/// Reads a request within one deadline: each read waits at most what is left of it. Once a read has timed out
/// the connection is not used again for reading (on Windows a socket whose receive timed out is in an
/// undefined state), and the answer that follows is the last thing written to it.
pub struct TimedRead {
    stream: TcpStream,
    until: std::time::Instant,
}

impl Read for TimedRead {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self
            .until
            .saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the request took too long",
            ));
        }
        self.stream.set_read_timeout(Some(left))?;
        self.stream.read(buf)
    }
}

impl Conn {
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

/// Serves `listener` until `stop` says so: each connection's request is read on a thread of its own and
/// handed to `handle`. A request that cannot be read is answered as Python's handler answers it.
pub fn serve(
    listener: TcpListener,
    handle: Arc<dyn Fn(Conn) + Send + Sync>,
    stop: Arc<std::sync::atomic::AtomicBool>,
) {
    let active = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let Ok(stream) = stream else {
            // A connection that failed before it was taken (reset by the client): nothing to do.
            std::thread::sleep(Duration::from_millis(5));
            continue;
        };
        if active.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
            let _ = stream.shutdown(Shutdown::Both);
            continue;
        }
        active.fetch_add(1, Ordering::SeqCst);
        let handle = handle.clone();
        let active_c = active.clone();
        let spawned = std::thread::Builder::new()
            .name("kafkatts-conn".into())
            .spawn(move || {
                let _ = serve_one(stream, &*handle);
                active_c.fetch_sub(1, Ordering::SeqCst);
            });
        if spawned.is_err() {
            active.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

fn serve_one(stream: TcpStream, handle: &(dyn Fn(Conn) + Send + Sync)) -> io::Result<()> {
    let _ = stream.set_nodelay(true);
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    let timed = TimedRead {
        stream: stream.try_clone()?,
        until: std::time::Instant::now() + READ_TIMEOUT,
    };
    let mut reader = BufReader::new(timed);
    let mut writer = stream;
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
            handle(Conn {
                request,
                reader,
                stream: writer,
            });
            Ok(())
        }
        Err(BadRequest(Some((status, message)))) => {
            writer.write_all(&error_response(status, &message))?;
            let _ = writer.shutdown(Shutdown::Write);
            Ok(())
        }
        Err(BadRequest(None)) => Ok(()),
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
        assert_eq!(
            parse("GET / FTP/1.0\r\n\r\n").unwrap_err().0.unwrap().0,
            400
        );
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
        assert_eq!(
            http_date(SystemTime::UNIX_EPOCH),
            "Thu, 01 Jan 1970 00:00:00 GMT"
        );
    }

    #[test]
    fn json_answers_close() {
        let out = String::from_utf8(json_response(
            404,
            &Json::obj().with("error", "not found"),
            false,
        ))
        .unwrap();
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
        let handle: Arc<dyn Fn(Conn) + Send + Sync> = Arc::new(|mut conn: Conn| {
            let body = conn.read_body(2);
            let _ = conn.send(&json_response(
                200,
                &Json::Str(String::from_utf8_lossy(&body).into()),
                false,
            ));
        });
        std::thread::spawn(move || {
            serve(
                listener,
                handle,
                Arc::new(std::sync::atomic::AtomicBool::new(false)),
            )
        });
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(b"POST /x HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 2\r\nExpect: 100-continue\r\n\r\n").unwrap();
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
