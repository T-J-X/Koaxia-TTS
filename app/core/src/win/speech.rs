//! The speak mode's SAPI call, and Windows' peak meter on the speak process's sound (`Get-SpeechPeak` in
//! `install/helper-ui.ps1`). Only the speak mode's own process calls [`speak`]: SAPI loads the voice's
//! engine (the bridge DLL) into the process that speaks, and that is never the app.

use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, MMDeviceEnumerator,
    eMultimedia, eRender,
};
use windows::Win32::Media::Speech::{
    ISpObjectToken, ISpObjectTokenCategory, ISpVoice, SPCAT_VOICES, SPF_IS_NOT_XML, SpObjectTokenCategory, SpVoice,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::core::{HSTRING, Interface, PCWSTR};

use crate::speech::{SpeakExit, SpeakRequest};

/// Speaks the line with the named voice (Windows' default voice when none has that name) and returns
/// once it has been said.
pub fn speak(request: &SpeakRequest) -> SpeakExit {
    render(request, false)
}

/// The unattended install uses the real voice and bridge even on machines with
/// no playback endpoint. Its child exits successfully only after receiving PCM.
pub fn render_check(request: &SpeakRequest) -> SpeakExit {
    render(request, true)
}

fn render(request: &SpeakRequest, memory: bool) -> SpeakExit {
    // SAFETY: COM is started on this thread for the call and ended after it; every COM object made in
    // `speak_on_this_thread` is released before `CoUninitialize`.
    unsafe {
        if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
            return SpeakExit::Failed;
        }
        let exit = speak_on_this_thread(request, memory);
        CoUninitialize();
        exit
    }
}

/// # Safety
///
/// COM must be initialised on the calling thread (`speak` does it) and stay so until this returns; every COM
/// object made here is released before it returns.
unsafe fn speak_on_this_thread(request: &SpeakRequest, memory: bool) -> SpeakExit {
    // SAFETY: plain COM calls on a thread with COM started.
    unsafe {
        let Ok(voice) = CoCreateInstance::<_, ISpVoice>(&SpVoice, None, CLSCTX_ALL) else {
            return SpeakExit::Failed;
        };
        let named = find_voice(&request.voice).is_some_and(|token| voice.SetVoice(&token).is_ok());
        if memory && !named {
            return SpeakExit::DefaultVoice;
        }
        let output = if memory {
            let Ok(stream) = memory_output(&voice) else {
                return SpeakExit::Failed;
            };
            Some(stream)
        } else {
            None
        };
        let line = HSTRING::from(request.text.as_str());
        match voice.Speak(&line, SPF_IS_NOT_XML.0 as u32, None) {
            Ok(()) if output.as_ref().is_some_and(|stream| !has_sound(stream)) => SpeakExit::Failed,
            Ok(()) if named => SpeakExit::Spoken,
            Ok(()) => SpeakExit::DefaultVoice,
            Err(_) => SpeakExit::Failed,
        }
    }
}

/// # Safety
///
/// Call in the COM apartment that owns the voice. SAPI holds the stream while
/// speaking. The returned backing stream has its own COM reference.
unsafe fn memory_output(voice: &ISpVoice) -> windows::core::Result<windows::Win32::System::Com::IStream> {
    use windows::Win32::Media::Audio::{WAVE_FORMAT_PCM, WAVEFORMATEX};
    use windows::Win32::Media::Speech::{ISpStream, SpStream};
    use windows::Win32::UI::Shell::SHCreateMemStream;
    // SPDFID_WaveFormatEx, the format identifier used by the bridge.
    const FORMAT: windows::core::GUID = windows::core::GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);
    let wave = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 1,
        nSamplesPerSec: 24_000,
        nAvgBytesPerSec: 48_000,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    // SAFETY: COM is active. SetBaseStream copies the format and keeps a
    // reference to the backing stream. Both parameters live through the call.
    unsafe {
        let memory = SHCreateMemStream(None).ok_or_else(windows::core::Error::from_thread)?;
        let output = CoCreateInstance::<_, ISpStream>(&SpStream, None, CLSCTX_ALL)?;
        output.SetBaseStream(&memory, &FORMAT, &wave)?;
        voice.SetOutput(&output, false)?;
        Ok(memory)
    }
}

/// The voice is done. Reject empty, truncated or silent output. Keep the
/// scratch buffer small and bound this check to a minute of mono speech.
fn has_sound(stream: &windows::Win32::System::Com::IStream) -> bool {
    use windows::Win32::System::Com::STREAM_SEEK_SET;
    let mut bytes = [0u8; 8192];
    let mut total = 0;
    let mut nonzero = false;
    // SAFETY: synchronous IStream calls on the owning thread. Read can write
    // only the advertised buffer and the live count variable.
    unsafe {
        if stream.Seek(0, STREAM_SEEK_SET, None).is_err() {
            return false;
        }
        while total <= 60 * 48_000 {
            let mut count = 0;
            if stream
                .Read(bytes.as_mut_ptr().cast(), bytes.len() as u32, Some(&mut count))
                .is_err()
            {
                return false;
            }
            let Some(data) = bytes.get(..count as usize) else {
                return false;
            };
            if data.is_empty() {
                return nonzero && total >= 1920 && total % 2 == 0;
            }
            total += data.len();
            nonzero |= data.iter().any(|&b| b != 0);
        }
    }
    false
}

/// The installed SAPI voice whose name (its token's default value) is `name`, ignoring case.
///
/// # Safety
///
/// COM must be initialised on the calling thread; the token returned must be released before it is uninitialised.
unsafe fn find_voice(name: &str) -> Option<ISpObjectToken> {
    // SAFETY: plain COM calls; each string SAPI hands back is freed with CoTaskMemFree once read.
    unsafe {
        let voices = CoCreateInstance::<_, ISpObjectTokenCategory>(&SpObjectTokenCategory, None, CLSCTX_ALL).ok()?;
        voices.SetId(SPCAT_VOICES, false).ok()?;
        let tokens = voices.EnumTokens(PCWSTR::null(), PCWSTR::null()).ok()?;
        let mut count = 0u32;
        tokens.GetCount(&mut count).ok()?;
        (0..count).filter_map(|i| tokens.Item(i).ok()).find(|token| {
            token.GetStringValue(PCWSTR::null()).is_ok_and(|text| {
                let found = text.to_string().unwrap_or_default();
                CoTaskMemFree(Some(text.0 as *const _));
                found.trim().eq_ignore_ascii_case(name.trim())
            })
        })
    }
}

/// Starts COM for a thread that reads a [`PeakMeter`]. Call once on that thread before making the meter.
pub fn start_meter_thread() -> bool {
    // SAFETY: starts COM on the calling thread; the thread ends without other COM use.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() }
}

/// Ends COM on a meter thread, once its [`PeakMeter`] is gone.
pub fn end_meter_thread() {
    // SAFETY: balances the `CoInitializeEx` of `start_meter_thread` on the same thread.
    unsafe { CoUninitialize() }
}

/// How many lookups in a row may fail (a device switching over) before the meter gives up for the line.
const LOOKUP_FAILURES: u32 = 3;

/// The loudest sample just played by one process: its own audio session once Windows lists it, all sound on
/// the default speakers until then. Made and read on one thread (see [`start_meter_thread`]).
pub struct PeakMeter {
    pid: u32,
    /// Made once and kept: looking for her session runs every third read until it appears.
    devices: Option<IMMDeviceEnumerator>,
    found: Option<IAudioMeterInformation>,
    speakers: Option<IAudioMeterInformation>,
    lookups: u32,
    failures: u32,
    broken: bool,
}

impl PeakMeter {
    pub fn new(pid: u32) -> Self {
        PeakMeter {
            pid,
            devices: None,
            found: None,
            speakers: None,
            lookups: 0,
            failures: 0,
            broken: false,
        }
    }

    /// 0..1, or `None` when there is no meter (no sound device, or the audio calls fail): the level then
    /// follows a flutter instead.
    pub fn peak(&mut self) -> Option<f32> {
        if self.broken {
            return None;
        }
        // Her sound appears only once the voice has made some: look for it every third read until then.
        if self.found.is_none() && self.lookups.is_multiple_of(3) {
            match self.find() {
                Ok(found) => {
                    self.found = found;
                    self.failures = 0;
                }
                Err(_) => {
                    self.failures += 1;
                    if self.failures >= LOOKUP_FAILURES {
                        self.broken = true;
                        self.found = None;
                        self.speakers = None;
                        self.devices = None;
                        return None;
                    }
                }
            }
        }
        self.lookups = self.lookups.wrapping_add(1);
        let from_session = self.found.is_some();
        let Some(meter) = self.found.as_ref().or(self.speakers.as_ref()) else {
            return Some(0.0);
        };
        // SAFETY: a COM call on the thread that made the meter.
        match unsafe { meter.GetPeakValue() } {
            Ok(peak) => Some(peak.clamp(0.0, 1.0)),
            Err(_) => {
                if from_session {
                    self.found = None;
                }
                Some(0.0)
            }
        }
    }

    /// The process's own session meter on any active output, keeping the default speakers' meter on the
    /// way. An error means there is no meter at all.
    fn find(&mut self) -> windows::core::Result<Option<IAudioMeterInformation>> {
        // SAFETY: COM calls on the meter's thread, which has COM started.
        unsafe {
            let devices = match &self.devices {
                Some(devices) => devices.clone(),
                None => self
                    .devices
                    .insert(CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?)
                    .clone(),
            };
            if self.speakers.is_none()
                && let Ok(main) = devices.GetDefaultAudioEndpoint(eRender, eMultimedia)
            {
                self.speakers = main.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None).ok();
            }
            let outputs = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            let count = outputs.GetCount()?;
            if count == 0 {
                return Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL));
            }
            for d in 0..count {
                let Ok(device) = outputs.Item(d) else {
                    continue;
                };
                let Ok(manager) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                    continue;
                };
                let Ok(sessions) = manager.GetSessionEnumerator() else {
                    continue;
                };
                let Ok(n) = sessions.GetCount() else { continue };
                for i in 0..n {
                    let Ok(session) = sessions.GetSession(i) else {
                        continue;
                    };
                    let owner = session.cast::<IAudioSessionControl2>().and_then(|c| c.GetProcessId());
                    if owner.is_ok_and(|pid| pid == self.pid)
                        && let Ok(meter) = session.cast::<IAudioMeterInformation>()
                    {
                        return Ok(Some(meter));
                    }
                }
            }
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_voice_is_not_found() {
        // SAFETY: COM is started for this test's thread and ended after the lookup's objects are released.
        unsafe {
            assert!(CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok());
            assert!(find_voice("No Such Voice Anywhere").is_none());
            CoUninitialize();
        }
    }

    #[test]
    fn the_meter_reads_a_level_or_says_there_is_none() {
        assert!(start_meter_thread());
        // This test's own process plays nothing: 0 from the speakers, or no meter on a machine with no sound.
        let mut meter = PeakMeter::new(std::process::id());
        for _ in 0..6 {
            let peak = meter.peak();
            assert!(peak.is_none_or(|p| (0.0..=1.0).contains(&p)), "{peak:?}");
        }
    }
}
