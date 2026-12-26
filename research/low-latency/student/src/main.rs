//! A synthetic speech student for testing early PCM. Research process only.
#![forbid(unsafe_code)]

mod model;
mod synth;
mod text;

use std::fs::File;
use std::io::{self, BufRead, Read, Write};

use synth::Rendering;

const USAGE: &str = concat!(
    "usage: speech-student MODEL stream|buffered|burst ",
    "[--centered] [--pitch-contrast] or --energy-fir or --voiced-contour"
);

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

fn parse_rendering(args: impl Iterator<Item = std::ffi::OsString>) -> io::Result<Rendering> {
    let mut rendering = Rendering::Original;
    for arg in args {
        rendering = match (rendering, arg.to_str()) {
            (Rendering::Original, Some("--centered")) => Rendering::Centered,
            (Rendering::Original, Some("--pitch-contrast")) => Rendering::PitchContrast,
            (Rendering::Centered, Some("--pitch-contrast")) | (Rendering::PitchContrast, Some("--centered")) => {
                Rendering::CenteredContrast
            }
            (Rendering::Original, Some("--energy-fir")) => Rendering::EnergyFir,
            (Rendering::Original, Some("--voiced-contour")) => Rendering::VoicedContour,
            _ => return Err(invalid(USAGE)),
        };
    }
    Ok(rendering)
}

fn reply(
    model: &model::Model<'_>,
    basis: &synth::Basis,
    line: &[u8],
    mode: Mode,
    rendering: Rendering,
    writer: &mut impl Write,
) -> io::Result<()> {
    match mode {
        Mode::Buffered => {
            let mut all = Vec::new();
            synth::render(model, basis, line, rendering, &mut |chunk| {
                all.extend_from_slice(chunk);
                Ok(())
            })?;
            for chunk in all.chunks(synth::FRAME) {
                frame(writer, chunk)?;
            }
        }
        Mode::Stream => synth::render(model, basis, line, rendering, &mut |chunk| frame(writer, chunk))?,
        Mode::Burst => {
            // Deliver the first frame immediately, then combine four framed
            // writes at a time while preserving each packet's existing header.
            const LIMIT: usize = 4 * (4 + 2 * synth::FRAME);
            let mut pending = Vec::with_capacity(LIMIT);
            let mut first = true;
            synth::render(model, basis, line, rendering, &mut |chunk| {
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
    let path = args.next().ok_or_else(|| invalid(USAGE))?;
    let mode = match args.next().as_deref().and_then(|a| a.to_str()) {
        Some("stream") => Mode::Stream,
        Some("buffered") => Mode::Buffered,
        Some("burst") => Mode::Burst,
        _ => return Err(invalid(USAGE)),
    };
    let rendering = parse_rendering(args)?;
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
        reply(&model, &basis, &line, mode, rendering, &mut writer)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rendering_options_keep_old_modes_and_isolate_experiments() {
        let parse = |args: &[&str]| parse_rendering(args.iter().map(|s| std::ffi::OsString::from(*s)));
        assert_eq!(parse(&[]).unwrap(), Rendering::Original);
        assert_eq!(parse(&["--centered"]).unwrap(), Rendering::Centered);
        assert_eq!(parse(&["--pitch-contrast"]).unwrap(), Rendering::PitchContrast);
        for args in [["--pitch-contrast", "--centered"], ["--centered", "--pitch-contrast"]] {
            assert_eq!(parse(&args).unwrap(), Rendering::CenteredContrast);
        }
        assert_eq!(parse(&["--energy-fir"]).unwrap(), Rendering::EnergyFir);
        assert!(parse(&["--energy-fir", "--energy-fir"]).is_err());
        assert!(parse(&["--energy-fir", "--centered"]).is_err());
        assert!(parse(&["--pitch-contrast", "--energy-fir"]).is_err());
        assert_eq!(parse(&["--voiced-contour"]).unwrap(), Rendering::VoicedContour);
        assert!(parse(&["--voiced-contour", "--voiced-contour"]).is_err());
        assert!(parse(&["--voiced-contour", "--energy-fir"]).is_err());
        assert!(parse(&["--centered", "--voiced-contour"]).is_err());
        assert!(parse(&["--unknown"]).is_err());
    }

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
    fn renderers_keep_frame_counts_across_pauses_and_transports() {
        let data = model::fixture();
        let model = model::Model::parse(&data).unwrap();
        let basis = synth::Basis::new();
        let packets = |mode, rendering| {
            let mut out = Vec::new();
            reply(&model, &basis, b"a b, a. a b?", mode, rendering, &mut out).unwrap();
            out
        };
        let legacy = packets(Mode::Stream, Default::default());
        for rendering in [
            Rendering::Centered,
            Rendering::CenteredContrast,
            Rendering::EnergyFir,
            Rendering::VoicedContour,
        ] {
            let rendered = packets(Mode::Stream, rendering);
            assert_eq!(legacy.len(), rendered.len());
            assert_ne!(legacy, rendered);
            assert_eq!(rendered, packets(Mode::Buffered, rendering));
            assert_eq!(rendered, packets(Mode::Burst, rendering));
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
        let say = |line: &[u8], rendering| {
            let mut pcm = Vec::new();
            synth::render(&model, &basis, line, rendering, &mut |frame| {
                pcm.extend_from_slice(frame);
                Ok(())
            })
            .unwrap();
            pcm
        };
        let original = say(b"a b a b a b a?", Rendering::Original);
        for rendering in [Rendering::Original, Rendering::VoicedContour] {
            let question = say(b"a b a b a b a?", rendering);
            let statement = say(b"a b a b a b a.", rendering);
            let exclamation = say(b"a b a b a b a!", rendering);
            assert_eq!(question.len(), statement.len());
            assert_eq!(question.len(), exclamation.len());
            // The first two phones precede the five-phone contour.
            for pcm in [&question, &statement, &exclamation] {
                assert_eq!(&pcm[..6 * synth::FRAME], &original[..6 * synth::FRAME]);
            }
            assert_ne!(question, statement);
            assert_ne!(question, exclamation);
        }
    }
}
