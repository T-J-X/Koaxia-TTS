//! Speaking a test line from the Voice tab. The app never loads the bridge DLL itself: it runs its own exe
//! again in a hidden speak mode (`--speak`), which speaks the line through SAPI with the Kafka voice, the way
//! WoW does, and exits. Stop ends that process. While it speaks, the app reads that process's sound level
//! (Windows' peak meter on its audio session) for the equaliser and Kafka's threads (`Get-SpeechLevel` in
//! `install/helper-ui.ps1`). The Windows calls are in `win::speech`; this module is the part that tests on
//! any system: the command line, the exit codes and the level.

use std::ffi::{OsStr, OsString};

/// The flag that starts the speak mode. It must be the first argument.
pub const SPEAK_FLAG: &str = "--speak";
const VOICE_FLAG: &str = "--voice";
const TEXT_FLAG: &str = "--text";

/// The voice token's key under `HKLM\SOFTWARE\Microsoft\Speech\Voices\Tokens` when
/// `HKLM\SOFTWARE\KafkaTTS\TokenKey` is not set.
pub const DEFAULT_TOKEN_KEY: &str = "SpokenPlayers_kafka";
/// The voice's name when its token has none.
pub const DEFAULT_VOICE_NAME: &str = "Spoken Players Kafka";

/// The longest line the speak mode is given (a chat line is far shorter; this keeps the command line small).
pub const MAX_LINE_CHARS: usize = 2000;

/// How often the level is read while she speaks: the WPF app's 65 ms animation tick.
pub const LEVEL_TICK_MS: u64 = 65;

/// What the speak mode is asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeakRequest {
    /// The SAPI voice to speak with, by name (its token's default value, as `GetDescription` reads it).
    pub voice: String,
    pub text: String,
}

/// The line as it is spoken: trimmed and cut to [`MAX_LINE_CHARS`]. `None` when nothing is left to say.
pub fn speakable(text: &str) -> Option<String> {
    let line: String = text.trim().chars().take(MAX_LINE_CHARS).collect();
    let line = line.trim_end();
    (!line.is_empty()).then(|| line.to_string())
}

/// The arguments that run the exe in speak mode (after the exe's own path).
pub fn speak_args(request: &SpeakRequest) -> Vec<OsString> {
    vec![
        SPEAK_FLAG.into(),
        VOICE_FLAG.into(),
        request.voice.clone().into(),
        TEXT_FLAG.into(),
        request.text.clone().into(),
    ]
}

/// Reads the speak mode's command line (`args` without the exe's path). `None`: not the speak mode (the
/// first argument is not [`SPEAK_FLAG`]). `Some(Err)`: the speak mode with arguments it cannot use.
/// Values are taken as they are, so a line that starts with `--` is still a line.
pub fn parse_speak_args<I, S>(args: I) -> Option<Result<SpeakRequest, String>>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let args: Vec<OsString> = args
        .into_iter()
        .map(|a| a.as_ref().to_os_string())
        .collect();
    if args.first().map(OsString::as_os_str) != Some(OsStr::new(SPEAK_FLAG)) {
        return None;
    }
    let text = |a: &OsString| {
        a.to_str()
            .map(str::to_string)
            .ok_or_else(|| "an argument is not Unicode".to_string())
    };
    Some(match args.as_slice() {
        [_, v, voice, t, line] if v == VOICE_FLAG && t == TEXT_FLAG => {
            text(line).and_then(|line| {
                let line = speakable(&line).ok_or_else(|| "nothing to say".to_string())?;
                Ok(SpeakRequest {
                    voice: text(voice)?,
                    text: line,
                })
            })
        }
        _ => Err(format!(
            "usage: {SPEAK_FLAG} {VOICE_FLAG} <name> {TEXT_FLAG} <line>"
        )),
    })
}

/// How the speak mode ended, by its exit code. The codes stay clear of 1, which is what a process ended
/// by Stop exits with on Windows (`TerminateProcess(.., 1)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeakExit {
    /// Spoken with the Kafka voice.
    Spoken = 0,
    /// Spoken, but with Windows' default voice: no installed voice has the Kafka voice's name.
    DefaultVoice = 10,
    /// SAPI failed (no voice could be made, or speaking failed).
    Failed = 11,
    /// The command line was not one the speak mode reads.
    Usage = 12,
}

impl SpeakExit {
    pub fn code(self) -> i32 {
        self as i32
    }

    /// The outcome of an exit code; `None` for a code the speak mode does not use (it was killed: Stop).
    pub fn from_code(code: i32) -> Option<SpeakExit> {
        [
            SpeakExit::Spoken,
            SpeakExit::DefaultVoice,
            SpeakExit::Failed,
            SpeakExit::Usage,
        ]
        .into_iter()
        .find(|e| e.code() == code)
    }
}

/// `Get-SpeechLevel`: how loud she is now, 0 (silent) to 1 (loud), for the equaliser and the threads.
/// `peak` is the meter's loudest sample just played (0..1), or `None` when there is no meter (no sound
/// device, an older Windows); `tick` counts [`LEVEL_TICK_MS`] ticks since she started.
pub fn speech_level(peak: Option<f32>, tick: u64) -> f64 {
    let t = tick as f64;
    match peak {
        // Nothing playing yet: she is still working out what to say, so the threads only stir.
        Some(p) if p < 0.004 => 0.1 + 0.05 * (t * 0.2).sin(),
        Some(p) => (f64::from(p.min(1.0)).sqrt() * 1.2).min(1.0),
        // No meter: a speech-like flutter.
        None => 0.45 + 0.3 * (t * 0.9).sin().abs() * (t * 0.37 + 1.1).sin().abs(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(voice: &str, text: &str) -> SpeakRequest {
        SpeakRequest {
            voice: voice.into(),
            text: text.into(),
        }
    }

    #[test]
    fn the_command_line_round_trips() {
        for line in [
            "Hello",
            "--text",
            "-- leading dashes",
            "Kill {skull} first, then {cross}.",
            "say \"this\" & that",
        ] {
            let r = req("Spoken Players Kafka", line);
            assert_eq!(
                parse_speak_args(speak_args(&r)),
                Some(Ok(r.clone())),
                "{line}"
            );
        }
    }

    #[test]
    fn only_the_first_argument_starts_the_speak_mode() {
        assert_eq!(parse_speak_args(Vec::<OsString>::new()), None);
        assert_eq!(parse_speak_args(["--minimized"]), None);
        assert_eq!(
            parse_speak_args(["--minimized", "--speak", "--voice", "v", "--text", "t"]),
            None
        );
        assert!(matches!(parse_speak_args(["--speak"]), Some(Err(_))));
        assert!(matches!(
            parse_speak_args(["--speak", "--voice", "v"]),
            Some(Err(_))
        ));
        assert!(matches!(
            parse_speak_args(["--speak", "--text", "t", "--voice", "v"]),
            Some(Err(_))
        ));
        assert!(matches!(
            parse_speak_args(["--speak", "--voice", "v", "--text", "t", "extra"]),
            Some(Err(_))
        ));
        assert!(matches!(
            parse_speak_args(["--speak", "--voice", "v", "--text", "   "]),
            Some(Err(_))
        ));
    }

    #[test]
    fn lines_are_trimmed_and_capped() {
        assert_eq!(speakable("  hi  "), Some("hi".into()));
        assert_eq!(speakable(" \t\n"), None);
        assert_eq!(
            speakable(&"a".repeat(MAX_LINE_CHARS + 50)).map(|s| s.len()),
            Some(MAX_LINE_CHARS)
        );
        let parsed = parse_speak_args(["--speak", "--voice", "v", "--text", "  spaced  "]);
        assert_eq!(parsed, Some(Ok(req("v", "spaced"))));
    }

    #[test]
    fn exit_codes() {
        for e in [
            SpeakExit::Spoken,
            SpeakExit::DefaultVoice,
            SpeakExit::Failed,
            SpeakExit::Usage,
        ] {
            assert_eq!(SpeakExit::from_code(e.code()), Some(e));
        }
        assert_eq!(SpeakExit::from_code(1), None); // ended by Stop
        assert_eq!(SpeakExit::from_code(-1), None);
    }

    #[test]
    fn level_follows_the_meter() {
        // Loud speech is near the top; the curve lifts quiet speech (square root).
        assert!((speech_level(Some(1.0), 0) - 1.0).abs() < 1e-9);
        assert!((speech_level(Some(0.25), 0) - 0.6).abs() < 1e-6);
        assert!((speech_level(Some(0.5), 3) - (0.5f64.sqrt() * 1.2)).abs() < 1e-6);
        assert!((speech_level(Some(7.0), 0) - 1.0).abs() < 1e-9);
        // Silence: a small stir round 0.1.
        for tick in 0..200 {
            let l = speech_level(Some(0.0), tick);
            assert!((0.05..=0.15).contains(&l), "{l}");
        }
        // No meter: a flutter between 0.45 and 0.75 that moves.
        let levels: Vec<f64> = (0..200).map(|t| speech_level(None, t)).collect();
        assert!(levels.iter().all(|l| (0.45..=0.75).contains(l)));
        assert!(levels.windows(2).any(|w| (w[0] - w[1]).abs() > 0.05));
    }
}
