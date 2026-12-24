//! Which device speaks. A device can load the graphs and then fail, give noise, or be slower than speech, so each is
//! given a test line and the first that says it right and in time is taken. The processor is always the last.

use std::path::Path;
use std::time::{Duration, Instant};

use kafka_lux::engine::candidates;

use crate::{Device, EngineOptions, Error, Provider, Result, SovitsEngine, Stop, Voice};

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
    /// Seconds of work for a second of the test line.
    pub cost: f64,
}

/// How long a card may take to say the test line once: the first time, DirectML builds its programs.
const FIRST_LINE: Duration = Duration::from_secs(20);
/// Seconds of work for a second of speech from which a card is no use: it would never catch up.
const TOO_SLOW: f64 = 1.0;

/// The ways to try for a folder, best first: half precision on a card, int8 on the processor, full precision where the
/// folder has nothing smaller or the smaller one fails.
fn ways(folder: &Path, provider: Provider) -> Vec<Way> {
    let has = |file: &str| folder.join(file).is_file();
    let (half, small, full) = (
        has("t2s_start_fp16.onnx") && has("t2s_step_fp16.onnx") && has("vits_fp16.onnx"),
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

/// The first way that `attempt` takes, and the ones before it.
fn first_good<T>(ways: Vec<Way>, mut attempt: impl FnMut(Way) -> Result<T>) -> Result<(T, Way, Vec<Refused>)> {
    let mut refused = Vec::new();
    let mut last = Error::Format("the folder has no GPT that a device here can run: export the model again".into());
    for way in ways {
        match attempt(way) {
            Ok(good) => return Ok((good, way, refused)),
            Err(e) => {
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

/// Loads a voice on the first device that says a test line right and in time. `opts.provider` names the devices to try,
/// and the processor comes after them; its `int8`, `fp16` and `fixed_cache` are chosen here. An error means that the
/// processor failed too.
pub fn pick(folder: &Path, voice: &Voice, opts: &EngineOptions) -> Result<Picked> {
    let attempt = |way: Way| {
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
            ..opts.clone()
        };
        let mut engine = SovitsEngine::load_with_voice(folder, voice.clone(), &opts)?;
        // The processor is what is left: slow, it is still taken.
        if way.device == Device::Cpu {
            let cost = engine.warm_up(&Stop::new())?;
            return Ok((engine, cost));
        }
        let slow = |why: String| Error::Runtime(format!("too slow: {why}"));
        let first = Stop::at(Instant::now() + FIRST_LINE);
        engine.warm_up(&first).map_err(|e| match e {
            Error::Stopped => slow(format!("no line in {} s", FIRST_LINE.as_secs())),
            e => e,
        })?;
        let cost = engine.warm_up(&Stop::new())?;
        if cost > TOO_SLOW {
            return Err(slow(format!("{cost:.1} s of work for a second of speech")));
        }
        Ok((engine, cost))
    };
    let ((engine, cost), way, refused) = first_good(ways(folder, opts.provider), attempt)?;
    Ok(Picked {
        engine,
        way,
        refused,
        cost,
    })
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
        assert!(matches!(first_good(vec![], |_| Ok(())), Err(Error::Format(_))));
        put("t2s.onnx");
        let names = |p| ways(&dir, p).into_iter().map(Way::name).collect::<Vec<_>>();
        assert_eq!(names(Provider::DirectMl), ["DirectML", "CPU"]);
        for f in [
            "t2s_int8.onnx",
            "t2s_start_fp16.onnx",
            "t2s_step_fp16.onnx",
            "vits_fp16.onnx",
        ] {
            put(f);
        }
        assert_eq!(
            names(Provider::DirectMl),
            ["DirectML, half precision", "DirectML", "CPU, int8", "CPU"]
        );
        assert_eq!(names(Provider::Cpu), ["CPU, int8", "CPU"]);

        let (on, way, refused) = first_good(ways(&dir, Provider::DirectMl), |way| match way {
            Way {
                device: Device::Cpu, ..
            } => Ok("spoke"),
            Way { fp16: true, .. } => Err(Error::Runtime("values that are not numbers".into())),
            _ => Err(Error::CardLost("887A0005".into())),
        })
        .unwrap();
        assert_eq!((on, way.name().as_str(), refused.len()), ("spoke", "CPU, int8", 2));
        assert!(
            refused[0].why.contains("not numbers") && refused[1].why.contains("887A0005"),
            "{refused:?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
