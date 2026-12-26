//! Code signing on the player's PC (`Protect-BridgeDll`, `Remove-BridgeCertificates`). WoW loads a SAPI engine
//! only when its DLL carries a signature this PC trusts, so the DLL (and the app and the kit's scripts) are
//! signed here with a self-signed certificate made for code signing only, trusted on this PC (Trusted Root and
//! Trusted Publishers), whose private key is deleted right after signing, so it can never sign anything else.
//!
//! Differences from the PowerShell, each safer: the key is made in the machine's key store (only
//! administrators reach it) and the certificate is never put in a personal store; the trusted copies are made
//! from the certificate's bytes in memory, never from a file.

use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{GetLastError, SYSTEMTIME};
use windows::Win32::Security::Cryptography::{
    BCRYPT_RSA_ALGORITHM, CALG_SHA_256, CERT_CONTEXT, CERT_CREATE_SELFSIGN_FLAGS, CERT_EXTENSION, CERT_EXTENSIONS,
    CERT_HASH_PROP_ID, CERT_KEY_SPEC, CERT_OPEN_STORE_FLAGS, CERT_QUERY_ENCODING_TYPE, CERT_STORE_ADD_REPLACE_EXISTING,
    CERT_STORE_PROV_SYSTEM_W, CERT_STRING_TYPE, CERT_SYSTEM_STORE_CURRENT_USER, CERT_SYSTEM_STORE_LOCAL_MACHINE,
    CERT_X500_NAME_STR, CRYPT_ALGORITHM_IDENTIFIER, CRYPT_BIT_BLOB, CRYPT_ENCODE_OBJECT_FLAGS, CRYPT_INTEGER_BLOB,
    CRYPT_KEY_FLAGS, CRYPT_KEY_PROV_INFO, CTL_USAGE, CertAddEncodedCertificateToStore, CertCloseStore,
    CertCreateSelfSignCertificate, CertDeleteCertificateFromStore, CertDuplicateCertificateContext,
    CertEnumCertificatesInStore, CertFreeCertificateContext, CertGetCertificateContextProperty, CertNameToStrW,
    CertOpenStore, CertStrToNameW, CryptEncodeObjectEx, HCERTSTORE, HCRYPTPROV_OR_NCRYPT_KEY_HANDLE,
    MS_KEY_STORAGE_PROVIDER, NCRYPT_EXPORT_POLICY_PROPERTY, NCRYPT_FLAGS, NCRYPT_HANDLE, NCRYPT_KEY_HANDLE,
    NCRYPT_LENGTH_PROPERTY, NCRYPT_MACHINE_KEY_FLAG, NCRYPT_PROV_HANDLE, NCryptCreatePersistedKey, NCryptDeleteKey,
    NCryptFinalizeKey, NCryptFreeObject, NCryptOpenKey, NCryptOpenStorageProvider, NCryptSetProperty,
    SIGNER_ATTR_AUTHCODE, SIGNER_AUTHCODE_ATTR, SIGNER_CERT, SIGNER_CERT_0, SIGNER_CERT_POLICY_CHAIN,
    SIGNER_CERT_STORE, SIGNER_CERT_STORE_INFO, SIGNER_FILE_INFO, SIGNER_SIGN_FLAGS, SIGNER_SIGNATURE_INFO,
    SIGNER_SIGNATURE_INFO_0, SIGNER_SUBJECT_FILE, SIGNER_SUBJECT_INFO, SIGNER_SUBJECT_INFO_0, SignerFreeSignerContext,
    SignerSignEx, X509_ASN_ENCODING, X509_ENHANCED_KEY_USAGE, X509_KEY_USAGE,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetSystemTime;
use windows::core::{HSTRING, PCSTR, PCWSTR, PSTR, PWSTR};

use crate::install::names::CERT_SUBJECT;
use crate::install::rules::hex_upper;

fn err(what: &str, e: windows::core::Error) -> io::Error {
    io::Error::other(format!("{what}: {}", e.message()))
}

const ENCODING: CERT_QUERY_ENCODING_TYPE = X509_ASN_ENCODING;

/// How the name of every signing key starts, in the machine's key store.
const KEY_NAME: &str = "KafkaTTS-sign-";

/// The longest wait for Windows to notice, in this process, that a certificate came or went. It takes a busy PC up to half a
/// second, and until then what a new certificate signed is not trusted. (CertResyncCertificateChainEngine does not help.)
const NOTICED: Duration = Duration::from_secs(10);

/// A certificate store, closed when dropped.
struct Store(HCERTSTORE);

impl Drop for Store {
    fn drop(&mut self) {
        // SAFETY: the store was opened here and is closed once.
        unsafe {
            let _ = CertCloseStore(Some(self.0), 0);
        }
    }
}

fn open_store(name: &str, machine: bool) -> io::Result<Store> {
    let n = HSTRING::from(name);
    let location = if machine {
        CERT_SYSTEM_STORE_LOCAL_MACHINE
    } else {
        CERT_SYSTEM_STORE_CURRENT_USER
    };
    // SAFETY: the name outlives the call; the store is owned by the returned value.
    let store = unsafe {
        CertOpenStore(
            CERT_STORE_PROV_SYSTEM_W,
            ENCODING,
            None,
            CERT_OPEN_STORE_FLAGS(location),
            Some(n.as_ptr().cast()),
        )
    }
    .map_err(|e| err(&format!("opening the certificate store {name}"), e))?;
    Ok(Store(store))
}

/// A certificate context, freed when dropped.
struct Cert(*const CERT_CONTEXT);

impl Drop for Cert {
    fn drop(&mut self) {
        // SAFETY: the context is owned by this value.
        unsafe {
            let _ = CertFreeCertificateContext(Some(self.0));
        }
    }
}

fn subject_of(cert: *const CERT_CONTEXT) -> String {
    // SAFETY: a valid context; the buffer is sized by the first call.
    unsafe {
        let name = &(*(*cert).pCertInfo).Subject;
        let n = CertNameToStrW(ENCODING, name, CERT_X500_NAME_STR, None);
        let mut buf = vec![0u16; n as usize];
        CertNameToStrW(ENCODING, name, CERT_X500_NAME_STR, Some(&mut buf));
        String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())])
    }
}

fn thumbprint(cert: *const CERT_CONTEXT) -> String {
    let mut hash = [0u8; 20];
    let mut len = hash.len() as u32;
    // SAFETY: the buffer and its length go together.
    match unsafe {
        CertGetCertificateContextProperty(cert, CERT_HASH_PROP_ID, Some(hash.as_mut_ptr().cast()), &mut len)
    } {
        Ok(()) => hex_upper(&hash[..len as usize]),
        Err(_) => String::new(),
    }
}

/// The certificate's subject as `.Subject` gives it, without quotes round the common name.
fn is_ours(subject: &str) -> bool {
    subject.replace('"', "") == CERT_SUBJECT
}

/// Whether this program carries a signature, by its headers as Windows loaded them: at its path there may be another file by now.
pub fn this_exe_is_signed() -> bool {
    // SAFETY: null asks for the program itself. Its headers stay where they are as long as it runs, and take a page at least.
    let headers = unsafe {
        let Ok(program) = GetModuleHandleW(None) else {
            return true;
        };
        std::slice::from_raw_parts(program.0.cast::<u8>().cast_const(), 4096)
    };
    crate::install::rules::carries_signature(headers)
}

/// `Remove-BridgeCertificates`: every certificate with the kit's subject, from the machine's Trusted Root,
/// Trusted Publishers and personal stores and this account's personal store, and every signing key this installer made.
/// The key a certificate names is not looked at (`Remove-Item -DeleteKey` does): anyone can put one in the player's own
/// store that names another program's key. Returns how many went.
pub fn remove_certificates() -> usize {
    remove_certificates_but("")
}

/// [`remove_certificates`], all but the one with this thumbprint.
pub fn remove_certificates_but(keep: &str) -> usize {
    remove_leftover_keys();
    remove_matching(|thumbprint| thumbprint != keep)
}

/// A failed install must not remove trust from the earlier signed voice.
pub(super) fn remove_new_certificate(added: &str) {
    if !added.is_empty() {
        remove_matching(|thumbprint| thumbprint == added);
    }
}

fn remove_matching(remove: impl Fn(&str) -> bool) -> usize {
    let mut removed = 0;
    for (name, machine) in [("Root", true), ("TrustedPublisher", true), ("My", false), ("My", true)] {
        let Ok(store) = open_store(name, machine) else { continue };
        // Collected first: deleting while enumerating would skip the next one
        let mut ours = Vec::new();
        // SAFETY: enumerating an open store; each context kept is duplicated and freed by `Cert`.
        unsafe {
            let mut prev: *const CERT_CONTEXT = std::ptr::null();
            loop {
                let c = CertEnumCertificatesInStore(store.0, (!prev.is_null()).then_some(prev));
                if c.is_null() {
                    break;
                }
                if is_ours(&subject_of(c)) && remove(&thumbprint(c)) {
                    ours.push(Cert(CertDuplicateCertificateContext(Some(c))));
                }
                prev = c;
            }
        }
        for c in ours {
            // SAFETY: CertDeleteCertificateFromStore frees the context it is given, so a duplicate is passed.
            if unsafe { CertDeleteCertificateFromStore(CertDuplicateCertificateContext(Some(c.0))) }.is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

/// A machine key for signing, deleted (with its handle) when dropped.
struct Key {
    prov: NCRYPT_PROV_HANDLE,
    key: NCRYPT_KEY_HANDLE,
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the handles were opened here; NCryptDeleteKey also frees the key handle.
        unsafe {
            if self.key.0 != 0 && NCryptDeleteKey(self.key, 0).is_err() {
                let _ = NCryptFreeObject(NCRYPT_HANDLE(self.key.0));
            }
            if self.prov.0 != 0 {
                let _ = NCryptFreeObject(NCRYPT_HANDLE(self.prov.0));
            }
        }
    }
}

fn encode(kind: PCSTR, info: *const std::ffi::c_void) -> io::Result<Vec<u8>> {
    let mut len = 0u32;
    // SAFETY: `info` points at the structure `kind` names; the buffer is sized by the first call.
    unsafe {
        CryptEncodeObjectEx(ENCODING, kind, info, CRYPT_ENCODE_OBJECT_FLAGS(0), None, None, &mut len)
            .map_err(|e| err("encoding a certificate extension", e))?;
        let mut buf = vec![0u8; len as usize];
        CryptEncodeObjectEx(
            ENCODING,
            kind,
            info,
            CRYPT_ENCODE_OBJECT_FLAGS(0),
            None,
            Some(buf.as_mut_ptr().cast()),
            &mut len,
        )
        .map_err(|e| err("encoding a certificate extension", e))?;
        buf.truncate(len as usize);
        Ok(buf)
    }
}

/// `Protect-BridgeDll`: makes the certificate, trusts it on this PC, signs every file in `targets` (the DLL
/// first), deletes the private key whatever happened, then checks each file's signature is Valid. Returns the
/// certificate's thumbprint. The last install's certificate stays until the caller has put the files in place
/// ([`remove_certificates_but`]): until then WoW loads the DLL that one signed.
pub fn sign_and_trust(targets: &[&Path]) -> io::Result<String> {
    remove_leftover_keys();
    let container = format!(
        "{KEY_NAME}{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis())
    );
    let container_w = HSTRING::from(container.as_str());
    let mut key = Key {
        prov: NCRYPT_PROV_HANDLE::default(),
        key: NCRYPT_KEY_HANDLE::default(),
    };
    // SAFETY: the handles are owned by `key`; every buffer outlives the call that reads it.
    unsafe {
        NCryptOpenStorageProvider(&mut key.prov, MS_KEY_STORAGE_PROVIDER, 0)
            .map_err(|e| err("opening the key store", e))?;
        NCryptCreatePersistedKey(
            key.prov,
            &mut key.key,
            BCRYPT_RSA_ALGORITHM,
            &container_w,
            CERT_KEY_SPEC(0),
            NCRYPT_MACHINE_KEY_FLAG,
        )
        .map_err(|e| err("making the signing key", e))?;
        NCryptSetProperty(
            NCRYPT_HANDLE(key.key.0),
            NCRYPT_LENGTH_PROPERTY,
            &3072u32.to_le_bytes(),
            NCRYPT_FLAGS(0),
        )
        .map_err(|e| err("setting the key's length", e))?;
        // Not exportable: the key never leaves the machine's store
        NCryptSetProperty(
            NCRYPT_HANDLE(key.key.0),
            NCRYPT_EXPORT_POLICY_PROPERTY,
            &0u32.to_le_bytes(),
            NCRYPT_FLAGS(0),
        )
        .map_err(|e| err("setting the key's export policy", e))?;
        NCryptFinalizeKey(key.key, NCRYPT_FLAGS(0)).map_err(|e| err("finishing the signing key", e))?;
    }
    let cert = self_signed(&key, &container)?;
    let thumb = thumbprint(cert.0);
    if thumb.len() != 40 {
        return Err(io::Error::other(
            "Windows could not identify the new signing certificate.",
        ));
    }
    let result = trust_and_sign(&cert, targets);
    drop(key); // the private key goes whatever happened
    // A failure can follow the first store insertion or the first signed
    // file. The installer has no thumbprint yet. Undo only this new trust.
    if let Err(error) = result.and_then(|()| verify_targets(targets, &thumb)) {
        remove_new_certificate(&thumb);
        return Err(error);
    }
    Ok(thumb)
}

fn verify_targets(targets: &[&Path], thumb: &str) -> io::Result<()> {
    for t in targets {
        let mut facts = crate::win::checks::signature(t);
        let from = Instant::now();
        let ours = |facts: &crate::checks::SignatureFacts| {
            facts.trust.valid() && facts.signer.as_ref().is_some_and(|signer| signer.thumbprint == thumb)
        };
        while !ours(&facts) && from.elapsed() < NOTICED {
            std::thread::sleep(Duration::from_millis(50));
            facts = crate::win::checks::signature(t);
        }
        if !ours(&facts) {
            let (status, msg) = facts.trust.status();
            return Err(io::Error::other(format!(
                "{} could not be verified with the new certificate ({status} {msg})",
                t.display()
            )));
        }
    }
    Ok(())
}

fn self_signed(key: &Key, container: &str) -> io::Result<Cert> {
    // The subject
    let subject_w = HSTRING::from(format!("CN=\"{}\"", CERT_SUBJECT.trim_start_matches("CN=")));
    let mut len = 0u32;
    // SAFETY: the string outlives the calls; the buffer is sized by the first.
    let subject = unsafe {
        CertStrToNameW(
            ENCODING,
            &subject_w,
            CERT_STRING_TYPE(CERT_X500_NAME_STR.0),
            None,
            None,
            &mut len,
            None,
        )
        .map_err(|e| err("encoding the certificate's name", e))?;
        let mut buf = vec![0u8; len as usize];
        CertStrToNameW(
            ENCODING,
            &subject_w,
            CERT_STRING_TYPE(CERT_X500_NAME_STR.0),
            None,
            Some(buf.as_mut_ptr()),
            &mut len,
            None,
        )
        .map_err(|e| err("encoding the certificate's name", e))?;
        buf.truncate(len as usize);
        buf
    };
    // Code signing only (EKU 1.3.6.1.5.5.7.3.3), digital signature (key usage)
    let mut code_signing = *b"1.3.6.1.5.5.7.3.3\0";
    let mut usages = [PSTR(code_signing.as_mut_ptr())];
    let eku = CTL_USAGE {
        cUsageIdentifier: 1,
        rgpszUsageIdentifier: usages.as_mut_ptr(),
    };
    let eku_bytes = encode(X509_ENHANCED_KEY_USAGE, (&raw const eku).cast())?;
    let mut ku_bits = [0x80u8];
    let ku = CRYPT_BIT_BLOB {
        cbData: 1,
        pbData: ku_bits.as_mut_ptr(),
        cUnusedBits: 7,
    };
    let ku_bytes = encode(X509_KEY_USAGE, (&raw const ku).cast())?;
    let mut eku_oid = *b"2.5.29.37\0";
    let mut ku_oid = *b"2.5.29.15\0";
    let mut exts = [
        CERT_EXTENSION {
            pszObjId: PSTR(eku_oid.as_mut_ptr()),
            fCritical: false.into(),
            Value: CRYPT_INTEGER_BLOB {
                cbData: eku_bytes.len() as u32,
                pbData: eku_bytes.as_ptr().cast_mut(),
            },
        },
        CERT_EXTENSION {
            pszObjId: PSTR(ku_oid.as_mut_ptr()),
            fCritical: true.into(),
            Value: CRYPT_INTEGER_BLOB {
                cbData: ku_bytes.len() as u32,
                pbData: ku_bytes.as_ptr().cast_mut(),
            },
        },
    ];
    let extensions = CERT_EXTENSIONS {
        cExtension: exts.len() as u32,
        rgExtension: exts.as_mut_ptr(),
    };
    let mut sha256_rsa = *b"1.2.840.113549.1.1.11\0";
    let alg = CRYPT_ALGORITHM_IDENTIFIER {
        pszObjId: PSTR(sha256_rsa.as_mut_ptr()),
        Parameters: CRYPT_INTEGER_BLOB::default(),
    };
    let mut container_w: Vec<u16> = container.encode_utf16().chain([0]).collect();
    let mut provider_w: Vec<u16> = "Microsoft Software Key Storage Provider"
        .encode_utf16()
        .chain([0])
        .collect();
    let prov_info = CRYPT_KEY_PROV_INFO {
        pwszContainerName: PWSTR(container_w.as_mut_ptr()),
        pwszProvName: PWSTR(provider_w.as_mut_ptr()),
        dwProvType: 0,
        dwFlags: CRYPT_KEY_FLAGS(NCRYPT_MACHINE_KEY_FLAG.0),
        cProvParam: 0,
        rgProvParam: std::ptr::null_mut(),
        dwKeySpec: 0,
    };
    // SAFETY: GetSystemTime fills the structure.
    let mut start = unsafe { GetSystemTime() };
    let mut end = start;
    end.wYear += 30;
    // 29 February thirty years on may not exist (2058 is no leap year): the 28th then
    if end.wMonth == 2 && end.wDay == 29 {
        end.wDay = 28;
    }
    // A day back, so a clock a little behind does not make it "not yet valid"
    start = day_before(start);
    let blob = CRYPT_INTEGER_BLOB {
        cbData: subject.len() as u32,
        pbData: subject.as_ptr().cast_mut(),
    };
    // SAFETY: every pointer refers to a value that outlives the call; the context returned is owned by `Cert`.
    let ctx = unsafe {
        CertCreateSelfSignCertificate(
            Some(HCRYPTPROV_OR_NCRYPT_KEY_HANDLE(key.key.0)),
            &blob,
            CERT_CREATE_SELFSIGN_FLAGS(0),
            Some(&prov_info),
            Some(&alg),
            Some(&start),
            Some(&end),
            Some(&extensions),
        )
    };
    if ctx.is_null() {
        // SAFETY: reads this thread's last error.
        let e = unsafe { GetLastError() };
        return Err(io::Error::other(format!(
            "making the signing certificate failed ({e:?})"
        )));
    }
    Ok(Cert(ctx))
}

fn day_before(t: SYSTEMTIME) -> SYSTEMTIME {
    let mut s = t;
    if s.wDay > 1 {
        s.wDay -= 1;
    } else if s.wHour > 0 {
        s.wHour = 0; // the first of the month: midnight is early enough
    }
    s
}

fn trust_and_sign(cert: &Cert, targets: &[&Path]) -> io::Result<()> {
    // SAFETY: the context is valid while `cert` lives; its encoded bytes are copied into each store.
    let encoded = unsafe { std::slice::from_raw_parts((*cert.0).pbCertEncoded, (*cert.0).cbCertEncoded as usize) };
    for name in ["Root", "TrustedPublisher"] {
        let store = open_store(name, true)?;
        // Trusted from its bytes in memory: the public certificate only, never a file another program could swap
        // SAFETY: the bytes outlive the call.
        unsafe {
            CertAddEncodedCertificateToStore(Some(store.0), ENCODING, encoded, CERT_STORE_ADD_REPLACE_EXISTING, None)
        }
        .map_err(|e| err(&format!("trusting the certificate in LocalMachine\\{name}"), e))?;
    }
    for t in targets {
        sign_file(cert, t)?;
    }
    Ok(())
}

fn sign_file(cert: &Cert, path: &Path) -> io::Result<()> {
    let name = HSTRING::from(path.as_os_str());
    let mut file = SIGNER_FILE_INFO {
        cbSize: size_of::<SIGNER_FILE_INFO>() as u32,
        pwszFileName: PCWSTR(name.as_ptr()),
        ..Default::default()
    };
    let mut index = 0u32;
    let subject = SIGNER_SUBJECT_INFO {
        cbSize: size_of::<SIGNER_SUBJECT_INFO>() as u32,
        pdwIndex: &mut index,
        dwSubjectChoice: SIGNER_SUBJECT_FILE,
        Anonymous: SIGNER_SUBJECT_INFO_0 {
            pSignerFileInfo: &mut file,
        },
    };
    let mut store_info = SIGNER_CERT_STORE_INFO {
        cbSize: size_of::<SIGNER_CERT_STORE_INFO>() as u32,
        pSigningCert: cert.0,
        dwCertPolicy: SIGNER_CERT_POLICY_CHAIN,
        hCertStore: HCERTSTORE::default(),
    };
    let signer = SIGNER_CERT {
        cbSize: size_of::<SIGNER_CERT>() as u32,
        dwCertChoice: SIGNER_CERT_STORE,
        Anonymous: SIGNER_CERT_0 {
            pCertStoreInfo: &mut store_info,
        },
        hwnd: Default::default(),
    };
    let mut authcode = SIGNER_ATTR_AUTHCODE {
        cbSize: size_of::<SIGNER_ATTR_AUTHCODE>() as u32,
        fCommercial: false.into(),
        fIndividual: true.into(),
        pwszName: PCWSTR::null(),
        pwszInfo: PCWSTR::null(),
    };
    let info = SIGNER_SIGNATURE_INFO {
        cbSize: size_of::<SIGNER_SIGNATURE_INFO>() as u32,
        algidHash: CALG_SHA_256,
        dwAttrChoice: SIGNER_AUTHCODE_ATTR,
        Anonymous: SIGNER_SIGNATURE_INFO_0 {
            pAttrAuthcode: &mut authcode,
        },
        psAuthenticated: std::ptr::null_mut(),
        psUnauthenticated: std::ptr::null_mut(),
    };
    // SAFETY: every structure points at values that outlive the call; the context returned is freed.
    unsafe {
        let ctx = SignerSignEx(
            SIGNER_SIGN_FLAGS(0),
            &subject,
            &signer,
            &info,
            None,
            PCWSTR::null(),
            None,
            None,
        )
        .map_err(|e| err(&format!("signing {}", path.display()), e))?;
        if !ctx.is_null() {
            let _ = SignerFreeSignerContext(ctx);
        }
    }
    Ok(())
}

/// Signing keys an earlier install made but could not delete (its window was closed while it signed): every machine
/// key whose name starts with [`KEY_NAME`] goes.
fn remove_leftover_keys() {
    use windows::Win32::Security::Cryptography::{NCryptEnumKeys, NCryptFreeBuffer, NCryptKeyName};
    let mut prov = NCRYPT_PROV_HANDLE::default();
    // SAFETY: the provider, each name buffer and the enumeration state are freed here.
    unsafe {
        if NCryptOpenStorageProvider(&mut prov, MS_KEY_STORAGE_PROVIDER, 0).is_err() {
            return;
        }
        let mut names = Vec::new();
        let mut state: *mut std::ffi::c_void = std::ptr::null_mut();
        loop {
            let mut name: *mut NCryptKeyName = std::ptr::null_mut();
            if NCryptEnumKeys(prov, PCWSTR::null(), &mut name, &mut state, NCRYPT_MACHINE_KEY_FLAG).is_err()
                || name.is_null()
            {
                break;
            }
            if let Ok(n) = (*name).pszName.to_string()
                && n.starts_with(KEY_NAME)
            {
                names.push(n);
            }
            let _ = NCryptFreeBuffer(name.cast());
        }
        if !state.is_null() {
            let _ = NCryptFreeBuffer(state);
        }
        for n in names {
            let mut key = NCRYPT_KEY_HANDLE::default();
            if NCryptOpenKey(
                prov,
                &mut key,
                &HSTRING::from(n.as_str()),
                CERT_KEY_SPEC(0),
                NCRYPT_MACHINE_KEY_FLAG,
            )
            .is_ok()
            {
                let _ = NCryptDeleteKey(key, 0);
            }
        }
        let _ = NCryptFreeObject(NCRYPT_HANDLE(prov.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_subject_reads_with_or_without_quotes() {
        assert!(is_ours("CN=Kafka TTS voice (signed on this PC only)"));
        assert!(is_ours("CN=\"Kafka TTS voice (signed on this PC only)\""));
        assert!(!is_ours("CN=Someone else"));
    }

    /// Signs a copy of a system exe, checks Windows trusts it, then removes the certificate: needs administrator
    /// rights (CI's runner has them); skipped on a plain account.
    #[test]
    fn signs_a_file_this_pc_then_trusts() {
        let dir = std::env::temp_dir().join(format!("kafka-sign-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("signed-copy.exe");
        let next = dir.join("signed-by-the-next-install.exe");
        for t in [&target, &next] {
            std::fs::copy(r"C:\Windows\System32\where.exe", t).unwrap();
        }
        let signed = |file: &Path| crate::install::rules::carries_signature(&std::fs::read(file).unwrap());
        assert!(!signed(&target) && !this_exe_is_signed());
        match sign_and_trust(&[&target]) {
            Ok(thumb) => {
                assert!(signed(&target));
                assert_eq!(thumb.len(), 40, "{thumb}");
                let facts = crate::win::checks::signature(&target);
                assert!(facts.trust.valid(), "{:?}", facts.trust.status());
                let signer = facts.signer.expect("a signer");
                assert!(signer.in_root && signer.in_trusted_publisher, "{signer:?}");
                assert_eq!(signer.thumbprint, thumb);
                // The next install signs its files while the last one's are still in use, and still valid
                let valid = |t: &Path| crate::win::checks::signature(t).trust.valid();
                // An interrupted upgrade can sign its first target
                // before it discovers the missing second one.
                let snapshot = || {
                    let entries = std::cell::RefCell::new(Vec::new());
                    remove_matching(|hash| {
                        entries.borrow_mut().push(hash.to_owned());
                        false
                    });
                    let mut result = entries.into_inner();
                    result.sort();
                    result
                };
                let before = snapshot();
                let interrupted = dir.join("interrupted.exe");
                std::fs::copy(&next, &interrupted).unwrap();
                assert!(sign_and_trust(&[&interrupted, &dir.join("missing.exe")]).is_err());
                assert!(signed(&interrupted));
                assert!(valid(&target));
                assert_eq!(snapshot(), before, "a failed signing changed machine trust");
                let second = sign_and_trust(&[&next]).unwrap();
                assert!(second != thumb && valid(&target) && valid(&next));
                assert!(remove_certificates_but(&second) >= 2);
                let from = Instant::now();
                while valid(&target) && from.elapsed() < NOTICED {
                    std::thread::sleep(Duration::from_millis(50));
                }
                assert!(
                    !valid(&target),
                    "still trusted {:?} after its certificate went",
                    from.elapsed()
                );
                assert!(
                    valid(&next),
                    "the next install's file went with the last one's certificate"
                );
                assert!(remove_certificates() >= 2);
                assert_eq!(remove_certificates(), 0);
            }
            Err(e) if e.to_string().contains("ccess") => eprintln!("not an administrator: skipped ({e})"),
            Err(e) => panic!("{e}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
