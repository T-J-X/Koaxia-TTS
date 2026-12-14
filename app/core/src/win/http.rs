//! One HTTPS `GET` through WinHTTP (the update check reads GitHub's releases list with it): Windows' own TLS,
//! certificate store and proxy settings, and no TLS library in the exe. Blocking; the caller runs it off the
//! UI thread. Redirects are followed as WinHTTP does by default (never from HTTPS to plain HTTP).

use std::io;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows_sys::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpAddRequestHeaders,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetTimeouts,
};

use super::wide;

/// An answer: its HTTP status and body.
#[derive(Debug)]
pub struct Answer {
    pub status: u16,
    pub body: Vec<u8>,
}

/// A WinHTTP handle, closed when dropped.
struct Handle(*mut core::ffi::c_void);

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
        // SAFETY: the handle is open and owned by this value alone; children are dropped before parents (the
        // order they are declared in `get`, reversed).
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// `GET https://<host><path>` with `user_agent` and `Accept: application/vnd.github+json`. Fails when the
/// whole exchange takes longer than `timeout` or the body is larger than `max_bytes`.
pub fn get(
    host: &str,
    path: &str,
    user_agent: &str,
    timeout: Duration,
    max_bytes: usize,
) -> io::Result<Answer> {
    let started = Instant::now();
    // Each of WinHTTP's phases (resolve, connect, send, receive) gets a quarter, so together they stay within
    // `timeout`; the body's reads are checked against it as well.
    let ms = i32::try_from(timeout.as_millis() / 4)
        .unwrap_or(i32::MAX)
        .max(1000);
    let (agent, host_w, path_w, verb) = (wide(user_agent), wide(host), wide(path), wide("GET"));
    let accept = wide("Accept: application/vnd.github+json");
    // SAFETY: every string outlives the calls that read it; each handle is closed by its `Handle`; buffers are
    // passed with their true lengths.
    unsafe {
        // The system's proxy settings (Windows 8.1 and later), else WinHTTP's own (netsh winhttp).
        let mut raw = WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        );
        if raw.is_null() {
            raw = WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                null(),
                null(),
                0,
            );
        }
        let session = Handle::new(raw, "opening WinHTTP")?;
        if WinHttpSetTimeouts(session.0, ms, ms, ms, ms) == 0 {
            return Err(last_error("setting the timeouts"));
        }
        let connect = Handle::new(
            WinHttpConnect(session.0, host_w.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0),
            "connecting",
        )?;
        let request = Handle::new(
            WinHttpOpenRequest(
                connect.0,
                verb.as_ptr(),
                path_w.as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE,
            ),
            "opening the request",
        )?;
        if WinHttpAddRequestHeaders(
            request.0,
            accept.as_ptr(),
            u32::MAX,
            WINHTTP_ADDREQ_FLAG_ADD,
        ) == 0
        {
            return Err(last_error("adding a header"));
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
        let mut body = Vec::new();
        loop {
            if started.elapsed() > timeout {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the answer took too long",
                ));
            }
            let mut available: u32 = 0;
            if WinHttpQueryDataAvailable(request.0, &mut available) == 0 {
                return Err(last_error("reading the answer"));
            }
            if available == 0 {
                break;
            }
            if body.len() + available as usize > max_bytes {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the answer is too long",
                ));
            }
            let at = body.len();
            body.resize(at + available as usize, 0);
            let mut read: u32 = 0;
            if WinHttpReadData(
                request.0,
                body[at..].as_mut_ptr().cast(),
                available,
                &mut read,
            ) == 0
            {
                return Err(last_error("reading the answer"));
            }
            body.truncate(at + read as usize);
            if read == 0 {
                break;
            }
        }
        drop((request, connect, session));
        Ok(Answer {
            status: u16::try_from(status).unwrap_or(0),
            body,
        })
    }
}

/// The last WinHTTP error, in words for the common ones (Windows' own message table does not know them).
fn last_error(what: &str) -> io::Error {
    let err = io::Error::last_os_error();
    let words = match err.raw_os_error() {
        Some(12002) => "timed out",
        Some(12007) => "the name could not be resolved (offline?)",
        Some(12029) | Some(12030) => "the connection failed",
        Some(12175) => "the secure connection failed (certificate or TLS)",
        _ => "",
    };
    let kind = if err.raw_os_error() == Some(12002) {
        io::ErrorKind::TimedOut
    } else {
        err.kind()
    };
    if words.is_empty() {
        io::Error::new(kind, format!("{what}: {err}"))
    } else {
        io::Error::new(kind, format!("{what}: {words}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real thing, on Windows CI: GitHub's releases list over WinHTTP, or GitHub's own refusal when the
    /// runner's address is rate limited (403 or 429): either way TLS, the proxy and the request work.
    #[test]
    fn githubs_releases_list_is_read() {
        let answer = get(
            crate::update::RELEASES_HOST,
            crate::update::RELEASES_PATH,
            crate::update::USER_AGENT,
            crate::update::CHECK_TIMEOUT,
            crate::update::MAX_RELEASES_BYTES,
        )
        .expect("api.github.com answers");
        assert!(
            matches!(answer.status, 200 | 403 | 429),
            "status {}",
            answer.status
        );
        if answer.status == 200 {
            let list = crate::update::read_releases(answer.status, &answer.body).unwrap();
            assert!(
                list.as_array().is_some_and(|l| !l.is_empty()),
                "no releases"
            );
        }
    }

    #[test]
    fn a_name_that_does_not_resolve_is_an_error_not_a_hang() {
        let started = Instant::now();
        let err = get(
            "no-such-host.invalid",
            "/",
            "True-Kafka-TTS-App",
            Duration::from_secs(20),
            1024,
        )
        .unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(40), "{err}");
    }
}
