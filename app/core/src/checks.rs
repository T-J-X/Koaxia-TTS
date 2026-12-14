//! The six Windows voice checks of the Health tab: what each decides from the facts this PC gives
//! (`Get-VoiceChecks` in `install/common.ps1`, with the row words of `Update-PcHealthChecks` in
//! `install/helper-ui.ps1`). The facts are read in `win::checks`; everything here is plain logic.

use serde::Serialize;

/// The bridge's COM class (`$Clsid` in `install/common.ps1`, `CLSID_KAFKA_VOICE` in `bridge/src/engine.rs`).
pub const CLSID: &str = "{fb2427b7-6214-4ca4-8b52-aaf531bd0ae1}";
/// Where SAPI keeps the voices WoW lists (under `HKLM`).
pub const VOICE_TOKENS: &str = r"SOFTWARE\Microsoft\Speech\Voices\Tokens";
/// The attributes a voice token needs for WoW to list it.
pub const VOICE_ATTRIBUTES: [&str; 5] = ["Name", "Gender", "Age", "Language", "Vendor"];
/// While this key is in `HKCU`, WoW lists only its own two voices (Blizzard support article 354390).
pub const WINE_KEY: &str = r"Software\Wine";
/// More voices than this and WoW stalls at every login and `/reload`.
pub const TOO_MANY_VOICES: usize = 60;
/// How many checks there are.
pub const COUNT: usize = 6;

const AGAIN: &str =
    "run 'Install Kafka' from the kit again: it signs and registers the voice again";

/// What a check found: `ok`, or a `problem` to fix.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Ok,
    Problem,
}

/// One row of the Health tab: its words, whether it passed, what was found, and how to fix it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Check {
    pub label: String,
    pub level: Level,
    pub detail: String,
    /// Empty when it passed.
    pub fix: String,
}

impl Check {
    fn ok(label: impl Into<String>, detail: impl Into<String>) -> Self {
        Check {
            label: label.into(),
            level: Level::Ok,
            detail: detail.into(),
            fix: String::new(),
        }
    }

    fn problem(label: impl Into<String>, detail: impl Into<String>, fix: &str) -> Self {
        Check {
            label: label.into(),
            level: Level::Problem,
            detail: detail.into(),
            fix: fix.into(),
        }
    }

    pub fn passed(&self) -> bool {
        self.level == Level::Ok
    }
}

/// The voice's token (`HKLM\...\Voices\Tokens\<TokenKey>`), when it is there.
#[derive(Clone, Debug, Default)]
pub struct TokenFacts {
    /// Its `CLSID` value: the engine that speaks it.
    pub clsid: Option<String>,
    /// Its default value: the voice's name.
    pub name: Option<String>,
    /// The [`VOICE_ATTRIBUTES`] its `Attributes` key lacks.
    pub missing_attributes: Vec<&'static str>,
}

/// The engine's file, from its 64-bit COM class (`HKLM\SOFTWARE\Classes\CLSID\<CLSID>\InprocServer32`).
#[derive(Clone, Debug)]
pub enum EngineFacts {
    NotRegistered,
    Missing(String),
    Present(String),
}

/// What `WinVerifyTrust` said about the engine's signature: `S_OK` or its error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trust(pub i32);

impl Trust {
    pub fn valid(self) -> bool {
        self.0 == 0
    }

    /// The word PowerShell's `Get-AuthenticodeSignature` gives for it, and a sentence.
    pub fn status(self) -> (&'static str, String) {
        let message = |m: &str| m.to_string();
        // The HRESULTs as unsigned: TRUST_E_*, CERT_E_*, CRYPT_E_*.
        match self.0 as u32 {
            0 => ("Valid", message("Signature verified.")),
            0x800B_0100 => ("NotSigned", message("The file is not digitally signed.")),
            0x800B_0001 => (
                "NotSupportedFileFormat",
                message("The file's form is not one that can be signed."),
            ),
            0x8009_6010 | 0x8009_200D => (
                "HashMismatch",
                message("The file was changed after it was signed."),
            ),
            0x800B_0109 => (
                "UnknownError",
                message("The certificate chain ends in a root certificate this PC does not trust."),
            ),
            0x800B_0101 => (
                "UnknownError",
                message("The signing certificate has expired."),
            ),
            0x800B_0111 => (
                "NotTrusted",
                message("The signature is not trusted on this PC."),
            ),
            0x800B_0004 => (
                "UnknownError",
                message("The subject is not trusted for this action."),
            ),
            0x8009_2026 => (
                "UnknownError",
                message("This PC's security settings stopped the check."),
            ),
            other => (
                "UnknownError",
                format!("WinVerifyTrust answered 0x{other:08X}."),
            ),
        }
    }
}

/// The certificate that signed the engine, and whether this PC trusts it as `Install Kafka` sets it up.
#[derive(Clone, Debug)]
pub struct Signer {
    pub subject: String,
    /// SHA-1, upper-case hex (as Windows shows a thumbprint).
    pub thumbprint: String,
    pub in_root: bool,
    pub in_trusted_publisher: bool,
}

/// The engine's signature: the trust check's answer and its signer, when it carries one.
#[derive(Clone, Debug)]
pub struct SignatureFacts {
    pub trust: Trust,
    pub signer: Option<Signer>,
}

/// A voice Windows lists to a 64-bit program: its token's id (a registry path) and its name.
#[derive(Clone, Debug)]
pub struct Voice {
    pub id: String,
    pub name: String,
}

/// Everything the checks look at.
#[derive(Clone, Debug)]
pub struct Facts {
    /// `HKLM\SOFTWARE\KafkaTTS\TokenKey`.
    pub token_key: String,
    /// The voice's name as the app knows it (for the row's words).
    pub voice_name: String,
    pub token: Option<TokenFacts>,
    pub engine: EngineFacts,
    /// `None` when there was no engine file to check.
    pub signature: Option<SignatureFacts>,
    /// Windows' voice list, or why the speech API did not answer.
    pub voices: Result<Vec<Voice>, String>,
    /// Whether `HKCU\Software\Wine` is there.
    pub wine_key: bool,
}

/// The six checks, in the Health tab's order.
pub fn evaluate(facts: &Facts) -> Vec<Check> {
    let not_checked = "not checked: the voice engine file is missing";
    let mut checks = vec![token_check(facts), engine_check(&facts.engine)];
    match &facts.signature {
        Some(sig) => checks.extend(signature_checks(sig)),
        None => {
            checks.push(Check::problem(SIGNED, not_checked, AGAIN));
            checks.push(Check::problem(TRUSTED, not_checked, AGAIN));
        }
    }
    checks.push(voice_list_check(facts));
    checks.push(if facts.wine_key {
        Check::problem(
            WINE,
            format!(
                "the registry key HKEY_CURRENT_USER\\{WINE_KEY} exists (some game tools add it): WoW then shows only \
                 'enUS Male/Female'"
            ),
            "delete that key (Kafka Doctor offers to), then restart WoW",
        )
    } else {
        Check::ok(WINE, "no Wine key")
    });
    checks
}

const REGISTERED: &str = "64-bit SAPI registered (WoW)";
const ENGINE: &str = "Rust COM engine (kafka_sapi.dll)";
const SIGNED: &str = "Authenticode signature valid";
const TRUSTED: &str = "Per-PC signing cert trusted";
const WINE: &str = "WoW allowed to list voices";

/// The row that names the voice, before or without its check.
pub fn voice_list_label(voice_name: &str) -> String {
    format!("Windows lists '{voice_name}'")
}

fn token_check(facts: &Facts) -> Check {
    let key = &facts.token_key;
    let Some(token) = &facts.token else {
        return Check::problem(
            REGISTERED,
            format!(
                "there is no voice {key} in HKLM\\{VOICE_TOKENS}\\{key} (uninstalling or updating the Spoken Players \
                 voicepack removes it)"
            ),
            AGAIN,
        );
    };
    let name = token.name.as_deref().unwrap_or_default();
    let owner = token.clsid.as_deref().unwrap_or_default();
    if !owner.trim().eq_ignore_ascii_case(CLSID) {
        Check::problem(
            REGISTERED,
            format!(
                "'{name}' belongs to another voice engine ({owner}): the Spoken Players voicepack's setup puts its own \
                 Kafka back"
            ),
            AGAIN,
        )
    } else if !token.missing_attributes.is_empty() {
        Check::problem(
            REGISTERED,
            format!(
                "'{name}' lacks the attributes {}",
                token.missing_attributes.join(", ")
            ),
            AGAIN,
        )
    } else {
        Check::ok(REGISTERED, format!("'{name}' ({key})"))
    }
}

fn engine_check(engine: &EngineFacts) -> Check {
    match engine {
        EngineFacts::NotRegistered => Check::problem(
            ENGINE,
            format!("the voice engine's class {CLSID} is not registered"),
            AGAIN,
        ),
        EngineFacts::Missing(dll) => Check::problem(
            ENGINE,
            format!(
                "{dll} is missing (deleted, or taken by antivirus: see Windows Security > Protection history)"
            ),
            AGAIN,
        ),
        EngineFacts::Present(dll) => Check::ok(ENGINE, dll.clone()),
    }
}

fn signature_checks(sig: &SignatureFacts) -> [Check; 2] {
    let signed = if sig.trust.valid() {
        match &sig.signer {
            Some(signer) => Check::ok(SIGNED, format!("Valid, {}", signer.subject)),
            None => Check::ok(SIGNED, "Valid"),
        }
    } else {
        let (status, message) = sig.trust.status();
        Check::problem(
            SIGNED,
            format!("{status}: {message} WoW keeps the voice silent"),
            AGAIN,
        )
    };
    let trusted = match &sig.signer {
        None => Check::problem(TRUSTED, "the voice engine carries no certificate", AGAIN),
        Some(signer) => {
            let absent: Vec<&str> = [
                ("Root", signer.in_root),
                ("TrustedPublisher", signer.in_trusted_publisher),
            ]
            .iter()
            .filter(|(_, there)| !there)
            .map(|(store, _)| *store)
            .collect();
            if absent.is_empty() {
                Check::ok(
                    TRUSTED,
                    format!(
                        "certificate {} in Trusted Root and Trusted Publishers",
                        signer.thumbprint
                    ),
                )
            } else {
                Check::problem(
                    TRUSTED,
                    // The reason first (Get-VoiceChecks puts the thumbprint first): the row shows two lines.
                    format!(
                        "not in LocalMachine\\{}: certificate {}",
                        absent.join(" or LocalMachine\\"),
                        signer.thumbprint
                    ),
                    AGAIN,
                )
            }
        }
    };
    [signed, trusted]
}

fn voice_list_check(facts: &Facts) -> Check {
    let label = voice_list_label(&facts.voice_name);
    let voices = match &facts.voices {
        Ok(voices) => voices,
        Err(why) => {
            return Check::problem(
                label,
                format!("Windows' speech API did not answer: {why}"),
                "restart the PC, then run Kafka Doctor",
            );
        }
    };
    let suffix = format!("\\tokens\\{}", facts.token_key.to_ascii_lowercase());
    let ours: Vec<&Voice> = voices
        .iter()
        .filter(|v| v.id.to_ascii_lowercase().ends_with(&suffix))
        .collect();
    let count = voices.len();
    // Get-VoiceChecks warns of too many voices whether or not Kafka is among them.
    let crowded = if count > TOO_MANY_VOICES {
        format!(
            "; {count} voices: WoW stalls for a while at every login and /reload with this many (uninstall \
             voicepack voices you do not use)"
        )
    } else {
        String::new()
    };
    if let [voice] = ours.as_slice() {
        Check::ok(
            label,
            format!("as '{}', one of {count} voices{crowded}", voice.name),
        )
    } else {
        Check::problem(
            label,
            format!("it is not among the {count} voices Windows lists{crowded}"),
            AGAIN,
        )
    }
}

/// The line above the rows: how many passed, in a tone (`ok` all, `warn` otherwise).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub text: String,
    pub tone: &'static str,
    pub passed: usize,
}

pub fn summary(checks: &[Check]) -> Summary {
    let passed = checks.iter().filter(|c| c.passed()).count();
    if passed == checks.len() {
        Summary {
            text: format!("All {passed} checks passed"),
            tone: "ok",
            passed,
        }
    } else {
        Summary {
            text: format!(
                "{passed} of {} checks passed. Run Kafka Doctor.",
                checks.len()
            ),
            tone: "warn",
            passed,
        }
    }
}

/// The path a chat line takes from WoW to the server, with the server's port.
pub fn pipeline_line(port: u16) -> String {
    format!(
        "Spoken Players \u{2192} 64-bit SAPI 5 \u{2192} signed kafka_sapi.dll \u{2192} 127.0.0.1:{port} (Qwen / Piper)"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "SpokenPlayers_kafka";
    const NAME: &str = "Spoken Players Kafka";
    const DLL: &str = r"C:\Program Files\KafkaTTS\kafka_sapi.dll";
    const THUMB: &str = "0123456789ABCDEF0123456789ABCDEF01234567";

    fn voice(key: &str, name: &str) -> Voice {
        Voice {
            id: format!(r"HKEY_LOCAL_MACHINE\{VOICE_TOKENS}\{key}"),
            name: name.into(),
        }
    }

    /// A PC where everything is as `Install Kafka` leaves it.
    fn healthy() -> Facts {
        Facts {
            token_key: KEY.into(),
            voice_name: NAME.into(),
            token: Some(TokenFacts {
                clsid: Some(CLSID.to_ascii_uppercase()),
                name: Some(NAME.into()),
                missing_attributes: vec![],
            }),
            engine: EngineFacts::Present(DLL.into()),
            signature: Some(SignatureFacts {
                trust: Trust(0),
                signer: Some(Signer {
                    subject: "CN=Kafka TTS Local Signing".into(),
                    thumbprint: THUMB.into(),
                    in_root: true,
                    in_trusted_publisher: true,
                }),
            }),
            voices: Ok(vec![
                voice("TTS_MS_EN-US_ZIRA_11.0", "Microsoft Zira Desktop"),
                voice(KEY, NAME),
            ]),
            wine_key: false,
        }
    }

    fn levels(checks: &[Check]) -> Vec<Level> {
        checks.iter().map(|c| c.level).collect()
    }

    #[test]
    fn a_healthy_pc_passes_all_six() {
        let checks = evaluate(&healthy());
        assert_eq!(checks.len(), COUNT);
        let labels: Vec<_> = checks.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "64-bit SAPI registered (WoW)",
                "Rust COM engine (kafka_sapi.dll)",
                "Authenticode signature valid",
                "Per-PC signing cert trusted",
                "Windows lists 'Spoken Players Kafka'",
                "WoW allowed to list voices",
            ]
        );
        assert!(
            checks.iter().all(|c| c.passed() && c.fix.is_empty()),
            "{checks:#?}"
        );
        assert_eq!(
            checks[0].detail,
            "'Spoken Players Kafka' (SpokenPlayers_kafka)"
        );
        assert_eq!(checks[1].detail, DLL);
        assert_eq!(checks[2].detail, "Valid, CN=Kafka TTS Local Signing");
        assert_eq!(
            checks[3].detail,
            format!("certificate {THUMB} in Trusted Root and Trusted Publishers")
        );
        assert_eq!(
            checks[4].detail,
            "as 'Spoken Players Kafka', one of 2 voices"
        );
        assert_eq!(checks[5].detail, "no Wine key");
        assert_eq!(
            summary(&checks),
            Summary {
                text: "All 6 checks passed".into(),
                tone: "ok",
                passed: 6
            }
        );
    }

    #[test]
    fn no_token() {
        let mut facts = healthy();
        facts.token = None;
        let check = &evaluate(&facts)[0];
        assert_eq!(check.level, Level::Problem);
        assert_eq!(
            check.detail,
            r"there is no voice SpokenPlayers_kafka in HKLM\SOFTWARE\Microsoft\Speech\Voices\Tokens\SpokenPlayers_kafka (uninstalling or updating the Spoken Players voicepack removes it)"
        );
        assert_eq!(check.fix, AGAIN);
    }

    #[test]
    fn a_token_of_another_engine() {
        let mut facts = healthy();
        facts.token.as_mut().unwrap().clsid = Some("{179F3D56-1B0B-42B2-A962-59B7EF59FE1B}".into());
        let check = &evaluate(&facts)[0];
        assert_eq!(check.level, Level::Problem);
        assert!(
            check
                .detail
                .starts_with("'Spoken Players Kafka' belongs to another voice engine ({179F3D56")
        );
        facts.token.as_mut().unwrap().clsid = None;
        assert!(
            evaluate(&facts)[0]
                .detail
                .contains("another voice engine ()")
        );
    }

    #[test]
    fn a_token_without_its_attributes() {
        let mut facts = healthy();
        facts.token.as_mut().unwrap().missing_attributes = vec!["Gender", "Vendor"];
        let check = &evaluate(&facts)[0];
        assert_eq!(check.level, Level::Problem);
        assert_eq!(
            check.detail,
            "'Spoken Players Kafka' lacks the attributes Gender, Vendor"
        );
    }

    #[test]
    fn the_engine_file() {
        let mut facts = healthy();
        facts.engine = EngineFacts::NotRegistered;
        facts.signature = None;
        let checks = evaluate(&facts);
        assert_eq!(
            checks[1].detail,
            format!("the voice engine's class {CLSID} is not registered")
        );
        // With no file, its signature and certificate are not checked: both fail and say so.
        assert_eq!(&levels(&checks)[1..4], [Level::Problem; 3]);
        assert_eq!(
            checks[2].detail,
            "not checked: the voice engine file is missing"
        );
        assert_eq!(
            checks[3].detail,
            "not checked: the voice engine file is missing"
        );
        assert_eq!(
            summary(&checks).text,
            "3 of 6 checks passed. Run Kafka Doctor."
        );
        assert_eq!(summary(&checks).tone, "warn");

        facts.engine = EngineFacts::Missing(DLL.into());
        let check = &evaluate(&facts)[1];
        assert_eq!(
            check.detail,
            format!(
                "{DLL} is missing (deleted, or taken by antivirus: see Windows Security > Protection history)"
            )
        );
    }

    #[test]
    fn a_signature_windows_does_not_accept() {
        let mut facts = healthy();
        let sig = facts.signature.as_mut().unwrap();
        sig.trust = Trust(0x800B_0109_u32 as i32);
        sig.signer.as_mut().unwrap().in_root = false;
        let checks = evaluate(&facts);
        assert_eq!(
            checks[2].detail,
            "UnknownError: The certificate chain ends in a root certificate this PC does not trust. WoW keeps the voice silent"
        );
        assert_eq!(
            checks[3].detail,
            format!(r"not in LocalMachine\Root: certificate {THUMB}")
        );
        assert_eq!(summary(&checks).passed, 4);

        let sig = facts.signature.as_mut().unwrap();
        sig.signer.as_mut().unwrap().in_trusted_publisher = false;
        assert_eq!(
            evaluate(&facts)[3].detail,
            format!(
                r"not in LocalMachine\Root or LocalMachine\TrustedPublisher: certificate {THUMB}"
            )
        );
    }

    #[test]
    fn an_unsigned_engine() {
        let mut facts = healthy();
        facts.signature = Some(SignatureFacts {
            trust: Trust(0x800B_0100_u32 as i32),
            signer: None,
        });
        let checks = evaluate(&facts);
        assert_eq!(
            checks[2].detail,
            "NotSigned: The file is not digitally signed. WoW keeps the voice silent"
        );
        assert_eq!(checks[3].detail, "the voice engine carries no certificate");
        assert_eq!(&levels(&checks)[2..4], [Level::Problem; 2]);
    }

    #[test]
    fn a_valid_signature_whose_signer_was_not_read() {
        let mut facts = healthy();
        facts.signature.as_mut().unwrap().signer = None;
        let checks = evaluate(&facts);
        assert_eq!(
            (checks[2].level, checks[2].detail.as_str()),
            (Level::Ok, "Valid")
        );
        assert_eq!(checks[3].level, Level::Problem);
    }

    #[test]
    fn trust_words() {
        assert_eq!(Trust(0).status().0, "Valid");
        assert!(Trust(0).valid());
        assert_eq!(Trust(0x8009_6010_u32 as i32).status().0, "HashMismatch");
        assert_eq!(Trust(0x800B_0111_u32 as i32).status().0, "NotTrusted");
        assert_eq!(Trust(0x8009_200D_u32 as i32).status().0, "HashMismatch");
        assert_eq!(
            Trust(0x800B_0001_u32 as i32).status().0,
            "NotSupportedFileFormat"
        );
        assert_eq!(Trust(0x800B_0004_u32 as i32).status().0, "UnknownError");
        assert_eq!(
            Trust(0x8007_0005_u32 as i32).status(),
            ("UnknownError", "WinVerifyTrust answered 0x80070005.".into())
        );
        assert!(!Trust(1).valid());
    }

    #[test]
    fn the_voice_list() {
        let mut facts = healthy();
        // The token's id is matched by its key, in any case; the name is what Windows shows.
        facts.voices = Ok(vec![voice("spokenplayers_KAFKA", "Kafka (renamed)")]);
        assert_eq!(
            evaluate(&facts)[4].detail,
            "as 'Kafka (renamed)', one of 1 voices"
        );

        facts.voices = Ok(vec![
            voice("SpokenPlayers_kafka_old", NAME),
            voice("Other", "Other"),
        ]);
        let check = &evaluate(&facts)[4];
        assert_eq!(check.level, Level::Problem);
        assert_eq!(check.detail, "it is not among the 2 voices Windows lists");

        // Twice is as bad as not at all (the PowerShell asks for exactly one).
        facts.voices = Ok(vec![voice(KEY, NAME), voice(KEY, NAME)]);
        assert_eq!(evaluate(&facts)[4].level, Level::Problem);

        facts.voices = Err("Class not registered (0x80040154)".into());
        let check = &evaluate(&facts)[4];
        assert_eq!(
            check.detail,
            "Windows' speech API did not answer: Class not registered (0x80040154)"
        );
        assert_eq!(check.fix, "restart the PC, then run Kafka Doctor");
    }

    #[test]
    fn too_many_voices_is_said_but_still_passes() {
        let mut facts = healthy();
        let mut voices: Vec<Voice> = (0..TOO_MANY_VOICES)
            .map(|i| voice(&format!("Pack_{i}"), "Pack"))
            .collect();
        voices.push(voice(KEY, NAME));
        facts.voices = Ok(voices);
        let check = &evaluate(&facts)[4];
        assert!(check.passed());
        assert!(
            check.detail.contains("61 voices: WoW stalls"),
            "{}",
            check.detail
        );
        facts.voices.as_mut().unwrap().pop();
        facts.voices.as_mut().unwrap().pop();
        facts.voices.as_mut().unwrap().push(voice(KEY, NAME));
        assert!(!evaluate(&facts)[4].detail.contains("stalls"));
        // Said too when Kafka is not among them.
        let mut voices: Vec<Voice> = (0..=TOO_MANY_VOICES)
            .map(|i| voice(&format!("Pack_{i}"), "Pack"))
            .collect();
        voices.push(voice("Other", "Other"));
        facts.voices = Ok(voices);
        let check = &evaluate(&facts)[4];
        assert!(!check.passed());
        assert!(
            check
                .detail
                .starts_with("it is not among the 62 voices Windows lists; 62 voices: WoW stalls"),
            "{}",
            check.detail
        );
    }

    #[test]
    fn the_wine_key() {
        let mut facts = healthy();
        facts.wine_key = true;
        let check = &evaluate(&facts)[5];
        assert_eq!(check.level, Level::Problem);
        assert_eq!(
            check.detail,
            r"the registry key HKEY_CURRENT_USER\Software\Wine exists (some game tools add it): WoW then shows only 'enUS Male/Female'"
        );
        assert_eq!(
            check.fix,
            "delete that key (Kafka Doctor offers to), then restart WoW"
        );
        assert_eq!(
            summary(&evaluate(&facts)).text,
            "5 of 6 checks passed. Run Kafka Doctor."
        );
    }

    #[test]
    fn nothing_installed() {
        let facts = Facts {
            token_key: KEY.into(),
            voice_name: NAME.into(),
            token: None,
            engine: EngineFacts::NotRegistered,
            signature: None,
            voices: Ok(vec![]),
            wine_key: true,
        };
        let checks = evaluate(&facts);
        assert_eq!(levels(&checks), [Level::Problem; 6]);
        assert_eq!(
            summary(&checks).text,
            "0 of 6 checks passed. Run Kafka Doctor."
        );
    }

    #[test]
    fn the_pipeline_names_the_port() {
        assert_eq!(
            pipeline_line(41729),
            "Spoken Players \u{2192} 64-bit SAPI 5 \u{2192} signed kafka_sapi.dll \u{2192} 127.0.0.1:41729 (Qwen / Piper)"
        );
        assert!(pipeline_line(5000).contains("127.0.0.1:5000 "));
    }

    #[test]
    fn levels_are_words_for_the_page() {
        assert_eq!(serde_json::to_value(Level::Ok).unwrap(), "ok");
        assert_eq!(serde_json::to_value(Level::Problem).unwrap(), "problem");
    }
}
