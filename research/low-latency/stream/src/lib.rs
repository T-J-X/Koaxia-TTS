//! In-process streaming experiments. No changes to the server, bridge or their wire protocol.
//!
//! One [Worker] keeps a model on its own thread. Submitting another line deliberately
//! supersedes any unread result. Pass [Output::stop_flag] to the model's token loop.
//! [Phrases] offers an independent, optional front end for cleaned text.
#![forbid(unsafe_code)]

use std::fmt;

mod phrases;
mod worker;

pub use kafka_app_core::server::frames::{MAX_FRAME_SAMPLES, SAMPLE_RATE, pcm16};
pub use kafka_app_core::server::textnorm::{Lexicon, for_own_voice, normalize};
pub use phrases::Phrases;
pub use worker::{Event, Line, Output, QUEUE_DEPTH, Worker};

/// Maximum UTF-8 bytes accepted across an entire request. Covers the supervisor's
/// 600 characters, with headroom for applying the voice word list.
pub const MAX_TEXT_BYTES: usize = 8192;

/// Errors in the streaming protocol. A model error travels separately in [Event::Done].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Cancelled,
    Closed,
    TimedOut,
    Stalled,
    TooLong,
    InvalidUtf8,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Cancelled => "the line was cancelled or replaced",
            Self::Closed => "the line ended or the worker closed",
            Self::TimedOut => "no event arrived in time",
            Self::Stalled => "the consumer stopped taking audio",
            Self::TooLong => "the line exceeds the byte limit",
            Self::InvalidUtf8 => "the text contains invalid or incomplete UTF-8",
        })
    }
}

impl std::error::Error for Error {}
