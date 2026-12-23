//! Whose process is at the other end of a pipe or of a connection to this PC. The bridge hands a line only to a
//! server that runs as this process's user: a pipe's name and port 41729 are there for every account on the PC.

use std::ffi::c_void;
use std::net::{SocketAddr, SocketAddrV4, TcpStream};
use std::sync::OnceLock;
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, HANDLE, HLOCAL, LocalFree, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_ALL,
};
use windows::Win32::Networking::WinSock::AF_INET;
use windows::Win32::Security::Authorization::{ConvertSidToStringSidW, GetSecurityInfo, SE_KERNEL_OBJECT};
use windows::Win32::Security::{
    EqualSid, GetTokenInformation, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::core::PWSTR;

use crate::client::PIPE_PREFIX;

/// A token's user, kept aligned.
struct TokenUserBuf(Vec<u64>);

impl TokenUserBuf {
    fn of(process: HANDLE) -> Result<TokenUserBuf, String> {
        let mut token = HANDLE::default();
        // SAFETY: `token` receives a handle closed below.
        unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.map_err(|e| e.message())?;
        let mut need = 0u32;
        // SAFETY: asks for the size, then fills a buffer of that size, 8-aligned.
        unsafe {
            let _ = GetTokenInformation(token, TokenUser, None, 0, &mut need);
            let mut buf = vec![0u64; (need as usize).div_ceil(8).max(1)];
            let filled = GetTokenInformation(token, TokenUser, Some(buf.as_mut_ptr().cast()), need, &mut need);
            let _ = CloseHandle(token);
            filled.map(|()| TokenUserBuf(buf)).map_err(|e| e.message())
        }
    }

    fn mine() -> Result<TokenUserBuf, String> {
        // SAFETY: the pseudo handle of this process needs no closing.
        TokenUserBuf::of(unsafe { GetCurrentProcess() }).map_err(|e| format!("cannot read this user ({e})"))
    }

    fn sid(&self) -> PSID {
        // SAFETY: the buffer holds a TOKEN_USER that GetTokenInformation wrote.
        unsafe { (*(self.0.as_ptr() as *const TOKEN_USER)).User.Sid }
    }

    fn sid_string(&self) -> Option<String> {
        let mut text = PWSTR::null();
        // SAFETY: `text` receives a LocalAlloc'd string, freed below.
        unsafe {
            ConvertSidToStringSidW(self.sid(), &mut text).ok()?;
            let out = text.to_string().ok();
            let _ = LocalFree(Some(HLOCAL(text.0.cast())));
            out
        }
    }
}

/// The TTS server's pipe for this process's user: each account has its own, as the app names it
/// (`launch::pipe_name`), so two people signed in to one PC each have their server.
pub fn my_pipe_name() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| {
        // A user that cannot be read (it always can) leaves a name nobody serves.
        let sid = TokenUserBuf::mine().ok().and_then(|me| me.sid_string());
        format!("{PIPE_PREFIX}{}", sid.unwrap_or_default())
    })
}

/// Whether process `pid` runs as this process's user: `Ok(None)` when that cannot be read (it runs as
/// someone else, or elevated).
fn runs_as_me(pid: u32) -> Result<Option<bool>, String> {
    let mine = TokenUserBuf::mine()?;
    // SAFETY: a query-only handle, closed below.
    let Ok(process) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return Ok(None);
    };
    let theirs = TokenUserBuf::of(process);
    // SAFETY: the handle opened above; both SIDs point into live buffers.
    unsafe {
        let _ = CloseHandle(process);
        Ok(theirs.ok().map(|theirs| EqualSid(theirs.sid(), mine.sid()).is_ok()))
    }
}

/// Whether the pipe is this user's: the pipe object's owner must be this user (only its own creator
/// could have made it so), and the process serving it must not run as anyone else (a server whose
/// user cannot be read, such as an elevated one, is judged by the owner alone).
pub fn pipe_is_mine(pipe: HANDLE) -> Result<(), String> {
    let mine = TokenUserBuf::mine()?;
    let mut owner = PSID::default();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: `owner` points into `descriptor`, a LocalAlloc'd block freed below.
    unsafe {
        let status = GetSecurityInfo(
            pipe,
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            None,
            None,
            Some(&mut descriptor),
        );
        if status.is_err() {
            return Err(format!(
                "cannot read the pipe's owner ({})",
                status.to_hresult().message()
            ));
        }
        let owned = EqualSid(owner, mine.sid()).is_ok();
        let _ = LocalFree(Some(HLOCAL(descriptor.0)));
        if !owned {
            return Err("the pipe belongs to another user".into());
        }
    }
    let mut pid = 0u32;
    // SAFETY: the handle is an open pipe client.
    unsafe { GetNamedPipeServerProcessId(pipe, &mut pid) }
        .map_err(|e| format!("no server process ({})", e.message()))?;
    match runs_as_me(pid)? {
        Some(false) => Err(format!("process {pid} runs as another user")),
        _ => Ok(()),
    }
}

/// Whether the process that serves `stream`, a connection to this PC, runs as this process's user. Asked of the
/// connection itself, not of the port, so nobody can take the port between this and the line. A port has no owner
/// as a pipe has: a process whose user cannot be read is not taken to be this user's.
pub fn peer_is_mine(stream: &TcpStream) -> Result<(), String> {
    let (here, there) = match (stream.local_addr(), stream.peer_addr()) {
        (Ok(SocketAddr::V4(here)), Ok(SocketAddr::V4(there))) if there.ip().is_loopback() => (here, there),
        _ => return Err("it is not on this PC".into()),
    };
    let pid = serving(there, here).ok_or("Windows does not say which program it is")?;
    match runs_as_me(pid)? {
        Some(true) => Ok(()),
        Some(false) => Err(format!("process {pid} runs as another user")),
        None => Err(format!(
            "process {pid} runs as administrator or as another user: Windows does not say which"
        )),
    }
}

/// The process that holds the end `there` of the connection between `here` and `there`.
fn serving(there: SocketAddrV4, here: SocketAddrV4) -> Option<u32> {
    // Windows gives an address and a port as they are on the wire, the port in the low half of its DWORD.
    let address = |a: SocketAddrV4| (u32::from_ne_bytes(a.ip().octets()), a.port().to_be());
    let end = |address: u32, port: u32| (address, port as u16);
    let (theirs, mine) = (address(there), address(here));
    for attempt in 0..5 {
        if attempt > 0 {
            // The server's end of a connection just made can be a moment late in the table.
            std::thread::sleep(Duration::from_millis(2));
        }
        let table = tcp_table()?;
        let found = rows(&table)
            .iter()
            .find(|r| end(r.dwLocalAddr, r.dwLocalPort) == theirs && end(r.dwRemoteAddr, r.dwRemotePort) == mine);
        if let Some(row) = found {
            // 0: a connection that has ended, or a system that does not know (Wine).
            return Some(row.dwOwningPid).filter(|pid| *pid != 0);
        }
    }
    None
}

/// Every IPv4 connection on this PC with its process, as Windows lists them (8-aligned).
fn tcp_table() -> Option<Vec<u64>> {
    let mut size = 0u32;
    let mut table: Vec<u64> = Vec::new();
    for _ in 0..8 {
        let buffer = (!table.is_empty()).then(|| table.as_mut_ptr().cast::<c_void>());
        // SAFETY: Windows writes at most `size` bytes into the buffer, which has that many (none the first time).
        let status = unsafe {
            GetExtendedTcpTable(
                buffer,
                &mut size,
                false,
                u32::from(AF_INET.0),
                TCP_TABLE_OWNER_PID_ALL,
                0,
            )
        };
        if status == NO_ERROR.0 && !table.is_empty() {
            return Some(table);
        }
        if status != ERROR_INSUFFICIENT_BUFFER.0 {
            return None;
        }
        // Room for the connections made meanwhile.
        size += 4096;
        table = vec![0u64; (size as usize).div_ceil(8)];
    }
    None
}

fn rows(table: &[u64]) -> &[MIB_TCPROW_OWNER_PID] {
    let head = size_of::<u32>();
    let most = (size_of_val(table) - head) / size_of::<MIB_TCPROW_OWNER_PID>();
    // SAFETY: GetExtendedTcpTable wrote a MIB_TCPTABLE_OWNER_PID: a count and that many rows (of u32s, so 4-aligned
    // as the count leaves them); the count is held to what the buffer has room for.
    unsafe {
        let table = table.as_ptr().cast::<MIB_TCPTABLE_OWNER_PID>();
        let count = ((*table).dwNumEntries as usize).min(most);
        std::slice::from_raw_parts((&raw const (*table).table).cast(), count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{self, AudioSink, Outcome, ServerConfig, Transport};
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, TcpListener};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Sink(Vec<i16>);

    impl AudioSink for Sink {
        fn aborted(&mut self) -> bool {
            false
        }
        fn write(&mut self, samples: &[i16]) -> bool {
            self.0.extend_from_slice(samples);
            true
        }
    }

    /// In pipe mode, with no pipe by the name.
    fn no_pipe(tag: &str, port: u16) -> ServerConfig {
        ServerConfig {
            port,
            transport: Transport::Pipe,
            pipe: format!(r"\\.\pipe\KafkaTTS-owner-{tag}-{}", std::process::id()),
            ..ServerConfig::default()
        }
    }

    #[test]
    fn every_account_has_a_pipe_of_its_own() {
        let name = my_pipe_name();
        assert!(name.starts_with(r"\\.\pipe\KafkaTTS-S-1-5-"), "{name}");
        assert_eq!(name, my_pipe_name());
        assert_eq!(ServerConfig::default().pipe, name);
    }

    /// The Python server had to step in for the Rust one: it serves the port alone, as this user.
    #[test]
    fn without_a_pipe_a_run_goes_to_this_users_server_on_the_port() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        if let Err(why) = peer_is_mine(&stream) {
            // Wine lists the connection without its process
            assert!(std::env::var_os("CI").is_none(), "{why}");
            assert!(why.contains("does not say which program"), "{why}");
            eprintln!("skipped: {why} (Wine)");
            return;
        }
        drop(stream);
        let cfg = no_pipe("mine", listener.local_addr().unwrap().port());
        let heard = Arc::new(AtomicUsize::new(0));
        let count = heard.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut request = Vec::new();
                let mut buf = [0u8; 4096];
                while !request.ends_with(b"}") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => request.extend_from_slice(&buf[..n]),
                    }
                }
                if request.starts_with(b"POST /speak ") {
                    count.fetch_add(1, Ordering::SeqCst);
                    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nX-Sample-Rate: 24000\r\nConnection: close\r\n\r\n");
                    let _ = stream.write_all(&[2, 0, 0, 0, 7, 0, 0, 0, 0, 0]);
                }
            }
        });
        assert!(client::reachable(&cfg));
        for _ in 0..3 {
            let mut sink = Sink(Vec::new());
            let outcome = client::speak(&cfg, "hi", 0, &mut sink);
            assert!(matches!(outcome, Outcome::Completed { samples: 1, .. }), "{outcome:?}");
            assert_eq!(sink.0, [7]);
        }
        assert_eq!(heard.load(Ordering::SeqCst), 3);
    }

    /// Port 135 is on every Windows PC and served by a Windows service, which runs as another account.
    #[test]
    fn a_server_of_another_account_gets_nothing() {
        let Ok(stream) = TcpStream::connect((Ipv4Addr::LOCALHOST, 135)) else {
            assert!(std::env::var_os("CI").is_none(), "nothing answers on port 135");
            eprintln!("skipped: nothing answers on port 135 (Wine)");
            return;
        };
        let why = peer_is_mine(&stream).unwrap_err();
        assert!(why.contains("as another user"), "{why}");
        let cfg = no_pipe("theirs", 135);
        assert!(!client::reachable(&cfg));
        let outcome = client::speak(&cfg, "hi", 0, &mut Sink(Vec::new()));
        assert!(
            matches!(outcome, Outcome::Unavailable(ref why) if why.contains("port 135 is not this user's")),
            "{outcome:?}"
        );
    }

    #[test]
    fn without_any_server_it_says_both() {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let cfg = no_pipe("none", port);
        assert!(!client::reachable(&cfg));
        let outcome = client::speak(&cfg, "hi", 0, &mut Sink(Vec::new()));
        assert!(
            matches!(outcome, Outcome::Unavailable(ref why) if why.contains("is not there, and cannot connect")),
            "{outcome:?}"
        );
    }
}
