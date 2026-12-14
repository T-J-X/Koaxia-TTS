//! A small blocking HTTP `GET` for Hugging Face (search, a model's details and its files), in place of the
//! Python supervisor's `urllib.request.urlopen`. It sends `User-Agent: True-Kafka-TTS`, follows redirects (a
//! file's `resolve` URL redirects to a CDN) and hands back the status and a streaming body.
//!
//! On Windows it is WinHTTP: the system proxy, TLS and redirects come with it, for `https://` and `http://`
//! alike. Elsewhere (the Linux tests) it speaks plain `http://` over a `TcpStream` (Content-Length, chunked or
//! read-to-close bodies, up to [`MAX_REDIRECTS`] redirects), and `https://` is an error: there is no TLS here.

use std::fmt;
use std::io::{self, Read};
use std::time::Duration;

/// The `User-Agent` every request sends (the Python supervisor's).
pub const USER_AGENT: &str = "True-Kafka-TTS";
/// How many redirects the plain HTTP client follows (WinHTTP keeps its own limit).
pub const MAX_REDIRECTS: usize = 5;

/// Why a request got no answer. An answer with an error status is not an error here: see [`Response`].
#[derive(Debug)]
pub enum HttpError {
    /// Not an `http://` or `https://` URL this client can read.
    InvalidUrl(String),
    /// `https://` without WinHTTP: this build has no TLS.
    HttpsNeedsWindows,
    /// No answer in time.
    Timeout,
    /// The host could not be reached, or the connection broke.
    Connect(String),
    /// The answer was not HTTP this client understands.
    Protocol(String),
    /// More than [`MAX_REDIRECTS`] redirects.
    TooManyRedirects,
}

impl HttpError {
    /// The Python exception type `urlopen` raises for the same failure, for texts such as
    /// `f"{type(exc).__name__}: {exc}"`.
    pub fn python_type(&self) -> &'static str {
        match self {
            HttpError::InvalidUrl(_) => "ValueError",
            HttpError::Timeout => "TimeoutError",
            HttpError::TooManyRedirects => "HTTPError",
            _ => "URLError",
        }
    }
}

impl fmt::Display for HttpError {
    /// The words `str(exc)` gives for the Python exception, as near as they can be.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HttpError::InvalidUrl(url) => write!(f, "unknown url type: '{url}'"),
            HttpError::HttpsNeedsWindows => {
                write!(f, "<urlopen error HTTPS downloads need Windows>")
            }
            HttpError::Timeout => write!(f, "timed out"),
            HttpError::Connect(why) | HttpError::Protocol(why) => {
                write!(f, "<urlopen error {why}>")
            }
            HttpError::TooManyRedirects => write!(
                f,
                "HTTP Error 302: The HTTP server returned a redirect error that would lead to an infinite loop."
            ),
        }
    }
}

impl std::error::Error for HttpError {}

/// An answer: its status (after redirects) and its body, read as it arrives.
pub struct Response {
    status: u16,
    reason: String,
    body: Box<dyn Read + Send>,
}

impl Response {
    /// The HTTP status code.
    pub fn status(&self) -> u16 {
        self.status
    }

    /// The reason phrase (the server's, or the standard one for the code).
    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// A 2xx status: what `urlopen` returns without raising `HTTPError`.
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// `str(HTTPError)` for this answer: `HTTP Error 404: Not Found`.
    pub fn error_text(&self) -> String {
        format!("HTTP Error {}: {}", self.status, self.reason)
    }

    /// The whole body as text (invalid UTF-8 replaced, as `decode("utf-8", "replace")` does).
    pub fn text(&mut self) -> io::Result<String> {
        let mut bytes = Vec::new();
        self.body.read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// The body, read as it arrives.
    pub fn into_body(self) -> Box<dyn Read + Send> {
        self.body
    }
}

impl Read for Response {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.body.read(buf)
    }
}

impl fmt::Debug for Response {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Response")
            .field("status", &self.status)
            .field("reason", &self.reason)
            .finish_non_exhaustive()
    }
}

/// `GET url`, following redirects, with `timeout` for connecting and for each read.
pub fn get(url: &str, timeout: Duration) -> Result<Response, HttpError> {
    #[cfg(windows)]
    {
        winhttp::get(url, timeout)
    }
    #[cfg(not(windows))]
    {
        tcp::get(url, timeout)
    }
}

/// The standard reason phrase for `code` (Python's `http.client.responses`).
pub fn reason_phrase(code: u16) -> &'static str {
    match code {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        206 => "Partial Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "",
    }
}

/// A URL split for a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Url {
    pub secure: bool,
    /// The host name or address (an IPv6 address without its brackets).
    pub host: String,
    pub port: u16,
    /// The path and query, never empty (`/` at least), without the fragment.
    pub target: String,
}

impl Url {
    /// `scheme://host[:port]`, the port only when it is not the scheme's own.
    pub fn origin(&self) -> String {
        let scheme = if self.secure { "https" } else { "http" };
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        let default_port = if self.secure { 443 } else { 80 };
        if self.port == default_port {
            format!("{scheme}://{host}")
        } else {
            format!("{scheme}://{host}:{}", self.port)
        }
    }

    /// The `Host` header's value.
    #[cfg_attr(windows, allow(dead_code))]
    pub fn host_header(&self) -> String {
        let origin = self.origin();
        origin[origin.find("://").map_or(0, |at| at + 3)..].to_string()
    }
}

/// Splits an `http://` or `https://` URL.
pub(crate) fn parse_url(url: &str) -> Result<Url, HttpError> {
    let invalid = || HttpError::InvalidUrl(url.to_string());
    let trimmed = url.trim();
    let (secure, rest) = match trimmed.find("://") {
        Some(at) if trimmed[..at].eq_ignore_ascii_case("http") => (false, &trimmed[at + 3..]),
        Some(at) if trimmed[..at].eq_ignore_ascii_case("https") => (true, &trimmed[at + 3..]),
        _ => return Err(invalid()),
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.is_empty() || authority.contains('@') {
        return Err(invalid());
    }
    let (host, port) = if let Some(after) = authority.strip_prefix('[') {
        let close = after.find(']').ok_or_else(invalid)?;
        let host = &after[..close];
        let port = match &after[close + 1..] {
            "" => None,
            p => Some(p.strip_prefix(':').ok_or_else(invalid)?),
        };
        (host, port)
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (authority, None),
        }
    };
    if host.is_empty() || host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(invalid());
    }
    let port = match port {
        None | Some("") => {
            if secure {
                443
            } else {
                80
            }
        }
        Some(p) => p.parse::<u16>().map_err(|_| invalid())?,
    };
    let tail = tail.split('#').next().unwrap_or("");
    let target = if tail.is_empty() {
        "/".to_string()
    } else if tail.starts_with('?') {
        format!("/{tail}")
    } else {
        tail.to_string()
    };
    if target.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(invalid());
    }
    Ok(Url {
        secure,
        host: host.to_string(),
        port,
        target,
    })
}

/// Where a redirect's `Location` points, from the URL that answered with it.
#[cfg_attr(windows, allow(dead_code))]
pub(crate) fn join_location(base: &Url, location: &str) -> String {
    let location = location.trim();
    let lower = location.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return location.to_string();
    }
    if let Some(rest) = location.strip_prefix("//") {
        let scheme = if base.secure { "https" } else { "http" };
        return format!("{scheme}://{rest}");
    }
    if location.starts_with('/') {
        return format!("{}{location}", base.origin());
    }
    let path = base.target.split('?').next().unwrap_or("/");
    let dir = &path[..path.rfind('/').map_or(0, |at| at + 1)];
    let dir = if dir.is_empty() { "/" } else { dir };
    format!("{}{dir}{location}", base.origin())
}

/// The plain HTTP client (no TLS): `http://` only.
#[cfg(any(not(windows), test))]
#[cfg_attr(windows, allow(dead_code))]
mod tcp {
    use std::io::{self, BufRead, BufReader, Read, Write};
    use std::net::{TcpStream, ToSocketAddrs};
    use std::time::Duration;

    use super::{HttpError, MAX_REDIRECTS, Response, USER_AGENT, join_location, parse_url};

    const MAX_HEAD: usize = 64 * 1024;

    fn io_error(err: io::Error) -> HttpError {
        match err.kind() {
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => HttpError::Timeout,
            _ => HttpError::Connect(err.to_string()),
        }
    }

    pub fn get(url: &str, timeout: Duration) -> Result<Response, HttpError> {
        let mut current = url.to_string();
        for _ in 0..=MAX_REDIRECTS {
            let u = parse_url(&current)?;
            if u.secure {
                return Err(HttpError::HttpsNeedsWindows);
            }
            let stream = connect(&u.host, u.port, timeout)?;
            stream.set_read_timeout(Some(timeout)).map_err(io_error)?;
            stream.set_write_timeout(Some(timeout)).map_err(io_error)?;
            let request = format!(
                "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {USER_AGENT}\r\nAccept: */*\r\n\
                 Accept-Encoding: identity\r\nConnection: close\r\n\r\n",
                u.target,
                u.host_header()
            );
            (&stream).write_all(request.as_bytes()).map_err(io_error)?;
            let mut reader = BufReader::new(stream);
            let head = read_head(&mut reader)?;
            if matches!(head.status, 301 | 302 | 303 | 307 | 308)
                && let Some(location) = head.header("location")
            {
                current = join_location(&u, location);
                continue;
            }
            let reason = if head.reason.is_empty() {
                super::reason_phrase(head.status).to_string()
            } else {
                head.reason.clone()
            };
            let chunked = head
                .header("transfer-encoding")
                .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
            let body: Box<dyn Read + Send> = if chunked {
                Box::new(Chunked::new(reader))
            } else if let Some(len) = head.header("content-length") {
                let len: u64 = len
                    .trim()
                    .parse()
                    .map_err(|_| HttpError::Protocol(format!("bad Content-Length '{len}'")))?;
                Box::new(Fixed {
                    inner: reader,
                    left: len,
                })
            } else {
                Box::new(reader)
            };
            return Ok(Response {
                status: head.status,
                reason,
                body,
            });
        }
        Err(HttpError::TooManyRedirects)
    }

    fn connect(host: &str, port: u16, timeout: Duration) -> Result<TcpStream, HttpError> {
        let addrs = (host, port).to_socket_addrs().map_err(io_error)?;
        let mut last = None;
        for addr in addrs {
            match TcpStream::connect_timeout(&addr, timeout) {
                Ok(stream) => return Ok(stream),
                Err(err) => last = Some(err),
            }
        }
        Err(last.map_or_else(
            || HttpError::Connect(format!("no address for {host}")),
            io_error,
        ))
    }

    pub(super) struct Head {
        pub status: u16,
        pub reason: String,
        pub headers: Vec<(String, String)>,
    }

    impl Head {
        pub fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        }
    }

    fn read_line<R: BufRead>(reader: &mut R, budget: &mut usize) -> Result<String, HttpError> {
        let mut line = Vec::new();
        let n = reader
            .take(*budget as u64 + 1)
            .read_until(b'\n', &mut line)
            .map_err(io_error)?;
        if n > *budget {
            return Err(HttpError::Protocol(
                "the answer's headers are too long".into(),
            ));
        }
        *budget -= n;
        if n == 0 {
            return Err(HttpError::Protocol(
                "Remote end closed connection without response".into(),
            ));
        }
        while matches!(line.last(), Some(b'\n' | b'\r')) {
            line.pop();
        }
        Ok(String::from_utf8_lossy(&line).into_owned())
    }

    /// The status line and headers (an interim `100 Continue` skipped).
    pub(super) fn read_head<R: BufRead>(reader: &mut R) -> Result<Head, HttpError> {
        let mut budget = MAX_HEAD;
        loop {
            let status_line = read_line(reader, &mut budget)?;
            let mut parts = status_line.splitn(3, ' ');
            let version = parts.next().unwrap_or("");
            let code = parts.next().unwrap_or("");
            if !version.starts_with("HTTP/") {
                return Err(HttpError::Protocol(format!(
                    "bad status line '{status_line}'"
                )));
            }
            let status: u16 = code
                .parse()
                .map_err(|_| HttpError::Protocol(format!("bad status line '{status_line}'")))?;
            let reason = parts.next().unwrap_or("").trim().to_string();
            let mut headers = Vec::new();
            loop {
                let line = read_line(reader, &mut budget)?;
                if line.is_empty() {
                    break;
                }
                if let Some((k, v)) = line.split_once(':') {
                    headers.push((k.trim().to_string(), v.trim().to_string()));
                }
            }
            if status == 100 {
                continue;
            }
            return Ok(Head {
                status,
                reason,
                headers,
            });
        }
    }

    /// A body of `Content-Length` bytes: ending early is an error (Python's `IncompleteRead`).
    pub(super) struct Fixed<R> {
        pub inner: R,
        pub left: u64,
    }

    impl<R: Read> Read for Fixed<R> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.left == 0 || buf.is_empty() {
                return Ok(0);
            }
            let want = buf
                .len()
                .min(usize::try_from(self.left).unwrap_or(usize::MAX));
            let n = self.inner.read(&mut buf[..want])?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    format!("IncompleteRead({} bytes missing)", self.left),
                ));
            }
            self.left -= n as u64;
            Ok(n)
        }
    }

    /// A `Transfer-Encoding: chunked` body.
    pub(super) struct Chunked<R> {
        inner: R,
        left: u64,
        done: bool,
    }

    impl<R: BufRead> Chunked<R> {
        pub fn new(inner: R) -> Self {
            Chunked {
                inner,
                left: 0,
                done: false,
            }
        }

        fn line(&mut self) -> io::Result<String> {
            let mut line = Vec::new();
            let n = (&mut self.inner).take(4096).read_until(b'\n', &mut line)?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "the chunked body ended early",
                ));
            }
            Ok(String::from_utf8_lossy(&line).trim().to_string())
        }
    }

    impl<R: BufRead> Read for Chunked<R> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.done || buf.is_empty() {
                return Ok(0);
            }
            if self.left == 0 {
                let line = self.line()?;
                let size = line.split(';').next().unwrap_or("").trim();
                self.left = u64::from_str_radix(size, 16).map_err(|_| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("bad chunk size '{size}'"),
                    )
                })?;
                if self.left == 0 {
                    // The trailers, up to the empty line.
                    while !self.line()?.is_empty() {}
                    self.done = true;
                    return Ok(0);
                }
            }
            let want = buf
                .len()
                .min(usize::try_from(self.left).unwrap_or(usize::MAX));
            let n = self.inner.read(&mut buf[..want])?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "the chunked body ended early",
                ));
            }
            self.left -= n as u64;
            if self.left == 0 {
                // The CRLF after the chunk's data.
                self.line()?;
            }
            Ok(n)
        }
    }
}

/// WinHTTP: the system proxy, TLS and redirects.
#[cfg(windows)]
mod winhttp {
    use std::ffi::c_void;
    use std::io::{self, Read};
    use std::time::Duration;

    use windows::Win32::Networking::WinHttp::{
        ERROR_WINHTTP_TIMEOUT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
        WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData,
        WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    };
    use windows::core::{HRESULT, HSTRING, PCWSTR};

    use super::{HttpError, Response, USER_AGENT, parse_url, reason_phrase};

    /// A WinHTTP handle, closed when dropped.
    struct Handle(*mut c_void);

    // SAFETY: WinHTTP handles may be used from any thread; each is used by one thread at a time here.
    unsafe impl Send for Handle {}

    impl Handle {
        fn new(raw: *mut c_void) -> Result<Handle, HttpError> {
            if raw.is_null() {
                Err(last_error())
            } else {
                Ok(Handle(raw))
            }
        }
    }

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: the handle is open and owned by this value alone.
            let _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }

    fn last_error() -> HttpError {
        win_error(&windows::core::Error::from_thread())
    }

    fn win_error(err: &windows::core::Error) -> HttpError {
        if err.code() == HRESULT::from_win32(ERROR_WINHTTP_TIMEOUT) {
            return HttpError::Timeout;
        }
        let code = err.code().0 as u32 & 0xFFFF;
        let message = err.message();
        if message.trim().is_empty() {
            HttpError::Connect(format!("WinHTTP error {code}"))
        } else {
            HttpError::Connect(format!("WinHTTP error {code}: {}", message.trim()))
        }
    }

    /// The body: the request handle, with its connection and session (dropped in this order).
    struct Body {
        request: Handle,
        _connect: Handle,
        _session: Handle,
    }

    impl Read for Body {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
            let mut read: u32 = 0;
            // SAFETY: WinHTTP writes at most `len` bytes into `buf`, which outlives the call.
            unsafe { WinHttpReadData(self.request.0, buf.as_mut_ptr().cast(), len, &mut read) }
                .map_err(|err| match win_error(&err) {
                    HttpError::Timeout => io::Error::new(io::ErrorKind::TimedOut, "timed out"),
                    other => io::Error::other(other.to_string()),
                })?;
            Ok(read as usize)
        }
    }

    pub fn get(url: &str, timeout: Duration) -> Result<Response, HttpError> {
        let u = parse_url(url)?;
        let agent = HSTRING::from(USER_AGENT);
        // SAFETY: the strings outlive the calls; each handle is checked and closed by `Handle`.
        unsafe {
            let mut session = WinHttpOpen(
                &agent,
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            );
            if session.is_null() {
                // Before Windows 8.1: the proxy from `netsh winhttp`.
                session = WinHttpOpen(
                    &agent,
                    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                    PCWSTR::null(),
                    PCWSTR::null(),
                    0,
                );
            }
            let session = Handle::new(session)?;
            let ms = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
            WinHttpSetTimeouts(session.0, ms, ms, ms, ms).map_err(|e| win_error(&e))?;
            let connect = Handle::new(WinHttpConnect(
                session.0,
                &HSTRING::from(u.host.as_str()),
                u.port,
                0,
            ))?;
            let flags = if u.secure {
                WINHTTP_FLAG_SECURE
            } else {
                WINHTTP_OPEN_REQUEST_FLAGS(0)
            };
            let request = Handle::new(WinHttpOpenRequest(
                connect.0,
                &HSTRING::from("GET"),
                &HSTRING::from(u.target.as_str()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                flags,
            ))?;
            WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(|e| win_error(&e))?;
            WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(|e| win_error(&e))?;
            let mut status: u32 = 0;
            let mut size = size_of::<u32>() as u32;
            WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&raw mut status).cast()),
                &mut size,
                std::ptr::null_mut(),
            )
            .map_err(|e| win_error(&e))?;
            let status = u16::try_from(status)
                .map_err(|_| HttpError::Protocol(format!("bad status {status}")))?;
            Ok(Response {
                status,
                reason: reason_phrase(status).to_string(),
                body: Box::new(Body {
                    request,
                    _connect: connect,
                    _session: session,
                }),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufReader, Cursor, Read, Write};
    use std::net::TcpListener;

    #[test]
    fn parses_urls() {
        let u = parse_url("https://huggingface.co/api/models?limit=5").unwrap();
        assert!(u.secure);
        assert_eq!(u.host, "huggingface.co");
        assert_eq!(u.port, 443);
        assert_eq!(u.target, "/api/models?limit=5");
        assert_eq!(u.origin(), "https://huggingface.co");

        let u = parse_url("http://127.0.0.1:8123").unwrap();
        assert!(!u.secure);
        assert_eq!(
            (u.host.as_str(), u.port, u.target.as_str()),
            ("127.0.0.1", 8123, "/")
        );
        assert_eq!(u.host_header(), "127.0.0.1:8123");

        let u = parse_url("HTTP://[::1]:81/x#frag").unwrap();
        assert_eq!(
            (u.host.as_str(), u.port, u.target.as_str()),
            ("::1", 81, "/x")
        );
        assert_eq!(u.origin(), "http://[::1]:81");

        for bad in [
            "ftp://x/",
            "huggingface.co/x",
            "http:///x",
            "http://u@h/",
            "http://h:99999/",
            "http://h/a b",
        ] {
            assert!(
                matches!(parse_url(bad), Err(HttpError::InvalidUrl(_))),
                "{bad}"
            );
        }
    }

    #[test]
    fn joins_redirect_locations() {
        let base = parse_url("http://127.0.0.1:5000/o/r/resolve/main/a/b.bin?x=1").unwrap();
        assert_eq!(
            join_location(&base, "https://cdn.example/f"),
            "https://cdn.example/f"
        );
        assert_eq!(
            join_location(&base, "//cdn.example/f"),
            "http://cdn.example/f"
        );
        assert_eq!(
            join_location(&base, "/cdn/f"),
            "http://127.0.0.1:5000/cdn/f"
        );
        assert_eq!(
            join_location(&base, "c.bin"),
            "http://127.0.0.1:5000/o/r/resolve/main/a/c.bin"
        );
    }

    #[test]
    fn error_texts_read_like_python() {
        assert_eq!(HttpError::Timeout.to_string(), "timed out");
        assert_eq!(
            HttpError::Connect("offline".into()).to_string(),
            "<urlopen error offline>"
        );
        assert_eq!(HttpError::Timeout.python_type(), "TimeoutError");
        assert_eq!(HttpError::Connect(String::new()).python_type(), "URLError");
    }

    #[test]
    fn reads_chunked_and_fixed_bodies() {
        let raw = b"4\r\nWiki\r\n5;ext=1\r\npedia\r\n0\r\nTrailer: x\r\n\r\n";
        let mut body = String::new();
        tcp::Chunked::new(BufReader::new(Cursor::new(&raw[..])))
            .read_to_string(&mut body)
            .unwrap();
        assert_eq!(body, "Wikipedia");

        let mut short = tcp::Fixed {
            inner: Cursor::new(b"abc".to_vec()),
            left: 5,
        };
        let mut out = Vec::new();
        assert!(short.read_to_end(&mut out).is_err());

        let mut exact = tcp::Fixed {
            inner: Cursor::new(b"abcdef".to_vec()),
            left: 4,
        };
        let mut out = Vec::new();
        exact.read_to_end(&mut out).unwrap();
        assert_eq!(out, b"abcd");
    }

    #[test]
    fn reads_the_head() {
        let raw = b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nX-A:  b \r\n\r\n";
        let head = tcp::read_head(&mut BufReader::new(Cursor::new(&raw[..]))).unwrap();
        assert_eq!(head.status, 404);
        assert_eq!(head.reason, "Not Found");
        assert_eq!(head.header("x-a"), Some("b"));
        assert_eq!(head.header("content-length"), Some("0"));
    }

    /// A one-shot server: answers each connection with the next canned answer, and records the requests.
    fn serve(answers: Vec<Vec<u8>>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for answer in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut head = String::new();
                loop {
                    let mut line = String::new();
                    std::io::BufRead::read_line(&mut reader, &mut line).unwrap();
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                    head.push_str(&line);
                }
                seen.push(head);
                stream.write_all(&answer).unwrap();
            }
            seen
        });
        (base, handle)
    }

    #[test]
    fn gets_over_plain_http_with_a_redirect() {
        let (base, server) = serve(vec![
            b"HTTP/1.1 302 Found\r\nLocation: /cdn/file\r\nContent-Length: 0\r\n\r\n".to_vec(),
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n"
                .to_vec(),
            b"HTTP/1.1 403 Forbidden\r\nContent-Length: 2\r\n\r\nno".to_vec(),
        ]);
        let mut resp = get(
            &format!("{base}/o/r/resolve/main/f"),
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(resp.status(), 200);
        assert!(resp.is_success());
        assert_eq!(resp.text().unwrap(), "hello");
        let denied = get(&format!("{base}/x"), Duration::from_secs(5)).unwrap();
        assert_eq!(denied.status(), 403);
        assert_eq!(denied.error_text(), "HTTP Error 403: Forbidden");
        let seen = server.join().unwrap();
        assert!(seen[0].starts_with("GET /o/r/resolve/main/f HTTP/1.1\r\n"));
        assert!(seen[0].contains("User-Agent: True-Kafka-TTS\r\n"));
        assert!(seen[1].starts_with("GET /cdn/file HTTP/1.1\r\n"));
    }

    #[cfg(not(windows))]
    #[test]
    fn https_needs_windows_here() {
        assert!(matches!(
            get("https://huggingface.co/api/models", Duration::from_secs(1)),
            Err(HttpError::HttpsNeedsWindows)
        ));
    }

    #[test]
    fn a_closed_port_is_a_connect_error() {
        let port = {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let err = get(&format!("http://127.0.0.1:{port}/"), Duration::from_secs(2)).unwrap_err();
        assert!(
            matches!(err, HttpError::Connect(_) | HttpError::Timeout),
            "{err:?}"
        );
    }
}
