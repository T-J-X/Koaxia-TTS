// SPDX-License-Identifier: GPL-3.0-or-later
//! The only caller of espeak-ng. Match piper-tts 1.9.0's espeakbridge and
//! EspeakPhonemizer.phonemize("en-us", text), including the clause boundaries.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::Path;
use std::ptr;
use std::sync::{Mutex, MutexGuard};
use unicode_normalization::UnicodeNormalization;

// espeak-ng/espeak_ng.h and speak_lib.h at the revision in native/CMakeLists.txt.
unsafe extern "C" {
    fn espeak_ng_InitializePath(path: *const c_char);
    fn espeak_ng_Initialize(context: *mut *mut c_void) -> c_int;
    fn espeak_ng_InitializeOutput(mode: c_int, length: c_int, device: *const c_char) -> c_int;
    fn espeak_ng_SetVoiceByFile(filename: *const c_char) -> c_int;
    fn espeak_TextToPhonemesWithTerminator(
        text: *mut *const c_void,
        encoding: c_int,
        format: c_int,
        terminator: *mut c_int,
    ) -> *const c_char;
    fn espeak_ng_Terminate() -> c_int;
}

pub struct English {
    // The translator, current voice and returned character buffer are process-global.
    _exclusive: MutexGuard<'static, ()>,
}

impl English {
    pub fn load() -> Result<Self, &'static str> {
        static LOCK: Mutex<()> = Mutex::new(());
        let guard = LOCK.try_lock().map_err(|_| "espeak-ng is already in use")?;
        // eSpeak's Windows file calls take narrow paths. Change directory with
        // Rust once in this single-threaded program and give C only ASCII paths.
        let unavailable = "The English phoneme data is missing or damaged";
        let exe = std::env::current_exe().map_err(|_| unavailable)?;
        std::env::set_current_dir(exe.parent().ok_or(unavailable)?).map_err(|_| unavailable)?;
        if !crate::data::valid(Path::new("espeak-ng-data")) {
            return Err(unavailable);
        }

        // SAFETY: the static C string names the verified data directory's parent.
        unsafe { espeak_ng_InitializePath(c".".as_ptr()) };
        // SAFETY: we hold exclusive access. The error context is optional.
        if unsafe { espeak_ng_Initialize(ptr::null_mut()) } != 0 {
            return Err("Could not initialize espeak-ng");
        }
        let engine = Self { _exclusive: guard };
        // SAFETY: initialized above. Synchronous mode, default buffer, no device.
        if unsafe { espeak_ng_InitializeOutput(1, 0, ptr::null()) } != 0 {
            return Err("Could not initialize the phoneme buffer");
        }
        Ok(engine)
    }

    pub fn sentences(&mut self, text: &str) -> Result<Vec<String>, &'static str> {
        let input = CString::new(text).map_err(|_| "The text contains a null character")?;
        // SAFETY: the verified file and this static name remain available. Select
        // it afresh for each request, as Piper does, without scanning for voices.
        if unsafe { espeak_ng_SetVoiceByFile(c"espeak-ng-data/en-us".as_ptr()) } != 0 {
            return Err("Could not select the English voice");
        }
        let mut remaining = input.as_ptr().cast::<c_void>();
        let mut sentence = String::new();
        let mut result = Vec::new();
        let mut bytes = 0;
        while !remaining.is_null() {
            let before = remaining;
            let mut end = 0;
            // SAFETY: remaining points into the live NUL-terminated input.
            // Both out-pointers are writable. CHARS_AUTO = 0, PHONEMES_IPA = 2.
            let ipa = unsafe { espeak_TextToPhonemesWithTerminator(&mut remaining, 0, 2, &mut end) };
            if ipa.is_null()
                || (!remaining.is_null()
                    && (remaining <= before || !input.as_bytes_with_nul().as_ptr_range().contains(&remaining.cast())))
            {
                return Err("Could not read a phoneme clause");
            }
            // SAFETY: the returned C string is valid until the next call. Copy
            // its contents before then, while holding exclusive translator access.
            let clause = unsafe { CStr::from_ptr(ipa) }
                .to_str()
                .map_err(|_| "Invalid phonemes")?;
            let start = sentence.len();
            sentence.extend(without_flags(clause).nfd());
            sentence.push_str(punctuation(end));
            bytes += sentence.len() - start;
            if bytes > 1024 * 1024 {
                return Err("The phoneme result is too long");
            }
            if end & 0x80000 != 0 {
                result.push(std::mem::take(&mut sentence));
            }
        }
        if !sentence.is_empty() {
            result.push(sentence);
        }
        Ok(result)
    }
}

impl Drop for English {
    fn drop(&mut self) {
        // SAFETY: one successful initialization, no calls in flight, lock still held.
        unsafe { espeak_ng_Terminate() };
    }
}

// As in Piper, strip the nonempty parenthesized language flags before NFD.
fn without_flags(mut text: &str) -> String {
    let mut clean = String::new();
    while let Some((before, rest)) = text.split_once('(') {
        let Some((flag, after)) = rest.split_once(')') else {
            break;
        };
        clean.push_str(before);
        if flag.is_empty() {
            clean.push_str("()");
        }
        text = after;
    }
    clean.push_str(text);
    clean
}

// libespeak-ng/translate.h. Only these six full clause codes get punctuation.
// EOF, paragraph breaks and short pauses have different codes.
fn punctuation(end: c_int) -> &'static str {
    match end & 0xfffff {
        0x80028 => ".",
        0x82028 => "?",
        0x8302d => "!",
        0x41014 => ", ",
        0x4001e => ": ",
        0x4101e => "; ",
        _ => "",
    }
}
