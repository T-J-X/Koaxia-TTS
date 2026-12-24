//! The supervisor's test hooks: environment variables that the Python tests' monkeypatching stands for, read
//! only in a build with the `test-hooks` feature (never in one that ships). They are:
//!
//! - `KAFKA_TTS_TEST_HF_ENDPOINT`: the base URL that takes `https://huggingface.co`'s place in every Hugging Face
//!   request (search, model details, files);
//! - `KAFKA_TTS_TEST_HARDWARE`: a JSON object that `detect_hardware` returns as it is;
//! - `KAFKA_TTS_TEST_DISK_FREE`: the free bytes the disk space check (and `disk_free_gb`) sees;
//! - `KAFKA_TTS_TEST_VOICE`: a voice folder, listed as the model this exe speaks with itself, and never checked.

/// Hugging Face, as the user sees it in messages and links.
pub(crate) const HF_SITE: &str = "https://huggingface.co";

/// The value of the test hook `name`: `None` without the `test-hooks` feature, or when it is unset or empty.
pub(crate) fn test_env(name: &str) -> Option<String> {
    #[cfg(feature = "test-hooks")]
    {
        std::env::var(name).ok().filter(|v| !v.trim().is_empty())
    }
    #[cfg(not(feature = "test-hooks"))]
    {
        let _ = name;
        None
    }
}

/// Where Hugging Face requests go: [`HF_SITE`], or the test endpoint (without a trailing `/`).
pub(crate) fn hf_base() -> String {
    test_env("KAFKA_TTS_TEST_HF_ENDPOINT")
        .map(|url| url.trim().trim_end_matches('/').to_string())
        .unwrap_or_else(|| HF_SITE.to_string())
}

/// Tests that set or read the hooks hold this, so that no two of them change the process's environment at once.
#[cfg(test)]
pub(crate) fn env_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    #[cfg(not(feature = "test-hooks"))]
    #[test]
    fn hooks_are_off_without_the_feature() {
        use super::*;
        assert_eq!(test_env("PATH"), None);
        assert_eq!(hf_base(), HF_SITE);
    }
}
