//! The kit's scheduled tasks through Task Scheduler's COM API (`Register-ScheduledTask`, `Get-ScheduledTask`,
//! `Stop-ScheduledTask`, `Unregister-ScheduledTask`, `Start-ScheduledTask`), registered from XML in memory,
//! never from a file; and the Start menu shortcuts through `IShellLinkW` with the app's AppUserModelID
//! (`New-AppShortcut`, `Set-ShortcutAppId`, `Get-ShortcutAppId`).

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile,
    STGM_READ,
};
use windows::Win32::System::TaskScheduler::{
    IRegisteredTask, ITaskFolder, ITaskService, TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN, TaskScheduler,
};
use windows::Win32::System::Variant::{VARIANT, VT_LPWSTR};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{IShellLinkW, SHStrDupW, ShellLink};
use windows::core::{BSTR, HSTRING, Interface};

use super::sys;

fn err(e: windows::core::Error) -> io::Error {
    io::Error::other(e.message())
}

/// COM for this thread while the value lives (single-threaded apartment, as the shell's objects want).
pub struct Com(bool);

impl Com {
    pub fn init() -> Com {
        // SAFETY: balanced by CoUninitialize when it succeeded.
        Com(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: CoInitializeEx succeeded on this thread.
            unsafe { CoUninitialize() };
        }
    }
}

fn root() -> io::Result<(Com, ITaskFolder)> {
    let com = Com::init();
    // SAFETY: COM is initialised on this thread; the interfaces are released when dropped.
    unsafe {
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER).map_err(err)?;
        let none = VARIANT::default();
        service.Connect(&none, &none, &none, &none).map_err(err)?;
        let folder = service.GetFolder(&BSTR::from("\\")).map_err(err)?;
        Ok((com, folder))
    }
}

fn task(folder: &ITaskFolder, name: &str) -> Option<IRegisteredTask> {
    // SAFETY: a COM call on an initialised interface.
    unsafe { folder.GetTask(&BSTR::from(name)).ok() }
}

/// `Register-ScheduledTask -Force`: the task from its XML, run as `user` with their interactive token (never a
/// stored password), replacing one of that name.
pub fn register_task(name: &str, xml: &str, user: &str) -> io::Result<()> {
    let (_com, folder) = root()?;
    let none = VARIANT::default();
    // SAFETY: COM calls on initialised interfaces; the BSTRs and VARIANTs outlive them.
    unsafe {
        folder
            .RegisterTask(
                &BSTR::from(name),
                &BSTR::from(xml),
                TASK_CREATE_OR_UPDATE.0,
                &VARIANT::from(user),
                &none,
                TASK_LOGON_INTERACTIVE_TOKEN,
                &none,
            )
            .map(|_| ())
            .map_err(err)
    }
}

/// Whether a task of that name is registered.
pub fn task_exists(name: &str) -> bool {
    root().is_ok_and(|(_c, f)| task(&f, name).is_some())
}

/// Whether a task is on (`None` when there is no such task): the player can turn one off in Windows' own lists.
pub fn task_enabled(name: &str) -> Option<bool> {
    let (_c, f) = root().ok()?;
    // SAFETY: a COM call on an initialised interface.
    unsafe { task(&f, name)?.Enabled().ok().map(|on| on.as_bool()) }
}

/// The task's XML as Task Scheduler holds it (`None` when there is no such task).
pub fn task_xml(name: &str) -> Option<String> {
    let (_c, f) = root().ok()?;
    // SAFETY: a COM call on an initialised interface.
    unsafe { task(&f, name)?.Xml().ok().map(|b| b.to_string()) }
}

/// `Stop-ScheduledTask`: ends every running instance (none running is fine).
pub fn stop_task(name: &str) {
    if let Ok((_c, f)) = root()
        && let Some(t) = task(&f, name)
    {
        // SAFETY: a COM call on an initialised interface.
        let _ = unsafe { t.Stop(0) };
    }
}

/// `Start-ScheduledTask`.
pub fn run_task(name: &str) -> io::Result<()> {
    let (_c, f) = root()?;
    let t = task(&f, name).ok_or_else(|| io::Error::other(format!("there is no scheduled task '{name}'")))?;
    // SAFETY: a COM call on an initialised interface.
    unsafe { t.Run(&VARIANT::default()) }.map(|_| ()).map_err(err)
}

/// The exit code of the task's last run once that has ended (`None`: not yet, or there is no such task).
pub fn task_ended(name: &str) -> Option<i32> {
    let (_c, f) = root().ok()?;
    let t = task(&f, name)?;
    // SAFETY: COM calls on an initialised interface.
    let (state, result) = unsafe { (t.State().ok()?, t.LastTaskResult().ok()?) };
    crate::install::rules::task_ended(state.0, result)
}

/// `Unregister-ScheduledTask` after `Stop-ScheduledTask`. A task that is not there is fine.
pub fn delete_task(name: &str) -> io::Result<()> {
    let (_c, f) = root()?;
    let Some(t) = task(&f, name) else { return Ok(()) };
    // SAFETY: COM calls on initialised interfaces.
    unsafe {
        let _ = t.Stop(0);
        f.DeleteTask(&BSTR::from(name), 0).map_err(err)
    }
}

/// The values of an element in a task's XML (`<WorkingDirectory>`, `<Command>`), unescaped.
pub fn xml_values(xml: &str, element: &str) -> Vec<String> {
    let open = format!("<{element}>");
    let close = format!("</{element}>");
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(a) = rest.find(&open) {
        let after = &rest[a + open.len()..];
        let Some(b) = after.find(&close) else { break };
        out.push(
            after[..b]
                .replace("&quot;", "\"")
                .replace("&apos;", "'")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&amp;", "&"),
        );
        rest = &after[b + close.len()..];
    }
    out
}

// ---- Shortcuts ---------------------------------------------------------------------------------------

/// `System.AppUserModel.ID`.
const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: windows::core::GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 5,
};

/// A shortcut to make.
#[derive(Debug, Clone, Default)]
pub struct Shortcut<'a> {
    pub target: &'a str,
    pub arguments: &'a str,
    pub working_dir: &'a str,
    pub description: &'a str,
    /// `path,index`.
    pub icon: Option<(&'a str, i32)>,
    pub app_id: Option<&'a str>,
}

/// A text as the value of a property whose type is a string (`VT_LPWSTR`, which the AppUserModelID is; common.ps1's
/// `Set-ShortcutAppId` writes the same). `PROPVARIANT::from` makes a `VT_BSTR`, which a reader may take for no id.
fn text_value(text: &str) -> windows::core::Result<PROPVARIANT> {
    // SAFETY: the copy is made for the value, which frees it when it is dropped (`PropVariantClear`).
    unsafe {
        let copy = SHStrDupW(&HSTRING::from(text))?;
        let mut value = PROPVARIANT::default();
        let inner = &mut *value.Anonymous.Anonymous;
        inner.vt = VT_LPWSTR;
        inner.Anonymous.pwszVal = copy;
        Ok(value)
    }
}

/// Makes (or replaces) a `.lnk`, with the AppUserModelID when given, so Windows shows the app's window as this
/// entry. Beside its place first ([`new_beside`]), then in it: Windows empties a shortcut before it writes it, and an install
/// that ended just then left an entry that opens nothing.
pub fn save_shortcut(lnk: &Path, s: &Shortcut<'_>) -> io::Result<()> {
    let new = new_beside(lnk);
    sys::remove_tree(&new)?;
    let saved = write_shortcut(&new, s).and_then(|()| {
        let _ = sys::flush_file(&new);
        // A program that reads the old one (Explorer, the search index) may let nobody replace it meanwhile
        let from = Instant::now();
        loop {
            match sys::replace_file(&new, lnk) {
                Err(_) if from.elapsed() < Duration::from_secs(3) => std::thread::sleep(Duration::from_millis(50)),
                done => return done,
            }
        }
    });
    if saved.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    saved
}

/// Where a shortcut is made before it takes its place. No entry of the Start menu has such a name.
pub fn new_beside(lnk: &Path) -> PathBuf {
    let mut new = lnk.as_os_str().to_owned();
    new.push(".new");
    PathBuf::from(new)
}

fn write_shortcut(lnk: &Path, s: &Shortcut<'_>) -> io::Result<()> {
    let _com = Com::init();
    // SAFETY: COM is initialised; the interfaces are released when dropped; the strings outlive the calls.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(err)?;
        link.SetPath(&HSTRING::from(s.target)).map_err(err)?;
        link.SetArguments(&HSTRING::from(s.arguments)).map_err(err)?;
        link.SetWorkingDirectory(&HSTRING::from(s.working_dir)).map_err(err)?;
        link.SetDescription(&HSTRING::from(s.description)).map_err(err)?;
        if let Some((icon, index)) = s.icon {
            link.SetIconLocation(&HSTRING::from(icon), index).map_err(err)?;
        }
        if let Some(id) = s.app_id {
            let store: IPropertyStore = link.cast().map_err(err)?;
            store
                .SetValue(&PKEY_APP_USER_MODEL_ID, &text_value(id).map_err(err)?)
                .map_err(err)?;
            store.Commit().map_err(err)?;
        }
        let file: IPersistFile = link.cast().map_err(err)?;
        file.Save(&HSTRING::from(lnk.as_os_str()), true).map_err(err)
    }
}

/// A shortcut's target, arguments and AppUserModelID (tests and the migration's checks).
pub fn read_shortcut(lnk: &Path) -> io::Result<(String, String, Option<String>)> {
    let _com = Com::init();
    // SAFETY: as in `write_shortcut`; the buffers are sized for the calls.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(err)?;
        let file: IPersistFile = link.cast().map_err(err)?;
        file.Load(&HSTRING::from(lnk.as_os_str()), STGM_READ).map_err(err)?;
        let mut target = [0u16; 1024];
        link.GetPath(&mut target, std::ptr::null_mut(), 0).map_err(err)?;
        let mut args = [0u16; 1024];
        link.GetArguments(&mut args).map_err(err)?;
        let s = |b: &[u16]| String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]);
        let store: IPropertyStore = link.cast().map_err(err)?;
        let id = store
            .GetValue(&PKEY_APP_USER_MODEL_ID)
            .ok()
            .map(|v| v.to_string())
            .filter(|v| !v.is_empty());
        Ok((s(&target), s(&args), id))
    }
}

/// Opens a file, folder, page or shortcut as the signed-in user (not as administrator), through Explorer,
/// which hands it to the running desktop (`Open-AsUser`, `Start-VoiceStudio`).
pub fn open_as_user(target: &str) -> io::Result<()> {
    let explorer = sys::windows_dir() + r"\explorer.exe";
    std::process::Command::new(explorer).arg(target).spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_values_are_found_and_unescaped() {
        let x = "<Exec><Command>C:\\a&amp;b\\p.exe</Command><WorkingDirectory>&quot;C:\\K&quot;</WorkingDirectory></Exec>\
                 <Exec><WorkingDirectory>D:\\</WorkingDirectory></Exec>";
        assert_eq!(xml_values(x, "Command"), vec!["C:\\a&b\\p.exe".to_string()]);
        assert_eq!(
            xml_values(x, "WorkingDirectory"),
            vec!["\"C:\\K\"".to_string(), "D:\\".to_string()]
        );
    }

    #[test]
    fn a_task_registers_runs_and_goes() {
        let name = "KafkaTTS R3 unit test";
        let user = std::env::var("USERNAME").unwrap_or_default();
        let domain = std::env::var("USERDOMAIN").unwrap_or_default();
        let who = format!("{domain}\\{user}");
        let spec = crate::install::rules::TaskSpec {
            description: "unit test".into(),
            user: who.clone(),
            command: r"C:\Windows\System32\cmd.exe".into(),
            arguments: "/d /c exit 7".into(),
            working_dir: r"C:\Windows".into(),
            at_logon: false,
            priority: 7,
            restart_on_failure: false,
        };
        // Registering needs administrator rights (CI's runner has them); a plain account skips the test.
        if register_task(name, &spec.xml(), &who).is_err() {
            eprintln!("not an administrator: skipped");
            return;
        }
        assert!(task_exists(name));
        let xml = task_xml(name).unwrap();
        assert_eq!(xml_values(&xml, "Arguments"), vec!["/d /c exit 7".to_string()]);
        assert!(!xml.contains("<LogonTrigger>"));
        delete_task(name).unwrap();
        assert!(!task_exists(name));
        delete_task(name).unwrap();
    }

    #[test]
    fn a_shortcut_carries_its_target_and_app_id() {
        let dir = std::env::temp_dir().join(format!("kafka-lnk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let lnk = dir.join("Koaxia TTS.lnk");
        let target = r"C:\Windows\System32\notepad.exe";
        save_shortcut(
            &lnk,
            &Shortcut {
                target,
                working_dir: r"C:\Windows",
                description: "test",
                app_id: Some("TJX.TrueKafkaTTS.VoiceStudio"),
                ..Default::default()
            },
        )
        .unwrap();
        let (t, a, id) = read_shortcut(&lnk).unwrap();
        assert!(t.eq_ignore_ascii_case(target), "{t}");
        assert_eq!(a, "");
        assert_eq!(id.as_deref(), Some("TJX.TrueKafkaTTS.VoiceStudio"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Its window closed, or the power gone, while it is written: the old entry is whole until the new one is.
    #[test]
    fn a_shortcut_is_replaced_whole_never_written_over() {
        use std::io::Read as _;
        use std::os::windows::fs::OpenOptionsExt as _;
        let dir = std::env::temp_dir().join(format!("kafka-lnk-whole-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let lnk = dir.join("Koaxia TTS.lnk");
        let to = |target| Shortcut {
            target,
            working_dir: r"C:\Windows",
            ..Default::default()
        };
        save_shortcut(&lnk, &to(r"C:\Windows\System32\notepad.exe")).unwrap();
        let was = std::fs::read(&lnk).unwrap();
        // Open as the search index has it: this reads what is in that file, whatever has its name by then
        let mut old = std::fs::File::open(&lnk).unwrap();
        save_shortcut(&lnk, &to(r"C:\Windows\System32\where.exe")).unwrap();
        let mut still = Vec::new();
        old.read_to_end(&mut still).unwrap();
        assert!(
            still == was,
            "the old entry was written over ({} bytes, {} before)",
            still.len(),
            was.len()
        );
        let (target, _, _) = read_shortcut(&lnk).unwrap();
        assert!(
            target.eq_ignore_ascii_case(r"C:\Windows\System32\where.exe"),
            "{target}"
        );
        // One that somebody reads, and lets nobody replace meanwhile, is waited for
        let reading = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(3) // FILE_SHARE_READ | FILE_SHARE_WRITE
            .open(&lnk)
            .unwrap();
        let reader = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(reading);
        });
        save_shortcut(&lnk, &to(r"C:\Windows\System32\notepad.exe")).unwrap();
        reader.join().unwrap();
        assert!(read_shortcut(&lnk).unwrap().0.ends_with("notepad.exe"));
        let left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|f| f.unwrap().file_name())
            .collect();
        assert_eq!(left, ["Koaxia TTS.lnk"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
