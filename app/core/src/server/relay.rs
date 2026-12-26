//! One private `/speak` at a time per socket. The keyed Rust worker can keep the link after a complete line.
//! The worker still checks the guard and key on every request. The supervisor checks the peer on every new
//! socket, never trusting a port number or process id from an earlier connection.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant};

use super::frames::FrameEnd;
use super::{http, worker};

/// A socket and its only reader. Dropping the socket interrupts a blocked read, including on cancellation.
pub(super) struct Socket {
    stream: TcpStream,
    chunks: Receiver<io::Result<Vec<u8>>>,
    pub starts: u64,
    idle: Instant,
}

impl Drop for Socket {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

impl Socket {
    /// The worker waits READ_TIMEOUT for a new request. Retire our end early so it cannot time out in use.
    /// An unsolicited byte, EOF or an error while idle also retires the socket. A request is never replayed.
    fn available(&self, starts: u64) -> bool {
        self.starts == starts
            && self.idle.elapsed() < http::READ_TIMEOUT / 2
            && matches!(self.chunks.try_recv(), Err(TryRecvError::Empty))
    }

    fn open(stream: TcpStream, starts: u64) -> io::Result<Self> {
        let _ = stream.set_nodelay(true);
        let mut reader = stream.try_clone()?;
        // Blocking reads: on Windows a timed-out receive leaves the socket undefined. The supervisor waits
        // on the channel, at most Timings::look at a time. Keep at most four chunks ahead of the relay.
        let (tx, chunks) = mpsc::sync_channel(4);
        std::thread::Builder::new()
            .name("kafkatts-relay".into())
            .spawn(move || {
                let mut buf = vec![0u8; 65536];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => return,
                        Ok(n) => {
                            if tx.send(Ok(buf[..n].to_vec())).is_err() {
                                return;
                            }
                        }
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) => {
                            let _ = tx.send(Err(e));
                            return;
                        }
                    }
                }
            })?;
        Ok(Socket {
            stream,
            chunks,
            starts,
            idle: Instant::now(),
        })
    }
}

pub(super) struct Line {
    socket: Socket,
    head: Option<Vec<u8>>,
    /// Up to five bytes while the bridge cannot play even one sample.
    first: Option<Vec<u8>>,
    end: FrameEnd,
    reusable: bool,
    #[cfg(test)]
    pub steps: [Instant; 3],
    #[cfg(test)]
    pub reused: bool,
    #[cfg(test)]
    pub first_fragment: Option<Instant>,
}

pub(super) struct Chunk {
    pub bytes: Vec<u8>,
    /// Up to and including the last byte of the end frame.
    pub used: usize,
}

/// Waking the worker may have used nearly the whole first-sound allowance. Give
/// each socket operation its usual upper bound or the time left, whichever is shorter.
fn io_budget(by: Instant, now: Instant) -> io::Result<Duration> {
    let left = by.saturating_duration_since(now);
    if left.is_zero() {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "no time left to ask the voice worker",
        ));
    }
    Ok(left.min(Duration::from_secs(2)))
}

impl Line {
    pub fn request(
        port: u16,
        key: Option<&str>,
        starts: u64,
        native: bool,
        socket: Option<Socket>,
        body: &[u8],
        by: Instant,
    ) -> io::Result<Self> {
        let reusable = native && key.is_some();
        let socket = socket.filter(|s| reusable && s.available(starts));
        #[cfg(test)]
        let reused = socket.is_some();
        #[cfg(test)]
        let mut connected = Instant::now();
        #[cfg(test)]
        let known;
        let mut socket = if let Some(socket) = socket {
            #[cfg(test)]
            {
                known = connected;
            }
            socket
        } else {
            let stream = worker::connect(port, key, io_budget(by, Instant::now())?, || {
                #[cfg(test)]
                {
                    connected = Instant::now();
                }
            })?;
            #[cfg(test)]
            {
                known = Instant::now();
            }
            io_budget(by, Instant::now())?;
            Socket::open(stream, starts)?
        };
        let connection = if reusable {
            "keep-alive\r\nX-Kafka-Relay: 1"
        } else {
            "close"
        };
        let mut request = format!(
            "POST /speak HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{}Connection: {connection}\r\n\r\n",
            body.len(),
            worker::key_line(key),
        ).into_bytes();
        request.extend_from_slice(body);
        // Include the Windows peer check, a reused socket and every partial write
        // in that same deadline. An incomplete request always retires its socket.
        let mut pending = request.as_slice();
        while !pending.is_empty() {
            socket.stream.set_write_timeout(Some(io_budget(by, Instant::now())?))?;
            match socket.stream.write(pending) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => pending = &pending[n..],
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(Line {
            socket,
            head: Some(Vec::new()),
            first: Some(Vec::new()),
            end: FrameEnd::default(),
            reusable,
            #[cfg(test)]
            steps: [connected, known, Instant::now()],
            #[cfg(test)]
            reused,
            #[cfg(test)]
            first_fragment: None,
        })
    }

    /// A timeout or a partial header or first sample returns control to the supervisor to check its deadlines.
    pub fn next(&mut self, look: Duration) -> Result<Option<Chunk>, String> {
        let mut bytes = match self.socket.chunks.recv_timeout(look) {
            Err(RecvTimeoutError::Timeout) => return Ok(None),
            Err(RecvTimeoutError::Disconnected) => return Err("no audio: it closed the line".into()),
            Ok(Err(e)) => return Err(format!("no audio: {e}")),
            Ok(Ok(bytes)) => bytes,
        };
        if let Some(mut head) = self.head.take() {
            if !head.is_empty() {
                head.extend_from_slice(&bytes);
                bytes = head;
            }
            let cut = bytes.windows(4).position(|w| w == b"\r\n\r\n");
            if cut.unwrap_or(bytes.len()) > 65536 {
                return Err("the worker's header is too long".into());
            }
            let Some(cut) = cut else {
                self.head = Some(bytes);
                return Ok(None);
            };
            let header = String::from_utf8_lossy(&bytes[..cut]);
            let status = header.split(' ').nth(1).unwrap_or("?");
            if status != "200" {
                return Err(format!("it answered {status}"));
            }
            self.reusable &= header.lines().any(|line| line == "Connection: keep-alive");
            bytes.drain(..cut + 4);
            if bytes.is_empty() {
                return Ok(None);
            }
        }
        let mut used = self.end.feed(&bytes);
        if self.end.invalid {
            self.reusable = false;
            return Err("the worker sent an invalid frame length".into());
        }
        self.reusable &= used == bytes.len();
        // Like the bridge's FrameParser, wait for the first sample. The only successful reply with
        // fewer bytes is a complete END. Until then Piper can still take over.
        if let Some(mut first) = self.first.take() {
            if !first.is_empty() {
                used += first.len();
                first.extend_from_slice(&bytes);
                bytes = first;
            }
            if !self.done() && used < size_of::<u32>() + size_of::<i16>() {
                #[cfg(test)]
                self.first_fragment.get_or_insert_with(Instant::now);
                self.first = Some(bytes);
                return Ok(None);
            }
        }
        Ok(Some(Chunk { bytes, used }))
    }

    pub fn done(&self) -> bool {
        self.end.done
    }

    pub fn starts(&self) -> u64 {
        self.socket.starts
    }

    pub fn keep(mut self) -> Option<Socket> {
        if self.reusable && self.done() {
            self.socket.idle = Instant::now();
            Some(self.socket)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, TcpListener};

    /// Exact read boundaries, independent of how the system groups writes.
    fn reply(parts: &[&[u8]]) -> Line {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (send, chunks) = mpsc::channel();
        for part in parts {
            send.send(Ok(part.to_vec())).unwrap();
        }
        let now = Instant::now();
        Line {
            socket: Socket {
                stream,
                chunks,
                starts: 1,
                idle: now,
            },
            head: Some(Vec::new()),
            first: Some(Vec::new()),
            end: FrameEnd::default(),
            reusable: true,
            steps: [now; 3],
            reused: false,
            first_fragment: None,
        }
    }

    #[test]
    fn a_partial_head_or_frame_never_marks_the_link_ready() {
        let mut line = reply(&[
            b"HTTP/1.1 200 OK\r\nConnection: keep-alive\r\n\r",
            b"\n\x02\x00",
            b"\x00\x00ab\x00",
            b"\x00\x00\x00",
        ]);
        assert!(line.next(Duration::ZERO).unwrap().is_none());
        assert!(line.first_fragment.is_none());
        assert!(line.next(Duration::ZERO).unwrap().is_none());
        assert!(line.first_fragment.is_some());
        for n in [7, 3] {
            assert!(!line.done());
            assert_eq!(line.next(Duration::ZERO).unwrap().unwrap().used, n);
        }
        assert!(line.done());
        assert!(!line.keep().unwrap().available(1), "the peer closed while idle");
    }

    #[test]
    fn a_line_starts_with_one_complete_sample_or_an_end_frame() {
        let head = b"HTTP/1.1 200 OK\r\nConnection: keep-alive\r\n\r\n";
        for start in [b"\x04\0\0\0ab".as_slice(), b"\0\0\0\0"] {
            // A worker may die after any byte. The supervisor can still use Piper until the bridge
            // would have a whole sample. A complete END alone is a deliberate silent line.
            for cut in 0..=start.len() {
                let parts: Vec<_> = std::iter::once(head.as_slice()).chain(start[..cut].chunks(1)).collect();
                let mut line = reply(&parts);
                assert!(line.next(Duration::ZERO).unwrap().is_none());
                for _ in 0..cut.min(start.len() - 1) {
                    assert!(line.next(Duration::ZERO).unwrap().is_none());
                }
                if cut == start.len() {
                    let chunk = line.next(Duration::ZERO).unwrap().unwrap();
                    assert_eq!(chunk.bytes, start);
                    assert_eq!(chunk.used, start.len());
                    assert_eq!(line.done(), start.len() == 4);
                }
                if !line.done() {
                    assert!(line.next(Duration::ZERO).is_err());
                    assert!(line.keep().is_none());
                }
            }
        }
    }

    #[test]
    fn invalid_frame_lengths_never_start_a_line_or_allow_reuse() {
        let head = b"HTTP/1.1 200 OK\r\nConnection: keep-alive\r\n\r\n";
        for length in [1u32, 3, 24_002, u32::MAX] {
            let mut line = reply(&[head, &length.to_le_bytes()]);
            assert!(line.next(Duration::ZERO).unwrap().is_none());
            assert!(line.next(Duration::ZERO).is_err());
            assert!(line.keep().is_none());

            let mut line = reply(&[head, b"\x02\0\0\0ab", &length.to_le_bytes()]);
            assert!(line.next(Duration::ZERO).unwrap().is_none());
            assert!(line.next(Duration::ZERO).unwrap().is_some());
            assert!(line.next(Duration::ZERO).is_err());
            assert!(line.keep().is_none());
        }
    }

    #[test]
    fn an_expired_or_noisy_socket_is_never_taken_for_another_line() {
        let mut socket = reply(&[]).socket;
        let (tx, chunks) = mpsc::channel();
        socket.chunks = chunks;
        assert!(socket.available(1));
        assert!(!socket.available(2));
        socket.idle = Instant::now() - http::READ_TIMEOUT / 2;
        assert!(!socket.available(1));
        socket.idle = Instant::now();
        tx.send(Ok(b"extra".to_vec())).unwrap();
        assert!(!socket.available(1));
    }

    #[test]
    fn the_first_sound_deadline_also_covers_connect_and_write() {
        let now = Instant::now();
        assert_eq!(io_budget(now, now).unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert_eq!(
            io_budget(now + Duration::from_millis(12), now).unwrap(),
            Duration::from_millis(12)
        );
        assert_eq!(
            io_budget(now + Duration::from_secs(30), now).unwrap(),
            Duration::from_secs(2)
        );

        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let expired = |socket| Line::request(address.port(), Some("test"), 1, true, socket, b"{}", now);
        assert!(matches!(expired(None), Err(e) if e.kind() == io::ErrorKind::TimedOut));
        listener.set_nonblocking(true).unwrap();
        assert_eq!(listener.accept().unwrap_err().kind(), io::ErrorKind::WouldBlock);
        listener.set_nonblocking(false).unwrap();

        let old = Socket::open(TcpStream::connect(address).unwrap(), 1).unwrap();
        let (mut peer, _) = listener.accept().unwrap();
        assert!(matches!(expired(Some(old)), Err(e) if e.kind() == io::ErrorKind::TimedOut));
        peer.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        match peer.read(&mut [0; 1]) {
            Ok(0) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::ConnectionAborted | io::ErrorKind::ConnectionReset
                ) => {}
            result => panic!("expired request did not close without writing: {result:?}"),
        }
    }

    #[test]
    fn a_worker_that_closed_an_idle_socket_gets_a_fresh_request() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let old = Socket::open(TcpStream::connect(address).unwrap(), 1).unwrap();
        let (peer, _) = listener.accept().unwrap();
        peer.shutdown(Shutdown::Write).unwrap();
        assert!(matches!(
            old.chunks.recv_timeout(Duration::from_secs(5)),
            Err(RecvTimeoutError::Disconnected)
        ));

        let accept = std::thread::spawn(move || listener.accept().unwrap().0);
        let request = Line::request(
            address.port(),
            Some("test"),
            1,
            true,
            Some(old),
            b"{}",
            Instant::now() + Duration::from_secs(5),
        )
        .unwrap();
        assert!(!request.reused);
        let mut peer = accept.join().unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut start = [0; 20];
        peer.read_exact(&mut start).unwrap();
        assert_eq!(&start, b"POST /speak HTTP/1.1");
    }

    #[test]
    fn trailing_bytes_or_no_keep_alive_forbid_reuse() {
        for data in [
            b"HTTP/1.1 200 OK\r\nConnection: keep-alive\r\n\r\n\0\0\0\0extra".as_slice(),
            b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n\0\0\0\0",
        ] {
            let mut line = reply(&[data]);
            let chunk = line.next(Duration::ZERO).unwrap().unwrap();
            assert_eq!(chunk.used, 4);
            assert!(line.done() && line.keep().is_none());
        }
        let mut short = reply(&[b"HTTP/1.1 200 OK\r\nConnection: keep-alive\r\n\r\n\0\0"]);
        assert!(short.next(Duration::ZERO).unwrap().is_none());
        assert!(short.next(Duration::ZERO).is_err());
        assert!(short.keep().is_none());
    }
}
