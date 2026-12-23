//! HTTP client for the supervisor on `127.0.0.1:<port>` (default 41729).
//!
//! The page never calls the server itself: `server/kafkatts/guard.py` refuses a browser on every route
//! but `GET /health`. Every call goes through a Tauri command and this client, which sends what the guard
//! lets through: `Host: 127.0.0.1`, `Content-Type: application/json` on every POST, and no `Origin` or
//! `Sec-Fetch-*` headers. It is a small blocking HTTP/1.1 client on `std::net` so that the request on the
//! wire is exactly the one written here (a test reads it back byte for byte).

use std::fmt;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream};
use std::time::{Duration, Instant};

use serde_json::Value;

/// The supervisor's port when the registry does not say otherwise (`HKLM\SOFTWARE\KafkaTTS\Port`).
pub const DEFAULT_PORT: u16 = 41729;

/// How long `/health` may take: the WPF app's probe waits 450 ms.
pub const HEALTH_TIMEOUT: Duration = Duration::from_millis(450);

/// Every other call, unless the caller asks for longer (up to [`MAX_TIMEOUT`]).
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(3);

/// The longest any call may take (a Hugging Face search goes out to the internet).
pub const MAX_TIMEOUT: Duration = Duration::from_secs(30);

/// The largest answer read (the model list and search results are a few kilobytes).
pub const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

const USER_AGENT: &str = "True-Kafka-TTS-App";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
        }
    }

    pub fn parse(text: &str) -> Option<Method> {
        match text.trim().to_ascii_uppercase().as_str() {
            "GET" => Some(Method::Get),
            "POST" => Some(Method::Post),
            _ => None,
        }
    }
}

/// The routes the app may call, as the supervisor serves them (`do_GET` and `do_POST` in
/// `server/kafkatts/supervisor.py`). `/speak` is not one: a test line is spoken through SAPI by the exe's
/// own speak mode, the way WoW speaks.
pub const GET_ROUTES: &[&str] = &[
    "/health",
    "/hardware",
    "/models",
    "/hf/search",
    "/hf/status",
    "/voice-settings",
];
pub const POST_ROUTES: &[&str] = &[
    "/model",
    "/model/delete",
    "/hf/download",
    "/hf/cancel",
    "/voice-settings",
    "/unload",
    "/wake",
];

#[derive(Debug)]
pub enum ApiError {
    /// The route is not one the app calls, or the path is malformed.
    Refused(String),
    /// Nothing listens on the port, or the connection failed.
    Connect(io::Error),
    /// The server did not answer in time.
    Timeout,
    /// The answer was not HTTP, was cut short, or was too long.
    BadResponse(String),
    /// The body was not JSON.
    Json(serde_json::Error),
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApiError::Refused(why) => write!(f, "refused: {why}"),
            ApiError::Connect(e) => write!(f, "the server is not reachable: {e}"),
            ApiError::Timeout => write!(f, "the server did not answer in time"),
            ApiError::BadResponse(why) => write!(f, "bad answer from the server: {why}"),
            ApiError::Json(e) => write!(f, "the server's answer is not JSON: {e}"),
        }
    }
}

impl std::error::Error for ApiError {}

impl From<serde_json::Error> for ApiError {
    fn from(e: serde_json::Error) -> Self {
        ApiError::Json(e)
    }
}

/// An answer: the status code and the body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

impl Response {
    pub fn json(&self) -> Result<Value, ApiError> {
        Ok(serde_json::from_slice(&self.body)?)
    }
}

/// Whether `path` (with an optional query) is a route the app may call with `method`.
pub fn route_allowed(method: Method, path: &str) -> bool {
    if !path_is_clean(path) {
        return false;
    }
    let route = path.split('?').next().unwrap_or("");
    match method {
        Method::Get => GET_ROUTES.contains(&route),
        Method::Post => POST_ROUTES.contains(&route) && !path.contains('?'),
    }
}

/// A request target that cannot break out of the request line: starts with `/`, printable ASCII, no
/// spaces, no `#`, at most 2 KB.
fn path_is_clean(path: &str) -> bool {
    path.starts_with('/') && path.len() <= 2048 && path.bytes().all(|b| b.is_ascii_graphic() && b != b'#')
}

/// The client for one port, or (R2, `Transport` pipe) the server's named pipe.
#[derive(Debug, Clone, Copy)]
pub struct Client {
    port: u16,
    /// The pipe requests go over while the server serves it (TCP then answers only `GET /health`).
    pipe: Option<&'static str>,
}

impl Default for Client {
    fn default() -> Self {
        Client::new(DEFAULT_PORT)
    }
}

impl Client {
    pub fn new(port: u16) -> Self {
        Client { port, pipe: None }
    }

    /// Requests over the pipe `name` (Windows), which only the signed-in user's processes can open. When no server
    /// serves it (the Python one had to step in for the Rust one, or the setting is newer than the server), or it does
    /// not open, over the port, which is there for every account on the PC: so only to a server that runs as this user.
    pub fn with_pipe(self, name: &'static str) -> Self {
        Client {
            pipe: Some(name),
            ..self
        }
    }

    pub fn pipe(&self) -> Option<&'static str> {
        self.pipe
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// `GET /health` as JSON, or `None` when nothing answers in time, the answer is not a 2xx or not
    /// JSON (the app shows "Server offline"). The same as `Get-LiveHealth`, whose `GetResponse()` throws
    /// on any status but 2xx.
    pub fn health(&self) -> Option<Value> {
        let resp = self.request(Method::Get, "/health", None, HEALTH_TIMEOUT).ok()?;
        if !(200..300).contains(&resp.status) {
            return None;
        }
        resp.json().ok()
    }

    /// `GET path` and its JSON.
    pub fn get_json(&self, path: &str, timeout: Duration) -> Result<(u16, Value), ApiError> {
        let resp = self.request(Method::Get, path, None, timeout)?;
        Ok((resp.status, resp.json()?))
    }

    /// `POST path` with a JSON body, and the JSON answer.
    pub fn post_json(&self, path: &str, body: &Value, timeout: Duration) -> Result<(u16, Value), ApiError> {
        let raw = serde_json::to_vec(body)?;
        let resp = self.request(Method::Post, path, Some(&raw), timeout)?;
        Ok((resp.status, resp.json()?))
    }

    /// One request on its own connection. Only the routes in [`GET_ROUTES`] and [`POST_ROUTES`] are sent.
    /// A POST always carries a body (`{}` when none is given), as JSON.
    pub fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<Response, ApiError> {
        if !route_allowed(method, path) {
            return Err(ApiError::Refused(format!(
                "{} {path} is not a route the app calls",
                method.as_str()
            )));
        }
        let timeout = timeout.clamp(Duration::from_millis(50), MAX_TIMEOUT);
        let deadline = Instant::now() + timeout;
        let request = build_request(method, path, body);

        #[cfg(windows)]
        if let Some(name) = self.pipe {
            use crate::win::{owner, pipe};
            return match pipe::connect(name, timeout) {
                Ok(pipe) => exchange(pipe, &request, deadline),
                Err(no_pipe) => {
                    // Both reasons, for the log
                    let neither = |kind, why: String| {
                        ApiError::Connect(io::Error::new(
                            kind,
                            format!("{no_pipe}, and port {}: {why}", self.port),
                        ))
                    };
                    let stream = self.connect(deadline).map_err(|e| match e {
                        ApiError::Connect(e) => neither(e.kind(), e.to_string()),
                        late => late,
                    })?;
                    owner::peer_is_mine(&stream).map_err(|why| {
                        neither(
                            io::ErrorKind::PermissionDenied,
                            format!("its server is not this user's: {why}"),
                        )
                    })?;
                    exchange(stream, &request, deadline)
                }
            };
        }
        exchange(self.connect(deadline)?, &request, deadline)
    }

    fn connect(&self, deadline: Instant) -> Result<TcpStream, ApiError> {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ApiError::Timeout);
        }
        let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.port));
        let stream = TcpStream::connect_timeout(&addr, left).map_err(|e| match e.kind() {
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => ApiError::Timeout,
            _ => ApiError::Connect(e),
        })?;
        let _ = stream.set_nodelay(true);
        Ok(stream)
    }
}

/// Sends `request` and reads the answer, every read and write within `deadline`.
fn exchange(mut stream: impl Read + Write + Timed, request: &[u8], deadline: Instant) -> Result<Response, ApiError> {
    set_timeouts(&stream, deadline)?;
    stream.write_all(request).map_err(io_error)?;
    let mut raw = Vec::with_capacity(4096);
    let mut buf = [0u8; 16 * 1024];
    loop {
        set_timeouts(&stream, deadline)?;
        let n = match stream.read(&mut buf) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            // A server that closes right after its answer can reset the socket on Windows.
            Err(e) if e.kind() == io::ErrorKind::ConnectionReset && !raw.is_empty() => 0,
            Err(e) => return Err(io_error(e)),
        };
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..n]);
        if raw.len() > MAX_RESPONSE_BYTES {
            return Err(ApiError::BadResponse("answer too long".into()));
        }
        // Done as soon as the whole body is in (or the answer is bad), without waiting for a close.
        if let Some(result) = parse_response(&raw, false) {
            return result;
        }
    }
    match parse_response(&raw, true) {
        Some(result) => result,
        None => Err(ApiError::BadResponse(
            "the connection closed before a full answer".into(),
        )),
    }
}

/// The request exactly as it goes on the wire.
pub fn build_request(method: Method, path: &str, body: Option<&[u8]>) -> Vec<u8> {
    let mut head = format!(
        "{} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nUser-Agent: {USER_AGENT}\r\nAccept: application/json\r\nConnection: close\r\n",
        method.as_str()
    );
    let body: &[u8] = match (method, body) {
        (Method::Post, None) => b"{}",
        (_, Some(b)) => b,
        (Method::Get, None) => b"",
    };
    if method == Method::Post {
        head.push_str("Content-Type: application/json\r\n");
    }
    if method == Method::Post || !body.is_empty() {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    head.push_str("\r\n");
    let mut out = head.into_bytes();
    out.extend_from_slice(body);
    out
}

/// A connection whose reads and writes can be given a deadline.
trait Timed {
    fn set_read_timeout(&self, t: Option<Duration>) -> io::Result<()>;
    fn set_write_timeout(&self, t: Option<Duration>) -> io::Result<()>;
}

impl Timed for TcpStream {
    fn set_read_timeout(&self, t: Option<Duration>) -> io::Result<()> {
        TcpStream::set_read_timeout(self, t)
    }
    fn set_write_timeout(&self, t: Option<Duration>) -> io::Result<()> {
        TcpStream::set_write_timeout(self, t)
    }
}

#[cfg(windows)]
impl Timed for crate::win::pipe::Pipe {
    fn set_read_timeout(&self, t: Option<Duration>) -> io::Result<()> {
        crate::server::http::Duplex::set_read_timeout(self, t)
    }
    fn set_write_timeout(&self, t: Option<Duration>) -> io::Result<()> {
        crate::server::http::Duplex::set_write_timeout(self, t)
    }
}

fn set_timeouts(stream: &impl Timed, deadline: Instant) -> Result<(), ApiError> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(ApiError::Timeout);
    }
    stream.set_read_timeout(Some(left)).map_err(io_error)?;
    stream.set_write_timeout(Some(left)).map_err(io_error)?;
    Ok(())
}

fn io_error(e: io::Error) -> ApiError {
    match e.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => ApiError::Timeout,
        _ => ApiError::Connect(e),
    }
}

/// Parses an HTTP/1.x answer. `None` while more bytes are needed; with `closed` (the server hung up) a
/// body without a length runs to the end, and anything short is an error.
fn parse_response(mut raw: &[u8], closed: bool) -> Option<Result<Response, ApiError>> {
    // An interim answer (100 Continue, 1xx) comes before the real one: skip its head.
    while raw.starts_with(b"HTTP/1.") && raw.get(9) == Some(&b'1') {
        match find(raw, b"\r\n\r\n") {
            Some(end) => raw = &raw[end + 4..],
            None => return closed.then(|| Err(ApiError::BadResponse("no complete header".into()))),
        }
    }
    let Some(head_end) = find(raw, b"\r\n\r\n") else {
        return closed.then(|| Err(ApiError::BadResponse("no complete header".into())));
    };
    let head = match std::str::from_utf8(&raw[..head_end]) {
        Ok(h) => h,
        Err(_) => return Some(Err(ApiError::BadResponse("header is not text".into()))),
    };
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let mut parts = status_line.splitn(3, ' ');
    let version = parts.next().unwrap_or("");
    let status = parts.next().and_then(|s| s.parse::<u16>().ok());
    let Some(status) = status.filter(|_| version.starts_with("HTTP/1.")) else {
        return Some(Err(ApiError::BadResponse(format!(
            "not an HTTP answer: {status_line:.60}"
        ))));
    };

    let mut length: Option<usize> = None;
    let mut chunked = false;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-length") {
            match value.parse::<usize>() {
                Ok(n) if value.bytes().all(|b| b.is_ascii_digit()) && n <= MAX_RESPONSE_BYTES => length = Some(n),
                _ => return Some(Err(ApiError::BadResponse("bad Content-Length".into()))),
            }
        } else if name.eq_ignore_ascii_case("transfer-encoding") && value.to_ascii_lowercase().contains("chunked") {
            chunked = true;
        }
    }

    let rest = &raw[head_end + 4..];
    if chunked {
        return match dechunk(rest) {
            Some(Ok(body)) => Some(Ok(Response { status, body })),
            Some(Err(why)) => Some(Err(ApiError::BadResponse(why))),
            None if closed => Some(Err(ApiError::BadResponse("chunked body cut short".into()))),
            None => None,
        };
    }
    match length {
        Some(n) if rest.len() >= n => Some(Ok(Response {
            status,
            body: rest[..n].to_vec(),
        })),
        Some(_) if closed => Some(Err(ApiError::BadResponse("body cut short".into()))),
        Some(_) => None,
        None if closed || status == 204 || status == 304 => Some(Ok(Response {
            status,
            body: if closed { rest.to_vec() } else { Vec::new() },
        })),
        None => None,
    }
}

/// A chunked body: `None` until the last chunk is in.
fn dechunk(mut rest: &[u8]) -> Option<Result<Vec<u8>, String>> {
    let mut body = Vec::new();
    loop {
        let line_end = find(rest, b"\r\n")?;
        let size_text = std::str::from_utf8(&rest[..line_end]).ok()?;
        let size_text = size_text.split(';').next().unwrap_or("").trim();
        let size = match usize::from_str_radix(size_text, 16) {
            Ok(n) if n <= MAX_RESPONSE_BYTES - body.len() => n,
            Ok(_) => return Some(Err("answer too long".into())),
            Err(_) => return Some(Err(format!("bad chunk size {size_text:.20}"))),
        };
        rest = &rest[line_end + 2..];
        if size == 0 {
            return Some(Ok(body));
        }
        // The chunk and its CRLF (size is at most MAX_RESPONSE_BYTES, so this cannot overflow).
        if rest.len() < size + 2 {
            return None;
        }
        if &rest[size..size + 2] != b"\r\n" {
            return Some(Err("chunk without its CRLF".into()));
        }
        body.extend_from_slice(&rest[..size]);
        rest = &rest[size + 2..];
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread;

    /// A one-shot server on a free loopback port: it reads one request (head and body), sends it back
    /// through the channel, and answers with `reply`.
    fn one_shot(reply: &'static [u8]) -> (u16, mpsc::Receiver<Vec<u8>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            sock.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let n = sock.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&buf[..n]);
                if let Some(end) = find(&got, b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&got[..end]).to_ascii_lowercase();
                    let len = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .map(|v| v.trim().parse::<usize>().unwrap())
                        .unwrap_or(0);
                    if got.len() >= end + 4 + len {
                        break;
                    }
                }
            }
            sock.write_all(reply).unwrap();
            tx.send(got).unwrap();
        });
        (port, rx)
    }

    fn header_names(request: &str) -> Vec<String> {
        request
            .split("\r\n\r\n")
            .next()
            .unwrap()
            .lines()
            .skip(1)
            .map(|l| l.split(':').next().unwrap().trim().to_ascii_lowercase())
            .collect()
    }

    #[test]
    fn post_sends_exactly_the_guard_safe_request() {
        let (port, rx) =
            one_shot(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\n\r\n{\"ok\":true}");
        let client = Client::new(port);
        let (status, answer) = client
            .post_json("/model", &serde_json::json!({"id": "luxtts"}), Duration::from_secs(5))
            .unwrap();
        assert_eq!(status, 200);
        assert_eq!(answer, serde_json::json!({"ok": true}));

        let request = String::from_utf8(rx.recv().unwrap()).unwrap();
        assert_eq!(
            request,
            "POST /model HTTP/1.1\r\n\
             Host: 127.0.0.1\r\n\
             User-Agent: True-Kafka-TTS-App\r\n\
             Accept: application/json\r\n\
             Connection: close\r\n\
             Content-Type: application/json\r\n\
             Content-Length: 15\r\n\
             \r\n\
             {\"id\":\"luxtts\"}"
        );
        for name in header_names(&request) {
            assert!(
                name != "origin" && !name.starts_with("sec-fetch"),
                "browser header {name}"
            );
        }
    }

    #[test]
    fn get_health_has_no_body_and_no_browser_headers() {
        let (port, rx) = one_shot(
            b"HTTP/1.0 200 OK\r\nServer: BaseHTTP/0.6 Python/3.12\r\nContent-Type: application/json\r\nContent-Length: 17\r\n\r\n{\"state\":\"ready\"}",
        );
        let health = Client::new(port).health().expect("an answer");
        assert_eq!(health["state"], "ready");

        let request = String::from_utf8(rx.recv().unwrap()).unwrap();
        assert_eq!(
            request,
            "GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nUser-Agent: True-Kafka-TTS-App\r\nAccept: application/json\r\nConnection: close\r\n\r\n"
        );
        let names = header_names(&request);
        assert!(
            !names
                .iter()
                .any(|n| n == "origin" || n.starts_with("sec-fetch") || n == "content-type")
        );
    }

    #[test]
    fn post_without_a_body_sends_an_empty_json_object() {
        let (port, rx) = one_shot(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
        let resp = Client::new(port)
            .request(Method::Post, "/unload", None, Duration::from_secs(5))
            .unwrap();
        assert_eq!(resp.status, 200);
        let request = String::from_utf8(rx.recv().unwrap()).unwrap();
        assert!(request.contains("\r\nContent-Type: application/json\r\n"));
        assert!(request.ends_with("Content-Length: 2\r\n\r\n{}"), "{request}");
    }

    #[test]
    fn a_refusal_is_passed_on_with_its_status() {
        let (port, _rx) = one_shot(
            b"HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: 30\r\n\r\n{\"ok\":false,\"error\":\"refused\"}",
        );
        let (status, body) = Client::new(port).get_json("/models", Duration::from_secs(5)).unwrap();
        assert_eq!(status, 403);
        assert_eq!(body["ok"], false);
    }

    #[test]
    fn chunked_and_close_delimited_bodies_are_read() {
        let (port, _rx) =
            one_shot(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\n{\"a\":\r\n3\r\n12}\r\n0\r\n\r\n");
        let (_, v) = Client::new(port)
            .get_json("/hf/status", Duration::from_secs(5))
            .unwrap();
        assert_eq!(v, serde_json::json!({"a": 12}));

        let (port, _rx) = one_shot(b"HTTP/1.0 200 OK\r\n\r\n{\"b\":1}");
        let (_, v) = Client::new(port)
            .get_json("/voice-settings", Duration::from_secs(5))
            .unwrap();
        assert_eq!(v, serde_json::json!({"b": 1}));
    }

    #[test]
    fn nothing_listening_is_offline() {
        let port = {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        assert!(Client::new(port).health().is_none());
        assert!(matches!(
            Client::new(port).get_json("/models", Duration::from_millis(300)),
            Err(ApiError::Connect(_) | ApiError::Timeout)
        ));
    }

    #[test]
    fn a_silent_server_times_out() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let hold = thread::spawn(move || {
            let (sock, _) = listener.accept().unwrap();
            thread::sleep(Duration::from_millis(900));
            drop(sock);
        });
        let started = Instant::now();
        let result = Client::new(port).get_json("/models", Duration::from_millis(250));
        assert!(matches!(result, Err(ApiError::Timeout)), "{result:?}");
        assert!(started.elapsed() < Duration::from_millis(800));
        hold.join().unwrap();
    }

    #[test]
    fn only_the_app_routes_are_sent() {
        assert!(route_allowed(Method::Get, "/health"));
        assert!(route_allowed(Method::Get, "/hf/search?q=kafka&limit=15"));
        assert!(route_allowed(Method::Post, "/model/delete"));
        assert!(route_allowed(Method::Post, "/voice-settings"));
        assert!(!route_allowed(Method::Post, "/speak"));
        assert!(!route_allowed(Method::Get, "/speak"));
        assert!(!route_allowed(Method::Post, "/health"));
        assert!(!route_allowed(Method::Get, "health"));
        assert!(!route_allowed(Method::Get, "/health HTTP/1.1\r\nOrigin: x"));
        assert!(!route_allowed(Method::Get, "/health\r\nOrigin:x"));
        assert!(!route_allowed(Method::Get, "/models#x"));
        assert!(!route_allowed(Method::Post, "/model?id=x"));
        assert!(matches!(
            Client::new(1).request(Method::Post, "/speak", None, DEFAULT_TIMEOUT),
            Err(ApiError::Refused(_))
        ));
    }

    #[test]
    fn health_is_offline_unless_2xx() {
        let (port, _rx) =
            one_shot(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 30\r\n\r\n{\"ok\":false,\"error\":\"refused\"}");
        assert!(Client::new(port).health().is_none());
        let (port, _rx) = one_shot(b"HTTP/1.1 404 Not Found\r\nContent-Length: 2\r\n\r\n{}");
        assert!(Client::new(port).health().is_none());
        let (port, _rx) = one_shot(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello");
        assert!(Client::new(port).health().is_none());
    }

    #[test]
    fn hostile_answers_are_errors_not_panics() {
        for raw in [
            &b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nffffffffffffffff\r\nx"[..],
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n10000000000000000\r\nx",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nabXY0\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nContent-Length: +2\r\n\r\n{}",
            b"HTTP/1.1 200 OK\r\nContent-Length: 99999999999\r\n\r\n{}",
        ] {
            assert!(
                matches!(parse_response(raw, false), Some(Err(ApiError::BadResponse(_)))),
                "{}",
                String::from_utf8_lossy(raw)
            );
        }
    }

    #[test]
    fn an_interim_answer_is_skipped() {
        let raw = b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}";
        assert_eq!(
            parse_response(raw, false).unwrap().unwrap(),
            Response {
                status: 200,
                body: b"{}".to_vec()
            }
        );
        assert!(parse_response(b"HTTP/1.1 100 Continue\r\n\r\n", false).is_none());
    }

    #[test]
    fn partial_answers_wait_for_more() {
        assert!(parse_response(b"HTTP/1.1 200 OK\r\nContent-Len", false).is_none());
        assert!(parse_response(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n{}", false).is_none());
        assert!(matches!(
            parse_response(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n{}", true),
            Some(Err(ApiError::BadResponse(_)))
        ));
        assert!(matches!(
            parse_response(b"SSH-2.0-x\r\n\r\n", true),
            Some(Err(ApiError::BadResponse(_)))
        ));
    }
}
