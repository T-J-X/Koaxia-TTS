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
    /// What came before it in the order, with the reasons.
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

/// The first way that `attempt` takes, and the ones before it.
fn first_good<T>(
    ways: Vec<Way>,
    try_padding: bool,
    mut attempt: impl FnMut(Way, bool) -> std::result::Result<T, No>,
) -> Result<(T, Way, Vec<Refused>)> {
    let mut refused = Vec::new();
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
            Ok(good) => return Ok((good, way, refused)),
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

/// Whether a card said a line at all: values that are numbers can still be noise that never ends, or silence.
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

/// Says a test line on a card. Gives the seconds of work it took for a second of speech.
fn say_on_card(engine: &mut SovitsEngine, line: Option<&str>) -> std::result::Result<f64, No> {
    let stop = Stop::at(Instant::now() + LINE_TIME);
    let said = match line {
        Some(line) => engine.say_streaming(line, &stop, &mut |_| {}),
        None => engine.say_warm_up(&stop),
    };
    let said = said.map_err(|e| match e {
        Error::Stopped => too_slow(format!("no line in {} s", LINE_TIME.as_secs())),
        e => e.into(),
    })?;
    check(&said)?;
    Ok(said.cost())
}

/// Loads a voice on the first device that says two test lines right and in time. `opts.provider` names the devices to
/// try, and the processor comes after them; its `int8`, `fp16` and `fixed_cache` are chosen here. An error means that
/// the processor failed too.
///
/// The time a device may take is looked at between two calls into its driver. A driver that never comes back hangs this
/// as well, so whoever calls it needs a time limit on the whole process.
pub fn pick(folder: &Path, voice: &Voice, opts: &EngineOptions) -> Result<Picked> {
    let attempt = |way: Way, padded_decoder: bool| {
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
        // The processor is what is left: slow, it is still taken.
        if way.device == Device::Cpu {
            let cost = engine.warm_up(&Stop::new())?;
            return Ok((engine, cost));
        }
        say_on_card(&mut engine, None)?;
        let cost = say_on_card(&mut engine, Some(TIMED))?;
        if cost > TOO_SLOW {
            return Err(too_slow(format!("{cost:.1} s of work for a second of speech")));
        }
        Ok((engine, cost))
    };
    let padding = opts.padded_decoder && crate::SovitsConfig::load(folder)?.format >= 3;
    let ((engine, cost), way, mut refused) = first_good(ways(folder, opts.provider), padding, attempt)?;
    let mut picked = Picked {
        engine,
        way,
        refused: Vec::new(),
        cost,
    };
    if way.device != Device::Cpu && cost > MAYBE_SLOWER {
        // The same line on the processor. One that fails is no better.
        let on_cpu = first_good(ways(folder, Provider::Cpu), false, attempt).and_then(|((mut engine, _), way, _)| {
            let cost = engine.say_streaming(TIMED, &Stop::new(), &mut |_| {})?.cost();
            Ok((engine, way, cost))
        });
        if let Ok((engine, cpu, on_cpu)) = on_cpu
            && on_cpu < cost
        {
            refused.push(Refused {
                way,
                why: format!("slower than the processor: {cost:.2} s of work for a second of speech, not {on_cpu:.2}"),
            });
            (picked.engine, picked.way, picked.cost) = (engine, cpu, on_cpu);
        }
    }
    picked.refused = refused;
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
            first_good(vec![], false, |_, _| Ok(())),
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

        let (on, way, refused) = first_good(ways(&dir, Provider::DirectMl), false, |way, _| match way {
            Way {
                device: Device::Cpu, ..
            } => Ok("spoke"),
            Way { fp16: true, .. } => Err(Error::Runtime("values that are not numbers".into()).into()),
            _ => Err(Error::CardLost("887A0005".into()).into()),
        })
        .unwrap();
        assert_eq!((on, way.name().as_str(), refused.len()), ("spoke", "CPU, int8", 2));
        assert!(
            refused[0].why.contains("not numbers") && refused[1].why.contains("887A0005"),
            "{refused:?}"
        );
        // A lost or slow card is not tried again with another version of the model.
        for no in [|| Error::CardLost("887A0005".into()).into(), || too_slow("9 s".into())] {
            let (_, way, refused) = first_good(ways(&dir, Provider::DirectMl), true, |way, _| match way.device {
                Device::Cpu => Ok(()),
                _ => Err(no()),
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
        let (_, chosen, refused) = first_good(vec![card, cpu], true, |way, padded| {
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
            let (padded, ..) = first_good(vec![way], trial, |_, padded| Ok(padded)).unwrap();
            assert!(!padded);
        }
    }

    #[test]
    fn noise_without_end_and_silence_are_not_a_line() {
        let said = |cut: bool, loud: f32| Synthesis {
            audio: vec![0.0, loud, 0.0],
            fragments: vec![crate::Fragment {
                cut,
                ..Default::default()
            }],
            ..Synthesis::default()
        };
        assert!(check(&said(false, 0.3)).is_ok());
        assert!(check(&said(true, 0.3)).is_err());
        assert!(check(&said(false, 1e-4)).is_err());
    }
}
