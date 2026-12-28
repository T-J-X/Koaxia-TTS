//! The names the installer gives things and the names earlier kits gave them (`install/common.ps1`'s
//! `$AppExeName`, `$AppImageNames`, `$KitShortcutNames`, `$StartMenuFolderName`, `$TaskName`, `$TrayTaskName`,
//! `$SettingsKey`, `$Clsid`).
//!
//! The brand is Koaxia TTS (owner, 2026-12-15): the exe, its Start menu entry and folder and the install folder
//! carry the new name. What players do not see keeps its name, so settings, WoW's voice and the server keep
//! working across an update: the registry keys, the task names, the AppUserModelID, `%LOCALAPPDATA%\KafkaTTS`,
//! the mutex and events, the SAPI voice and its CLSID. Every old name stays listed here, so an update finds and
//! removes what an earlier kit left (no second copy, no dead shortcut).

/// The app's exe as the kit carries it and the install folder holds it.
pub const APP_EXE: &str = "Koaxia TTS.exe";
/// Earlier kits' names for the exe (0.13.x shipped `True Kafka TTS.exe`), and the name cargo builds.
pub const LEGACY_APP_EXES: [&str; 2] = ["True Kafka TTS.exe", "true_kafka_tts.exe"];
/// Every image name the app runs under, lower case (processes are found by it).
pub const APP_IMAGES_LOWER: [&str; 3] = ["koaxia tts.exe", "true kafka tts.exe", "true_kafka_tts.exe"];
/// What the voice in the exe runs on (`app/shell/src/sovits.rs`), beside the exe in the kit and in an install
/// (`$KitRuntimeNames`), and the licences of both.
pub const RUNTIME_DLLS: [&str; 2] = ["onnxruntime.dll", "DirectML.dll"];
pub const RUNTIME_LICENSES: &str = "onnxruntime-licenses.txt";

/// The voice engine WoW loads, in the install folder; the kit's new one beside it until it is signed.
pub const BRIDGE: &str = "kafka_sapi.dll";
pub const BRIDGE_NEW: &str = "kafka_sapi.new.dll";

/// The install folder's name under Program Files.
pub const INSTALL_DIR_NAME: &str = "Koaxia TTS";
/// Earlier kits' folder name under Program Files.
pub const LEGACY_INSTALL_DIR_NAME: &str = "KafkaTTS";

/// The Start menu folder and its entries.
pub const START_MENU_FOLDER: &str = crate::launch::START_MENU_FOLDER;
pub const LEGACY_START_MENU_FOLDERS: [&str; 1] = ["Kafka voice"];
pub const APP_SHORTCUT: &str = "Koaxia TTS.lnk";
pub const GUIDE_SHORTCUT: &str = "Koaxia TTS guide.lnk";
/// Desktop icons for everyone on the PC (they name the Kafka voice, so they keep their names).
pub const DESKTOP_ICONS: [(&str, &str); 2] = [
    (
        "Test Kafka Voice",
        "Hear the Kafka voice, and type lines for her to say",
    ),
    (
        "Kafka Doctor",
        "Check the Kafka voice, start its server, and write KafkaDoctor.txt",
    ),
];
/// Every Start menu and desktop shortcut any kit made (kit-v1 to now), by name: removed before an install.
pub const KIT_SHORTCUTS: [&str; 8] = [
    "Koaxia TTS.lnk",
    "Koaxia TTS guide.lnk",
    "True Kafka TTS.lnk",
    "True Kafka Voice Studio.lnk",
    "Kafka voice tray.lnk",
    "Kafka voice guide.lnk",
    "Test Kafka Voice.lnk",
    "Kafka Doctor.lnk",
];

/// The scheduled tasks (names kept across the rename).
pub const SERVER_TASK: &str = "KafkaTTS Server";
pub const TRAY_TASK: &str = "KafkaTTS Tray";
/// A short-lived task that speaks the install's test line as the player (never elevated).
pub const VOICE_TEST_TASK: &str = "KafkaTTS Voice Test";

/// The settings key (HKLM for the installer's, HKCU for the player's).
pub const SETTINGS_KEY: &str = r"SOFTWARE\KafkaTTS";
/// Where a voice this kit's token took over is kept (`$BackupRoot\Tokens`).
pub const BACKUP_TOKENS: &str = r"SOFTWARE\KafkaTTS\Tokens";
/// The bridge's COM class (`bridge/src/engine.rs` `CLSID_KAFKA_VOICE`).
pub const CLSID: &str = crate::checks::CLSID;
pub const VOICE_TOKENS: &str = crate::checks::VOICE_TOKENS;
pub const VOICE_TOKENS_32: &str = r"SOFTWARE\WOW6432Node\Microsoft\Speech\Voices\Tokens";
/// The voice's default name and its token's key.
pub const DEFAULT_VOICE_NAME: &str = "Spoken Players Kafka";
/// The app's AppUserModelID (`app/shell/src/host.rs`), kept so pinned taskbar entries keep working.
pub const APP_USER_MODEL_ID: &str = "TJX.TrueKafkaTTS.VoiceStudio";
/// The app's exit event (the installer closes the app this way before replacing its files).
pub const APP_EXIT_EVENT: &str = r"Local\KafkaTTS-App-Exit";
/// One installer at a time (shared with `install.ps1`, so the two engines never run together).
pub const INSTALL_MUTEX: &str = r"Global\KafkaTTS-Install";
/// The signing certificate's subject (`$CertSubject`).
pub const CERT_SUBJECT: &str = "CN=Kafka TTS voice (signed on this PC only)";
/// The WebView2 Evergreen Runtime's client id and Microsoft's bootstrapper.
pub const WEBVIEW2_CLIENT_ID: &str = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
pub const WEBVIEW2_BOOTSTRAPPER: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";
/// The Python packages a kept venv must have, at these versions (`$VenvPins`).
pub const VENV_PINS: [(&str, &str); 7] = [
    ("torch", "2.10.0+cu128"),
    ("torchaudio", "2.10.0+cu128"),
    ("faster-qwen3-tts", "0.5.4"),
    ("transformers", "5.15.1+koaxia.1"),
    ("piper-tts", "1.9.0"),
    ("qwen-tts-hf", "0.1.1.post1+koaxia.1"),
    ("accelerate", "1.12.0+koaxia.1"),
];
/// Packages removed from the default inference runtime; never reuse an old environment containing them.
pub const VENV_RETIRED: [&str; 22] = [
    "brotli",
    "fastapi",
    "gradio",
    "gradio-client",
    "groovy",
    "hf-gradio",
    "opentelemetry-api",
    "orjson",
    "pandas",
    "pillow",
    "pydub",
    "pystray",
    "python-dateutil",
    "python-multipart",
    "pytz",
    "safehttpx",
    "semantic-version",
    "six",
    "starlette",
    "tomlkit",
    "tzdata",
    "uvicorn",
];
/// The scripts and tools the install folder holds beside the exe (install.ps1 step 2's copy list).
pub const KIT_TOOL_FILES: [&str; 12] = [
    "common.ps1",
    "uninstall.ps1",
    "test-voice.ps1",
    "simulate-wow.ps1",
    "Test Kafka Voice.cmd",
    "doctor.ps1",
    "Kafka Doctor.cmd",
    "Uninstall.cmd",
    "kafka_tray.py",
    "tray-helper.ps1",
    "helper-ui.ps1",
    "tutorial.html",
];
/// The scripts among them that are signed with the voice's certificate.
pub const SIGNED_SCRIPTS: [&str; 7] = [
    "common.ps1",
    "uninstall.ps1",
    "test-voice.ps1",
    "simulate-wow.ps1",
    "doctor.ps1",
    "tray-helper.ps1",
    "helper-ui.ps1",
];
/// What the installer keeps in an install folder: the voice models and the runtime an earlier full kit copied.
pub const KEPT_FOLDERS: [&str; 5] = ["models", "piper", "refs", "python", "venv"];
/// The base model the kit's voice clones with.
pub const BASE_MODEL: &str = "Qwen/Qwen3-TTS-12Hz-1.7B-Base";
/// The Piper voice the server speaks with while the real voice cannot.
pub const PIPER_VOICE: &str = "en_US-kafka-medium.onnx";
/// The installer's own log, beside the app's logs.
pub const INSTALL_LOG: &str = "install-live.log";
/// Where the updater downloads, checks and unpacks a kit, under `%ProgramData%`: a folder only administrators can
/// change, so what was checked is what runs.
pub const UPDATE_DIR: &str = r"KafkaTTS\update";
/// The updater's log, in that folder.
pub const UPDATE_LOG: &str = "update.log";
/// The settings value that chooses the installer (`ps` default, `rust`).
pub const ENGINE_VALUE: &str = "InstallerEngine";
