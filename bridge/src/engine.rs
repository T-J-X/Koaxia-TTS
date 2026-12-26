//! The SAPI 5 engine: ISpTTSEngine and ISpObjectWithToken.
//!
//! The voice token (written by install/install.ps1) names this engine's CLSID and carries its
//! settings as values:
//!   ServerHost (default 127.0.0.1), ServerPort (DWORD, default 41729),
//!   FirstAudioMs (DWORD, default 6000): no audio by then and the line goes to the fallback,
//!   StartCommand: run (hidden) when the server is down, at most once every 30 s,
//!   FallbackToken: the full registry id of the voice token that speaks when the server cannot.
//! At Speak, read the transport and, only where both servers are possible, the choice of server.
//!
//! WoW creates an engine and sets its token for every line, so SetObjectToken only reads those
//! values. Checking the installed files and reaching the server both wait for Speak.

use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Component, PathBuf, Prefix};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, E_FAIL, E_POINTER};
use windows::Win32::Media::Audio::{WAVE_FORMAT_PCM, WAVEFORMATEX};
use windows::Win32::Media::Speech::*;
use windows::Win32::System::Com::{CoTaskMemAlloc, CoTaskMemFree};
use windows::Win32::System::Threading::{CREATE_NO_WINDOW, CreateProcessW, PROCESS_INFORMATION, STARTUPINFOW};
use windows::core::{GUID, PCWSTR, PWSTR, Ref, Result, implement, w};

use windows::Win32::Foundation::ERROR_MORE_DATA;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_ROUTINE_FLAGS, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
    RegGetValueW,
};

use crate::client::{self, AudioSink, Outcome, SAMPLE_RATE, ServerConfig};
use crate::fallback;
use crate::log;
use crate::parts::{self, Frag, Group, Part, Plan};

/// This engine's class: the CLSID the voice token names.
pub const CLSID_KAFKA_VOICE: GUID = GUID::from_u128(0xfb2427b7_6214_4ca4_8b52_aaf531bd0ae1);
/// SAPI's format id for "a WAVEFORMATEX follows" (SPDFID_WaveFormatEx).
pub const SPDFID_WAVEFORMATEX: GUID = GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);

#[derive(Clone)]
pub struct Settings {
    pub name: String,
    pub server: ServerConfig,
    /// On Alpha only, give the Python supervisor time to replace a failed Rust one.
    hand_over: bool,
    pub start_command: Option<String>,
    pub fallback_token: Option<String>,
}

pub fn token_string(token: &ISpObjectToken, name: PCWSTR) -> Option<String> {
    unsafe {
        let value = token.GetStringValue(name).ok()?;
        let text = value.to_string().ok();
        CoTaskMemFree(Some(value.0 as *const c_void));
        text.filter(|t| !t.trim().is_empty())
    }
}

fn token_dword(token: &ISpObjectToken, name: PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    unsafe { token.GetDWORD(name, &mut value).ok()? };
    Some(value)
}

fn settings(token: &ISpObjectToken) -> Settings {
    let mut server = ServerConfig::default();
    if let Some(host) = token_string(token, w!("ServerHost")) {
        server.host = host;
    }
    if let Some(port) = token_dword(token, w!("ServerPort"))
        .and_then(|p| u16::try_from(p).ok())
        .filter(|p| *p > 0)
    {
        server.port = port;
    }
    if let Some(ms) = token_dword(token, w!("FirstAudioMs")).filter(|ms| *ms >= 500) {
        server.first_audio_timeout = Duration::from_millis(ms as u64);
    }
    Settings {
        name: token_string(token, PCWSTR::null()).unwrap_or_else(|| "Kafka".into()),
        server,
        hand_over: false,
        start_command: token_string(token, w!("StartCommand")),
        fallback_token: token_string(token, w!("FallbackToken")),
    }
}

/// A string value under `SOFTWARE\KafkaTTS` in `root`.
fn setting(root: HKEY, name: PCWSTR, kinds: REG_ROUTINE_FLAGS) -> Option<String> {
    // SAFETY: the first call asks the size; the second writes at most `size` bytes into a buffer of
    // that many. The value can grow in between: then it is asked again.
    unsafe {
        for _ in 0..3 {
            let mut size = 0u32;
            RegGetValueW(root, w!("SOFTWARE\\KafkaTTS"), name, kinds, None, None, Some(&mut size))
                .ok()
                .ok()?;
            let mut buf = vec![0u16; (size as usize).div_ceil(2).max(1)];
            let status = RegGetValueW(
                root,
                w!("SOFTWARE\\KafkaTTS"),
                name,
                kinds,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size),
            );
            if status == ERROR_MORE_DATA {
                continue;
            }
            status.ok().ok()?;
            let len = (size as usize / 2).min(buf.len());
            let text = String::from_utf16_lossy(&buf[..len]);
            return Some(text.trim_end_matches('\0').trim().to_string());
        }
        None
    }
}

/// Never probe a path supplied by the player or a network drive from inside the game.
fn install_dir() -> Option<PathBuf> {
    let dir = PathBuf::from(setting(
        HKEY_LOCAL_MACHINE,
        w!("InstallDir"),
        RRF_RT_REG_SZ | RRF_NOEXPAND,
    )?);
    let Component::Prefix(prefix) = dir.components().next()? else {
        return None;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return None;
    };
    if !dir.is_absolute() {
        return None;
    }
    let root = [u16::from(letter), b':' as u16, b'\\' as u16, 0];
    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;
    const DRIVE_RAMDISK: u32 = 6;
    // SAFETY: root is a terminated drive root and lives for the call.
    let drive = unsafe { windows::Win32::Storage::FileSystem::GetDriveTypeW(PCWSTR(root.as_ptr())) };
    matches!(drive, DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_RAMDISK).then_some(dir)
}

fn switches() -> crate::route::Route {
    let kinds = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
    let read = |name| {
        (
            setting(HKEY_CURRENT_USER, name, kinds),
            setting(HKEY_LOCAL_MACHINE, name, kinds),
        )
    };
    let (user, machine) = read(w!("Transport"));
    crate::route::choose(install_dir().as_deref(), (user.as_deref(), machine.as_deref()), || {
        read(w!("ServerEngine"))
    })
}

/// The addon's group map, shared by every engine instance (one per line) in the process.
fn group() -> &'static Mutex<Group> {
    static GROUP: OnceLock<Mutex<Group>> = OnceLock::new();
    GROUP.get_or_init(|| Mutex::new(Group::default()))
}

/// Starts the server when it is not answering: runs StartCommand hidden (the installer makes it
/// start the server's scheduled task, so the server never belongs to the game's process), at
/// most once every 30 s. Returns at once; the check runs on a thread of its own.
pub fn wake_server(settings: &Settings) {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let Some(command) = settings.start_command.clone() else {
        return;
    };
    let now = log::start().elapsed().as_millis() as u64 + 1;
    let last = LAST.load(Ordering::Relaxed);
    if last != 0 && now.saturating_sub(last) < 30_000 {
        return;
    }
    if LAST
        .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
        .is_err()
    {
        return;
    }
    let server = settings.server.clone();
    let patience = if settings.hand_over { HAND_OVER } else { Duration::ZERO };
    let _ = std::thread::Builder::new()
        .name("kafka server start".into())
        .spawn(move || start_unless_running(&server, &command, patience));
}

/// How long the Python server may take to be there after a Rust one that failed. Whichever started that one (the app,
/// or `kafka_server.py` for the voice and the task) sees it end and starts the other in its place. StartCommand would
/// end the one that is just coming up, since it ends the task's server first, and start the Rust one again.
const HAND_OVER: Duration = Duration::from_secs(3);

/// Runs `command` when no server answers, nor one within `patience`.
fn start_unless_running(server: &ServerConfig, command: &str, patience: Duration) {
    let until = Instant::now() + patience;
    loop {
        if client::reachable(server) {
            return;
        }
        if Instant::now() >= until {
            break;
        }
        std::thread::sleep(Duration::from_millis(500).min(patience));
    }
    let mut line: Vec<u16> = command.encode_utf16().chain(Some(0)).collect();
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut info = PROCESS_INFORMATION::default();
    let started = unsafe {
        CreateProcessW(
            PCWSTR::null(),
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            false,
            CREATE_NO_WINDOW,
            None,
            PCWSTR::null(),
            &startup,
            &mut info,
        )
    };
    match started {
        Ok(()) => {
            // start-server.cmd may refuse (after Quit nothing starts the server but the app)
            log::write(&format!(
                "server not running: asked for it to be started ({command}); start.log says what happened"
            ));
            unsafe {
                let _ = CloseHandle(info.hThread);
                let _ = CloseHandle(info.hProcess);
            }
        }
        Err(e) => log::write(&format!("server not running, and could not start it ({command}): {e}")),
    }
}

/// SAPI's site as the client's audio sink, with the line's volume applied.
struct SiteSink<'a> {
    site: &'a ISpTTSEngineSite,
    gain: f32,
    scratch: Vec<i16>,
}

pub fn aborted(site: &ISpTTSEngineSite) -> bool {
    unsafe { site.GetActions() & SPVES_ABORT.0 as u32 != 0 }
}

/// Writes 16-bit samples to SAPI, all of them. False when SAPI takes no more.
pub fn write_samples(site: &ISpTTSEngineSite, samples: &[i16]) -> bool {
    let mut bytes: &[u8] = unsafe { std::slice::from_raw_parts(samples.as_ptr() as *const u8, samples.len() * 2) };
    while !bytes.is_empty() {
        match unsafe { site.Write(bytes.as_ptr() as *const c_void, bytes.len() as u32) } {
            Ok(0) | Err(_) => return false,
            Ok(written) => bytes = &bytes[(written as usize).min(bytes.len())..],
        }
    }
    true
}

impl AudioSink for SiteSink<'_> {
    fn aborted(&mut self) -> bool {
        aborted(self.site)
    }

    fn write(&mut self, samples: &[i16]) -> bool {
        if (self.gain - 1.0).abs() < 1e-3 {
            return write_samples(self.site, samples);
        }
        self.scratch.clear();
        self.scratch.extend(
            samples
                .iter()
                .map(|&s| (s as f32 * self.gain).round().clamp(-32768.0, 32767.0) as i16),
        );
        let scratch = std::mem::take(&mut self.scratch);
        let ok = write_samples(self.site, &scratch);
        self.scratch = scratch;
        ok
    }
}

#[implement(ISpTTSEngine, ISpObjectWithToken)]
pub struct Engine {
    token: Mutex<Option<ISpObjectToken>>,
    settings: Mutex<Option<Settings>>,
}

impl Engine {
    pub fn new() -> Self {
        Engine {
            token: Mutex::new(None),
            settings: Mutex::new(None),
        }
    }
}

impl ISpObjectWithToken_Impl for Engine_Impl {
    fn SetObjectToken(&self, ptoken: Ref<ISpObjectToken>) -> Result<()> {
        let token = ptoken.ok()?.clone();
        let read = catch_unwind(AssertUnwindSafe(|| settings(&token)));
        let Ok(read) = read else {
            log::write("panic while reading the voice token");
            return Err(E_FAIL.into());
        };
        *self.settings.lock().map_err(|_| E_FAIL)? = Some(read);
        *self.token.lock().map_err(|_| E_FAIL)? = Some(token);
        Ok(())
    }

    fn GetObjectToken(&self) -> Result<ISpObjectToken> {
        self.token
            .lock()
            .map_err(|_| E_FAIL)?
            .clone()
            .ok_or_else(|| E_POINTER.into())
    }
}

/// SAPI's fragments as the engine's own (it has already parsed any XML into their state).
unsafe fn fragments(mut fragment: *const SPVTEXTFRAG) -> Vec<Frag> {
    let mut out = Vec::new();
    while let Some(frag) = unsafe { fragment.as_ref() } {
        let state = &frag.State;
        let text = || {
            if frag.pTextStart.is_null() || frag.ulTextLen == 0 {
                return String::new();
            }
            let units = unsafe { std::slice::from_raw_parts(frag.pTextStart.0, frag.ulTextLen as usize) };
            String::from_utf16_lossy(units)
        };
        let action = state.eAction;
        out.push(
            if action == SPVA_Speak || action == SPVA_SpellOut || action == SPVA_Pronounce {
                Frag::Speak {
                    text: text(),
                    rate: state.RateAdj,
                    volume: state.Volume.min(100),
                    pitch: state.PitchAdj.MiddleAdj,
                }
            } else if action == SPVA_Silence {
                Frag::Silence(state.SilenceMSecs)
            } else if action == SPVA_Bookmark {
                Frag::Bookmark(text())
            } else {
                Frag::Other
            },
        );
        fragment = frag.pNext;
    }
    out
}

fn preview(text: &str) -> String {
    let short: String = text.chars().take(60).collect();
    if short.len() < text.len() {
        format!("{short:?}...")
    } else {
        format!("{short:?}")
    }
}

impl Engine_Impl {
    fn speak(&self, frags: Vec<Frag>, site: &ISpTTSEngineSite) -> Result<()> {
        let mut settings = self.settings.lock().map_err(|_| E_FAIL)?.clone().ok_or(E_FAIL)?;
        let route = switches();
        settings.server.transport = route.transport;
        settings.hand_over = route.hand_over;
        let base_rate = unsafe { site.GetRate() }.unwrap_or(0);
        let base_volume = unsafe { site.GetVolume() }.unwrap_or(100).min(100) as u32;
        match parts::plan(parts::parts(&frags), base_volume, group(), &settings.name) {
            Plan::Silent => Ok(()),
            Plan::WarmUp => {
                wake_server(&settings);
                Ok(())
            }
            Plan::Delegate {
                voice,
                speaker,
                pitch,
                volume,
                parts,
            } => {
                let options = fallback::Options {
                    prefix: Some(format!("{{sp:{speaker}}} ")),
                    pitch,
                    volume,
                };
                match fallback::find_voice(&voice) {
                    Some(token_id) => {
                        let attempt = fallback::speak(&token_id, &parts, &options, site);
                        match attempt.error {
                            None => return Ok(()),
                            // Some of it was heard: saying it again as Kafka would repeat it.
                            Some(e) if attempt.written > 0 => {
                                log::write(&format!("{voice:?} broke off a hidden line: {e}"));
                                return Ok(());
                            }
                            Some(e) => {
                                log::write(&format!("could not hand a line to {voice:?}: {e}; saying it as Kafka"))
                            }
                        }
                    }
                    None => log::write(&format!(
                        "no voice named {voice:?} for a hidden line; saying it as Kafka"
                    )),
                }
                self.say(&settings, &parts, volume, base_rate, base_volume, site);
                Ok(())
            }
            Plan::Speak { parts, volume } => {
                self.say(&settings, &parts, volume, base_rate, base_volume, site);
                Ok(())
            }
        }
    }

    /// Says the parts through the server; from the first run it cannot reach on, through the
    /// fallback voice.
    fn say(
        &self,
        settings: &Settings,
        parts: &[Part],
        volume: u32,
        base_rate: i32,
        base_volume: u32,
        site: &ISpTTSEngineSite,
    ) {
        for (index, part) in parts.iter().enumerate() {
            if aborted(site) {
                return;
            }
            match part {
                Part::Mark(_) => {}
                Part::Silence(ms) => {
                    let count = (SAMPLE_RATE as u64 * (*ms).min(10_000) as u64 / 1000) as usize;
                    if !write_samples(site, &vec![0i16; count]) {
                        return;
                    }
                }
                Part::Say(run) => {
                    if run.text.trim().is_empty() {
                        continue;
                    }
                    let gain = base_volume as f32 / 100.0 * run.volume.min(100) as f32 / 100.0 * volume.min(100) as f32
                        / 100.0;
                    let mut sink = SiteSink {
                        site,
                        gain,
                        scratch: Vec::new(),
                    };
                    let started = Instant::now();
                    match client::speak(&settings.server, &run.text, base_rate + run.rate, &mut sink) {
                        Outcome::Completed { samples, first_audio } => log::write(&format!(
                            "said {} in {:.0?} (first audio after {:.0?}, {:.1} s of speech)",
                            preview(&run.text),
                            started.elapsed(),
                            first_audio,
                            samples as f32 / SAMPLE_RATE as f32
                        )),
                        Outcome::Aborted => return,
                        Outcome::Failed(why) => {
                            log::write(&format!("{} broke off: {why}", preview(&run.text)));
                            return;
                        }
                        Outcome::Unavailable(why) => {
                            wake_server(settings);
                            let rest: Vec<Part> = parts[index..].to_vec();
                            let Some(token_id) = settings.fallback_token.as_deref() else {
                                log::write(&format!(
                                    "server unavailable ({why}); no fallback voice set: {} not said",
                                    preview(&run.text)
                                ));
                                return;
                            };
                            let options = fallback::Options {
                                prefix: None,
                                pitch: 0,
                                volume,
                            };
                            let attempt = fallback::speak(token_id, &rest, &options, site);
                            match attempt.error {
                                None => log::write(&format!(
                                    "server unavailable ({why}): said {} with the fallback voice",
                                    preview(&run.text)
                                )),
                                Some(e) => log::write(&format!(
                                    "server unavailable ({why}), and the fallback voice failed after {} bytes: {e}",
                                    attempt.written
                                )),
                            }
                            return;
                        }
                    }
                }
            }
        }
    }
}

impl ISpTTSEngine_Impl for Engine_Impl {
    fn Speak(
        &self,
        _flags: u32,
        _format: *const GUID,
        _wave: *const WAVEFORMATEX,
        fragments_list: *const SPVTEXTFRAG,
        site: Ref<ISpTTSEngineSite>,
    ) -> Result<()> {
        let site = site.ok()?.clone();
        match catch_unwind(AssertUnwindSafe(|| {
            let frags = unsafe { fragments(fragments_list) };
            self.speak(frags, &site)
        })) {
            Ok(result) => result,
            Err(_) => {
                log::write("panic while speaking");
                Err(E_FAIL.into())
            }
        }
    }

    fn GetOutputFormat(
        &self,
        _target_format: *const GUID,
        _target_wave: *const WAVEFORMATEX,
        output_format: *mut GUID,
        output_wave: *mut *mut WAVEFORMATEX,
    ) -> Result<()> {
        if output_format.is_null() || output_wave.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe {
            let wave = CoTaskMemAlloc(size_of::<WAVEFORMATEX>()) as *mut WAVEFORMATEX;
            if wave.is_null() {
                return Err(E_FAIL.into());
            }
            wave.write(pcm_format(SAMPLE_RATE));
            *output_format = SPDFID_WAVEFORMATEX;
            *output_wave = wave;
        }
        Ok(())
    }
}

/// 16-bit mono PCM at `rate`.
pub fn pcm_format(rate: u32) -> WAVEFORMATEX {
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 1,
        nSamplesPerSec: rate,
        nAvgBytesPerSec: rate * 2,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// A server on the port of `listener`, and a command that leaves a file when it is run.
    fn on(listener: &TcpListener, tag: &str) -> (ServerConfig, String, std::path::PathBuf) {
        let mark = std::env::temp_dir().join(format!("kafka-start-{tag}-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&mark);
        let cfg = ServerConfig {
            port: listener.local_addr().unwrap().port(),
            ..ServerConfig::default()
        };
        (cfg, format!("cmd.exe /d /c echo started> \"{}\"", mark.display()), mark)
    }

    fn comes(mark: &std::path::Path, within: Duration) -> bool {
        let until = Instant::now() + within;
        while Instant::now() < until {
            if mark.exists() {
                let _ = std::fs::remove_file(mark);
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    #[test]
    fn a_server_that_is_just_taking_over_is_not_started_again() {
        // The Rust server has died, and its port is closed. The Python one takes the port 1.5 s later.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let (cfg, command, mark) = on(&listener, "over");
        let port = cfg.port;
        drop(listener);
        let python = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1500));
            TcpListener::bind(("127.0.0.1", port)).unwrap()
        });
        start_unless_running(&cfg, &command, Duration::from_secs(20));
        let _listens = python.join().unwrap();
        assert!(
            !comes(&mark, Duration::from_secs(1)),
            "it would have ended the Python server"
        );
    }

    #[test]
    fn a_server_that_is_down_is_started() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let (cfg, command, mark) = on(&listener, "down");
        start_unless_running(&cfg, &command, Duration::ZERO);
        assert!(!comes(&mark, Duration::from_millis(500)), "one runs");
        drop(listener);
        // With the Python server at once; with the Rust one after the time another may need to follow it
        for patience in [Duration::ZERO, Duration::from_secs(1)] {
            let started = Instant::now();
            start_unless_running(&cfg, &command, patience);
            assert!(started.elapsed() >= patience);
            assert!(comes(&mark, Duration::from_secs(20)), "nobody else starts it");
        }
    }
}
