//! What a line's sound looks like between two processes, for whoever sends or reads it: the server to the bridge, a
//! process that speaks (`voice_worker`) to the server. 16-bit mono samples in frames, a `u32` little-endian byte count
//! before each, and a count of 0 at the end of the line. A connection that closes without that end is a line that
//! failed part way.

use std::io::{self, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;

use super::http::{self, Conn};

/// The bridge's sample rate.
pub const SAMPLE_RATE: u32 = 24_000;
/// The most samples one frame carries: half a second (`MAX_FRAME_BYTES` in httpd.py). The bridge takes a frame of more
/// than 4 MiB for a lost place in the stream.
pub const MAX_FRAME_SAMPLES: usize = SAMPLE_RATE as usize / 2;
/// The end frame: a zero length.
pub const END: [u8; 4] = [0, 0, 0, 0];

/// What every call to a worker carries in pipe mode (R2, `Transport` pipe): the key's name in the worker's environment,
/// and the header that carries it (`WORKER_KEY_ENV` and `KEY_HEADER` in httpd.py). The worker listens on a port of
/// 127.0.0.1, which every account on the PC can reach; its environment only this user can read.
pub const KEY_ENV: &str = "KAFKA_TTS_WORKER_KEY";
pub const KEY_HEADER: &str = "X-Kafka-Key";

/// `samples` as frames of at most [`MAX_FRAME_SAMPLES`]; nothing for no samples, since an empty frame ends the line.
pub fn frames(samples: &[i16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 2 + 4 * samples.len().div_ceil(MAX_FRAME_SAMPLES));
    for part in samples.chunks(MAX_FRAME_SAMPLES) {
        out.extend_from_slice(&(part.len() as u32 * 2).to_le_bytes());
        out.extend(part.iter().flat_map(|s| s.to_le_bytes()));
    }
    out
}

/// -1..1 as 16-bit samples (`to_pcm16`): louder ones are cut off there, and what is no number is silence.
pub fn pcm16(samples: &[f32]) -> Vec<i16> {
    samples.iter().map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16).collect()
}

/// Follows the frames a reply carries, to tell whether its end frame came (`FrameEnd`).
#[derive(Default)]
pub struct FrameEnd {
    buf: Vec<u8>,
    left: u64,
    pub done: bool,
    /// Once a length breaks the PCM contract the relay must not trust this connection again.
    pub(super) invalid: bool,
}

impl FrameEnd {
    /// Follows `data`; returns how many of its bytes belong to the reply (all, or up to the end frame's last).
    pub fn feed(&mut self, data: &[u8]) -> usize {
        let mut i = 0;
        while i < data.len() && !self.done {
            if self.left > 0 {
                let take = self.left.min((data.len() - i) as u64);
                self.left -= take;
                i += take as usize;
                continue;
            }
            let need = 4 - self.buf.len();
            let end = (i + need).min(data.len());
            self.buf.extend_from_slice(&data[i..end]);
            i = end;
            if self.buf.len() == 4 {
                let length = u32::from_le_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]]);
                self.buf.clear();
                if length == 0 {
                    self.done = true;
                } else if !length.is_multiple_of(2) || length as usize > MAX_FRAME_SAMPLES * 2 {
                    self.invalid = true;
                }
                self.left = u64::from(length);
            }
        }
        i
    }
}

/// Writes to the client from a thread of its own, and tells whether the client is still there (`Writer`). A write that
/// fails sets `gone` too, so that flag alone says whether anyone still wants the line.
pub struct Writer {
    tx: Option<Sender<Vec<u8>>>,
    failed: Arc<AtomicBool>,
    gone: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    pub fn new(stream: &dyn http::Duplex, gone: Arc<AtomicBool>) -> io::Result<Writer> {
        let mut out = stream.try_clone()?;
        let failed = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let (f, g) = (failed.clone(), gone.clone());
        let thread = std::thread::Builder::new()
            .name("kafkatts-writer".into())
            .spawn(move || {
                for data in rx {
                    if f.load(Ordering::SeqCst) {
                        continue;
                    }
                    if out.write_all(&data).and_then(|()| out.flush()).is_err() {
                        f.store(true, Ordering::SeqCst);
                        g.store(true, Ordering::SeqCst);
                    }
                }
            })?;
        Ok(Writer {
            tx: Some(tx),
            failed,
            gone,
            thread: Some(thread),
        })
    }

    pub fn write(&self, data: &[u8]) -> io::Result<()> {
        self.write_owned(data.to_vec())
    }

    /// Forward a whole batch of frames without copying it into a second allocation for the writer.
    pub(super) fn write_owned(&self, data: Vec<u8>) -> io::Result<()> {
        if self.failed.load(Ordering::SeqCst) {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "the client hung up"));
        }
        if let Some(tx) = &self.tx {
            tx.send(data)
                .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "the writer stopped"))?;
        }
        Ok(())
    }

    /// Sends `samples` as frames: nothing for none.
    pub fn sound(&self, samples: &[i16]) -> io::Result<()> {
        if samples.is_empty() {
            return Ok(());
        }
        self.write_owned(frames(samples))
    }

    /// Ends the line.
    pub fn end(&self) -> io::Result<()> {
        self.write(&END)
    }

    /// False once the client has closed the connection (it sends nothing after its request).
    pub fn alive(&self) -> bool {
        !self.failed.load(Ordering::SeqCst) && !self.gone.load(Ordering::SeqCst)
    }

    pub fn finish(&mut self) {
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.finish();
    }
}

/// Watches the client's side of the connection: the bridge sends nothing after its request, so input ending
/// (or failing) means it hung up. The watch ends when the line does.
pub fn watch_hangup(conn: &Conn) -> http::Watch {
    conn.end_of_request();
    conn.stream.watch_hangup()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_end_is_found_across_chunks() {
        let mut data = 3u32.to_le_bytes().to_vec();
        data.extend_from_slice(b"abc");
        data.extend_from_slice(&2u32.to_le_bytes());
        data.extend_from_slice(b"de");
        data.extend_from_slice(&END);
        for cut in 0..data.len() {
            let mut end = FrameEnd::default();
            end.feed(&data[..cut]);
            assert!(!end.done);
            end.feed(&data[cut..]);
            assert!(end.done);
        }
    }

    #[test]
    fn no_frame_is_empty_odd_or_long() {
        assert!(frames(&[]).is_empty());
        for n in [1, 2, MAX_FRAME_SAMPLES, MAX_FRAME_SAMPLES + 1, 3 * MAX_FRAME_SAMPLES] {
            let samples: Vec<i16> = (0..n).map(|i| i as i16).collect();
            let out = frames(&samples);
            let (mut at, mut back) = (0, Vec::new());
            while at < out.len() {
                let len = u32::from_le_bytes(out[at..at + 4].try_into().unwrap()) as usize;
                assert!((2..=24_000).contains(&len) && len.is_multiple_of(2), "{n}: {len}");
                back.extend_from_slice(&out[at + 4..at + 4 + len]);
                at += 4 + len;
            }
            assert_eq!(back, samples.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<_>>());
            // The end frame is the only one that ends the line.
            let mut end = FrameEnd::default();
            assert_eq!((end.feed(&out), end.done), (out.len(), false));
            end.feed(&END);
            assert!(end.done);
        }
    }

    #[test]
    fn samples_are_cut_off_at_full_volume() {
        assert_eq!(
            pcm16(&[0.0, 1.0, -1.0, 2.0, -3.0, 0.5, f32::NAN]),
            [0, 32767, -32767, 32767, -32767, 16383, 0]
        );
    }
}
