//! A synthetic speech student for testing early PCM. Research process only.
#![forbid(unsafe_code)]

mod model;
mod synth;
mod text;

use std::fs::File;
use std::io::{self, BufRead, Read, Write};

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Same audio format as app/core/src/server/frames.rs. This process accepts one
/// plain ASCII line on stdin per reply and has no access to the live server.
fn frame(writer: &mut impl Write, samples: &[i16]) -> io::Result<()> {
    let mut packet = [0u8; 4 + 2 * synth::FRAME];
    let bytes = (samples.len() * 2) as u32;
    packet[..4].copy_from_slice(&bytes.to_le_bytes());
    for (out, sample) in packet[4..].as_chunks_mut::<2>().0.iter_mut().zip(samples) {
        out.copy_from_slice(&sample.to_le_bytes());
    }
    writer.write_all(&packet[..4 + bytes as usize])?;
    writer.flush()
}

#[derive(Clone, Copy)]
enum Mode {
    Buffered,
    Stream,
    Burst,
}

fn reply(
    model: &model::Model<'_>,
    basis: &synth::Basis,
    line: &[u8],
    mode: Mode,
    prosody: synth::Prosody,
    writer: &mut impl Write,
) -> io::Result<()> {
    match mode {
        Mode::Buffered => {
            let mut all = Vec::new();
            synth::render(model, basis, line, prosody, &mut |chunk| {
                all.extend_from_slice(chunk);
                Ok(())
            })?;
            for chunk in all.chunks(synth::FRAME) {
                frame(writer, chunk)?;
            }
        }
        Mode::Stream => synth::render(model, basis, line, prosody, &mut |chunk| frame(writer, chunk))?,
        Mode::Burst => {
            // Deliver the first frame immediately, then combine four framed
            // writes at a time while preserving each packet's existing header.
            const LIMIT: usize = 4 * (4 + 2 * synth::FRAME);
            let mut pending = Vec::with_capacity(LIMIT);
            let mut first = true;
            synth::render(model, basis, line, prosody, &mut |chunk| {
                frame(&mut pending, chunk)?;
                if first || pending.len() >= LIMIT {
                    writer.write_all(&pending)?;
                    writer.flush()?;
                    first = false;
                    pending.clear();
                }
                Ok(())
            })?;
            writer.write_all(&pending)?;
        }
    }
    frame(writer, &[])
}

fn main() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let usage = "usage: speech-student MODEL stream|buffered|burst [--centered] [--pitch-contrast]";
    let path = args.next().ok_or_else(|| invalid(usage))?;
    let mode = match args.next().as_deref().and_then(|a| a.to_str()) {
        Some("stream") => Mode::Stream,
        Some("buffered") => Mode::Buffered,
        Some("burst") => Mode::Burst,
        _ => return Err(invalid(usage)),
    };
    let mut prosody = synth::Prosody::default();
    for option in args {
        match option.to_str() {
            Some("--centered") if !prosody.centered => prosody.centered = true,
            Some("--pitch-contrast") if !prosody.pitch_contrast => prosody.pitch_contrast = true,
            _ => return Err(invalid(usage)),
        }
    }
    const LIMIT: u64 = 8 * 1024 * 1024;
    let mut data = vec![];
    File::open(path)?.take(LIMIT + 1).read_to_end(&mut data)?;
    if data.len() as u64 > LIMIT {
        return Err(invalid("oversize model"));
    }
    let model = model::Model::parse(&data)?;
    let basis = synth::Basis::new();
    let mut reader = io::stdin().lock();
    let mut writer = io::stdout().lock();
    loop {
        let mut line = Vec::new();
        if reader.by_ref().take(1025).read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        if line.len() > 1024 {
            return Err(invalid("line exceeds 1024 bytes"));
        }
        reply(&model, &basis, &line, mode, prosody, &mut writer)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_frame_has_exact_count_and_one_end() {
        let data = model::fixture();
        assert!(model::Model::parse(&data[..data.len() - 1]).is_err());
        let model = model::Model::parse(&data).unwrap();
        let basis = synth::Basis::new();
        let mut a = vec![];
        let mut b = vec![];
        reply(&model, &basis, b"a", Mode::Stream, Default::default(), &mut a).unwrap();
        reply(&model, &basis, b"a", Mode::Buffered, Default::default(), &mut b).unwrap();
        assert_eq!(a, b);
        // 60 ms phone + 5 ms release = three whole frames and a final 120 samples.
        assert_eq!(a.len(), 3 * (4 + 960) + 4 + 240 + 4);
        assert_eq!(&a[..4], &960_u32.to_le_bytes());
        assert_eq!(&a[3 * 964..3 * 964 + 4], &240_u32.to_le_bytes());
        assert_eq!(&a[a.len() - 4..], &[0; 4]);
        assert!(a[4..964].iter().any(|&b| b != 0));
        let mut empty = vec![];
        reply(&model, &basis, b" ", Mode::Stream, Default::default(), &mut empty).unwrap();
        assert_eq!(empty, [0; 4]);
    }

    #[test]
    fn burst_delivers_first_then_groups_four_without_changing_packets() {
        #[derive(Default)]
        struct Recorder {
            sizes: Vec<usize>,
            flushes: usize,
        }
        impl Write for Recorder {
            fn write(&mut self, data: &[u8]) -> io::Result<usize> {
                self.sizes.push(data.len());
                Ok(data.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                self.flushes += 1;
                Ok(())
            }
        }

        let data = model::fixture();
        let model = model::Model::parse(&data).unwrap();
        let basis = synth::Basis::new();
        for text in [&b" "[..], b"a", b"a b a b a b a, a b."] {
            let mut plain = vec![];
            let mut burst = vec![];
            reply(&model, &basis, text, Mode::Stream, Default::default(), &mut plain).unwrap();
            reply(&model, &basis, text, Mode::Burst, Default::default(), &mut burst).unwrap();
            assert_eq!(plain, burst);
        }
        let mut out = Recorder::default();
        reply(
            &model,
            &basis,
            b"a b a b a b",
            Mode::Burst,
            Default::default(),
            &mut out,
        )
        .unwrap();
        // 18 full frames plus 120 samples. The last two frames precede the end marker.
        assert_eq!(out.sizes, [964, 3856, 3856, 3856, 3856, 1208, 4]);
        assert_eq!(out.flushes, 6);
    }

    #[test]
    fn centered_targets_keep_frame_counts_across_pauses_and_transports() {
        let data = model::fixture();
        let model = model::Model::parse(&data).unwrap();
        let basis = synth::Basis::new();
        let packets = |mode, prosody| {
            let mut out = Vec::new();
            reply(&model, &basis, b"a b, a. a b?", mode, prosody, &mut out).unwrap();
            out
        };
        let legacy = packets(Mode::Stream, Default::default());
        for pitch_contrast in [false, true] {
            let options = synth::Prosody {
                centered: true,
                pitch_contrast,
            };
            let centered = packets(Mode::Stream, options);
            assert_eq!(legacy.len(), centered.len());
            assert_ne!(legacy, centered);
            assert_eq!(centered, packets(Mode::Buffered, options));
            assert_eq!(centered, packets(Mode::Burst, options));
        }
    }

    #[test]
    fn stop_after_one_frame_then_resume_with_fresh_state() {
        let data = model::fixture();
        let model = model::Model::parse(&data).unwrap();
        let basis = synth::Basis::new();
        let mut first = vec![];
        let err = synth::render(&model, &basis, b"a b a!", Default::default(), &mut |chunk| {
            first.extend_from_slice(chunk);
            Err(io::ErrorKind::BrokenPipe.into())
        })
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
        assert_eq!(first.len(), synth::FRAME);
        let mut next = vec![];
        synth::render(&model, &basis, b"a b a!", Default::default(), &mut |chunk| {
            next.extend_from_slice(chunk);
            Ok(())
        })
        .unwrap();
        assert_eq!(&next[..synth::FRAME], &first);
        assert!(next.len() > first.len());
    }

    #[test]
    fn question_moves_only_the_end_contour() {
        let data = model::fixture();
        let model = model::Model::parse(&data).unwrap();
        let basis = synth::Basis::new();
        let say = |line: &[u8]| {
            let mut pcm = Vec::new();
            synth::render(&model, &basis, line, Default::default(), &mut |frame| {
                pcm.extend_from_slice(frame);
                Ok(())
            })
            .unwrap();
            pcm
        };
        let question = say(b"a b a b a b a?");
        let statement = say(b"a b a b a b a.");
        assert_eq!(question.len(), statement.len());
        // The first two phones precede the five-phone contour.
        assert_eq!(&question[..6 * synth::FRAME], &statement[..6 * synth::FRAME]);
        assert_ne!(question, statement);
    }
}
