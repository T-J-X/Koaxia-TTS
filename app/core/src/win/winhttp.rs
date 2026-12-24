//! One `GET` through WinHTTP: Windows' own TLS, certificate store and proxy settings, and no TLS library in the exe.
//! The update check reads GitHub's list of releases with it (`update.rs`), and the TTS server Hugging Face's search
//! and files (`server/hf_http.rs`). Blocking; the caller runs it off the UI thread. Redirects are followed as WinHTTP
//! does by default (never from HTTPS to plain HTTP).

use std::io::{self, Read};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows_sys::Win32::Networking::WinHttp::{
    ERROR_WINHTTP_CANNOT_CONNECT, ERROR_WINHTTP_CONNECTION_ERROR, ERROR_WINHTTP_NAME_NOT_RESOLVED,
    ERROR_WINHTTP_SECURE_FAILURE, ERROR_WINHTTP_TIMEOUT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE, WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen,
    WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetTimeouts,
};

use super::wide;
use crate::server::hf_http::Url;

/// A WinHTTP handle, closed when dropped.
struct Handle(*mut core::ffi::c_void);

// SAFETY: WinHTTP handles may be used from any thread; each is used by one thread at a time here.
unsafe impl Send for Handle {}

impl Handle {
    fn new(raw: *mut core::ffi::c_void, what: &str) -> io::Result<Handle> {
        if raw.is_null() {
            Err(last_error(what))
        } else {
            Ok(Handle(raw))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is open and owned by this value alone.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// An answer: its status (after redirects), and its body, read as it arrives.
pub(crate) struct Reply {
    pub status: u16,
    // Closed in this order: the request, then its connection, then the session.
    request: Handle,
    _connect: Handle,
    _session: Handle,
}

/// Fills the whole buffer before it returns, unless the answer ends first (as WinHTTP does): best for a large file.
impl Read for Reply {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
        let mut read: u32 = 0;
        // SAFETY: WinHTTP writes at most `len` bytes into `buf`, which outlives the call.
        if unsafe { WinHttpReadData(self.request.0, buf.as_mut_ptr().cast(), len, &mut read) } == 0 {
            return Err(last_error("reading the answer"));
        }
        Ok(read as usize)
    }
}

impl Reply {
    /// What has arrived, as far as it fits in `buf`, or 0 at the end; waits only for the first of it.
    fn read_some(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut here: u32 = 0;
        // SAFETY: WinHTTP writes the number of bytes that wait into `here`.
        if unsafe { WinHttpQueryDataAvailable(self.request.0, &mut here) } == 0 {
            return Err(last_error("reading the answer"));
        }
        let most = buf.len().min(here as usize);
        if most == 0 {
            return Ok(0);
        }
        self.read(&mut buf[..most])
    }

    /// The whole body: an error when it is longer than `max_bytes` or still going at `deadline`.
    pub fn read_all(mut self, max_bytes: usize, deadline: Instant) -> io::Result<Vec<u8>> {
        let mut body = Vec::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            if Instant::now() > deadline {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "the answer took too long"));
            }
            match self.read_some(&mut buf)? {
                0 => return Ok(body),
                n if body.len() + n > max_bytes => {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "the answer is too long"));
                }
                n => body.extend_from_slice(&buf[..n]),
            }
        }
    }
}

/// `GET url` with `user_agent` and `headers` (each `Name: value`). Each of WinHTTP's phases (finding the host,
/// connecting, sending, and every read) may take `timeout`; an error of that is of the kind `TimedOut`.
pub(crate) fn get(url: &Url, user_agent: &str, headers: &[&str], timeout: Duration) -> io::Result<Reply> {
    let ms = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
    let (agent, host, target, verb) = (wide(user_agent), wide(&url.host), wide(&url.target), wide("GET"));
    // SAFETY: every string outlives the calls that read it; each handle is checked, and closed by its `Handle`.
    unsafe {
        // The system's proxy settings (Windows 8.1 and later), else WinHTTP's own (netsh winhttp).
        let mut raw = WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0);
        if raw.is_null() {
            raw = WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, null(), null(), 0);
        }
        let session = Handle::new(raw, "opening WinHTTP")?;
        if WinHttpSetTimeouts(session.0, ms, ms, ms, ms) == 0 {
            return Err(last_error("setting the timeouts"));
        }
        let connect = Handle::new(WinHttpConnect(session.0, host.as_ptr(), url.port, 0), "connecting")?;
        let flags = if url.secure { WINHTTP_FLAG_SECURE } else { 0 };
        let request = Handle::new(
            WinHttpOpenRequest(connect.0, verb.as_ptr(), target.as_ptr(), null(), null(), null(), flags),
            "opening the request",
        )?;
        for header in headers {
            if WinHttpAddRequestHeaders(request.0, wide(header).as_ptr(), u32::MAX, WINHTTP_ADDREQ_FLAG_ADD) == 0 {
                return Err(last_error("adding a header"));
            }
        }
        if WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) == 0 {
            return Err(last_error("sending the request"));
        }
        if WinHttpReceiveResponse(request.0, null_mut()) == 0 {
            return Err(last_error("reading the answer"));
        }
        let mut status: u32 = 0;
        let mut size = size_of::<u32>() as u32;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&raw mut status).cast(),
            &mut size,
            null_mut(),
        ) == 0
        {
            return Err(last_error("reading the status"));
        }
        Ok(Reply {
            status: u16::try_from(status).unwrap_or(0),
            request,
            _connect: connect,
            _session: session,
        })
    }
}

/// The last WinHTTP error, in words for the common ones (Windows' own message table does not know them).
fn last_error(what: &str) -> io::Error {
    let err = io::Error::last_os_error();
    let words = match err.raw_os_error().map(|code| code as u32) {
        Some(ERROR_WINHTTP_TIMEOUT) => return io::Error::new(io::ErrorKind::TimedOut, format!("{what}: timed out")),
        Some(ERROR_WINHTTP_NAME_NOT_RESOLVED) => "the name could not be resolved (offline?)",
        Some(ERROR_WINHTTP_CANNOT_CONNECT | ERROR_WINHTTP_CONNECTION_ERROR) => "the connection failed",
        Some(ERROR_WINHTTP_SECURE_FAILURE) => "the secure connection failed (certificate or TLS)",
        _ => return io::Error::new(err.kind(), format!("{what}: {err}")),
    };
    io::Error::new(err.kind(), format!("{what}: {words}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::hf_http::parse_url;

    /// The real thing, on Windows CI: GitHub's releases list over WinHTTP, or GitHub's own refusal when the
    /// runner's address is rate limited (403 or 429): either way TLS, the proxy and the request work.
    #[test]
    fn githubs_releases_list_is_read() {
        let (status, body) = crate::update::get_releases().expect("api.github.com answers");
        assert!(matches!(status, 200 | 403 | 429), "status {status}");
        if status == 200 {
            let list = crate::update::read_releases(status, &body).unwrap();
            assert!(list.as_array().is_some_and(|l| !l.is_empty()), "no releases");
        }
    }

    #[test]
    fn a_name_that_does_not_resolve_is_an_error_not_a_hang() {
        let started = Instant::now();
        let url = parse_url("https://no-such-host.invalid/").unwrap();
        let err = get(&url, "True-Kafka-TTS-App", &[], Duration::from_secs(5))
            .err()
            .unwrap();
        assert!(started.elapsed() < Duration::from_secs(40), "{err}");
    }

    #[test]
    fn a_body_has_a_limit_and_a_deadline() {
        use std::io::Write;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = parse_url(&format!("http://{}/x", listener.local_addr().unwrap())).unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let _ = stream.read(&mut [0u8; 2048]);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3000\r\nConnection: close\r\n\r\n");
                let _ = stream.write_all(&[7u8; 3000]);
            }
        });
        let ask = || get(&url, "test", &["Accept: */*"], Duration::from_secs(5)).unwrap();
        let soon = Instant::now() + Duration::from_secs(5);
        assert_eq!(ask().read_all(3000, soon).unwrap(), [7u8; 3000]);
        assert_eq!(
            ask().read_all(2999, soon).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        let past = Instant::now() - Duration::from_millis(1);
        assert_eq!(ask().read_all(3000, past).unwrap_err().kind(), io::ErrorKind::TimedOut);
    }

    /// Every read brings something, so none of them times out: only the deadline ends it, and it must be looked at
    /// between them, not first when a whole buffer is full.
    #[test]
    fn a_body_that_only_drips_in_ends_at_the_deadline() {
        use std::io::Write;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = parse_url(&format!("http://{}/x", listener.local_addr().unwrap())).unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.read(&mut [0u8; 2048]);
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3000\r\nConnection: close\r\n\r\n");
            for _ in 0..200 {
                if stream.write_all(b"x").is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        let reply = get(&url, "test", &[], Duration::from_secs(5)).unwrap();
        let started = Instant::now();
        let ended = reply.read_all(3000, started + Duration::from_millis(500)).unwrap_err();
        assert_eq!(ended.kind(), io::ErrorKind::TimedOut, "{ended}");
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    }
}
