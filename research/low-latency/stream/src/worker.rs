//! A single model, one current request and a bounded queue. The current request's
//! flag also identifies the line. A cancelled callback can still hold its flag,
//! but can never publish samples or completion into its successor's queue.

use std::collections::VecDeque;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use kafka_app_core::server::timings::Timings;

use super::{Error, MAX_FRAME_SAMPLES, MAX_TEXT_BYTES, pcm16};

/// At most one second of 24 kHz mono PCM can be queued. Small frames trade
/// synthesis headroom for a tighter memory bound.
pub const QUEUE_DEPTH: usize = 2;

/// Only a successful completion corresponds to a zero-length wire frame. On an
/// error the receiver knows whether any audio was already passed on.
#[derive(Debug, PartialEq)]
pub enum Event<T> {
    Pcm(Vec<i16>),
    Done(Result<T, String>),
}

/// Borrowed by a single rendering call, so a producer cannot escape its line.
pub struct Output<'a> {
    flag: Arc<AtomicBool>,
    deliver: &'a dyn Fn(Vec<i16>) -> Result<(), Error>,
}

impl Output<'_> {
    /// A fresh flag per line, suitable for Stop::watching. Treat it as read-only.
    /// Use [Line::cancel] to also wake a producer or consumer waiting for audio.
    pub fn stop_flag(&self) -> Arc<AtomicBool> {
        self.flag.clone()
    }

    /// Hand off one allocation directly when it fits. As in frames::Writer,
    /// empty input never means end of line. Larger inputs are split by sample.
    pub fn send(&self, pcm: Vec<i16>) -> Result<(), Error> {
        if pcm.is_empty() || pcm.len() > MAX_FRAME_SAMPLES {
            return self.send_slice(&pcm);
        }
        // A short slice of a very large allocation must not defeat the bound.
        let pcm = if pcm.capacity() > MAX_FRAME_SAMPLES {
            pcm.into_boxed_slice().into_vec()
        } else {
            pcm
        };
        (self.deliver)(pcm)
    }

    /// Copy borrowed samples once per frame. Backpressure is applied before
    /// copying the following frame, even for a whole sentence.
    pub fn send_slice(&self, pcm: &[i16]) -> Result<(), Error> {
        for frame in pcm.chunks(MAX_FRAME_SAMPLES) {
            (self.deliver)(frame.to_vec())?;
        }
        Ok(())
    }

    /// Convert resampled 24 kHz mono directly into each outgoing frame. This
    /// starts delivering large blocks before the whole block is converted.
    pub fn send_f32(&self, samples: &[f32]) -> Result<(), Error> {
        for frame in samples.chunks(MAX_FRAME_SAMPLES) {
            (self.deliver)(pcm16(frame))?;
        }
        Ok(())
    }
}

struct Request<T> {
    flag: Arc<AtomicBool>,
    pending: Option<String>,
    pcm: VecDeque<Vec<i16>>,
    done: Option<Result<T, String>>,
    stalled: bool,
}

struct State<T> {
    current: Option<Request<T>>,
    closed: bool,
    exited: bool,
}

impl<T> State<T> {
    fn request(&mut self, flag: &Arc<AtomicBool>) -> Result<&mut Request<T>, Error> {
        if self.closed {
            return Err(Error::Closed);
        }
        let Some(req) = &mut self.current else {
            return Err(if flag.load(Ordering::Acquire) {
                Error::Cancelled
            } else {
                Error::Closed
            });
        };
        if !Arc::ptr_eq(flag, &req.flag) {
            return Err(Error::Cancelled);
        }
        if req.stalled {
            return Err(Error::Stalled);
        }
        if flag.load(Ordering::Acquire) {
            return Err(Error::Cancelled);
        }
        Ok(req)
    }

    /// Callers drop the old request *after* unlocking. A model's result may
    /// have an expensive destructor or interact with other threads.
    fn replace(&mut self, next: Option<Request<T>>) -> Option<Request<T>> {
        if let Some(old) = &self.current {
            old.flag.store(true, Ordering::Release);
        }
        std::mem::replace(&mut self.current, next)
    }
}

struct Shared<T> {
    state: Mutex<State<T>>,
    // Publish state changes and check the predicates under the same lock.
    // Wake all because a stale receiver can be waiting on this condition too.
    changed: Condvar,
    stall: Duration,
}

impl<T> Shared<T> {
    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn close(&self, exited: bool) {
        let old = {
            let mut state = self.lock();
            state.closed = true;
            state.exited |= exited;
            state.replace(None)
        };
        self.changed.notify_all();
        drop(old);
    }

    fn next(&self) -> Option<(String, Arc<AtomicBool>)> {
        let mut state = self
            .changed
            .wait_while(self.lock(), |s| {
                !s.closed && !s.current.as_ref().is_some_and(|r| r.pending.is_some())
            })
            .unwrap_or_else(|e| e.into_inner());
        let req = state.current.as_mut()?;
        Some((req.pending.take()?, req.flag.clone()))
    }

    fn deliver(&self, flag: &Arc<AtomicBool>, frame: Vec<i16>) -> Result<(), Error> {
        let (mut state, _) = self
            .changed
            .wait_timeout_while(self.lock(), self.stall, |s| {
                s.request(flag).is_ok_and(|r| r.pcm.len() >= QUEUE_DEPTH)
            })
            .unwrap_or_else(|e| e.into_inner());
        let req = state.request(flag)?;
        if req.pcm.len() >= QUEUE_DEPTH {
            req.stalled = true;
            req.pcm.clear();
            flag.store(true, Ordering::Release);
            self.changed.notify_all();
            return Err(Error::Stalled);
        }
        let wake = req.pcm.is_empty();
        req.pcm.push_back(frame);
        drop(state);
        if wake {
            self.changed.notify_all();
        }
        Ok(())
    }

    fn run(&self, mut render: impl FnMut(String, &Output<'_>) -> Result<T, String>) {
        while let Some((text, flag)) = self.next() {
            if flag.load(Ordering::Acquire) {
                continue;
            }
            let output = Output {
                flag: flag.clone(),
                deliver: &|frame| self.deliver(&flag, frame),
            };
            let result = render(text, &output);
            let mut state = self.lock();
            if let Ok(req) = state.request(&flag) {
                req.done = Some(result);
            }
            drop(state);
            // A model may also set its own stop flag on the way out.
            self.changed.notify_all();
        }
    }
}

/// Mark the worker closed even if a test build unwinds while rendering.
struct Exit<T>(Arc<Shared<T>>);

impl<T> Drop for Exit<T> {
    fn drop(&mut self) {
        self.0.close(true);
    }
}

/// A warm thread for one model. This does not replace process isolation for a
/// driver that can hang. Dropping the worker asks it to stop without blocking.
pub struct Worker<T> {
    shared: Arc<Shared<T>>,
}

impl<T: Send + 'static> Worker<T> {
    /// The closure owns its warmed engine across calls. Report a model error
    /// through the result even when some audio has already been emitted.
    pub fn spawn(render: impl FnMut(String, &Output<'_>) -> Result<T, String> + Send + 'static) -> io::Result<Self> {
        Self::with_stall_timeout(Timings::default().stall, render)
    }

    /// Stop a producer waiting on a full queue for longer than this duration.
    pub fn with_stall_timeout(
        stall: Duration,
        render: impl FnMut(String, &Output<'_>) -> Result<T, String> + Send + 'static,
    ) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                current: None,
                closed: false,
                exited: false,
            }),
            changed: Condvar::new(),
            stall,
        });
        let worker = shared.clone();
        std::thread::Builder::new()
            .name("speech-stream".into())
            .spawn(move || {
                let _exit = Exit(worker.clone());
                worker.run(render);
            })?;
        Ok(Self { shared })
    }

    /// Only the newest request is wanted. A rejected request leaves the
    /// previous line alone. A pending line replaced before it starts is skipped.
    pub fn submit(&self, mut text: String) -> Result<Line<T>, Error> {
        if text.len() > MAX_TEXT_BYTES {
            return Err(Error::TooLong);
        }
        text.shrink_to_fit();
        let flag = Arc::new(AtomicBool::new(false));
        let request = Request {
            flag: flag.clone(),
            pending: Some(text),
            pcm: VecDeque::with_capacity(QUEUE_DEPTH),
            done: None,
            stalled: false,
        };
        let old = {
            let mut state = self.shared.lock();
            if state.closed {
                return Err(Error::Closed);
            }
            state.replace(Some(request))
        };
        self.shared.changed.notify_all();
        drop(old);
        Ok(Line {
            shared: self.shared.clone(),
            flag,
        })
    }

    /// Stop and wait for the rendering closure to release its model. A stalled
    /// native call cannot be killed from here. A timeout leaves the thread detached.
    pub fn shutdown(self, timeout: Duration) -> Result<(), Error> {
        self.shared.close(false);
        let (state, _) = self
            .shared
            .changed
            .wait_timeout_while(self.shared.lock(), timeout, |s| !s.exited)
            .unwrap_or_else(|e| e.into_inner());
        if state.exited { Ok(()) } else { Err(Error::TimedOut) }
    }
}

impl<T> Drop for Worker<T> {
    fn drop(&mut self) {
        self.shared.close(false);
    }
}

/// One receive handle. Dropping it also cancels its line.
pub struct Line<T> {
    shared: Arc<Shared<T>>,
    flag: Arc<AtomicBool>,
}

impl<T> Line<T> {
    /// A timeout leaves the request alive. Callers apply their own first-audio
    /// and gap deadlines and cancel on expiry. Completion is delivered once.
    pub fn recv_timeout(&self, timeout: Duration) -> Result<Event<T>, Error> {
        let (mut state, _) = self
            .shared
            .changed
            .wait_timeout_while(self.shared.lock(), timeout, |s| {
                s.request(&self.flag)
                    .is_ok_and(|r| r.pcm.is_empty() && r.done.is_none())
            })
            .unwrap_or_else(|e| e.into_inner());
        let req = state.request(&self.flag)?;
        if let Some(frame) = req.pcm.pop_front() {
            let wake = req.pcm.len() == QUEUE_DEPTH - 1;
            drop(state);
            if wake {
                self.shared.changed.notify_all();
            }
            return Ok(Event::Pcm(frame));
        }
        if let Some(result) = req.done.take() {
            state.current = None;
            return Ok(Event::Done(result));
        }
        Err(Error::TimedOut)
    }

    /// Wakes a producer blocked by backpressure and discards any queued audio.
    pub fn cancel(&self) {
        let old = {
            let mut state = self.shared.lock();
            if !state.current.as_ref().is_some_and(|r| Arc::ptr_eq(&r.flag, &self.flag)) {
                return;
            }
            state.replace(None)
        };
        self.shared.changed.notify_all();
        drop(old);
    }
}

impl<T> Drop for Line<T> {
    fn drop(&mut self) {
        self.cancel();
    }
}
