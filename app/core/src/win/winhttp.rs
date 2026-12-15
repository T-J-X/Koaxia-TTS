//! Hugging Face downloads through WinHTTP (the system's TLS and proxy): the Windows side of
//! `server/hf_http.rs`.

use std::ffi::c_void;
use std::io::{self, Read};
use std::time::Duration;

use windows::Win32::Networking::WinHttp::{
    ERROR_WINHTTP_TIMEOUT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
    WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetTimeouts,
};
use windows::core::{HRESULT, HSTRING, PCWSTR};

use crate::server::hf_http::{HttpError, Response, USER_AGENT, parse_url, reason_phrase};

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
