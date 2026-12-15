//! Speaking through another installed voice from inside this engine: the fallback voice when the
//! server cannot speak (the voicepack's Piper Kafka, or a Windows voice), and the voices of group
//! members whose hidden lines reach this engine.
//!
//! The other voice's engine is created in-process from its token's CLSID, given its token, and
//! asked to speak the parts. Its audio comes to a site of ours (`ProxySite`), which converts it
//! to the 24 kHz 16-bit mono this engine told SAPI it writes and passes it on to the real site,
//! along with SAPI's stop requests, rate and volume.

use std::collections::HashMap;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::{E_FAIL, E_NOINTERFACE, E_POINTER};
use windows::Win32::Media::Audio::{WAVE_FORMAT_PCM, WAVEFORMATEX};
use windows::Win32::Media::Speech::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CLSCTX_INPROC_SERVER, CLSIDFromString, CoCreateInstance, CoTaskMemFree};
use windows::core::{GUID, HRESULT, HSTRING, IUnknown, IUnknown_Vtbl, Interface, PCWSTR, Result, w};

use crate::client::SAMPLE_RATE;
use crate::engine::{CLSID_KAFKA_VOICE, SPDFID_WAVEFORMATEX, pcm_format, token_string, write_samples};
use crate::parts::Part;
use crate::resample::{Converter, InputFormat};

pub struct Options {
    /// Put before the first text (`{sp:N} `: the speaker, for the voicepack's engine).
    pub prefix: Option<String>,
    /// Added to the pitch of every run (semitones, as SAPI's pitch adjustment).
    pub pitch: i32,
    /// Scales every run's volume (0-100).
    pub volume: u32,
}

/// How speaking through another voice went: the bytes of audio it passed on (so the caller
/// never says a line again once some of it was heard), and what went wrong, if anything.
pub struct Attempt {
    pub written: u64,
    pub error: Option<String>,
}

/// The token id ("HKEY_LOCAL_MACHINE\...\Tokens\<key>") of the installed voice named `name`.
/// Found voices are remembered for the process; a voice not found (or a failed lookup) is
/// looked up again next time.
pub fn find_voice(name: &str) -> Option<String> {
    static FOUND: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    let found = FOUND.get_or_init(|| Mutex::new(HashMap::new()));
    let key = name.to_lowercase();
    if let Some(id) = found.lock().ok()?.get(&key) {
        return Some(id.clone());
    }
    let id = enumerate_voice(name).ok().flatten()?;
    found.lock().ok()?.insert(key, id.clone());
    Some(id)
}

fn enumerate_voice(name: &str) -> Result<Option<String>> {
    unsafe {
        let category: ISpObjectTokenCategory = CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL)?;
        category.SetId(SPCAT_VOICES, false)?;
        let tokens = category.EnumTokens(PCWSTR::null(), PCWSTR::null())?;
        let mut count = 0u32;
        tokens.GetCount(&mut count)?;
        for index in 0..count {
            let Ok(token) = tokens.Item(index) else { continue };
            if token_string(&token, PCWSTR::null()).is_some_and(|n| n.eq_ignore_ascii_case(name)) {
                let id = token.GetId()?;
                let text = id.to_string().ok();
                CoTaskMemFree(Some(id.0 as *const c_void));
                return Ok(text);
            }
        }
        Ok(None)
    }
}

// ---- The site the other engine writes to ----------------------------------------------------
//
// Written by hand rather than with `#[implement]`: the windows crate's generated Write always
// stores the byte count through `pcbWritten`, but SAPI engines may pass NULL there (the SDK's
// sample engine does), which would crash the game. This one checks every out-pointer.

#[repr(C)]
struct ProxySite {
    vtable: *const ISpTTSEngineSite_Vtbl,
    refs: AtomicU32,
    inner: ISpTTSEngineSite,
    converter: Mutex<Converter>,
    written: AtomicU64,
}

static PROXY_VTABLE: ISpTTSEngineSite_Vtbl = ISpTTSEngineSite_Vtbl {
    base__: ISpEventSink_Vtbl {
        base__: IUnknown_Vtbl {
            QueryInterface: proxy_query,
            AddRef: proxy_add_ref,
            Release: proxy_release,
        },
        AddEvents: proxy_add_events,
        GetEventInterest: proxy_event_interest,
    },
    GetActions: proxy_actions,
    Write: proxy_write,
    GetRate: proxy_rate,
    GetVolume: proxy_volume,
    GetSkipInfo: proxy_skip_info,
    CompleteSkip: proxy_complete_skip,
};

unsafe fn proxy<'a>(this: *mut c_void) -> &'a ProxySite {
    unsafe { &*(this as *const ProxySite) }
}

unsafe extern "system" fn proxy_query(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    if out.is_null() || iid.is_null() {
        return E_POINTER;
    }
    let iid = unsafe { &*iid };
    if *iid == IUnknown::IID || *iid == ISpEventSink::IID || *iid == ISpTTSEngineSite::IID {
        unsafe {
            proxy_add_ref(this);
            *out = this;
        }
        HRESULT(0)
    } else {
        unsafe { *out = std::ptr::null_mut() };
        E_NOINTERFACE
    }
}

unsafe extern "system" fn proxy_add_ref(this: *mut c_void) -> u32 {
    unsafe { proxy(this) }.refs.fetch_add(1, Ordering::AcqRel) + 1
}

unsafe extern "system" fn proxy_release(this: *mut c_void) -> u32 {
    let left = unsafe { proxy(this) }.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if left == 0 {
        drop(unsafe { Box::from_raw(this as *mut ProxySite) });
    }
    left
}

unsafe extern "system" fn proxy_add_events(_this: *mut c_void, _events: *const SPEVENT, _count: u32) -> HRESULT {
    // Its events count bytes in its own format; this engine's caller would misplace them.
    HRESULT(0)
}

unsafe extern "system" fn proxy_event_interest(_this: *mut c_void, interest: *mut u64) -> HRESULT {
    if !interest.is_null() {
        unsafe { *interest = 0 };
    }
    HRESULT(0)
}

unsafe extern "system" fn proxy_actions(this: *mut c_void) -> u32 {
    unsafe { proxy(this).inner.GetActions() }
}

unsafe extern "system" fn proxy_write(
    this: *mut c_void,
    buffer: *const c_void,
    bytes: u32,
    written: *mut u32,
) -> HRESULT {
    if !written.is_null() {
        unsafe { *written = 0 };
    }
    if buffer.is_null() || bytes == 0 {
        return HRESULT(0);
    }
    let site = unsafe { proxy(this) };
    let ok = catch_unwind(AssertUnwindSafe(|| {
        let data = unsafe { std::slice::from_raw_parts(buffer as *const u8, bytes as usize) };
        let samples = match site.converter.lock() {
            Ok(mut converter) => converter.push(data),
            Err(_) => return false,
        };
        let passed = write_samples(&site.inner, &samples);
        if passed {
            site.written.fetch_add(samples.len() as u64 * 2, Ordering::Relaxed);
        }
        passed
    }));
    match ok {
        Ok(true) => {
            if !written.is_null() {
                unsafe { *written = bytes };
            }
            HRESULT(0)
        }
        _ => E_FAIL,
    }
}

unsafe extern "system" fn proxy_rate(this: *mut c_void, rate: *mut i32) -> HRESULT {
    if rate.is_null() {
        return E_POINTER;
    }
    match unsafe { proxy(this).inner.GetRate() } {
        Ok(value) => {
            unsafe { *rate = value };
            HRESULT(0)
        }
        Err(e) => e.code(),
    }
}

unsafe extern "system" fn proxy_volume(this: *mut c_void, volume: *mut u16) -> HRESULT {
    if volume.is_null() {
        return E_POINTER;
    }
    match unsafe { proxy(this).inner.GetVolume() } {
        Ok(value) => {
            unsafe { *volume = value };
            HRESULT(0)
        }
        Err(e) => e.code(),
    }
}

unsafe extern "system" fn proxy_skip_info(this: *mut c_void, kind: *mut SPVSKIPTYPE, items: *mut i32) -> HRESULT {
    match unsafe { proxy(this).inner.GetSkipInfo(kind, items) } {
        Ok(()) => HRESULT(0),
        Err(e) => e.code(),
    }
}

unsafe extern "system" fn proxy_complete_skip(this: *mut c_void, skipped: i32) -> HRESULT {
    match unsafe { proxy(this).inner.CompleteSkip(skipped) } {
        Ok(()) => HRESULT(0),
        Err(e) => e.code(),
    }
}

/// A new proxy site with one reference, owned by the returned interface. The raw pointer stays
/// valid while that interface lives (for reading how much was written).
fn new_proxy(inner: &ISpTTSEngineSite, format: InputFormat) -> (ISpTTSEngineSite, *const ProxySite) {
    let site = Box::new(ProxySite {
        vtable: &PROXY_VTABLE,
        refs: AtomicU32::new(1),
        inner: inner.clone(),
        converter: Mutex::new(Converter::new(format, SAMPLE_RATE, 1.0)),
        written: AtomicU64::new(0),
    });
    let raw = Box::into_raw(site);
    (unsafe { ISpTTSEngineSite::from_raw(raw as *mut c_void) }, raw)
}

// ---- Speaking --------------------------------------------------------------------------------

/// Speaks `parts` with the voice whose token id is `token_id`, into `site`.
pub fn speak(token_id: &str, parts: &[Part], options: &Options, site: &ISpTTSEngineSite) -> Attempt {
    let mut written = 0u64;
    let result = catch_unwind(AssertUnwindSafe(|| unsafe {
        speak_inner(token_id, parts, options, site, &mut written)
    }));
    let error = match result {
        Ok(Ok(())) => None,
        Ok(Err(e)) => Some(e.to_string()),
        Err(_) => Some("panic while speaking through the other voice".into()),
    };
    Attempt { written, error }
}

/// SAPI hands engines text that ends in a NUL and fragments whose text pointer is never null,
/// each at its offset in the whole text; the fragments built here keep to that.
struct Fragments {
    _text: Vec<u16>,
    list: Vec<SPVTEXTFRAG>,
}

fn fragments(parts: &[Part], options: &Options) -> Fragments {
    // All the texts in one buffer, each followed by a NUL, so offsets are real.
    let mut text: Vec<u16> = Vec::new();
    let mut spans: Vec<(SPVSTATE, usize, usize)> = Vec::new();
    let mut prefix = options.prefix.clone();
    for part in parts {
        let mut state = SPVSTATE {
            LangID: 0x409,
            Volume: 100,
            ..Default::default()
        };
        match part {
            Part::Say(run) if !run.text.trim().is_empty() => {
                let words = match prefix.take() {
                    Some(p) => format!("{p}{}", run.text),
                    None => run.text.clone(),
                };
                state.eAction = SPVA_Speak;
                state.RateAdj = run.rate;
                state.Volume = run.volume.min(100) * options.volume.min(100) / 100;
                state.PitchAdj.MiddleAdj = (run.pitch + options.pitch).clamp(-10, 10);
                let start = text.len();
                text.extend(words.encode_utf16());
                spans.push((state, start, text.len() - start));
                text.push(0);
            }
            Part::Silence(ms) => {
                state.eAction = SPVA_Silence;
                state.SilenceMSecs = *ms;
                spans.push((state, text.len(), 0));
            }
            _ => {}
        }
    }
    text.push(0); // a non-null place for fragments without text
    let base = text.as_ptr();
    let mut list: Vec<SPVTEXTFRAG> = spans
        .iter()
        .map(|&(state, start, len)| SPVTEXTFRAG {
            pNext: std::ptr::null_mut(),
            State: state,
            pTextStart: PCWSTR(unsafe { base.add(start) }),
            ulTextLen: len as u32,
            ulTextSrcOffset: start as u32,
        })
        .collect();
    let first = list.as_mut_ptr();
    for i in 0..list.len().saturating_sub(1) {
        list[i].pNext = unsafe { first.add(i + 1) };
    }
    Fragments { _text: text, list }
}

unsafe fn speak_inner(
    token_id: &str,
    parts: &[Part],
    options: &Options,
    site: &ISpTTSEngineSite,
    written: &mut u64,
) -> Result<()> {
    let token: ISpObjectToken = unsafe { CoCreateInstance(&SpObjectToken, None, CLSCTX_ALL)? };
    unsafe { token.SetId(PCWSTR::null(), &HSTRING::from(token_id), false)? };
    let clsid_text =
        token_string(&token, w!("CLSID")).ok_or_else(|| windows::core::Error::new(E_FAIL, "the token has no CLSID"))?;
    let clsid: GUID = unsafe { CLSIDFromString(&HSTRING::from(clsid_text.as_str()))? };
    if clsid == CLSID_KAFKA_VOICE {
        return Err(windows::core::Error::new(
            E_FAIL,
            "that voice is this engine (it would speak through itself)",
        ));
    }
    let engine: ISpTTSEngine = unsafe { CoCreateInstance(&clsid, None, CLSCTX_INPROC_SERVER)? };
    unsafe { engine.cast::<ISpObjectWithToken>()?.SetObjectToken(&token)? };

    // Its format: asked for ours, it may give its own.
    let wanted = pcm_format(SAMPLE_RATE);
    let mut format_id = GUID::zeroed();
    let mut wave_ptr: *mut WAVEFORMATEX = std::ptr::null_mut();
    unsafe { engine.GetOutputFormat(&SPDFID_WAVEFORMATEX, &wanted, &mut format_id, &mut wave_ptr)? };
    if wave_ptr.is_null() {
        return Err(windows::core::Error::new(E_FAIL, "the voice gave no output format"));
    }
    let wave = unsafe { wave_ptr.read_unaligned() };
    unsafe { CoTaskMemFree(Some(wave_ptr as *const c_void)) };
    let input = InputFormat {
        rate: wave.nSamplesPerSec,
        channels: wave.nChannels,
        bits: wave.wBitsPerSample,
    };
    if format_id != SPDFID_WAVEFORMATEX || wave.wFormatTag != WAVE_FORMAT_PCM as u16 || !input.supported() {
        return Err(windows::core::Error::new(
            E_FAIL,
            format!("the voice writes a format this engine cannot convert ({input:?})"),
        ));
    }

    let frags = fragments(parts, options);
    if frags.list.is_empty() {
        return Ok(());
    }
    let (proxy_site, raw) = new_proxy(site, input);
    let result = unsafe { engine.Speak(0, &SPDFID_WAVEFORMATEX, &wave, frags.list.as_ptr(), &proxy_site) };
    // Still alive: `proxy_site` holds a reference until it drops below.
    *written = unsafe { (*raw).written.load(Ordering::Relaxed) };
    drop(proxy_site);
    drop(frags);
    result
}
