//! What the Health tab's six checks look at on this PC ([`facts`]): the voice's token and the engine's COM
//! class in the registry, the engine's Authenticode signature (WinVerifyTrust) and whether its certificate is
//! in the machine's Trusted Root and Trusted Publishers stores, the voices SAPI lists to a 64-bit program,
//! and the Wine key. `crate::checks` decides what they mean.

use std::ffi::c_void;
use std::path::Path;

use windows::Win32::Foundation::HWND;
use windows::Win32::Media::Speech::{ISpObjectTokenCategory, SPCAT_VOICES, SpObjectTokenCategory};
use windows::Win32::Security::Cryptography::{
    CERT_CONTEXT, CERT_FIND_SHA1_HASH, CERT_NAME_RDN_TYPE, CERT_NAME_STR_REVERSE_FLAG, CERT_OPEN_STORE_FLAGS,
    CERT_QUERY_ENCODING_TYPE, CERT_SHA1_HASH_PROP_ID, CERT_STORE_OPEN_EXISTING_FLAG, CERT_STORE_PROV_SYSTEM_W,
    CERT_STORE_READONLY_FLAG, CERT_SYSTEM_STORE_LOCAL_MACHINE, CERT_X500_NAME_STR, CRYPT_INTEGER_BLOB, CertCloseStore,
    CertFindCertificateInStore, CertFreeCertificateContext, CertGetCertificateContextProperty, CertGetNameStringW,
    CertOpenStore, PKCS_7_ASN_ENCODING, X509_ASN_ENCODING,
};
use windows::Win32::Security::WinTrust::{
    WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_DATA_PROVIDER_FLAGS,
    WINTRUST_FILE_INFO, WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE,
    WTD_STATEACTION_VERIFY, WTD_UI_NONE, WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
use windows::core::{HSTRING, PCWSTR, PWSTR};

use super::settings::{self, key_exists, read_string, value_exists};
use crate::checks::{
    CLSID, EngineFacts, Facts, SignatureFacts, Signer, TokenFacts, Trust, VOICE_ATTRIBUTES, VOICE_TOKENS, Voice,
    WINE_KEY,
};

/// Everything the checks look at, read now. Blocking (the signature check reads the file): call it off the
/// UI thread.
pub fn facts() -> Facts {
    let token_key = settings::token_key();
    let voice_name = settings::voice_name(&token_key);
    let engine = engine();
    let signature = match &engine {
        EngineFacts::Present(dll) => Some(signature(Path::new(dll))),
        _ => None,
    };
    Facts {
        token: token(&token_key),
        token_key,
        voice_name,
        engine,
        signature,
        voices: voices(),
        wine_key: key_exists(HKEY_CURRENT_USER, WINE_KEY),
    }
}

/// The voice's token in the 64-bit registry, where WoW looks for voices.
fn token(token_key: &str) -> Option<TokenFacts> {
    let path = format!(r"{VOICE_TOKENS}\{token_key}");
    if !key_exists(HKEY_LOCAL_MACHINE, &path) {
        return None;
    }
    let attributes = format!(r"{path}\Attributes");
    Some(TokenFacts {
        clsid: read_string(HKEY_LOCAL_MACHINE, &path, "CLSID"),
        name: read_string(HKEY_LOCAL_MACHINE, &path, ""),
        missing_attributes: VOICE_ATTRIBUTES
            .into_iter()
            .filter(|name| !value_exists(HKEY_LOCAL_MACHINE, &attributes, name))
            .collect(),
    })
}

/// The engine's file, from its COM class.
fn engine() -> EngineFacts {
    let class = format!(r"SOFTWARE\Classes\CLSID\{CLSID}\InprocServer32");
    match read_string(HKEY_LOCAL_MACHINE, &class, "") {
        Some(dll) if !dll.trim().is_empty() => {
            let dll = dll.trim().to_string();
            if Path::new(&dll).exists() {
                EngineFacts::Present(dll)
            } else {
                EngineFacts::Missing(dll)
            }
        }
        _ => EngineFacts::NotRegistered,
    }
}

/// The file's embedded Authenticode signature, as `Get-AuthenticodeSignature` checks it (no revocation
/// check and nothing fetched from the network), and the certificate that signed it.
pub fn signature(path: &Path) -> SignatureFacts {
    signature_with(path, WTD_CACHE_ONLY_URL_RETRIEVAL)
}

/// The same for a file from the internet. Windows may fetch a root certificate it trusts but has not needed on this PC
/// yet: without that, a genuine setup would read as signed by nobody it knows.
pub fn signature_of_download(path: &Path) -> SignatureFacts {
    signature_with(path, WINTRUST_DATA_PROVIDER_FLAGS::default())
}

fn signature_with(path: &Path, flags: WINTRUST_DATA_PROVIDER_FLAGS) -> SignatureFacts {
    let wide = HSTRING::from(path.as_os_str());
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(wide.as_ptr()),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: flags,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: `data` points at `file`, which points at `wide`; all three outlive both calls. The state the
    // first call keeps (and the signer read from it) is used before the second call frees it.
    unsafe {
        let code = WinVerifyTrust(HWND::default(), &mut action, (&raw mut data).cast::<c_void>());
        let signer = if data.hWVTStateData.is_invalid() {
            None
        } else {
            first_signer(&data)
        };
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(HWND::default(), &mut action, (&raw mut data).cast::<c_void>());
        SignatureFacts {
            trust: Trust(code),
            signer,
        }
    }
}

/// The leaf certificate of the first signer in a verified file's trust state.
///
/// # Safety
/// `data` holds the state of a `WinVerifyTrust` verify call that has not been closed yet.
unsafe fn first_signer(data: &WINTRUST_DATA) -> Option<Signer> {
    // SAFETY: the provider data and its signer live until the state is closed; each pointer is checked.
    unsafe {
        let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
        if provider.is_null() {
            return None;
        }
        let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
        if signer.is_null() || (*signer).csCertChain == 0 || (*signer).pasCertChain.is_null() {
            return None;
        }
        let cert = (*(*signer).pasCertChain).pCert;
        if cert.is_null() {
            return None;
        }
        let thumbprint = sha1(cert)?;
        Some(Signer {
            subject: subject(cert),
            in_root: in_machine_store("Root", &thumbprint),
            in_trusted_publisher: in_machine_store("TrustedPublisher", &thumbprint),
            thumbprint: thumbprint.iter().map(|b| format!("{b:02X}")).collect(),
        })
    }
}

/// The certificate's SHA-1 thumbprint.
///
/// # Safety
/// `cert` is a valid certificate context.
unsafe fn sha1(cert: *const CERT_CONTEXT) -> Option<[u8; 20]> {
    let mut hash = [0u8; 20];
    let mut len = hash.len() as u32;
    // SAFETY: writes at most `len` bytes into `hash`.
    unsafe {
        CertGetCertificateContextProperty(cert, CERT_SHA1_HASH_PROP_ID, Some(hash.as_mut_ptr().cast()), &mut len)
            .ok()?;
    }
    (len == 20).then_some(hash)
}

/// The certificate's subject as Windows writes a distinguished name (`CN=..., O=...`).
///
/// # Safety
/// `cert` is a valid certificate context.
unsafe fn subject(cert: *const CERT_CONTEXT) -> String {
    // CN first, as .NET's Subject (which Get-AuthenticodeSignature shows) writes it.
    let format = CERT_X500_NAME_STR.0 | CERT_NAME_STR_REVERSE_FLAG;
    let para = Some((&raw const format).cast::<c_void>());
    // SAFETY: the first call asks for the length in characters (with its NUL); the second writes at most that.
    unsafe {
        let len = CertGetNameStringW(cert, CERT_NAME_RDN_TYPE, 0, para, None);
        let mut buf = vec![0u16; len as usize];
        let written = CertGetNameStringW(cert, CERT_NAME_RDN_TYPE, 0, para, Some(&mut buf)) as usize;
        String::from_utf16_lossy(&buf[..written.saturating_sub(1).min(buf.len())])
    }
}

/// Whether the machine's store (`Root`, `TrustedPublisher`) holds the certificate with this thumbprint.
fn in_machine_store(store: &str, thumbprint: &[u8; 20]) -> bool {
    let name = HSTRING::from(store);
    let flags = CERT_OPEN_STORE_FLAGS(
        CERT_SYSTEM_STORE_LOCAL_MACHINE | CERT_STORE_READONLY_FLAG.0 | CERT_STORE_OPEN_EXISTING_FLAG.0,
    );
    let hash = CRYPT_INTEGER_BLOB {
        cbData: thumbprint.len() as u32,
        pbData: thumbprint.as_ptr().cast_mut(),
    };
    // SAFETY: the store name and the hash outlive the calls; a found context is freed and the store closed.
    unsafe {
        let Ok(handle) = CertOpenStore(
            CERT_STORE_PROV_SYSTEM_W,
            CERT_QUERY_ENCODING_TYPE(0),
            None,
            flags,
            Some(name.as_ptr().cast()),
        ) else {
            return false;
        };
        let found = CertFindCertificateInStore(
            handle,
            X509_ASN_ENCODING | PKCS_7_ASN_ENCODING,
            0,
            CERT_FIND_SHA1_HASH,
            Some((&raw const hash).cast()),
            None,
        );
        let there = !found.is_null();
        if there {
            let _ = CertFreeCertificateContext(Some(found));
        }
        let _ = CertCloseStore(Some(handle), 0);
        there
    }
}

/// The voices SAPI lists to this (64-bit) program: what WoW's voice list shows.
pub fn voices() -> Result<Vec<Voice>, String> {
    // SAFETY: COM is started on this thread for the call and ended after it when this call started it; every
    // COM object made in `list_voices` is released before `CoUninitialize`.
    unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED);
        let voices = list_voices();
        if com.is_ok() {
            CoUninitialize();
        }
        voices
    }
}

/// # Safety
///
/// COM must be initialised on the calling thread (`voices` does it) and stay so until this returns; every COM
/// object made here is released before it returns.
unsafe fn list_voices() -> Result<Vec<Voice>, String> {
    // SAFETY: plain COM calls; each string SAPI hands back is freed with CoTaskMemFree once read.
    unsafe {
        let category: ISpObjectTokenCategory =
            CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL).map_err(|e| e.message())?;
        category.SetId(SPCAT_VOICES, false).map_err(|e| e.message())?;
        let tokens = category
            .EnumTokens(PCWSTR::null(), PCWSTR::null())
            .map_err(|e| e.message())?;
        let mut count = 0u32;
        tokens.GetCount(&mut count).map_err(|e| e.message())?;
        let take = |text: PWSTR| {
            let found = text.to_string().unwrap_or_default();
            CoTaskMemFree(Some(text.0 as *const _));
            found
        };
        Ok((0..count)
            .filter_map(|i| tokens.Item(i).ok())
            .filter_map(|token| {
                let id = take(token.GetId().ok()?);
                let name = token.GetStringValue(PCWSTR::null()).map(take).unwrap_or_default();
                Some(Voice { id, name })
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checks::{self, COUNT};

    #[test]
    fn the_checks_run_on_this_pc() {
        let facts = facts();
        let checks = checks::evaluate(&facts);
        assert_eq!(checks.len(), COUNT);
        assert!(checks.iter().all(|c| !c.label.is_empty() && !c.detail.is_empty()));
        // No kit is installed on a CI machine: no token there means a problem that says so.
        if facts.token.is_none() {
            assert!(!checks[0].passed());
            assert!(checks[0].detail.contains(&facts.token_key));
        }
    }

    #[test]
    fn a_signed_windows_file() {
        // The kernel carries its own (embedded) signature from Microsoft.
        let kernel = crate::tools::system_root().join("System32").join("ntoskrnl.exe");
        let sig = signature(&kernel);
        assert!(sig.trust.valid(), "{:?}", sig.trust.status());
        let signer = sig.signer.expect("a signer");
        assert!(signer.subject.contains("Microsoft"), "{}", signer.subject);
        assert!(signer.subject.starts_with("CN="), "{}", signer.subject);
        assert_eq!(signer.thumbprint.len(), 40);
        assert!(
            signer
                .thumbprint
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_lowercase())
        );
    }

    #[test]
    fn an_unsigned_file() {
        // This test's own exe is not signed.
        let sig = signature(&std::env::current_exe().unwrap());
        assert_eq!(sig.trust.status().0, "NotSigned");
        assert!(sig.signer.is_none());
        let sig = signature(Path::new(r"C:\No\Such\File.dll"));
        assert!(!sig.trust.valid());
    }

    #[test]
    fn windows_lists_its_voices() {
        let voices = voices().expect("SAPI answers");
        assert!(voices.iter().all(|v| v.id.contains(r"\Tokens\")), "{voices:?}");
        // Twice in a row on the same thread: COM is started and ended cleanly each time.
        assert_eq!(super::voices().map(|v| v.len()), Ok(voices.len()));
    }

    #[test]
    fn a_certificate_not_in_the_store() {
        assert!(!in_machine_store("Root", &[0u8; 20]));
        assert!(!in_machine_store("No Such Store", &[0u8; 20]));
    }
}
