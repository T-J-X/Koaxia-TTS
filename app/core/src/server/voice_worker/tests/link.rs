//! What the link between the server and the voice worker costs a line, and the most that a ring of shared memory
//! could win there (`docs/RUST_PLAN.md`, section 3). The protocol tests run normally. The stopwatch runs by name:
//!
//! ```text
//! cargo test --release -p kafka_app_core --locked --lib link_overhead -- --ignored --nocapture
//! ```
//!
//! "Today" is the worker on a real port of 127.0.0.1 with a voice that takes no time, asked as `Supervisor::relay`
//! asks it in pipe mode: the same checked socket when idle, the key, the answer read on a thread of its own. "A ring at its
//! best" is one writer and one reader over plain memory in this process, woken as an auto-reset event wakes
//! (`park` and `unpark`): no mapping, no names, no look at the other end. A real ring is not faster than that.

use std::thread::Thread;

use super::super::super::frames::MAX_FRAME_SAMPLES;
use super::super::super::relay::{Line as Request, Socket};
use super::super::super::supervisor::speak_body;
use super::*;
#[cfg(windows)]
use crate::win::shm::{ShmClient, ShmEnd, ShmHost, ShmRead};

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
    reused: bool,
    /// From asking until the voice was reached, and until the first sound was in the server's hands.
    reached: Duration,
    first: Duration,
    /// Time waiting for the rest of a split first sample, if the first body read was short.
    split: Option<Duration>,
    /// From the voice handing a piece over until the server held all of it.
    pieces: Vec<Duration>,
    whole: Duration,
}

impl Take {
    fn new(asked: Instant, first: Instant, made: &[Instant], got: &[Instant]) -> Take {
        assert_eq!(made.len(), got.len(), "a piece is missing");
        Take {
            steps: [Duration::ZERO; 3],
            reused: false,
            reached: made[0].duration_since(asked),
            first: first.duration_since(asked),
            split: None,
            pieces: got.iter().zip(made).map(|(g, m)| g.duration_since(*m)).collect(),
            whole: asked.elapsed(),
        }
    }
}

/// The production request, reader and frame parser, stopping where the supervisor hands bytes to the bridge.
fn today(port: u16, text: &str, shape: &Shape, script: &Script, socket: &mut Option<Socket>) -> Take {
    lock(&script.made).clear();
    let body = speak_body(text, 0);
    let ends = shape.ends_in_frames();
    let asked = Instant::now();
    let mut line = Request::request(
        port,
        Some(KEY),
        1,
        true,
        socket.take(),
        body.as_bytes(),
        asked + Timings::default().first_audio,
    )
    .unwrap();
    let (mut first, mut got, mut frames) = (None, Vec::new(), 0);
    while !line.done() {
        assert!(asked.elapsed() < Duration::from_secs(30), "the worker stalled");
        let Some(chunk) = line.next(LOOK).unwrap() else {
            continue;
        };
        let at = Instant::now();
        first.get_or_insert(at);
        frames += chunk.used;
        while got.len() < ends.len() && frames >= ends[got.len()] {
            got.push(at);
        }
    }
    let mut take = Take::new(asked, first.expect("sound"), &lock(&script.made), &got);
    take.steps = line.steps.map(|step| step.duration_since(asked));
    take.reused = line.reused;
    take.split = line.first_fragment.map(|at| first.expect("sound").duration_since(at));
    *socket = line.keep();
    assert!(socket.is_some(), "a clean line must leave a reusable socket");
    if take.first > SLOW {
        let [connected, known, written] = take.steps;
        println!(
            "  a slow line: connected after {} ms, the port's program known after {}, asked after {}, the voice \
             reached after {}, first sound after {} (socket reused: {}), wait after a short read: {}",
            ms(connected),
            ms(known),
            ms(written),
            ms(take.reached),
            ms(take.first),
            take.reused,
            take.split.map_or("none".into(), |d| format!("{} ms", ms(d))),
        );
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

/// The writer of the test-only shared memory comparison.
#[cfg(windows)]
fn write_shm(mut client: ShmClient, script: &Script, samples: &[f32], stop: &AtomicBool) {
    while !stop.load(Ordering::SeqCst) {
        let Some(mut asked) = client.wait_request(LOOK) else {
            continue;
        };
        script.say(samples, |piece| {
            assert!(asked.write_samples(&pcm16(piece)));
        });
        asked.finish(ShmEnd::Done);
    }
}

/// Never retry a truncated line or discard a slow observation.
#[cfg(windows)]
fn through_shm(host: &mut ShmHost, text: &str, shape: &Shape, script: &Script) -> Take {
    let ends = shape.ends();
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
            ShmRead::Timeout => assert!(asked.elapsed() < Duration::from_secs(30), "ring writer stopped"),
            other => panic!("the ring: {other:?}"),
        }
    }
    assert_eq!(held, ends.last().copied().unwrap(), "the ring lost or added samples");
    Take::new(asked, first.expect("sound"), &lock(&script.made), &got)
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
    reused: usize,
    reached: Vec<Duration>,
    first: Vec<Duration>,
    split: Vec<Duration>,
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
            let [connected, known, asked] = &mut self.steps;
            if !take.reused {
                connected.push(take.steps[0]);
                known.push(take.steps[1]);
            }
            asked.push(take.steps[2]);
            self.split.extend(take.split);
            self.reused += usize::from(take.reused);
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
        self.reused += other.reused;
        self.reached.extend(other.reached);
        self.first.extend(other.first);
        self.split.extend(other.split);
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

/// Separate from the gate. A run over one kept socket rarely measures the Windows peer check at all.
#[test]
#[ignore]
fn fresh_worker_connection_phases() {
    let shape = Shape::of(1, 0, false, 100);
    let script = Arc::new(Script::default());
    *lock(&script.shape) = Some(shape.clone());
    let voice = script.clone();
    let samples = vec![0.25; SAMPLE_RATE as usize];
    let worker = ready(scripted(move |_, _, out| {
        voice.say(&samples, out);
        Ok(())
    }));
    let mut fresh = Sum::default();
    let mut n = 0;
    fresh.add(&shape, || {
        n += 1;
        today(worker.port, &line(n), &shape, &script, &mut None)
    });
    assert_eq!(fresh.reused, 0);
    println!("{}", row("fresh", &fresh));
    #[cfg(not(windows))]
    println!("  Only Windows checks the peer. On this system the next interval measures clock overhead.");
    let [connected, known, _] = &fresh.steps;
    let check: Vec<_> = known.iter().zip(connected).map(|(k, c)| *k - *c).collect();
    println!(
        "  new sockets, middle / 95 of 100 / longest: connect {} / {} / {} ms, peer check {} / {} / {} ms",
        ms(at(connected, 50)),
        ms(at(connected, 95)),
        ms(at(connected, 100)),
        ms(at(&check, 50)),
        ms(at(&check, 95)),
        ms(at(&check, 100))
    );
}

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
    let (mut host, shm_stop, shm_writer) = {
        let began = Instant::now();
        let mut host = ShmHost::create().unwrap();
        let created = began.elapsed();
        let began = Instant::now();
        let client = host.attach().unwrap();
        println!(
            "KafkaShm: the mapping and its events made in {} ms, opened in {} ms",
            ms(created),
            ms(began.elapsed())
        );
        client.mark_ready();
        let stop = Arc::new(AtomicBool::new(false));
        let (voice, sound, over) = (script.clone(), samples.clone(), stop.clone());
        let writer = std::thread::spawn(move || write_shm(client, &voice, &sound, &over));
        (host, stop, writer)
    };

    let mut socket = None;
    let mut ways: Vec<Way> = vec![
        (
            "today",
            Box::new(|shape, text| today(worker.port, text, shape, &script, &mut socket)),
        ),
        (
            "a ring",
            Box::new(|shape, _| through_ring(&ring, writer.thread(), shape, &script)),
        ),
    ];
    #[cfg(windows)]
    ways.push((
        "KafkaShm",
        Box::new(|shape, text| through_shm(&mut host, text, shape, &script)),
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
    println!(
        "{} of {} measured lines reused the checked connection",
        lines.reused,
        lines.first.len()
    );
    let [connected, known, asked] = &lines.steps;
    if !connected.is_empty() {
        println!(
            "  {} new sockets, middle: connected after {} ms, the port's program known after {}",
            connected.len(),
            ms(at(connected, 50)),
            ms(at(known, 50)),
        );
    }
    println!(
        "  {} short first body reads, longest wait for a complete sample {} ms",
        lines.split.len(),
        ms(lines.split.iter().copied().max().unwrap_or_default()),
    );
    println!(
        "today, all {} lines: first sound {} / {} / {} / {} ms (middle / 95 of 100 / 99 of 100 / longest); {} of \
         them took more than {} ms. The middle line: asked after {} ms, the voice reached after {}",
        lines.first.len(),
        ms(at(&lines.first, 50)),
        ms(at(&lines.first, 95)),
        ms(at(&lines.first, 99)),
        ms(at(&lines.first, 100)),
        lines.first.iter().filter(|first| **first > SLOW).count(),
        ms(SLOW),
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

fn deadline() -> Instant {
    Instant::now() + Timings::default().first_audio
}

/// The same exchange as the stopwatch with a real frame check and a limit on the whole exchange.
fn receive(line: &mut Request) -> Result<Vec<u8>, String> {
    let began = Instant::now();
    let mut sound = Vec::new();
    while !line.done() {
        assert!(began.elapsed() < Duration::from_secs(10), "the worker stalled");
        if let Some(chunk) = line.next(LOOK)? {
            assert_eq!(chunk.used, chunk.bytes.len());
            sound.extend(chunk.bytes);
        }
    }
    Ok(sound)
}

fn ready(load: Load) -> Running {
    let worker = serve("", load, Some(KEY));
    let key = format!("{KEY_HEADER}: {KEY}\r\n");
    wait_until("the voice", || {
        let (status, body) = worker.ask("GET", "/health", &key, "");
        status == 200 && String::from_utf8_lossy(&body).contains("\"ready\"")
    });
    worker
}

#[test]
fn a_kept_link_still_checks_the_key_and_each_line_has_its_own_sound() {
    let w = ready(scripted(|text, _, sound| {
        sound(&vec![if text == "one" { 1.0 } else { -1.0 }; 100_001]);
        Ok(())
    }));
    let mut socket = None;
    for (text, starts, sample, reused) in [
        ("one", 1, 32767, false),
        ("two", 1, -32767, true),
        ("", 1, 0, true),
        ("one", 1, 32767, true),   // cached
        ("two", 2, -32767, false), // even a worker on the same port gets a fresh socket
    ] {
        let body = speak_body(text, 0);
        let mut line = Request::request(
            w.port,
            Some(KEY),
            starts,
            true,
            socket.take(),
            body.as_bytes(),
            deadline(),
        )
        .unwrap();
        assert_eq!(line.reused, reused);
        // Compare lengths and frame boundaries too, including the very first frame of a long sentence.
        let mut expected = crate::server::frames::frames(&vec![sample; if text.is_empty() { 0 } else { 100_001 }]);
        expected.extend(END);
        assert_eq!(receive(&mut line).unwrap(), expected);
        socket = line.keep();
        assert!(socket.is_some());
    }
    let mut refused = Request::request(w.port, Some("wrong"), 2, true, socket, b"{}", deadline()).unwrap();
    assert!(refused.reused);
    assert_eq!(receive(&mut refused), Err("it answered 403".into()));
    assert!(refused.keep().is_none());
}

#[test]
fn only_the_private_rust_link_is_kept() {
    let body = speak_body("line", 0);
    for (native, key) in [(false, Some(KEY)), (true, None)] {
        let load = scripted(|_, _, sound| {
            sound(&[0.25; 20]);
            Ok(())
        });
        let worker = if key.is_some() {
            ready(load)
        } else {
            serve("", load, None).ready()
        };
        let mut line = Request::request(worker.port, key, 1, native, None, body.as_bytes(), deadline()).unwrap();
        let (samples, ended) = unframe(&receive(&mut line).unwrap());
        assert!(ended && samples.len() == 20);
        assert!(line.keep().is_none());
    }
}

#[test]
fn dropping_a_kept_link_cancels_only_that_line_and_a_cache_hit_does_not_wait() {
    let (begun, began) = mpsc::channel();
    let (stop, stopped) = mpsc::channel();
    let w = ready(scripted(move |text, over, sound| {
        if text == "long" {
            begun.send(()).unwrap();
            wait_until("hang-up", || over.load(Ordering::SeqCst));
            stop.send(()).unwrap();
            return Err(SayError::Stopped);
        }
        sound(&[0.5; 20]);
        Ok(())
    }));
    let ask = |text, socket| {
        Request::request(
            w.port,
            Some(KEY),
            1,
            true,
            socket,
            speak_body(text, 0).as_bytes(),
            deadline(),
        )
        .unwrap()
    };
    let mut first = ask("cached", None);
    let sound = receive(&mut first).unwrap();
    let long = ask("long", first.keep());
    assert!(long.reused);
    began.recv_timeout(Duration::from_secs(5)).unwrap();
    let mut cached = ask("cached", None);
    assert_eq!(receive(&mut cached).unwrap(), sound);
    drop(long);
    stopped.recv_timeout(Duration::from_secs(5)).unwrap();
    let mut next = ask("next", cached.keep());
    assert!(next.reused);
    assert_eq!(receive(&mut next).unwrap(), sound);
}

#[test]
fn a_worker_error_before_or_after_sound_closes_the_kept_link() {
    let w = ready(scripted(|text, _, sound| {
        if text != "early" {
            sound(&[0.25; 100]);
        }
        if text == "early" || text == "late" {
            return Err(SayError::Failed("failed".into()));
        }
        Ok(())
    }));
    for (text, heard) in [("early", false), ("late", true)] {
        let ask = |text, socket| {
            Request::request(
                w.port,
                Some(KEY),
                1,
                true,
                socket,
                speak_body(text, 0).as_bytes(),
                deadline(),
            )
            .unwrap()
        };
        let mut first = ask("start", None);
        receive(&mut first).unwrap();
        let mut line = ask(text, first.keep());
        assert!(line.reused);
        let began = Instant::now();
        let mut bytes = Vec::new();
        while let Ok(chunk) = line.next(LOOK) {
            assert!(began.elapsed() < Duration::from_secs(10) && !line.done());
            if let Some(chunk) = chunk {
                bytes.extend(chunk.bytes);
            }
        }
        assert_eq!(!bytes.is_empty(), heard);
        assert!(line.keep().is_none());
    }
}

#[test]
fn the_guard_also_runs_on_a_second_request_with_the_right_key() {
    use std::io::BufRead;
    let worker = ready(scripted(|_, _, sound| {
        sound(&[1.0]);
        Ok(())
    }));
    let headers = format!("{KEY_HEADER}: {KEY}\r\nConnection: keep-alive\r\nX-Kafka-Relay: 1\r\n");
    let body = speak_body("one", 0);
    let mut conn = std::io::BufReader::new(worker.send("POST", "/speak", &headers, &body));
    let mut line = String::new();
    loop {
        line.clear();
        assert!(conn.read_line(&mut line).unwrap() > 0);
        if line == "\r\n" {
            break;
        }
    }
    let mut first = [0u8; 10];
    conn.read_exact(&mut first).unwrap();
    assert_eq!(first, [2, 0, 0, 0, 255, 127, 0, 0, 0, 0]);
    write!(
        conn.get_mut(),
        "POST /speak HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{headers}Origin: null\r\n\r\n{body}",
        body.len(),
    )
    .unwrap();
    let mut refused = String::new();
    conn.read_to_string(&mut refused).unwrap();
    assert!(refused.starts_with("HTTP/1.1 403 "));
}
