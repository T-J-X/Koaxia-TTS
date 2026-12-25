//! Whose process is at the other end of a pipe or of a connection to this PC. A pipe's name and the server's port
//! are there for every account on the PC, so in pipe mode (R2) the app, and the bridge in WoW with its own copy of
//! this (`bridge/src/owner.rs`), talk only to a server that runs as this process's user.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream};
use std::ptr::null_mut;
use std::time::Duration;

use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, HANDLE, LocalFree, NO_ERROR};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP_STATE_LISTEN, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_ALL,
};
use windows_sys::Win32::Networking::WinSock::AF_INET;
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{EqualSid, GetTokenInformation, PSID, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};

use super::OwnedHandle;

/// A token's user (`TOKEN_USER` and the SID it points into), kept aligned.
pub(super) struct TokenUserBuf(Vec<u64>);

impl TokenUserBuf {
    /// The user of `process`'s token.
    fn of(process: HANDLE) -> io::Result<TokenUserBuf> {
        let mut token = null_mut();
        // SAFETY: `token` receives a handle this function owns.
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = OwnedHandle::new(token).ok_or_else(io::Error::last_os_error)?;
        let mut need = 0u32;
        // SAFETY: asks for the size only.
        unsafe { GetTokenInformation(token.raw(), TokenUser, null_mut(), 0, &mut need) };
        if need == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut buf = vec![0u64; (need as usize).div_ceil(8)];
        // SAFETY: `buf` holds `need` bytes, 8-aligned.
        let ok = unsafe { GetTokenInformation(token.raw(), TokenUser, buf.as_mut_ptr().cast(), need, &mut need) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(TokenUserBuf(buf))
    }

    pub(super) fn mine() -> io::Result<TokenUserBuf> {
        // SAFETY: the pseudo handle of this process needs no closing.
        TokenUserBuf::of(unsafe { GetCurrentProcess() })
    }

    pub(super) fn sid(&self) -> PSID {
        // SAFETY: the buffer holds a TOKEN_USER that GetTokenInformation wrote.
        unsafe { (*(self.0.as_ptr() as *const TOKEN_USER)).User.Sid }
    }
}

/// This process's user as text (`S-1-5-21-...`).
pub fn my_sid() -> io::Result<String> {
    let me = TokenUserBuf::mine()?;
    let mut text = null_mut();
    // SAFETY: `text` receives a LocalAlloc'd string, freed below.
    if unsafe { ConvertSidToStringSidW(me.sid(), &mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a NUL-terminated string from ConvertSidToStringSidW.
    let out = unsafe {
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(text, len))
    };
    // SAFETY: frees what ConvertSidToStringSidW allocated.
    unsafe { LocalFree(text.cast()) };
    Ok(out)
}

/// Whether process `pid` runs as this process's user: `Ok(None)` when that cannot be read (it runs as someone else,
/// or elevated).
pub(super) fn runs_as_me(pid: u32) -> Result<Option<bool>, String> {
    let mine = TokenUserBuf::mine().map_err(|e| format!("cannot read this process's user ({e})"))?;
    // SAFETY: a query-only handle, owned here.
    let process = OwnedHandle::new(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) });
    let theirs = process.and_then(|p| TokenUserBuf::of(p.raw()).ok());
    // SAFETY: both SIDs point into live buffers.
    Ok(theirs.map(|theirs| unsafe { EqualSid(theirs.sid(), mine.sid()) } != 0))
}

/// Whether the process that serves `stream`, a connection to this PC, runs as this process's user. Asked of the
/// connection itself, not of the port, so nobody can take the port between this and what is sent. A port has no
/// owner as a pipe has: a process whose user cannot be read is not taken to be this user's.
pub fn peer_is_mine(stream: &TcpStream) -> Result<(), String> {
    #[cfg(test)]
    steps::STEPS.with_borrow_mut(Vec::clear);
    let (here, there) = match (stream.local_addr(), stream.peer_addr()) {
        (Ok(SocketAddr::V4(here)), Ok(SocketAddr::V4(there))) if there.ip().is_loopback() => (here, there),
        _ => return Err("it is not on this PC".into()),
    };
    let (theirs, mine) = (Row::address(there), Row::address(here));
    for attempt in 0..5 {
        if attempt > 0 {
            // The server's end of a connection just made can be a moment late in the table.
            #[cfg(test)]
            let step = steps::begin();
            std::thread::sleep(Duration::from_millis(2));
            #[cfg(test)]
            steps::end('n', step, 0);
        }
        let rows = tcp_table().ok_or("Windows lists no connections")?;
        if let Some(row) = rows.iter().find(|r| r.local == theirs && r.remote == mine) {
            // 0: a connection that has ended, or a system that does not know (Wine)
            let pid = row.pid;
            if pid == 0 {
                return Err("Windows does not say which program it is".into());
            }
            #[cfg(test)]
            let step = steps::begin();
            let whose = runs_as_me(pid)?;
            #[cfg(test)]
            steps::end('w', step, 0);
            return match whose {
                Some(true) => Ok(()),
                Some(false) => Err(format!("process {pid} runs as another user")),
                None => Err(format!(
                    "process {pid} runs as administrator or as another user: Windows does not say which"
                )),
            };
        }
    }
    Err("Windows does not list the connection".into())
}

/// Whether the program that listens on `port` of this PC runs as this process's user; false when none does, or when
/// that cannot be read.
pub fn port_is_mine(port: u16) -> bool {
    listeners(port)
        .iter()
        .any(|r| r.pid != 0 && matches!(runs_as_me(r.pid), Ok(Some(true))))
}

/// Whether any program listens on `port` of this PC. (Windows also refuses ports it keeps for itself, where none does.)
pub fn port_is_held(port: u16) -> bool {
    !listeners(port).is_empty()
}

fn listeners(port: u16) -> Vec<Row> {
    let (here, every) = (
        Row::address(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)),
        Row::address(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port)),
    );
    let mut rows = tcp_table().unwrap_or_default();
    rows.retain(|r| r.listens && (r.local == here || r.local == every));
    rows
}

/// One IPv4 connection or listener, its ends as Windows lists them: address and port in the wire's byte order.
#[derive(Debug)]
struct Row {
    listens: bool,
    local: (u32, u16),
    remote: (u32, u16),
    pid: u32,
}

impl Row {
    fn address(a: SocketAddrV4) -> (u32, u16) {
        (u32::from_ne_bytes(a.ip().octets()), a.port().to_be())
    }

    fn of(row: &MIB_TCPROW_OWNER_PID) -> Row {
        Row {
            listens: row.dwState == MIB_TCP_STATE_LISTEN as u32,
            // A port is the low half of its DWORD; the other may hold anything.
            local: (row.dwLocalAddr, row.dwLocalPort as u16),
            remote: (row.dwRemoteAddr, row.dwRemotePort as u16),
            pid: row.dwOwningPid,
        }
    }
}

/// Every IPv4 connection and listener on this PC, each with its process.
fn tcp_table() -> Option<Vec<Row>> {
    let mut size = 0u32;
    let mut table: Vec<u64> = Vec::new();
    #[cfg(test)]
    if std::env::var_os("KAFKA_ONE_CALL").is_some() {
        size = 1 << 18;
        table = steps::KEPT.with_borrow_mut(std::mem::take);
        table.resize(1 << 15, 0);
    }
    for _ in 0..8 {
        let buffer = if table.is_empty() {
            null_mut()
        } else {
            table.as_mut_ptr().cast()
        };
        #[cfg(test)]
        let step = steps::begin();
        // SAFETY: Windows writes at most `size` bytes into the buffer, which has that many (none the first time).
        let status =
            unsafe { GetExtendedTcpTable(buffer, &mut size, 0, u32::from(AF_INET), TCP_TABLE_OWNER_PID_ALL, 0) };
        #[cfg(test)]
        steps::end(if table.is_empty() { 'q' } else { 'f' }, step, size as usize / 24);
        if status == NO_ERROR && !table.is_empty() {
            let out = rows(&table).iter().map(Row::of).collect();
            #[cfg(test)]
            steps::KEPT.set(table);
            return Some(out);
        }
        if status != ERROR_INSUFFICIENT_BUFFER {
            return None;
        }
        // Room for the connections made meanwhile
        size += 4096;
        table = vec![0u64; (size as usize).div_ceil(8)];
    }
    None
}

#[cfg(test)]
pub(crate) mod steps {
    use std::cell::RefCell;
    use std::time::Instant;
    use windows_sys::Win32::System::Threading::GetCurrentThread;

    thread_local! {
        pub(super) static KEPT: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
        /// What was done, after how long it was over, the share of that time this thread ran, and the rows.
        pub(crate) static STEPS: RefCell<Vec<(char, f64, f64, usize)>> = const { RefCell::new(Vec::new()) };
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryThreadCycleTime(thread: windows_sys::Win32::Foundation::HANDLE, cycles: *mut u64) -> i32;
    }

    fn cycles() -> u64 {
        let mut n = 0;
        // SAFETY: the pseudo handle of this thread, and a place for the answer.
        unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut n) };
        n
    }

    fn a_millisecond() -> f64 {
        static RATE: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
        *RATE.get_or_init(|| {
            let (t, c) = (Instant::now(), cycles());
            while t.elapsed().as_millis() < 20 {}
            (cycles() - c) as f64 / 20.0
        })
    }

    pub(super) fn begin() -> (Instant, u64) {
        a_millisecond();
        (Instant::now(), cycles())
    }

    pub(super) fn end(kind: char, (t, c): (Instant, u64), rows: usize) {
        let took = t.elapsed().as_secs_f64() * 1000.0;
        let ran = (cycles() - c) as f64 / a_millisecond();
        STEPS.with_borrow_mut(|s| s.push((kind, took, ran, rows)));
    }

    pub(crate) fn told() -> String {
        STEPS.with_borrow(|s| {
            s.iter().map(|(k, took, ran, rows)| format!("{k} {took:.2} (ran {ran:.2}, {rows} rows)")).collect::<Vec<_>>().join(", ")
        })
    }
}

fn rows(table: &[u64]) -> &[MIB_TCPROW_OWNER_PID] {
    let most = (size_of_val(table) - size_of::<u32>()) / size_of::<MIB_TCPROW_OWNER_PID>();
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
    use std::net::TcpListener;

    #[test]
    fn a_connection_to_this_users_server_is_told_from_another_accounts() {
        assert!(my_sid().unwrap().starts_with("S-1-5-"));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        if let Err(why) = peer_is_mine(&stream) {
            // Wine lists the connection without its process
            assert!(std::env::var_os("CI").is_none(), "{why}");
            assert!(why.contains("does not say which program"), "{why}");
            eprintln!("skipped: {why} (Wine)");
            return;
        }
        assert!(port_is_mine(port) && port_is_held(port));
        drop((stream, listener));
        assert!(!port_is_mine(port) && !port_is_held(port), "nobody listens there now");
        // Port 135 is on every Windows PC and served by a Windows service, which runs as another account
        let service = TcpStream::connect(("127.0.0.1", 135)).expect("the RPC endpoint mapper answers");
        let why = peer_is_mine(&service).unwrap_err();
        assert!(why.contains("as another user"), "{why}");
        assert!(!port_is_mine(135) && port_is_held(135));
    }

    /// Scratch, never merged: where the time of the check goes, and what other ways of asking cost.
    #[test]
    #[ignore]
    fn check_costs() {
        use std::io::Read;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex};
        use std::time::Instant;
        fn ms(d: Duration) -> f64 {
            d.as_secs_f64() * 1000.0
        }
        /// One read of the table: the rows' bytes, and what each call into Windows took.
        fn read(class: i32, ready: usize, calls: &mut Vec<(char, f64)>) -> Vec<u64> {
            let mut table = vec![0u64; ready / 8];
            let mut size = ready as u32;
            loop {
                let buffer = if table.is_empty() { null_mut() } else { table.as_mut_ptr().cast() };
                let t = Instant::now();
                // SAFETY: as in `tcp_table`.
                let status = unsafe { GetExtendedTcpTable(buffer, &mut size, 0, u32::from(AF_INET), class, 0) };
                calls.push((if table.is_empty() { 'q' } else { 'f' }, ms(t.elapsed())));
                if status == NO_ERROR && !table.is_empty() {
                    return table;
                }
                assert_eq!(status, ERROR_INSUFFICIENT_BUFFER);
                size += 4096;
                table = vec![0u64; (size as usize).div_ceil(8)];
            }
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in listener.incoming() {
                let Ok(mut s) = s else { continue };
                std::thread::spawn(move || {
                    let _ = s.read(&mut [0u8; 8]);
                });
            }
        });
        // Is the whole machine late now and then, or only the check? A thread that sleeps 1 ms and notes long nights.
        let (over, nights) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(Vec::new())));
        let (o, n) = (over.clone(), nights.clone());
        let control = std::thread::spawn(move || {
            while !o.load(Ordering::SeqCst) {
                let t = Instant::now();
                std::thread::sleep(Duration::from_millis(1));
                n.lock().unwrap().push(ms(t.elapsed()));
            }
        });
        // How the connection is made, and what is waited for before Windows is asked.
        #[derive(Clone, Copy, PartialEq, Debug)]
        enum Before {
            Nothing,
            Spin(u64),
            Nap(u64),
        }
        let ways: [(&str, bool, usize, Before); 8] = [
            ("connect, two calls", false, 0, Before::Nothing),
            ("connect_timeout, two calls (the line)", true, 0, Before::Nothing),
            ("connect_timeout, one call", true, 1 << 18, Before::Nothing),
            ("connect_timeout, spin 0.1 ms, two calls", true, 0, Before::Spin(100)),
            ("connect_timeout, spin 0.3 ms, two calls", true, 0, Before::Spin(300)),
            ("connect_timeout, nap 1 ms, two calls", true, 0, Before::Nap(1000)),
            ("connect_timeout, two calls (the line) again", true, 0, Before::Nothing),
            ("connect, one call", false, 1 << 18, Before::Nothing),
        ];
        for (name, timed, ready, before) in ways {
            let takes = 700;
            let (mut all, mut slow, mut tries, mut seen) = (Vec::new(), Vec::new(), [0usize; 8], 0);
            let (mut query, mut fill, mut spare) = (0, 0, 0);
            for _ in 0..takes {
                let t = Instant::now();
                let stream = if timed {
                    TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Duration::from_secs(2)).unwrap()
                } else {
                    TcpStream::connect(("127.0.0.1", port)).unwrap()
                };
                let connect = ms(t.elapsed());
                let (SocketAddr::V4(here), SocketAddr::V4(there)) = (stream.local_addr().unwrap(), stream.peer_addr().unwrap()) else {
                    unreachable!()
                };
                let (theirs, mine) = (Row::address(there), Row::address(here));
                let t = Instant::now();
                match before {
                    Before::Nothing => {}
                    Before::Spin(us) => while t.elapsed() < Duration::from_micros(us) { std::hint::spin_loop() },
                    Before::Nap(us) => std::thread::sleep(Duration::from_micros(us)),
                }
                let (mut calls, mut looks) = (Vec::new(), 0);
                let pid = loop {
                    looks += 1;
                    let table = read(TCP_TABLE_OWNER_PID_ALL, ready, &mut calls);
                    seen = rows(&table).len();
                    if let Some(row) = rows(&table).iter().map(Row::of).find(|r| r.local == theirs && r.remote == mine) {
                        break row.pid;
                    }
                    assert!(t.elapsed() < Duration::from_secs(2), "never listed");
                    std::thread::yield_now();
                };
                let who = Instant::now();
                assert_eq!(runs_as_me(pid), Ok(Some(true)));
                let who = ms(who.elapsed());
                let total = ms(t.elapsed());
                tries[looks.min(7)] += 1;
                for (kind, took) in &calls {
                    if *took > 6.0 {
                        if *kind == 'q' { query += 1 } else { fill += 1 }
                    }
                }
                if who > 6.0 { spare += 1 }
                if total > 6.0 {
                    slow.push(format!(
                        "    {total:.1} ms (connect {connect:.1}) in {looks} looks, calls {}, whose {who:.2}",
                        calls.iter().map(|(k, v)| format!("{k}{v:.1}")).collect::<Vec<_>>().join(" ")
                    ));
                }
                all.push(total);
            }
            all.sort_by(f64::total_cmp);
            let at = |p: usize| all[(all.len() * p).div_ceil(100) - 1];
            println!(
                "{name}: {:.2} / {:.2} / {:.2} / {:.2} ms (middle / 95 / 99 of 100 / longest), {} of {takes} above 6 ms \
                 (slow calls: size {query}, rows {fill}, user {spare}); looks {tries:?}; {seen} rows",
                at(50), at(95), at(99), at(100), slow.len()
            );
            for line in slow.iter().take(8) {
                println!("{line}");
            }
        }
        // No connection of its own: Windows asked again and again, alone and while another thread opens and closes some.
        for churn in [false, true] {
            let end = Arc::new(AtomicBool::new(false));
            let e = end.clone();
            let other = std::thread::spawn(move || {
                let mut made = 0;
                while churn && !e.load(Ordering::SeqCst) {
                    drop(TcpStream::connect(("127.0.0.1", port)));
                    made += 1;
                    std::thread::sleep(Duration::from_micros(500));
                }
                made
            });
            let (mut took, began) = (Vec::new(), Instant::now());
            while began.elapsed() < Duration::from_secs(5) {
                let mut calls = Vec::new();
                read(TCP_TABLE_OWNER_PID_ALL, 1 << 20, &mut calls);
                took.extend(calls.iter().map(|(_, v)| *v));
            }
            end.store(true, Ordering::SeqCst);
            let made = other.join().unwrap();
            took.sort_by(f64::total_cmp);
            println!(
                "asked {} times while {made} connections came and went: middle {:.2}, 99 of 100 {:.2}, longest {:.2} ms, {} above 6 ms",
                took.len(), took[took.len() / 2], took[took.len() * 99 / 100], took[took.len() - 1],
                took.iter().filter(|v| **v > 6.0).count()
            );
        }
        over.store(true, Ordering::SeqCst);
        control.join().unwrap();
        let mut nights = nights.lock().unwrap().clone();
        nights.sort_by(f64::total_cmp);
        println!(
            "the control thread: {} naps of 1 ms, middle {:.2}, 99 of 100 {:.2}, longest {:.2}, {} above 5 ms",
            nights.len(), nights[nights.len() / 2], nights[nights.len() * 99 / 100], nights[nights.len() - 1],
            nights.iter().filter(|n| **n > 5.0).count()
        );
    }
}
