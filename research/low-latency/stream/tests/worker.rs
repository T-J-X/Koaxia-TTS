use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::Duration;

use kafka_app_core::server::frames;
use koaxia_stream::{Error, Event, MAX_FRAME_SAMPLES, MAX_TEXT_BYTES, QUEUE_DEPTH, Worker};

const WAIT: Duration = Duration::from_secs(5);

#[test]
fn a_model_lives_across_lines_and_pcm_moves_without_a_copy() {
    let mut count = 0;
    let worker = Worker::spawn(move |_, out| {
        count += 1;
        let samples = vec![count, -count];
        let address = samples.as_ptr() as usize;
        out.send(samples).unwrap();
        Ok(address)
    })
    .unwrap();
    for n in 1..=30 {
        let line = worker.submit("Next".into()).unwrap();
        let Event::Pcm(frame) = line.recv_timeout(WAIT).unwrap() else {
            panic!("no audio")
        };
        assert_eq!(frame, [n, -n]);
        assert_eq!(line.recv_timeout(WAIT), Ok(Event::Done(Ok(frame.as_ptr() as usize))));
        assert_eq!(line.recv_timeout(Duration::ZERO), Err(Error::Closed));
    }
    worker.shutdown(WAIT).unwrap();
}

#[test]
fn split_borrowed_or_owned_pcm_matches_real_frames_byte_for_byte() {
    let pcm: Vec<_> = (0..3 * MAX_FRAME_SAMPLES + 1).map(|n| n as i16).collect();
    let expected = frames::frames(&pcm);
    let worker = Worker::spawn(move |text, out| {
        out.send(Vec::new()).unwrap();
        if text == "borrow" {
            out.send_slice(&pcm).unwrap();
        } else {
            out.send(pcm.clone()).unwrap();
        }
        Ok(())
    })
    .unwrap();
    for text in ["borrow", "own"] {
        let line = worker.submit(text.into()).unwrap();
        let mut bytes = Vec::new();
        loop {
            match line.recv_timeout(WAIT).unwrap() {
                Event::Pcm(frame) => {
                    assert!((1..=MAX_FRAME_SAMPLES).contains(&frame.len()));
                    bytes.extend(frames::frames(&frame));
                }
                Event::Done(result) => {
                    result.unwrap();
                    break;
                }
            }
        }
        assert_eq!(bytes, expected);
        let mut end = frames::FrameEnd::default();
        end.feed(&bytes);
        assert!(!end.done);
        end.feed(&frames::END);
        assert!(end.done);
    }
}

#[test]
fn a_small_frame_cannot_keep_a_large_allocation_queued() {
    let worker = Worker::spawn(move |_, out| {
        let mut frame = Vec::with_capacity(100 * MAX_FRAME_SAMPLES);
        frame.push(-7);
        out.send(frame).unwrap();
        Ok(())
    })
    .unwrap();
    let line = worker.submit("Go".into()).unwrap();
    let Event::Pcm(frame) = line.recv_timeout(WAIT).unwrap() else {
        panic!("no audio")
    };
    assert_eq!(frame, [-7]);
    assert!(frame.capacity() <= MAX_FRAME_SAMPLES);
}

#[test]
fn silence_and_errors_before_and_after_audio_are_distinct() {
    let worker = Worker::spawn(|text, out| match text.as_str() {
        "" => Ok(()),
        "before" => Err("model".into()),
        _ => {
            out.send(vec![1]).unwrap();
            Err("model".into())
        }
    })
    .unwrap();
    for text in ["", "before", "after"] {
        let line = worker.submit(text.into()).unwrap();
        if text == "after" {
            assert_eq!(line.recv_timeout(WAIT), Ok(Event::Pcm(vec![1])));
        }
        let result = if text.is_empty() { Ok(()) } else { Err("model".into()) };
        assert_eq!(line.recv_timeout(WAIT), Ok(Event::Done(result)));
    }
}

#[test]
fn rejected_text_and_a_consumer_timeout_do_not_cancel_the_current_line() {
    let (go, wait) = mpsc::channel();
    let worker = Worker::spawn(move |text, _| {
        wait.recv_timeout(WAIT).unwrap();
        Ok(text)
    })
    .unwrap();
    let line = worker.submit("Hello".into()).unwrap();
    assert_eq!(line.recv_timeout(Duration::ZERO), Err(Error::TimedOut));
    assert!(matches!(
        worker.submit("x".repeat(MAX_TEXT_BYTES + 1)),
        Err(Error::TooLong)
    ));
    go.send(()).unwrap();
    assert_eq!(line.recv_timeout(WAIT), Ok(Event::Done(Ok("Hello".into()))));
}

#[test]
fn a_cancel_or_drop_wakes_the_full_queue_and_discards_its_samples() {
    let (ready, filled) = mpsc::channel();
    let (reported, result) = mpsc::channel();
    let worker = Worker::spawn(move |text, out| {
        if text == "new" {
            return Ok(());
        }
        for n in 0..QUEUE_DEPTH {
            out.send(vec![n as i16]).unwrap();
        }
        ready.send(out.stop_flag()).unwrap();
        reported.send(out.send(vec![-1])).unwrap();
        Ok(())
    })
    .unwrap();
    for drop_line in [false, true] {
        let line = worker.submit("old".into()).unwrap();
        let flag = filled.recv_timeout(WAIT).unwrap();
        assert!(!flag.load(Ordering::Acquire));
        assert!(result.try_recv().is_err());
        if drop_line {
            drop(line);
        } else {
            line.cancel();
            assert_eq!(line.recv_timeout(WAIT), Err(Error::Cancelled));
        }
        assert_eq!(result.recv_timeout(WAIT).unwrap(), Err(Error::Cancelled));
        assert!(flag.load(Ordering::Acquire));
        let new = worker.submit("new".into()).unwrap();
        assert_eq!(new.recv_timeout(WAIT), Ok(Event::Done(Ok(()))));
    }
}

#[test]
fn late_output_and_completion_are_ignored_and_superseded_pending_work_never_starts() {
    let (ready, started) = mpsc::channel();
    let (go, wait) = mpsc::channel();
    let worker = Worker::spawn(move |text, out| {
        if text == "first" {
            out.send(vec![1]).unwrap();
            ready.send(()).unwrap();
            wait.recv_timeout(WAIT).unwrap();
            // Even a callback that clears its old stop flag cannot write to a successor.
            out.stop_flag().store(false, Ordering::Release);
            assert_eq!(out.send(vec![2]), Err(Error::Cancelled));
        } else {
            assert_eq!(text, "last");
            out.send(vec![3]).unwrap();
        }
        Ok(text)
    })
    .unwrap();
    let first = worker.submit("first".into()).unwrap();
    started.recv_timeout(WAIT).unwrap();
    let middle = worker.submit("middle".into()).unwrap();
    let last = worker.submit("last".into()).unwrap();
    assert_eq!(first.recv_timeout(WAIT), Err(Error::Cancelled));
    assert_eq!(middle.recv_timeout(WAIT), Err(Error::Cancelled));
    drop(middle);
    go.send(()).unwrap();
    assert_eq!(last.recv_timeout(WAIT), Ok(Event::Pcm(vec![3])));
    drop(first);
    assert_eq!(last.recv_timeout(WAIT), Ok(Event::Done(Ok("last".into()))));
}

#[test]
fn stalled_consumer_stops_production_even_if_model_ignores_the_error() {
    let (report, result) = mpsc::channel();
    let worker = Worker::with_stall_timeout(Duration::ZERO, move |text, out| {
        if text == "stall" {
            for _ in 0..QUEUE_DEPTH {
                out.send(vec![1]).unwrap();
            }
            report.send(out.send(vec![2])).unwrap();
            assert!(out.stop_flag().load(Ordering::Acquire));
        }
        Ok(())
    })
    .unwrap();
    let line = worker.submit("stall".into()).unwrap();
    assert_eq!(result.recv_timeout(WAIT).unwrap(), Err(Error::Stalled));
    assert_eq!(line.recv_timeout(WAIT), Err(Error::Stalled));
    let fresh = worker.submit("new".into()).unwrap();
    assert_eq!(fresh.recv_timeout(WAIT), Ok(Event::Done(Ok(()))));
}

#[test]
fn a_hung_model_cannot_hold_shutdown_forever() {
    let (ready, started) = mpsc::channel();
    let (go, wait) = mpsc::channel();
    let (exit, exited) = mpsc::channel();
    let worker = Worker::spawn(move |_, out| {
        ready.send(out.stop_flag()).unwrap();
        wait.recv_timeout(WAIT).unwrap();
        exit.send(out.send(vec![1])).unwrap();
        Ok(())
    })
    .unwrap();
    let line = worker.submit("Hang".into()).unwrap();
    let flag = started.recv_timeout(WAIT).unwrap();
    assert_eq!(worker.shutdown(Duration::ZERO), Err(Error::TimedOut));
    assert!(flag.load(Ordering::Acquire));
    assert_eq!(line.recv_timeout(WAIT), Err(Error::Closed));
    go.send(()).unwrap();
    assert_eq!(exited.recv_timeout(WAIT).unwrap(), Err(Error::Closed));
}

#[test]
fn a_burst_of_concurrent_submissions_cannot_delay_cancellation_past_the_current_token() {
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;

    let (full, waiting) = mpsc::channel();
    let (blocked, status) = mpsc::channel();
    let attempts = Arc::new(AtomicUsize::new(0));
    let count = attempts.clone();
    let worker = Worker::spawn(move |text, out| {
        if text == "slow" {
            for token in 0..1000 {
                count.fetch_add(1, Ordering::Relaxed);
                if token == QUEUE_DEPTH {
                    full.send(()).unwrap();
                }
                if let Err(error) = out.send(vec![1; 960]) {
                    blocked.send(error).unwrap();
                    break;
                }
            }
        } else {
            let sample = if text == "urgent" { -9 } else { 42 };
            out.send(vec![sample]).map_err(|e| e.to_string())?;
        }
        Ok(())
    })
    .unwrap();
    let slow = worker.submit("slow".into()).unwrap();
    waiting.recv_timeout(WAIT).unwrap();
    // No reader for any of these lines. Leave them all live until the last
    // is requested so backpressure cannot be released by dropping a handle.
    let flood: Vec<_> = std::thread::scope(|scope| {
        let jobs: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    (0..250)
                        .map(|_| worker.submit("flood".into()).unwrap())
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        jobs.into_iter().flat_map(|job| job.join().unwrap()).collect()
    });
    let urgent = worker.submit("urgent".into()).unwrap();
    assert_eq!(urgent.recv_timeout(WAIT), Ok(Event::Pcm(vec![-9])));
    assert_eq!(status.recv_timeout(WAIT).unwrap(), Error::Cancelled);
    assert_eq!(attempts.load(Ordering::Relaxed), QUEUE_DEPTH + 1);
    for stale in flood.iter().chain([&slow]) {
        assert_eq!(stale.recv_timeout(Duration::ZERO), Err(Error::Cancelled));
    }
    assert_eq!(urgent.recv_timeout(WAIT), Ok(Event::Done(Ok(()))));
}

#[test]
fn replacement_releases_both_full_queues_before_the_scoped_join() {
    // Same shape as hybrid synthesis. When the PCM consumer leaves, the
    // waveform loop must drop its receiver before joining the token thread.
    const LOOKAHEAD: usize = 24;
    let (ready, full) = mpsc::sync_channel(1);
    let (report, disconnected) = mpsc::sync_channel(1);
    let worker = Worker::spawn(move |text, out| {
        if text == "short" {
            return out.send(vec![-1]).map_err(|e| e.to_string());
        }
        std::thread::scope(|scope| {
            let (tx, rx) = mpsc::sync_channel(LOOKAHEAD);
            let (ready, report) = (&ready, &report);
            scope.spawn(move || {
                // Two queued frames, one in flight, then all 24 token slots.
                for _ in 0..(QUEUE_DEPTH + 1 + LOOKAHEAD) {
                    tx.send(1).unwrap();
                }
                ready.send(()).unwrap();
                report.send(tx.send(2).is_err()).unwrap();
            });
            for token in rx {
                out.send(vec![token]).map_err(|e| e.to_string())?;
            }
            Ok(())
        })
    })
    .unwrap();
    let old = worker.submit("long".into()).unwrap();
    full.recv_timeout(WAIT).unwrap();
    let short = worker.submit("short".into()).unwrap();
    assert!(disconnected.recv_timeout(WAIT).unwrap());
    assert_eq!(short.recv_timeout(WAIT), Ok(Event::Pcm(vec![-1])));
    assert_eq!(short.recv_timeout(WAIT), Ok(Event::Done(Ok(()))));
    assert_eq!(old.recv_timeout(WAIT), Err(Error::Cancelled));
    worker.shutdown(WAIT).unwrap();
}

#[test]
fn direct_conversion_matches_worker_pcm16_at_the_boundaries() {
    let samples: Vec<f32> = [0.0, -1.0, 1.0, 2.0, -0.01, f32::NAN, 0.5]
        .into_iter()
        .cycle()
        .take(2 * MAX_FRAME_SAMPLES + 3)
        .collect();
    let expected = frames::pcm16(&samples);
    let worker = Worker::spawn(move |_, out| {
        out.send_f32(&[]).unwrap();
        out.send_f32(&samples).unwrap();
        Ok(())
    })
    .unwrap();
    let line = worker.submit("Go".into()).unwrap();
    for frame in expected.chunks(MAX_FRAME_SAMPLES) {
        assert_eq!(line.recv_timeout(WAIT), Ok(Event::Pcm(frame.to_vec())));
    }
    assert_eq!(line.recv_timeout(WAIT), Ok(Event::Done(Ok(()))));
}
