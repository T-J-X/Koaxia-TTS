//! Which device speaks. A device can load the graphs and then fail, give noise, or be slower than speech, so each is
//! given a test line and the first that says it right and in time is taken. The processor is always the last.

use std::path::Path;
use std::time::{Duration, Instant};

use kafka_lux::engine::candidates;

use crate::config::decoder_of;
use crate::{Device, EngineOptions, Error, Provider, Result, SovitsEngine, Stop, Synthesis, Voice};

/// A device, and the version of the model that suits it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Way {
    pub device: Device,
    pub fp16: bool,
    pub int8: bool,
}

impl Way {
    /// For a log or the app's window: "DirectML, half precision".
    pub fn name(self) -> String {
        let size = match self {
            Way { fp16: true, .. } => ", half precision",
            Way { int8: true, .. } => ", int8",
            _ => "",
        };
        format!("{}{size}", self.device.name())
    }
}

/// A way that was not taken, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub way: Way,
    pub why: String,
}

/// An engine that has said a line.
pub struct Picked {
    pub engine: SovitsEngine,
    pub way: Way,
    /// Failed attempts and the reasons for switching devices.
    pub refused: Vec<Refused>,
    /// Seconds of work for a second of the last test line.
    pub cost: f64,
}

/// How long a card may take to say a test line: the first time, DirectML builds its programs.
const LINE_TIME: Duration = Duration::from_secs(20);
/// Seconds of work for a second of speech from which a card is no use: it would never catch up.
const TOO_SLOW: f64 = 1.0;
/// From here the processor may be as fast, so it is measured too, and the faster of the two speaks.
const MAYBE_SLOWER: f64 = 0.4;
/// The line that is timed: of an ordinary length, and another one than the warm-up's. Without padding the
/// decoder's shapes follow the length, and DirectML may build it again for each, as it will in play.
const TIMED: &str = "The guards at the northern gate change their watch when the second bell rings.";
/// A louder sample than this is in every spoken line.
const SILENT: f32 = 0.01;

/// The ways to try for a folder, best first: half precision on a card, int8 on the processor, full precision where the
/// folder has nothing smaller or the smaller one fails.
fn ways(folder: &Path, provider: Provider) -> Vec<Way> {
    let has = |file: &str| folder.join(file).is_file();
    let (half, small, full) = (
        ["t2s_start", "t2s_step"]
            .iter()
            .chain(decoder_of(folder))
            .all(|graph| has(&format!("{graph}_fp16.onnx"))),
        has("t2s_int8.onnx"),
        has("t2s.onnx"),
    );
    let mut devices = candidates(provider).to_vec();
    if !devices.contains(&Device::Cpu) {
        devices.push(Device::Cpu);
    }
    let mut ways = Vec::new();
    for device in devices {
        let on_card = device != Device::Cpu;
        if (on_card && half) || (!on_card && small) {
            ways.push(Way {
                device,
                fp16: on_card,
                int8: !on_card,
            });
        }
        if full {
            ways.push(Way {
                device,
                fp16: false,
                int8: false,
            });
        }
    }
    ways
}

/// Why a way is refused.
enum No {
    /// Another version of the model may do on the same device.
    ThisWay(Error),
    /// The device is of no use: lost, or too slow.
    ThisDevice(Error),
}

impl From<Error> for No {
    fn from(e: Error) -> Self {
        match e {
            Error::CardLost(_) => No::ThisDevice(e),
            _ => No::ThisWay(e),
        }
    }
}

fn too_slow(why: String) -> No {
    No::ThisDevice(Error::Runtime(format!("too slow: {why}")))
}

/// The worker's console must not repeat paths, host names or quoted data from a driver or model.
fn failure_reason(no: &No) -> &'static str {
    let (No::ThisWay(error) | No::ThisDevice(error)) = no;
    match error {
        Error::CardLost(_) => "graphics card lost",
        Error::Io(..) => "could not read the model files",
        Error::Format(_) => "invalid or incompatible model",
        Error::Phonemizer(_) => "phonemizer failed",
        Error::NothingToSay => "nothing to say",
        Error::Stopped => "stopped",
        Error::Runtime(why) => match why.to_ascii_lowercase().as_str() {
            "it did not end the test line" => "unfinished test line",
            "it said the test line without a sound" | "the model said nothing for this line" => "silent test line",
            s if s.starts_with("too slow: no line in ") => "test line timed out",
            s if s.starts_with("too slow: ") => "slower than speech",
            s if s.contains("not numbers") || s.contains("invalid samples") => "invalid output",
            s if s.contains("8007000e") || s.contains("out of memory") || s.contains("not enough memory") => {
                "out of memory"
            }
            s if s.starts_with("onnx runtime was not found") || s.starts_with("cannot load ") => "runtime unavailable",
            _ => "ONNX Runtime failed",
        },
    }
}

/// The first way that `attempt` takes. Keep refusals even when a comparison finds no usable processor.
fn first_good<T>(
    ways: Vec<Way>,
    try_padding: bool,
    refused: &mut Vec<Refused>,
    mut attempt: impl FnMut(Way, bool) -> std::result::Result<T, No>,
) -> Result<(T, Way)> {
    let mut useless = None;
    let mut last = Error::Format("the folder has no GPT that a device here can run: export the model again".into());
    for way in ways {
        if useless == Some(way.device) {
            continue;
        }
        // An optional trial can fail on shapes the usual decoder never asks for. Give
        // that decoder a chance on the same card at the same precision. A lost card
        // or an expired time allowance still rules out the whole device at once.
        let padded = try_padding && matches!(way.device, Device::DirectMl | Device::DirectMlSoftware);
        let result = match attempt(way, padded) {
            Err(No::ThisWay(e)) if padded => {
                refused.push(Refused {
                    way,
                    why: format!("with decoder padding: {e}"),
                });
                attempt(way, false)
            }
            result => result,
        };
        match result {
            Ok(good) => return Ok((good, way)),
            Err(no) => {
                let e = match no {
                    No::ThisWay(e) => e,
                    No::ThisDevice(e) => {
                        useless = Some(way.device);
                        e
                    }
                };
                refused.push(Refused {
                    way,
                    why: e.to_string(),
                });
                last = e;
            }
        }
    }
    Err(last)
}

/// Only the initial search can leave us without an engine. In that case there is no
/// `Picked` to carry the refusals. Report the actual attempts and return the same last error.
fn initial_pick<T>(
    ways: Vec<Way>,
    try_padding: bool,
    mut attempt: impl FnMut(Way, bool) -> std::result::Result<T, No>,
    mut diagnostics: impl std::io::Write,
) -> Result<(T, Way, Vec<Refused>)> {
    let mut refused = Vec::new();
    let mut failures = Vec::new();
    let (chosen, way) = first_good(ways, try_padding, &mut refused, |way, padded| {
        attempt(way, padded).inspect_err(|no| failures.push((way, padded, failure_reason(no))))
    })
    .inspect_err(|_| {
        for (way, padded, why) in failures {
            let device = way.device.name();
            let precision = if way.fp16 {
                "fp16"
            } else if way.int8 {
                "int8"
            } else {
                "fp32"
            };
            let layout = if padded { "padded" } else { "unpadded" };
            let _ = writeln!(diagnostics, "GPT-SoVITS: {device} {precision} {layout} failed: {why}");
        }
    })?;
    Ok((chosen, way, refused))
}

/// Even finite samples can be noise that never ends, or silence.
fn check(said: &Synthesis) -> Result<()> {
    let why = if said.fragments.iter().any(|f| f.cut) {
        "it did not end the test line"
    } else if said.audio.iter().all(|s| s.abs() < SILENT) {
        "it said the test line without a sound"
    } else {
        return Ok(());
    };
    Err(Error::Runtime(why.into()))
}

/// Every candidate must finish the warm-up. Cards also say a timed line, as does the processor for a speed comparison.
/// A slow processor is still useful as the last resort. Only cards have a time limit.
fn probe(
    device: Device,
    compare: bool,
    mut say: impl FnMut(Option<&str>, &Stop) -> Result<Synthesis>,
) -> std::result::Result<f64, No> {
    let card = device != Device::Cpu;
    let mut measure = |line| -> std::result::Result<f64, No> {
        let stop = if card {
            Stop::at(Instant::now() + LINE_TIME)
        } else {
            Stop::new()
        };
        let said = say(line, &stop).map_err(|e| match e {
            Error::Stopped if card => too_slow(format!("no line in {} s", LINE_TIME.as_secs())),
            e => e.into(),
        })?;
        check(&said)?;
        Ok(said.cost())
    };
    let warm = measure(None)?;
    if !card && !compare {
        return Ok(warm);
    }
    let cost = measure(Some(TIMED))?;
    if card && cost > TOO_SLOW {
        return Err(too_slow(format!("{cost:.1} s of work for a second of speech")));
    }
    Ok(cost)
}

/// Loads a voice on the first device that passes its test lines. `opts.provider` names the devices to
/// try, and the processor comes after them; its `int8`, `fp16` and `fixed_cache` are chosen here. An error means that
/// the processor failed too.
///
/// The time a device may take is looked at between two calls into its driver. A driver that never comes back hangs this
/// as well, so whoever calls it needs a time limit on the whole process.
pub fn pick(folder: &Path, voice: &Voice, opts: &EngineOptions) -> Result<Picked> {
    let attempt = |way: Way, padded_decoder: bool, compare| {
        let opts = EngineOptions {
            provider: match way.device {
                Device::Cpu => Provider::Cpu,
                Device::Cuda => Provider::Cuda,
                Device::DirectMl => Provider::DirectMl,
                Device::DirectMlSoftware => Provider::DirectMlSoftware,
            },
            int8: way.int8,
            fp16: way.fp16,
            fixed_cache: None,
            padded_decoder,
            ..opts.clone()
        };
        let mut engine = SovitsEngine::load_with_voice(folder, voice.clone(), &opts)?;
        let cost = probe(way.device, compare, |line, stop| match line {
            Some(line) => engine.say_streaming(line, stop, &mut |_| {}),
            None => engine.say_warm_up(stop),
        })?;
        Ok((engine, cost))
    };
    let padding = opts.padded_decoder && crate::SovitsConfig::load(folder)?.format >= 3;
    let ((engine, cost), way, refused) = initial_pick(
        ways(folder, opts.provider),
        padding,
        |way, padded| attempt(way, padded, false),
        std::io::stderr(),
    )?;
    let mut picked = Picked {
        engine,
        way,
        refused,
        cost,
    };
    if way.device != Device::Cpu && cost > MAYBE_SLOWER {
        // Time each processor candidate before accepting it. If both fail, keep the card.
        let on_cpu = first_good(ways(folder, Provider::Cpu), false, &mut picked.refused, |way, _| {
            attempt(way, false, true)
        });
        if let Ok(((engine, on_cpu), cpu)) = on_cpu
            && on_cpu < cost
        {
            picked.refused.push(Refused {
                way,
                why: format!("slower than the processor: {cost:.2} s of work for a second of speech, not {on_cpu:.2}"),
            });
            (picked.engine, picked.way, picked.cost) = (engine, cpu, on_cpu);
        }
    }
    Ok(picked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_that_loads_and_fails_ends_on_the_processor_with_its_reason() {
        let dir = std::env::temp_dir().join(format!("kafka-sovits-pick-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let put = |f: &str| std::fs::write(dir.join(f), b"").unwrap();
        assert!(ways(&dir, Provider::Auto).is_empty());
        assert!(matches!(
            first_good(vec![], false, &mut Vec::new(), |_, _| Ok(())),
            Err(Error::Format(_))
        ));
        put("t2s.onnx");
        let names = |p| ways(&dir, p).into_iter().map(Way::name).collect::<Vec<_>>();
        assert_eq!(names(Provider::DirectMl), ["DirectML", "CPU"]);
        for f in [
            "t2s_int8.onnx",
            "t2s_start_fp16.onnx",
            "t2s_step_fp16.onnx",
            "vits_latent_fp16.onnx",
            "vits_sound_fp16.onnx",
        ] {
            put(f);
        }
        assert_eq!(
            names(Provider::DirectMl),
            ["DirectML, half precision", "DirectML", "CPU, int8", "CPU"]
        );
        assert_eq!(names(Provider::Cpu), ["CPU, int8", "CPU"]);
        // The format decides the graph set even if an older export left extra files behind.
        let config = crate::config::tests::V2PRO;
        let save = |text: &str| std::fs::write(dir.join("sovits-onnx.json"), text).unwrap();
        save(&config.replace("\"format\":3", "\"format\":2"));
        assert_eq!(names(Provider::DirectMl), ["DirectML", "CPU, int8", "CPU"]);
        put("vits_fp16.onnx");
        assert_eq!(names(Provider::DirectMl)[0], "DirectML, half precision");
        save(config);
        std::fs::remove_file(dir.join("vits_sound_fp16.onnx")).unwrap();
        assert_eq!(names(Provider::DirectMl), ["DirectML", "CPU, int8", "CPU"]);
        put("vits_sound_fp16.onnx");

        let mut refused = Vec::new();
        let (on, way) = first_good(
            ways(&dir, Provider::DirectMl),
            false,
            &mut refused,
            |way, _| match way {
                Way {
                    device: Device::Cpu, ..
                } => Ok("spoke"),
                Way { fp16: true, .. } => Err(Error::Runtime("values that are not numbers".into()).into()),
                _ => Err(Error::CardLost("887A0005".into()).into()),
            },
        )
        .unwrap();
        assert_eq!((on, way.name().as_str(), refused.len()), ("spoke", "CPU, int8", 2));
        assert!(
            refused[0].why.contains("not numbers") && refused[1].why.contains("887A0005"),
            "{refused:?}"
        );
        // A lost or slow card is not tried again with another version of the model.
        for no in [|| Error::CardLost("887A0005".into()).into(), || too_slow("9 s".into())] {
            let mut refused = Vec::new();
            let (_, way) = first_good(ways(&dir, Provider::DirectMl), true, &mut refused, |way, _| {
                match way.device {
                    Device::Cpu => Ok(()),
                    _ => Err(no()),
                }
            })
            .unwrap();
            assert_eq!((way.name().as_str(), refused.len()), ("CPU, int8", 1));
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_failed_padding_trial_can_keep_the_same_card_and_precision() {
        let card = Way {
            device: Device::DirectMl,
            fp16: true,
            int8: false,
        };
        let cpu = Way {
            device: Device::Cpu,
            fp16: false,
            int8: true,
        };
        let mut seen = Vec::new();
        let mut refused = Vec::new();
        let (_, chosen) = first_good(vec![card, cpu], true, &mut refused, |way, padded| {
            seen.push((way, padded));
            if padded {
                return Err(No::ThisWay(Error::Runtime("shape".into())));
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(chosen, card);
        assert_eq!(seen, [(card, true), (card, false)]);
        assert_eq!(refused.len(), 1);
        assert!(refused[0].why.contains("padding") && refused[0].why.contains("shape"));
        for (way, trial) in [(card, false), (cpu, true)] {
            let (padded, ..) = first_good(vec![way], trial, &mut refused, |_, padded| Ok(padded)).unwrap();
            assert!(!padded);
        }
    }

    fn said(cut: bool, loud: f32) -> Synthesis {
        Synthesis {
            audio: vec![0.0, loud, 0.0],
            sample_rate: 3,
            elapsed: Duration::from_secs(2),
            fragments: vec![crate::Fragment {
                cut,
                ..Default::default()
            }],
            ..Synthesis::default()
        }
    }

    #[test]
    fn noise_without_end_and_silence_are_not_a_line() {
        assert!(check(&said(false, 0.3)).is_ok());
        assert!(check(&said(true, 0.3)).is_err());
        assert!(check(&said(false, 1e-4)).is_err());
    }

    const SMALL: Way = Way {
        device: Device::Cpu,
        int8: true,
        fp16: false,
    };
    const FULL: Way = Way { int8: false, ..SMALL };

    #[test]
    fn a_total_failure_reports_only_the_attempts_and_keeps_the_last_error() {
        let card = Way {
            device: Device::DirectMl,
            fp16: true,
            int8: false,
        };
        let mut log = Vec::new();
        let last = initial_pick::<()>(
            vec![card, Way { fp16: false, ..card }, SMALL, FULL],
            true,
            |way, padded| {
                Err(match (way, padded) {
                    (_, true) => Error::Runtime(r"out of memory loading D:\example\model.onnx".into()).into(),
                    (w, false) if w == card => Error::CardLost("hostname=example".into()).into(),
                    (SMALL, false) => check(&said(false, 0.0)).unwrap_err().into(),
                    (FULL, false) => Error::Format("bad file /example/voice.json".into()).into(),
                    _ => panic!("a lost card must not be retried"),
                })
            },
            &mut log,
        )
        .unwrap_err();
        assert!(matches!(last, Error::Format(why) if why == "bad file /example/voice.json"));
        assert_eq!(
            String::from_utf8(log).unwrap(),
            concat!(
                "GPT-SoVITS: DirectML fp16 padded failed: out of memory\n",
                "GPT-SoVITS: DirectML fp16 unpadded failed: graphics card lost\n",
                "GPT-SoVITS: CPU int8 unpadded failed: silent test line\n",
                "GPT-SoVITS: CPU fp32 unpadded failed: invalid or incompatible model\n",
            )
        );
    }

    #[test]
    fn a_lost_card_was_tried_with_padding_even_without_a_retry() {
        let card = Way {
            device: Device::DirectMl,
            ..FULL
        };
        let fail = |_: Way, _: bool| Err::<(), No>(Error::CardLost("device reset".into()).into());
        let mut log = Vec::new();
        let result = initial_pick(vec![card], true, fail, &mut log);
        assert!(matches!(result, Err(Error::CardLost(_))));
        assert_eq!(log, b"GPT-SoVITS: DirectML fp32 padded failed: graphics card lost\n");
        // A closed diagnostic stream cannot mask the original error either.
        let result = initial_pick(vec![card], true, fail, &mut [][..]);
        assert!(matches!(result, Err(Error::CardLost(_))));
    }

    #[test]
    fn no_attempt_or_a_working_fallback_adds_no_diagnostics() {
        let mut log = Vec::new();
        let empty = initial_pick::<()>(vec![], false, |_, _| unreachable!(), &mut log);
        assert!(matches!(empty, Err(Error::Format(why)) if why.contains("no GPT")));
        let (_, chosen, refused) = initial_pick(
            vec![SMALL, FULL],
            false,
            |way, _| {
                if way.int8 {
                    return Err(check(&said(true, 0.3)).unwrap_err().into());
                }
                Ok(())
            },
            &mut log,
        )
        .unwrap();
        assert_eq!(chosen, FULL);
        assert_eq!(refused.len(), 1);
        assert_eq!(refused[0].way, SMALL);
        assert!(refused[0].why.contains("did not end"));
        assert!(log.is_empty());
    }

    #[test]
    fn the_processor_retries_full_precision_when_a_test_line_fails() {
        for (compare, bad_line) in [(false, None), (true, None), (true, Some(TIMED))] {
            for (cut, loud, why) in [(true, 0.3, "did not end"), (false, 0.0, "without a sound")] {
                let mut refused = Vec::new();
                let (cost, chosen) = first_good(vec![SMALL, FULL], false, &mut refused, |way, _| {
                    probe(way.device, compare, |line, _| {
                        Ok(if way.int8 && line == bad_line {
                            said(cut, loud)
                        } else {
                            said(false, 0.3)
                        })
                    })
                })
                .unwrap();
                assert_eq!((chosen, cost), (FULL, 2.0));
                assert_eq!(refused.len(), 1);
                assert_eq!(refused[0].way, SMALL);
                assert!(refused[0].why.contains(why), "{refused:?}");
            }
        }
    }

    #[test]
    fn a_slow_but_valid_int8_processor_remains_the_last_resort() {
        for compare in [false, true] {
            let mut refused = Vec::new();
            let mut calls = 0;
            let (cost, chosen) = first_good(vec![SMALL, FULL], false, &mut refused, |way, _| {
                probe(way.device, compare, |line, _| {
                    assert_eq!(line, (calls > 0).then_some(TIMED));
                    calls += 1;
                    let mut take = said(false, 0.3);
                    if line == Some(TIMED) {
                        take.elapsed = Duration::from_secs(3);
                    }
                    Ok(take)
                })
            })
            .unwrap();
            assert_eq!(chosen, SMALL);
            assert_eq!(cost, if compare { 3.0 } else { 2.0 });
            assert_eq!(calls, if compare { 2 } else { 1 });
            assert!(refused.is_empty());
        }
        assert!(matches!(
            probe(Device::DirectMl, false, |_, _| Ok(said(false, 0.3))),
            Err(No::ThisDevice(Error::Runtime(why))) if why.contains("too slow")
        ));
    }

    #[test]
    fn a_comparison_that_fails_in_both_precisions_keeps_both_reasons() {
        let mut refused = Vec::new();
        let result = first_good(vec![SMALL, FULL], false, &mut refused, |way, _| {
            probe(way.device, true, |line, _| {
                Ok(match line {
                    None => said(false, 0.3),
                    Some(_) if way.int8 => said(true, 0.3),
                    Some(_) => said(false, 0.0),
                })
            })
        });
        assert!(result.is_err());
        assert_eq!(refused.len(), 2);
        assert!(refused[0].why.contains("did not end") && refused[1].why.contains("without a sound"));
    }
}
