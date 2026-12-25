//! What the link between the server and the voice worker costs a line, and the most that a ring of shared memory
//! could win there (`docs/RUST_PLAN.md`, section 3). No case of the contract: it is ignored, and run by name:
//!
//! ```text
//! cargo test --release -p kafka_app_core --locked --lib link_overhead -- --ignored --nocapture
//! ```
//!
//! "Today" is the worker on a real port of 127.0.0.1 with a voice that takes no time, asked as `Supervisor::relay`
//! asks it in pipe mode: a connection for the line, the key, the answer read on a thread of its own. "A ring at its
//! best" is one writer and one reader over plain memory in this process, woken as an auto-reset event wakes
//! (`park` and `unpark`): no mapping, no names, no look at the other end. A real ring is not faster than that.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::mpsc::RecvTimeoutError;
use std::thread::Thread;

use super::super::super::frames::MAX_FRAME_SAMPLES;
use super::super::super::supervisor::speak_body;
use super::*;

/// The samples of one token of the voice: 40 ms.
const TOKEN: usize = SAMPLE_RATE as usize / 25;
/// The work for one token on the owner's card, as reported from it: 0.125 s for a second of speech.
const TOKEN_WORK: Duration = Duration::from_millis(5);
/// How long a wait for sound lasts at most (`Timings::look`).
const LOOK: Duration = Duration::from_millis(250);
const KEY: &str = "0123456789abcdef0123456789abcdef";
/// Each way says every line this often, in turn with the other way.
const ROUNDS: usize = 2;

/// A line whose first sound takes longer says where the time went.
const SLOW: Duration = Duration::from_millis(5);

/// The gate of `docs/RUST_PLAN.md`, section 3: the ring is worth finishing only above one of these.
const FIRST_SOUND: Duration = Duration::from_millis(10);
const STALL: Duration = Duration::from_millis(20);
const WORK_FOR_A_SECOND: Duration = Duration::from_millis(10);

/// How a line comes out of the voice: the samples of each piece, and how long the voice works before every piece
/// but the first.
#[derive(Clone)]
struct Shape {
    name: String,
    pieces: Vec<usize>,
    paced: bool,
    takes: usize,
}

impl Shape {
    /// `seconds` of speech in pieces of `tokens` (0: the whole line at once).
    fn of(seconds: usize, tokens: usize, paced: bool, takes: usize) -> Shape {
        let all = seconds * 25;
        let each = if tokens == 0 { all } else { tokens };
        let pieces = (0..all).step_by(each).map(|at| each.min(all - at) * TOKEN).collect();
        let how = match tokens {
            0 => "whole".to_string(),
            1 => "by the token".to_string(),
            n => format!("by {n} tokens"),
        };
        let pace = if paced { ", as a card makes them" } else { "" };
        Shape {
            name: format!("{seconds} s, {how}{pace}"),
            pieces,
            paced,
            takes,
        }
    }

    fn seconds(&self) -> f64 {
        seconds_of(self.pieces.iter().sum())
    }

    fn work_before(&self, piece: usize) -> Duration {
        if !self.paced || piece == 0 {
            return Duration::ZERO;
        }
        TOKEN_WORK * (self.pieces[piece] / TOKEN) as u32
    }

    /// After how many samples each piece is whole.
    fn ends(&self) -> Vec<usize> {
        self.pieces
            .iter()
            .scan(0, |sum, n| {
                *sum += n;
                Some(*sum)
            })
            .collect()
    }

    /// After how many bytes of frames each piece is whole: `frames` cuts every piece by itself.
    fn ends_in_frames(&self) -> Vec<usize> {
        self.pieces
            .iter()
            .scan(0, |sum, n| {
                *sum += n * 2 + 4 * n.div_ceil(MAX_FRAME_SAMPLES);
                Some(*sum)
            })
            .collect()
    }
}

/// What the voice was told to say, and when it handed each piece over.
#[derive(Default)]
struct Script {
    shape: Mutex<Option<Shape>>,
    made: Mutex<Vec<Instant>>,
}

impl Script {
    /// Hands the pieces to `sound`, each after the voice's work for it.
    fn say(&self, samples: &[f32], mut sound: impl FnMut(&[f32])) {
        let shape = lock(&self.shape).clone().expect("a shape");
        for (piece, &n) in shape.pieces.iter().enumerate() {
            let work = shape.work_before(piece);
            if !work.is_zero() {
                std::thread::sleep(work);
            }
            lock(&self.made).push(Instant::now());
            sound(&samples[..n]);
        }
    }
}

/// One line as the server saw it.
struct Take {
    /// From asking until the worker's port had taken the connection, its program was known to be this user's and the
    /// request was written: today's way only.
    steps: [Duration; 3],
    /// From asking until the voice was reached, and until the first sound was in the server's hands.
    reached: Duration,
    first: Duration,
    /// From the voice handing a piece over until the server held all of it.
    pieces: Vec<Duration>,
    whole: Duration,
}

impl Take {
    fn new(asked: Instant, first: Instant, made: &[Instant], got: &[Instant]) -> Take {
        assert_eq!(made.len(), got.len(), "a piece is missing");
        Take {
            steps: [Duration::ZERO; 3],
            reached: made[0].duration_since(asked),
            first: first.duration_since(asked),
            pieces: got.iter().zip(made).map(|(g, m)| g.duration_since(*m)).collect(),
            whole: asked.elapsed(),
        }
    }
}

/// `read_on_a_thread` of supervisor.rs.
fn read_on_a_thread(mut sock: TcpStream) -> Receiver<std::io::Result<Vec<u8>>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 65536];
        loop {
            match sock.read(&mut buf) {
                Ok(n) => {
                    if tx.send(Ok(buf[..n].to_vec())).is_err() || n == 0 {
                        return;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                    return;
                }
            }
        }
    });
    rx
}

/// One line the way it goes today: what `Supervisor::relay` does until the sound is its own.
fn today(port: u16, text: &str, shape: &Shape, script: &Script) -> Take {
    lock(&script.made).clear();
    let body = speak_body(text, 0);
    let asked = Instant::now();
    let mut sock =
        TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Duration::from_secs(2)).unwrap();
    let connected = asked.elapsed();
    // `worker::connect` with a key: the program on the port must run as this user.
    #[cfg(windows)]
    crate::win::owner::peer_is_mine(&sock).unwrap();
    let known = asked.elapsed();
    let _ = sock.set_nodelay(true);
    let mut request = format!(
        "POST /speak HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{KEY_HEADER}: {KEY}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    request.extend_from_slice(body.as_bytes());
    sock.write_all(&request).unwrap();
    let written = asked.elapsed();
    let chunks = read_on_a_thread(sock.try_clone().unwrap());
    let ends = shape.ends_in_frames();
    let (mut head, mut end, mut frames) = (Some(Vec::new()), FrameEnd::default(), 0);
    let (mut first, mut got) = (None, Vec::new());
    while !end.done {
        let chunk = match chunks.recv_timeout(LOOK) {
            Err(RecvTimeoutError::Timeout) => continue,
            Ok(Ok(chunk)) if !chunk.is_empty() => chunk,
            other => panic!("the worker ended the line early: {other:?}"),
        };
        let at = Instant::now();
        let chunk = match head.take() {
            None => chunk,
            Some(mut data) => {
                data.extend_from_slice(&chunk);
                let Some(cut) = data.windows(4).position(|w| w == b"\r\n\r\n") else {
                    head = Some(data);
                    continue;
                };
                assert!(data.starts_with(b"HTTP/1.1 200 "), "{}", String::from_utf8_lossy(&data));
                data.split_off(cut + 4)
            }
        };
        if chunk.is_empty() {
            continue;
        }
        first.get_or_insert(at);
        frames += end.feed(&chunk);
        while got.len() < ends.len() && frames >= ends[got.len()] {
            got.push(at);
        }
    }
    let mut take = Take::new(asked, first.expect("sound"), &lock(&script.made), &got);
    take.steps = [connected, known, written];
    let _ = sock.shutdown(Shutdown::Both);
    if take.first > SLOW {
        println!(
            "  a slow line: connected after {} ms, the port's program known after {}, asked after {}, the voice \
             reached after {}, first sound after {}",
            ms(connected),
            ms(known),
            ms(written),
            ms(take.reached),
            ms(take.first)
        );
        #[cfg(windows)]
        {
            static BEGAN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
            println!("    at {} ms: {}", ms(BEGAN.get_or_init(|| asked).elapsed()), crate::win::owner::steps::told());
        }
    }
    take
}

/// What a ring holds: the line asked last, the sound that waits, and whether the line is over.
#[derive(Default)]
struct Ring {
    asked: Mutex<u64>,
    sound: Mutex<(Vec<i16>, bool)>,
    stop: AtomicBool,
}

/// The ring's writer: waits for a line, says it into the ring and wakes the reader after every piece.
fn write_ring(ring: &Ring, script: &Script, samples: &[f32], reader: &Thread) {
    let mut said = 0;
    while !ring.stop.load(Ordering::SeqCst) {
        let asked = *lock(&ring.asked);
        if asked == said {
            std::thread::park();
            continue;
        }
        said = asked;
        script.say(samples, |piece| {
            let piece = pcm16(piece);
            lock(&ring.sound).0.extend_from_slice(&piece);
            reader.unpark();
        });
        lock(&ring.sound).1 = true;
        reader.unpark();
    }
}

/// One line through the ring: asked by a counter and a wake, read as it comes.
fn through_ring(ring: &Ring, writer: &Thread, shape: &Shape, script: &Script) -> Take {
    lock(&script.made).clear();
    let ends = shape.ends();
    let asked = Instant::now();
    *lock(&ring.asked) += 1;
    writer.unpark();
    let (mut mine, mut first, mut got) = (Vec::new(), None, Vec::new());
    loop {
        let (new, over) = {
            let mut sound = lock(&ring.sound);
            let new = sound.0.len();
            mine.append(&mut sound.0);
            (new, std::mem::take(&mut sound.1))
        };
        let at = Instant::now();
        if new > 0 {
            first.get_or_insert(at);
            while got.len() < ends.len() && mine.len() >= ends[got.len()] {
                got.push(at);
            }
        }
        if over {
            break;
        }
        if new == 0 {
            std::thread::park_timeout(LOOK);
        }
    }
    Take::new(asked, first.expect("sound"), &lock(&script.made), &got)
}

/// The ring as it came from the owner's PC (`shm.rs`, with the two changes that make it compile): its writer.
#[cfg(windows)]
fn write_shm(client: &crate::server::shm::ShmClient, script: &Script, samples: &[f32], stop: &AtomicBool) {
    let mut said = 0;
    while !stop.load(Ordering::SeqCst) {
        let Some(asked) = client.wait_request(said, LOOK) else {
            continue;
        };
        said = asked.gen_;
        script.say(samples, |piece| {
            client.write_samples(said, &pcm16(piece));
        });
        client.finish(crate::server::shm::STATE_DONE, None);
    }
}

/// Lines that the ring called done before the reader had all of their sound.
#[cfg(windows)]
static LOST: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// One line through that ring; one that loses its end is counted and said again.
#[cfg(windows)]
fn through_shm(host: &crate::server::shm::ShmHost, text: &str, shape: &Shape, script: &Script) -> Take {
    use crate::server::shm::ShmRead;
    let ends = shape.ends();
    loop {
        lock(&script.made).clear();
        let asked = Instant::now();
        let mut call = host.begin(text, 0).expect("the ring takes the line");
        let (mut held, mut first, mut got) = (0, None, Vec::new());
        loop {
            match call.next(LOOK) {
                ShmRead::Samples(new) => {
                    let at = Instant::now();
                    first.get_or_insert(at);
                    held += new.len();
                    while got.len() < ends.len() && held >= ends[got.len()] {
                        got.push(at);
                    }
                }
                ShmRead::Done => break,
                ShmRead::Timeout => continue,
                other => panic!("the ring: {other:?}"),
            }
        }
        if got.len() == ends.len() {
            return Take::new(asked, first.expect("sound"), &lock(&script.made), &got);
        }
        LOST.fetch_add(1, Ordering::SeqCst);
    }
}

/// The processor time of this process so far: both ends, and every thread that has ended. `None` where neither
/// Linux nor Windows says.
fn work_so_far() -> Option<Duration> {
    #[cfg(windows)]
    {
        Some(crate::win::sysstats::tests::process_cpu())
    }
    #[cfg(not(windows))]
    {
        let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
        let mut fields = stat.rsplit(')').next()?.split_whitespace().skip(11);
        let ticks = fields.next()?.parse::<u64>().ok()? + fields.next()?.parse::<u64>().ok()?;
        // A tick is a hundredth of a second on every Linux this runs on.
        Some(Duration::from_millis(ticks * 10))
    }
}

/// Every take of one shape one way.
#[derive(Default)]
struct Sum {
    steps: [Vec<Duration>; 3],
    reached: Vec<Duration>,
    first: Vec<Duration>,
    pieces: Vec<Duration>,
    whole: Vec<Duration>,
    work: Option<Duration>,
    speech: f64,
}

impl Sum {
    fn add(&mut self, shape: &Shape, mut takes: impl FnMut() -> Take) {
        let before = work_so_far();
        for _ in 0..shape.takes {
            let take = takes();
            for (all, step) in self.steps.iter_mut().zip(take.steps) {
                all.push(step);
            }
            self.reached.push(take.reached);
            self.first.push(take.first);
            self.pieces.extend(take.pieces);
            self.whole.push(take.whole);
        }
        self.speech += shape.seconds() * shape.takes as f64;
        if let (Some(before), Some(after)) = (before, work_so_far()) {
            *self.work.get_or_insert(Duration::ZERO) += after - before;
        }
    }

    fn take_in(&mut self, other: Sum) {
        for (all, new) in self.steps.iter_mut().zip(other.steps) {
            all.extend(new);
        }
        self.reached.extend(other.reached);
        self.first.extend(other.first);
        self.pieces.extend(other.pieces);
        self.whole.extend(other.whole);
        self.speech += other.speech;
        if let Some(work) = other.work {
            *self.work.get_or_insert(Duration::ZERO) += work;
        }
    }

    /// The processor time for a second of speech.
    fn work_for_a_second(&self) -> Option<Duration> {
        Some(self.work?.div_f64(self.speech))
    }
}

/// The value that `of_100` of 100 are not above.
fn at(values: &[Duration], of_100: usize) -> Duration {
    let mut sorted = values.to_vec();
    sorted.sort();
    sorted[((sorted.len() * of_100).div_ceil(100)).clamp(1, sorted.len()) - 1]
}

fn ms(d: Duration) -> String {
    format!("{:.3}", d.as_secs_f64() * 1000.0)
}

fn row(way: &str, sum: &Sum) -> String {
    format!(
        "  {way:<9} first sound {} / {} / {} ms (middle / 95 of 100 / longest), the voice reached after {} ms; \
         a piece {} / {} / {} ms (middle / 99 of 100 / longest); the line {} ms; processor {} ms for a second of \
         speech; {} takes, {} pieces",
        ms(at(&sum.first, 50)),
        ms(at(&sum.first, 95)),
        ms(at(&sum.first, 100)),
        ms(at(&sum.reached, 50)),
        ms(at(&sum.pieces, 50)),
        ms(at(&sum.pieces, 99)),
        ms(at(&sum.pieces, 100)),
        ms(at(&sum.whole, 50)),
        sum.work_for_a_second().map_or("not measured".into(), ms),
        sum.first.len(),
        sum.pieces.len(),
    )
}

/// A line nobody has said before (the worker plays those from its cache), with letters only: one sentence.
fn line(n: usize) -> String {
    let letters: String = (0..6)
        .map(|place| (b'a' + (n / 26usize.pow(place) % 26) as u8) as char)
        .collect();
    format!("Take {letters} is a line of the length that a player hears.")
}

/// One way for a line to go: its name, and what says a line of a shape that way.
type Way<'a> = (&'static str, Box<dyn FnMut(&Shape, &str) -> Take + 'a>);

#[test]
#[ignore]
fn link_overhead() {
    // Every shape has takes enough for "95 of 100": at least 40 over the rounds.
    let shapes = [
        Shape::of(5, 0, false, 100),
        Shape::of(5, 24, false, 100),
        Shape::of(5, 1, false, 100),
        Shape::of(1, 0, false, 100),
        Shape::of(15, 0, false, 50),
        Shape::of(5, 24, true, 25),
        Shape::of(5, 1, true, 20),
        Shape::of(1, 1, true, 40),
        Shape::of(15, 24, true, 20),
    ];
    let samples: Arc<Vec<f32>> = Arc::new(
        (0..15 * SAMPLE_RATE as usize)
            .map(|i| (i % 200) as f32 / 400.0)
            .collect(),
    );
    let script = Arc::new(Script::default());

    let (voice, sound) = (script.clone(), samples.clone());
    let worker = serve(
        "--backend sovits-v2pro",
        scripted(move |_, _, out| {
            voice.say(&sound, out);
            Ok(())
        }),
        Some(KEY),
    );
    let key = format!("{KEY_HEADER}: {KEY}\r\n");
    wait_until("the voice", || {
        let (status, body) = worker.ask("GET", "/health", &key, "");
        status == 200 && String::from_utf8_lossy(&body).contains("\"ready\"")
    });

    let ring = Arc::new(Ring::default());
    let (r, voice, sound, reader) = (ring.clone(), script.clone(), samples.clone(), std::thread::current());
    let writer = std::thread::spawn(move || write_ring(&r, &voice, &sound, &reader));

    #[cfg(windows)]
    let (host, shm_stop, shm_writer) = {
        use crate::server::shm::{ShmClient, ShmHost};
        let began = Instant::now();
        let host = ShmHost::create().unwrap();
        let created = began.elapsed();
        let began = Instant::now();
        let client = ShmClient::open(host.name()).unwrap();
        println!(
            "KafkaShm: the mapping and its events made in {} ms, opened in {} ms",
            ms(created),
            ms(began.elapsed())
        );
        client.mark_ready();
        let stop = Arc::new(AtomicBool::new(false));
        let (voice, sound, over) = (script.clone(), samples.clone(), stop.clone());
        let writer = std::thread::spawn(move || write_shm(&client, &voice, &sound, &over));
        (host, stop, writer)
    };

    let mut ways: Vec<Way> = vec![
        (
            "today",
            Box::new(|shape, text| today(worker.port, text, shape, &script)),
        ),
        (
            "a ring",
            Box::new(|shape, _| through_ring(&ring, writer.thread(), shape, &script)),
        ),
    ];
    #[cfg(windows)]
    ways.push((
        "KafkaShm",
        Box::new(|shape, text| through_shm(&host, text, shape, &script)),
    ));

    // Once each, unmeasured: the first line of a process pays for what the next ones find ready.
    let mut said = 0;
    let mut next_line = || {
        said += 1;
        line(said)
    };
    for shape in &shapes {
        *lock(&script.shape) = Some(shape.clone());
        for (_, say) in &mut ways {
            say(shape, &next_line());
        }
    }

    let mut sums: Vec<Vec<Sum>> = shapes
        .iter()
        .map(|_| ways.iter().map(|_| Sum::default()).collect())
        .collect();
    for round in 1..=ROUNDS {
        println!("round {round} of {ROUNDS}");
        for (shape, all) in shapes.iter().zip(&mut sums) {
            *lock(&script.shape) = Some(shape.clone());
            println!(" {} ({:.0} KB)", shape.name, shape.seconds() * 48.0);
            for ((way, say), all) in ways.iter_mut().zip(all) {
                let mut now = Sum::default();
                now.add(shape, || say(shape, &next_line()));
                println!("{}", row(way, &now));
                all.take_in(now);
            }
        }
    }
    let names: Vec<&str> = ways.iter().map(|(name, _)| *name).collect();
    drop(ways);
    ring.stop.store(true, Ordering::SeqCst);
    writer.thread().unpark();
    writer.join().unwrap();

    #[cfg(windows)]
    {
        shm_stop.store(true, Ordering::SeqCst);
        shm_writer.join().unwrap();
        println!(
            "KafkaShm called {} lines done before the reader had all of their sound",
            LOST.load(Ordering::SeqCst)
        );
    }

    println!("all rounds");
    let (mut stall, mut work, mut lines) = (Duration::ZERO, None::<Duration>, Sum::default());
    let mut first = Duration::ZERO;
    for (shape, all) in shapes.iter().zip(sums) {
        println!(" {}", shape.name);
        for (way, sum) in names.iter().zip(&all) {
            println!("{}", row(way, sum));
        }
        let Some(today) = all.into_iter().next() else {
            continue;
        };
        first = first.max(at(&today.first, 95));
        // The gate's pieces are those that come as a voice makes them: one for the line, or paced.
        if shape.paced || shape.pieces.len() == 1 {
            stall = stall.max(at(&today.pieces, 99));
        }
        work = work.max(today.work_for_a_second());
        lines.take_in(today);
    }
    let [connected, known, asked] = &lines.steps;
    println!(
        "today, all {} lines: first sound {} / {} / {} / {} ms (middle / 95 of 100 / 99 of 100 / longest); {} of \
         them took more than {} ms. The middle line: connected after {} ms, the port's program known after {}, \
         asked after {}, the voice reached after {}",
        lines.first.len(),
        ms(at(&lines.first, 50)),
        ms(at(&lines.first, 95)),
        ms(at(&lines.first, 99)),
        ms(at(&lines.first, 100)),
        lines.first.iter().filter(|first| **first > SLOW).count(),
        ms(SLOW),
        ms(at(connected, 50)),
        ms(at(known, 50)),
        ms(at(asked, 50)),
        ms(at(&lines.reached, 50)),
    );
    println!(
        "the gate, today's link at its worst shape: first sound {} ms for 95 of 100 (the ring goes on above {}), a \
         piece {} ms for 99 of 100 (above {}), processor {} ms for a second of speech (above {})",
        ms(first),
        ms(FIRST_SOUND),
        ms(stall),
        ms(STALL),
        work.map_or("not measured".into(), ms),
        ms(WORK_FOR_A_SECOND)
    );
    assert!(
        first < FIRST_SOUND,
        "first sound comes {first:?} after the server asked"
    );
    assert!(stall < STALL, "a piece comes {stall:?} after the voice made it");
    assert!(
        work.is_none_or(|w| w < WORK_FOR_A_SECOND),
        "the link takes {work:?} for a second of speech"
    );
}
