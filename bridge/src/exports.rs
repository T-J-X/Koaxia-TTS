//! The DLL's COM entry points: the class factory for this engine's CLSID.

use std::ffi::c_void;
use std::sync::OnceLock;

use windows::Win32::Foundation::{CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_POINTER, S_FALSE};
use windows::Win32::System::Com::{IClassFactory, IClassFactory_Impl};
use windows::core::{BOOL, GUID, HRESULT, IUnknown, Interface, Ref, Result, implement};

use crate::engine::{CLSID_KAFKA_VOICE, Engine};
use crate::log;

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: Ref<IUnknown>, iid: *const GUID, object: *mut *mut c_void) -> Result<()> {
        if object.is_null() || iid.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *object = std::ptr::null_mut() };
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let engine: IUnknown = Engine::new().into();
        unsafe { engine.query(iid, object).ok() }
    }

    fn LockServer(&self, _lock: BOOL) -> Result<()> {
        Ok(())
    }
}

/// This build, by the fingerprint of the source it was built from (build.rs). Not the crate's version, which is never
/// raised and would be taken for the kit's. `tools/bridge_dll.py` finds it in the shipped DLL by this text.
const BUILD: &str = concat!("Kafka voice engine (source ", env!("KAFKA_SAPI_SOURCE"), ")");

/// Logs once which build was loaded, and by which program (not in DllMain: the loader lock is held there).
fn announce() {
    static DONE: OnceLock<()> = OnceLock::new();
    DONE.get_or_init(|| {
        let exe = std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        log::write(&format!("{BUILD} loaded into {exe}"));
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn DllMain(_module: *mut c_void, reason: u32, _reserved: *mut c_void) -> BOOL {
    const DLL_PROCESS_ATTACH: u32 = 1;
    if reason == DLL_PROCESS_ATTACH {
        log::start();
    }
    true.into()
}

/// # Safety
/// Called by COM with valid pointers or null.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllGetClassObject(
    clsid: *const GUID,
    iid: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    if clsid.is_null() || iid.is_null() || object.is_null() {
        return E_POINTER;
    }
    announce();
    unsafe {
        *object = std::ptr::null_mut();
        if *clsid != CLSID_KAFKA_VOICE {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        let factory: IClassFactory = Factory.into();
        factory.query(iid, object)
    }
}

/// Never unloaded once loaded (WoW creates an engine per line; reloading each time is waste).
#[unsafe(no_mangle)]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}
