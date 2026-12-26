//! Optional local experiment with supersession over a pair of anonymous pipes.
//! No ports, file arguments or app protocol changes. See README for the wire format.

use std::{
    io::{self, Read, Write},
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

use koaxia_stream::{Error, Event, Line, MAX_FRAME_SAMPLES, MAX_TEXT_BYTES, Worker};

use crate::{Result, Stats};

const CANCELLED: u32 = u32::MAX;
const FAILED: u32 = u32::MAX - 1;
const TEXT_PART: u32 = 1 << 31;
const TIMEOUT: Duration = Duration::from_secs(30);
type Ticket = (u64, Arc<Line<Stats>>);

// Only the newest ID may receive more text. A cancelled sender can have
// additional packets in flight. Drain those without touching its successor.
enum InputState {
    Complete,
    Open(usize),
    Retired,
}

fn ingest(input: impl Read, w: Arc<Worker<Stats>>, tx: mpsc::SyncSender<Ticket>) -> Result<()> {
    let mut current = None;
    let result = read_requests(input, w, &tx, &mut current);
    // A clean EOF drains the final line. A framing error aborts it.
    if result.is_err()
        && let Some(line) = current
    {
        line.cancel();
    }
    result
}

fn read_requests(
    mut input: impl Read,
    w: Arc<Worker<Stats>>,
    tx: &mpsc::SyncSender<Ticket>,
    current: &mut Option<Arc<Line<Stats>>>,
) -> Result<()> {
    let mut newest = 0;
    let mut state = InputState::Complete;
    loop {
        let mut id = [0; 8];
        if input.read(&mut id[..1])? == 0 {
            if matches!(state, InputState::Open(_)) {
                return Err("missing text end marker".into());
            }
            return Ok(());
        }
        input.read_exact(&mut id[1..])?;
        let id = u64::from_le_bytes(id);
        let mut length = [0; 4];
        input.read_exact(&mut length)?;
        let length = u32::from_le_bytes(length);
        let part = length & TEXT_PART != 0;
        let n = (length & !TEXT_PART) as usize;
        if id == 0 || n > MAX_TEXT_BYTES {
            return Err("invalid request header".into());
        }
        if !part && n == 0 {
            // A late cancel for a superseded request cannot cancel its successor.
            if id == newest
                && let Some(line) = current.as_ref()
            {
                line.cancel();
                state = InputState::Retired;
            }
            continue;
        }
        let mut bytes = vec![0; n];
        input.read_exact(&mut bytes)?;
        if part && (id < newest || (id == newest && matches!(state, InputState::Retired))) {
            continue;
        }
        if part
            && id == newest
            && let InputState::Open(total) = state
        {
            if n > MAX_TEXT_BYTES - total {
                return Err("text stream too long".into());
            }
            let active = current.as_ref().ok_or("no active text stream")?;
            let push = if n == 0 {
                active.finish()
            } else {
                active.push_bytes(&bytes)
            };
            state = match push {
                Ok(()) if n == 0 => InputState::Complete,
                Ok(()) => InputState::Open(total + n),
                // The model can fail before a valid suffix arrives. Preserve
                // its terminal response and the already loaded worker.
                Err(Error::Stalled | Error::Closed | Error::Cancelled) => InputState::Retired,
                Err(error) => return Err(error.into()),
            };
            continue;
        }
        if id <= newest || n == 0 {
            return Err("expected a new, nonempty text request".into());
        }
        let line = if part {
            let line = w.begin()?;
            line.push_bytes(&bytes)?;
            Arc::new(line)
        } else {
            Arc::new(w.submit(String::from_utf8(bytes)?)?)
        };
        state = if part {
            InputState::Open(n)
        } else {
            InputState::Complete
        };
        newest = id;
        *current = Some(line.clone());
        tx.send((id, line)).map_err(|_| "reply pipe closed")?;
    }
}

// Only one outstanding write. A non-reading client can otherwise wedge
// stdout indefinitely, even after the model queue has detected its stall.
fn write_frames(
    mut output: impl Write,
    packets: mpsc::Receiver<Vec<u8>>,
    ack: mpsc::SyncSender<Vec<u8>>,
) -> io::Result<()> {
    for packet in packets {
        output.write_all(&packet)?;
        output.flush()?;
        if ack.send(packet).is_err() {
            break;
        }
    }
    Ok(())
}

fn replies(
    tickets: mpsc::Receiver<Ticket>,
    packets: mpsc::SyncSender<Vec<u8>>,
    ack: mpsc::Receiver<Vec<u8>>,
    timeout: Duration,
) -> Result<()> {
    let mut packet = Vec::with_capacity(12 + 2 * MAX_FRAME_SAMPLES);
    for (id, line) in tickets {
        loop {
            packet.clear();
            packet.extend_from_slice(&id.to_le_bytes());
            let (code, samples) = match line.recv_timeout(TIMEOUT) {
                Ok(Event::Pcm(pcm)) => ((pcm.len() * 2) as u32, Some(pcm)),
                Ok(Event::Done(Ok(_))) => (0, None),
                Err(Error::Cancelled) => (CANCELLED, None),
                Ok(Event::Done(Err(_))) | Err(Error::Stalled) => (FAILED, None),
                Err(e) => return Err(e.into()),
            };
            packet.extend_from_slice(&code.to_le_bytes());
            if let Some(pcm) = samples {
                packet.extend(pcm.into_iter().flat_map(i16::to_le_bytes));
            }
            // No new send before the writer has returned the previous buffer.
            packets.try_send(packet).map_err(|_| "reply writer unavailable")?;
            packet = ack
                .recv_timeout(timeout)
                .map_err(|_| "reply writer failed or stalled")?;
            if code == 0 || code >= FAILED {
                break;
            }
        }
    }
    Ok(())
}

fn serve(
    w: Worker<Stats>,
    input: impl Read + Send + 'static,
    output: impl Write + Send + 'static,
    timeout: Duration,
) -> Result<()> {
    let (tx, rx) = mpsc::sync_channel(1);
    let (packets, writes) = mpsc::sync_channel(1);
    let (ack, written) = mpsc::sync_channel(1);
    let writer = thread::Builder::new()
        .name("pcm".into())
        .spawn(move || write_frames(output, writes, ack))?;
    let owner = Arc::new(w);
    let reader = owner.clone();
    let incoming = thread::Builder::new()
        .name("requests".into())
        .spawn(move || ingest(input, reader, tx))?;
    // Do not wait on either blocked pipe on fatal errors. This routine is
    // only used by the isolated child, which exits immediately on failure.
    replies(rx, packets, written, timeout)?;
    writer.join().map_err(|_| "reply writer failed")??;
    incoming.join().map_err(|_| "request reader failed")??;
    Arc::try_unwrap(owner)
        .map_err(|_| "reader still active")?
        .shutdown(Duration::from_secs(10))?;
    Ok(())
}

#[cfg(unix)]
pub fn stdio(w: Worker<Stats>) -> Result<()> {
    use std::os::fd::AsFd;
    // A separate descriptor keeps a blocked writer from holding the global
    // stdout lock during process exit. No extra buffering on the pipe.
    let output = std::fs::File::from(io::stdout().as_fd().try_clone_to_owned()?);
    serve(w, io::stdin(), output, TIMEOUT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[derive(Clone, Default)]
    struct Capture(Arc<std::sync::Mutex<Vec<u8>>>);
    impl Write for Capture {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().write(b)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn exchange(w: Worker<Stats>, bytes: Vec<u8>) -> Vec<u8> {
        let output = Capture::default();
        serve(w, Cursor::new(bytes), output.clone(), TIMEOUT).unwrap();
        output.0.lock().unwrap().clone()
    }

    fn request(id: u64, body: &[u8]) -> Vec<u8> {
        [id.to_le_bytes().as_slice(), &(body.len() as u32).to_le_bytes(), body].concat()
    }

    fn fragment(id: u64, body: &[u8]) -> Vec<u8> {
        let mut data = request(id, body);
        data[11] |= 0x80;
        data
    }

    fn collect() -> Worker<Stats> {
        Worker::spawn_streaming(|s, out| {
            assert!(out.streaming() && s.is_empty());
            let mut bytes = Vec::new();
            while let Some(mut chunk) = out.next_bytes(TIMEOUT).map_err(|e| e.to_string())? {
                bytes.append(&mut chunk);
            }
            if bytes != "Café.".as_bytes() {
                return Err("unexpected byte sequence".into());
            }
            out.send(vec![1]).map_err(|e| e.to_string())?;
            Ok(Stats::default())
        })
        .unwrap()
    }

    #[test]
    fn input_can_split_at_any_byte_without_advancing_the_request() {
        let mut input = Vec::new();
        for b in "Café.".as_bytes() {
            input.extend(fragment(2, &[*b]));
        }
        input.extend(fragment(2, b""));
        let expected = [request(2, &[1, 0]), request(2, &[])].concat();
        assert_eq!(exchange(collect(), input), expected);
    }

    #[test]
    fn truncated_or_duplicate_text_end_marker_is_fatal() {
        for bytes in [
            fragment(1, b"incomplete"),
            fragment(1, b""),
            [fragment(1, "Café.".as_bytes()), fragment(1, b""), fragment(1, b"")].concat(),
            [fragment(1, b"complete"), fragment(1, &[0xff])].concat(),
        ] {
            assert!(serve(collect(), Cursor::new(bytes), io::sink(), TIMEOUT).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn suffix_in_flight_after_model_failure_or_replacement_is_safe() -> Result<()> {
        use std::net::Shutdown;
        use std::os::unix::net::UnixStream;
        let (mut client, child) = UnixStream::pair()?;
        client.set_read_timeout(Some(Duration::from_secs(3)))?;
        let w = Worker::spawn_streaming(|text, out| {
            if out.streaming() {
                out.next_bytes(TIMEOUT).map_err(|e| e.to_string())?;
                return Err("rejected by model".into());
            }
            assert_eq!(text, "next");
            out.send(vec![7]).map_err(|e| e.to_string())?;
            Ok(Stats::default())
        })?;
        let reader = child.try_clone()?;
        let worker = thread::spawn(move || serve(w, reader, child, TIMEOUT));
        client.write_all(&fragment(1, b"reject"))?;
        let mut status = [0; 12];
        client.read_exact(&mut status)?;
        assert_eq!(&status[8..], &FAILED.to_le_bytes());
        client.write_all(&fragment(1, b"late"))?;
        client.write_all(&fragment(1, b""))?;
        client.write_all(&request(2, b"next"))?;
        client.write_all(&fragment(1, b"even later"))?;
        client.write_all(&fragment(1, b""))?;
        client.shutdown(Shutdown::Write)?;
        let mut result = Vec::new();
        client.read_to_end(&mut result)?;
        worker.join().unwrap()?;
        assert_eq!(result, [request(2, &[7, 0]), request(2, &[])].concat());
        Ok(())
    }

    fn simple() -> Worker<Stats> {
        Worker::spawn(|_, out| {
            out.send(vec![1, -2]).map_err(|e| e.to_string())?;
            Ok(Stats::default())
        })
        .unwrap()
    }

    #[test]
    fn wire_is_little_endian_and_eof_drains_the_last_request() {
        let mut input = request(12, b"ready");
        input.extend(request(11, b"")); // stale cancel
        let result = exchange(simple(), input);
        let mut expected = request(12, &[1, 0, 254, 255]);
        expected.extend(request(12, &[]));
        assert_eq!(result, expected);
    }

    fn slow() -> Worker<Stats> {
        Worker::spawn(|text, out| {
            if text == "old" {
                let deadline = std::time::Instant::now() + Duration::from_secs(2);
                while !out.stop_flag().load(std::sync::atomic::Ordering::Acquire) {
                    if std::time::Instant::now() >= deadline {
                        return Err("never cancelled".to_owned());
                    }
                    std::thread::park_timeout(Duration::from_millis(1));
                }
                return Err("cancelled".to_owned());
            }
            out.send(vec![7]).map_err(|e| e.to_string())?;
            Ok(Stats::default())
        })
        .unwrap()
    }

    #[test]
    fn blocked_old_request_is_released_by_new_input() {
        let bytes = [request(1, b"old"), request(2, b"new")].concat();
        let result = exchange(slow(), bytes);
        assert_eq!(&result[8..12], &CANCELLED.to_le_bytes());
        assert_eq!(result[12..], [request(2, &[7, 0]), request(2, &[])].concat());
    }

    #[test]
    fn a_cancel_works_without_a_successor() {
        let bytes = [request(1, b"old"), request(1, b"")].concat();
        let result = exchange(slow(), bytes);
        assert_eq!(result.len(), 12);
        assert_eq!(&result[8..], &CANCELLED.to_le_bytes());
    }

    #[test]
    fn truncated_followup_aborts_the_active_request() {
        let bytes = [request(1, b"old"), vec![1, 2]].concat();
        let output = Capture::default();
        assert!(serve(slow(), Cursor::new(bytes), output.clone(), TIMEOUT).is_err());
        assert_eq!(&output.0.lock().unwrap()[8..], &CANCELLED.to_le_bytes());
    }

    #[test]
    fn blocked_output_cannot_hold_the_process_open() {
        struct Blocked(mpsc::Receiver<()>);
        impl Write for Blocked {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                let _ = self.0.recv_timeout(Duration::from_secs(3));
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let (open, gate) = mpsc::channel();
        let input = Cursor::new(request(1, b"ok"));
        let err = serve(simple(), input, Blocked(gate), Duration::from_millis(100)).unwrap_err();
        drop(open);
        assert!(err.to_string().contains("stalled"));
    }

    #[test]
    fn malformed_header_payload_or_reused_id_fails_closed() {
        let cases = [
            vec![1],
            request(0, b"bad"),
            request(1, &[0xff]),
            request(1, &vec![0; MAX_TEXT_BYTES + 1]),
            [request(1, b"a"), request(1, b"b")].concat(),
        ];
        for bytes in cases {
            assert!(serve(simple(), Cursor::new(bytes), io::sink(), TIMEOUT).is_err());
        }
    }
}
