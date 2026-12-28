use std::sync::mpsc;
use std::time::Duration;

use koaxia_stream::{Error, Event, MAX_TEXT_BYTES, Output, QUEUE_DEPTH, Worker};

const WAIT: Duration = Duration::from_secs(5);

fn complete(text: String, out: &Output<'_>) -> Result<String, String> {
    assert!(!out.streaming());
    assert_eq!(out.next_bytes(Duration::ZERO), Err(Error::Closed));
    Ok(text)
}

#[test]
fn streaming_is_opt_in_for_both_worker_and_line() {
    let worker = Worker::spawn(complete).unwrap();
    let line = worker.submit("whole".into()).unwrap();
    assert!(matches!(worker.begin(), Err(Error::Closed)));
    assert_eq!(line.push_bytes(b"more"), Err(Error::Closed));
    assert_eq!(line.finish(), Err(Error::Closed));
    assert_eq!(line.recv_timeout(WAIT), Ok(Event::Done(Ok("whole".into()))));
    let mixed = Worker::spawn_streaming(complete).unwrap();
    let line = mixed.submit(String::new()).unwrap();
    assert_eq!(line.recv_timeout(WAIT), Ok(Event::Done(Ok(String::new()))));
}

#[test]
fn timeout_then_split_character_then_delayed_eof() {
    let (notify, ready) = mpsc::channel();
    let worker = Worker::spawn_streaming(move |_, out| {
        assert_eq!(out.next_bytes(Duration::ZERO), Err(Error::TimedOut));
        notify.send(()).unwrap();
        assert_eq!(out.next_bytes(WAIT), Ok(Some(vec![0xf0, 0x9f])));
        notify.send(()).unwrap();
        assert_eq!(out.next_bytes(WAIT), Ok(Some(vec![0x90, 0x89])));
        notify.send(()).unwrap();
        assert_eq!(out.next_bytes(WAIT), Ok(None));
        assert_eq!(out.next_bytes(Duration::ZERO), Ok(None));
        Ok(())
    })
    .unwrap();
    let line = worker.begin().unwrap();
    ready.recv_timeout(WAIT).unwrap();
    line.push_bytes(&[]).unwrap();
    line.push_bytes(&[0xf0, 0x9f]).unwrap();
    ready.recv_timeout(WAIT).unwrap();
    line.push_bytes(&[0x90, 0x89]).unwrap();
    ready.recv_timeout(WAIT).unwrap();
    assert_eq!(line.recv_timeout(Duration::ZERO), Err(Error::TimedOut));
    line.finish().unwrap();
    assert_eq!(line.finish(), Err(Error::Closed));
    assert_eq!(line.push_bytes(b"extra"), Err(Error::Closed));
    assert_eq!(line.recv_timeout(WAIT), Ok(Event::Done(Ok(()))));
}

#[test]
fn input_coalesces_up_to_the_limit_while_pcm_is_full() {
    let (notify, full) = mpsc::channel();
    let worker = Worker::spawn_streaming(move |_, out| {
        for _ in 0..QUEUE_DEPTH {
            out.send(vec![1]).unwrap();
        }
        notify.send(()).unwrap();
        out.send(vec![2]).unwrap();
        let batch = out.next_bytes(WAIT).unwrap().unwrap();
        assert_eq!(out.next_bytes(WAIT), Ok(None));
        Ok(batch)
    })
    .unwrap();
    let line = worker.begin().unwrap();
    full.recv_timeout(WAIT).unwrap();
    let bytes = vec![b'x'; MAX_TEXT_BYTES];
    for part in bytes.chunks(13) {
        line.push_bytes(part).unwrap();
    }
    line.finish().unwrap();
    for _ in 0..QUEUE_DEPTH {
        assert_eq!(line.recv_timeout(WAIT), Ok(Event::Pcm(vec![1])));
    }
    assert_eq!(line.recv_timeout(WAIT), Ok(Event::Pcm(vec![2])));
    assert_eq!(line.recv_timeout(WAIT), Ok(Event::Done(Ok(bytes))));
}

#[test]
fn bad_input_after_a_read_cancels_and_discards_audio() {
    let (notify, ready) = mpsc::channel();
    let (report, stopped) = mpsc::channel();
    let worker = Worker::spawn_streaming(move |_, out| {
        let len = out.next_bytes(WAIT).unwrap().unwrap().len();
        out.send(vec![1]).unwrap();
        notify.send(len).unwrap();
        report.send(out.next_bytes(WAIT)).unwrap();
        Ok(())
    })
    .unwrap();
    for (prefix, tail, expected) in [
        (vec![b'x'; MAX_TEXT_BYTES], Some(b"!".as_slice()), Error::TooLong),
        (vec![0xe2], Some(b"x".as_slice()), Error::InvalidUtf8),
        (vec![0xe2, 0x82], None, Error::InvalidUtf8),
    ] {
        let line = worker.begin().unwrap();
        line.push_bytes(&prefix).unwrap();
        assert_eq!(ready.recv_timeout(WAIT).unwrap(), prefix.len());
        let result = match tail {
            Some(bytes) => line.push_bytes(bytes),
            None => line.finish(),
        };
        assert_eq!(result, Err(expected));
        assert_eq!(stopped.recv_timeout(WAIT).unwrap(), Err(Error::Cancelled));
        assert_eq!(line.recv_timeout(WAIT), Err(Error::Cancelled));
    }
}

#[test]
fn cancel_replacement_and_shutdown_each_wake_an_input_reader() {
    let (notify, ready) = mpsc::channel();
    let (report, stopped) = mpsc::channel();
    let worker = Worker::spawn_streaming(move |_, out| {
        notify.send(()).unwrap();
        report.send(out.next_bytes(WAIT)).unwrap();
        Ok(())
    })
    .unwrap();
    let first = worker.begin().unwrap();
    ready.recv_timeout(WAIT).unwrap();
    first.cancel();
    assert_eq!(stopped.recv_timeout(WAIT).unwrap(), Err(Error::Cancelled));
    let old = worker.begin().unwrap();
    ready.recv_timeout(WAIT).unwrap();
    let new = worker.begin().unwrap();
    assert_eq!(old.push_bytes(&[0xff]), Err(Error::Cancelled));
    assert_eq!(old.finish(), Err(Error::Cancelled));
    assert_eq!(stopped.recv_timeout(WAIT).unwrap(), Err(Error::Cancelled));
    ready.recv_timeout(WAIT).unwrap();
    worker.shutdown(WAIT).unwrap();
    assert_eq!(stopped.recv_timeout(WAIT).unwrap(), Err(Error::Closed));
    assert_eq!(new.finish(), Err(Error::Closed));
}

#[test]
fn early_model_return_ends_input_and_never_certifies_partial_speech() {
    let mut fail = true;
    let worker = Worker::spawn_streaming(move |_, out| {
        out.send(vec![1]).unwrap();
        if std::mem::take(&mut fail) {
            Err("voice failed".into())
        } else {
            Ok(())
        }
    })
    .unwrap();
    for reason in ["voice failed", "renderer returned before input EOF"] {
        let line = worker.begin().unwrap();
        assert_eq!(line.recv_timeout(WAIT), Ok(Event::Pcm(vec![1])));
        assert_eq!(line.recv_timeout(WAIT), Ok(Event::Done(Err(reason.into()))));
        assert_eq!(line.push_bytes(b"late"), Err(Error::Closed));
        assert_eq!(line.finish(), Err(Error::Closed));
    }
}
