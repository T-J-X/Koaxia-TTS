//! The installer's window (`--setup`), the Windows side: what the Setup screen says of this PC, the folder picker, the
//! installer it starts, and following it. It runs as the player: everything here only looks, except the one program it
//! starts, which Windows asks about. The installer checks each choice again by its own rules.

use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, IShellItem,
    SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use windows::core::{HRESULT, HSTRING, w};
use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, GetLastError};
use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
use windows_sys::Win32::System::Threading::{EVENT_MODIFY_STATE, OpenEventW, OpenMutexW, SetEvent};

use super::install::{console, run, steps, sys};
use super::{OwnedHandle, elevate, front, hardware, settings, sysstats, wide, wow};
use crate::install::folder;
use crate::install::names::{APP_EXE, INSTALL_MUTEX, LEGACY_APP_EXES};
use crate::install::options::{EXIT_CANCELLED, EXIT_FAILED};
use crate::setup::choices::{self, Drive, Folder, Layout, SetupOptions};
use crate::setup::probes::{self, Info};
use crate::setup::progress;

/// `GetDriveTypeW`'s answer for a disk that stays in the PC.
const DRIVE_FIXED: u32 = 3;
/// The `SYNCHRONIZE` right: enough to ask whether a mutex is there.
const SYNCHRONIZE: u32 = 0x0010_0000;
/// Of the log, at most this much from its end is read.
const LOG_END: u64 = 64 << 10;

// ---- The Setup screen -------------------------------------------------------------------------------------

/// What the window opens with. In an update only the kit version and layout are shown.
pub fn info(o: &SetupOptions, layout: Layout) -> Info {
    let version = std::fs::read_to_string(Path::new(&o.kit).join("kit-version.txt")).unwrap_or_default();
    let pf = sys::program_files();
    let named = steps::registered_dir();
    let registered = folder::registered_here(named.as_deref(), sys::drive_there);
    let dir = folder::resolve_install_dir(None, registered, &pf);
    let installed = registered.is_some_and(|d| Path::new(d).join(APP_EXE).is_file());
    let gpu = if layout.is_native() {
        probes::native_voice()
    } else {
        let cards: Vec<String> = sysstats::adapters()
            .unwrap_or_default()
            .into_iter()
            .map(|a| a.name)
            .collect();
        probes::gpu(&cards)
    };
    let (folder, drives) = folder_choice(&dir, layout);
    Info {
        version: probes::version(&version),
        native: layout.is_native(),
        asks: o.watch.is_none(),
        installed,
        gpu,
        wow: probes::wow(&crate::wow::detect(&wow::roots())),
        folder,
        drives,
        name: settings::player_name().unwrap_or_default(),
        start_with_windows: steps::start_with_windows().unwrap_or(true),
    }
}

/// The chosen drive and any alternatives. Native kits never count on deleting older files.
/// A missing estimate leaves the disk requirement to the installer's full inventory check.
pub fn folder_choice(path: &str, layout: Layout) -> (Folder, Vec<Drive>) {
    let (comes_free, need_gb, other_gb) = match layout {
        Layout::Native { need_gb } => (0, need_gb.unwrap_or(0), need_gb.unwrap_or(0)),
        Layout::Alpha { fast } => {
            let registered = steps::registered_dir();
            let earlier = steps::earlier_kit_folders(path, registered.as_deref());
            let room = steps::room_for(path, &earlier, fast);
            (
                room.comes_free,
                room.needs_gb,
                crate::install::rules::install_needs_gb(false, false),
            )
        }
    };
    let problem = steps::install_folder_problem(path);
    let free = free_bytes(&folder::path_root(path)).map(|free| (free + comes_free) >> 30);
    let chosen = choices::folder(path, problem.as_deref(), free, need_gb);
    let drives = if chosen.ok {
        Vec::new()
    } else {
        // (nothing of what an install keeps is on another drive)
        choices::drives_with_room(&fixed_drives(), other_gb)
    };
    (chosen, drives)
}

fn free_bytes(root: &str) -> Option<u64> {
    hardware::disk_free(Path::new(root)).ok()
}

/// The disks in this PC with their free GB, `C:\` first. Only NTFS and ReFS: the installer refuses the others.
fn fixed_drives() -> Vec<(String, u64)> {
    (b'A'..=b'Z')
        .map(|letter| format!("{}:\\", char::from(letter)))
        .filter(|root| {
            // SAFETY: a NUL-terminated string that outlives the call.
            let kind = unsafe { GetDriveTypeW(wide(root).as_ptr()) };
            kind == DRIVE_FIXED && matches!(sys::drive_format(root).as_str(), "NTFS" | "ReFS")
        })
        .filter_map(|root| free_bytes(&root).map(|free| (root, free >> 30)))
        .collect()
}

/// Windows' own folder picker over the window `owner`, opened at `from`. The folder the install would go into, or `None`
/// when the player closed it. It blocks, with a message loop: never on the window's own thread.
pub fn pick_folder(owner: isize, from: &str) -> io::Result<Option<String>> {
    // The nearest folder that is there: the install's own is still to be made
    let start = std::iter::once(from.to_string())
        .chain(folder::ancestors(from))
        .find(|d| Path::new(d).is_dir());
    // SAFETY: COM on this thread, let go when it was taken; every interface is used and dropped before that.
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_ok();
        let picked = ask_folder(HWND(owner as *mut _), start.as_deref());
        if com {
            CoUninitialize();
        }
        match picked {
            Ok(path) => {
                let a_kits = Path::new(&path).join(APP_EXE).is_file();
                Ok(Some(choices::install_folder_in(&path, a_kits)))
            }
            Err(e) if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => Ok(None),
            Err(e) => Err(io::Error::other(e.message())),
        }
    }
}

/// # Safety
/// COM is initialised on this thread.
unsafe fn ask_folder(owner: HWND, start: Option<&str>) -> windows::core::Result<String> {
    // SAFETY: COM is there (the caller's); the strings outlive their calls; the path is freed once, after it is read.
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)?;
        dialog.SetTitle(w!("Where to install Koaxia TTS"))?;
        dialog.SetOkButtonLabel(w!("Install here"))?;
        if let Some(start) = start
            && let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(start), None)
        {
            let _ = dialog.SetFolder(&item);
        }
        dialog.Show(Some(owner))?;
        let path = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let text = path.to_string();
        CoTaskMemFree(Some(path.as_ptr().cast()));
        Ok(text?)
    }
}

// ---- The installer ----------------------------------------------------------------------------------------

/// Whether this process may show the window: never as an administrator, and only with WebView2 to draw it.
pub fn can_show() -> bool {
    may_show() && super::webview::runtime_version().is_some()
}

/// Not as an administrator.
pub fn may_show() -> bool {
    !run::is_admin() || test_elevated()
}

/// First thing in `--setup`. Started as an administrator it shows nothing and starts the console installer, from a folder
/// the player's programs can write: it loads DLLs as that installer does, from `System32` only.
pub fn harden() {
    if !may_show() {
        super::install::harden_dll_search();
    }
}

/// Test builds only: the window opens although the test runs as an administrator (CI's runner has nobody else).
#[cfg(feature = "test-hooks")]
fn test_elevated() -> bool {
    std::env::var_os("KAFKA_APP_TEST_SETUP_ELEVATED").is_some()
}

#[cfg(not(feature = "test-hooks"))]
fn test_elevated() -> bool {
    false
}

/// Test builds only: while this file is there, the answer to Windows' question is No.
#[cfg(feature = "test-hooks")]
const TEST_SAYS_NO_ENV: &str = "KAFKA_APP_TEST_SETUP_SAYS_NO";

/// An install's name: 16 letters and digits nobody can guess.
pub fn new_run() -> io::Result<String> {
    let mut bytes = [0u8; 8];
    super::random(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Starts `exe` as the installer. It blocks while Windows asks. `None`: the player said No.
pub fn launch(exe: &Path, params: &str) -> io::Result<Option<Installer>> {
    #[cfg(feature = "test-hooks")]
    if std::env::var_os(TEST_SAYS_NO_ENV).is_some_and(|file| Path::new(&file).exists()) {
        return Ok(None);
    }
    #[cfg(feature = "test-hooks")]
    let params = &format!(
        "{params} {}",
        std::env::var("KAFKA_APP_TEST_INSTALL_ARGS").unwrap_or_default()
    );
    elevate::launch(exe, params).map(|process| process.map(Installer))
}

/// The installer this window started.
pub struct Installer(OwnedHandle);

impl Installer {
    /// Its exit code once it has ended, waited for at most `wait`; `None`: it still runs.
    pub fn ended_within(&self, wait: Duration) -> io::Result<Option<i32>> {
        elevate::ended_within(&self.0, wait.as_millis() as u32)
    }
}

/// The installer in a console window, as it is without this one. Its exit code.
pub fn install_in_console(exe: &Path, o: &SetupOptions) -> i32 {
    match launch(exe, &choices::console_params(&o.kit, o.fast)) {
        Ok(Some(installer)) => loop {
            match installer.ended_within(Duration::from_secs(3600)) {
                Ok(None) => {}
                Ok(Some(code)) => return code,
                Err(_) => return EXIT_FAILED,
            }
        },
        Ok(None) => EXIT_CANCELLED,
        Err(_) => EXIT_FAILED,
    }
}

/// Whether an installer is at work, whoever started it. It only asks: the installer's own claim is never taken.
pub fn installer_there() -> bool {
    let name = wide(INSTALL_MUTEX);
    // SAFETY: a NUL-terminated name; the handle is owned at once. GetLastError right after the call.
    unsafe {
        match OwnedHandle::new(OpenMutexW(SYNCHRONIZE, 0, name.as_ptr())) {
            Some(_) => true,
            // (an administrator's: this process may not even look)
            None => GetLastError() == ERROR_ACCESS_DENIED,
        }
    }
}

/// Asks the install called `run` to stop, which it does only while nothing is changed. `false`: it listens to nobody yet.
/// An error: Windows does not let this window ask it.
pub fn ask_to_cancel(run: &str) -> io::Result<bool> {
    let name = wide(&progress::cancel_event(run));
    // SAFETY: a NUL-terminated name; the handle is owned, and open while it is set. GetLastError right after the call.
    unsafe {
        let Some(event) = OwnedHandle::new(OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr())) else {
            return match GetLastError() {
                ERROR_FILE_NOT_FOUND => Ok(false),
                why => Err(io::Error::from_raw_os_error(why.cast_signed())),
            };
        };
        if SetEvent(event.raw()) == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(true)
}

/// Where the installer says how far it is: a folder only administrators can write.
pub fn progress_file() -> PathBuf {
    console::log_path().with_file_name(progress::FILE)
}

// ---- What the buttons open --------------------------------------------------------------------------------

/// The log's last lines, as text.
pub fn log_end() -> Vec<String> {
    read_end(&console::log_path()).unwrap_or_default()
}

fn read_end(path: &Path) -> io::Result<Vec<String>> {
    let mut file = std::fs::File::open(path)?;
    let from = file.metadata()?.len().saturating_sub(LOG_END);
    file.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::new();
    file.take(LOG_END).read_to_end(&mut bytes)?;
    Ok(progress::log_lines(&String::from_utf8_lossy(&bytes), from > 0))
}

/// The log in Notepad.
pub fn open_log() -> io::Result<()> {
    let log = console::log_path();
    if !log.is_file() {
        return Err(io::Error::other("The installer has not written a log yet."));
    }
    std::process::Command::new(sys::system32("notepad.exe"))
        .arg(log)
        .spawn()
        .map(drop)
}

/// How long the window waits for the app's window to be in front before it goes.
const APP_IN_FRONT: Duration = Duration::from_secs(12);

/// The installed app, from the folder the install registered (which only an administrator writes), opened in front:
/// this window has the foreground to give, and goes once the app has it. `asked`: the player pressed for it; else a game
/// in front keeps its place (`front::open_app`).
pub fn open_app(asked: bool) -> io::Result<front::Opened> {
    let exe = installed_app().ok_or_else(|| io::Error::other("Koaxia TTS is not where it was installed."))?;
    front::open_app(&exe, asked, APP_IN_FRONT)
}

/// The app in the folder the install registered: by today's name, or an earlier kit's (an install that stopped before
/// it put the new one there leaves that one). `None`: there is none for the window to open.
pub fn installed_app() -> Option<PathBuf> {
    let dir = settings::installed_dir()?;
    std::iter::once(APP_EXE)
        .chain(LEGACY_APP_EXES)
        .map(|name| dir.join(name))
        .find(|exe| exe.is_file())
}

/// Whether World of Warcraft is in front: then this window shows without taking its place.
pub fn game_in_front() -> bool {
    front::game_in_front()
}

/// Shows the window `hwnd` in the taskbar only.
pub fn show_behind(hwnd: isize) {
    front::show_behind(hwnd);
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
    use windows_sys::Win32::System::Threading::{CreateEventW, CreateMutexW, WaitForSingleObject};

    #[test]
    fn an_install_gets_a_name_of_its_own() {
        let (a, b) = (new_run().unwrap(), new_run().unwrap());
        assert!(progress::is_run(&a) && progress::is_run(&b) && a != b, "{a} {b}");
    }

    #[test]
    fn cancel_reaches_the_event_of_that_install_alone() {
        let run = new_run().unwrap();
        assert!(!ask_to_cancel(&run).unwrap());
        let name = wide(&progress::cancel_event(&run));
        // SAFETY: a NUL-terminated name; the handle is owned.
        let event = unsafe { OwnedHandle::new(CreateEventW(std::ptr::null(), 1, 0, name.as_ptr())) }.unwrap();
        let set = || unsafe { WaitForSingleObject(event.raw(), 0) == WAIT_OBJECT_0 };
        assert!(!ask_to_cancel(&new_run().unwrap()).unwrap() && !set());
        assert!(ask_to_cancel(&run).unwrap() && set());
    }

    #[test]
    fn asking_for_an_installer_does_not_take_its_place() {
        let name = wide(INSTALL_MUTEX);
        // SAFETY: a NUL-terminated name; the handle is owned.
        let held = unsafe { OwnedHandle::new(CreateMutexW(std::ptr::null(), 0, name.as_ptr())) };
        assert!(installer_there());
        drop(held);
    }

    #[test]
    fn the_setup_screen_knows_this_pc() {
        let o = SetupOptions {
            kit: std::env::temp_dir().display().to_string(),
            fast: false,
            watch: None,
        };
        let info = info(&o, o.layout());
        assert!(
            info.asks && !info.folder.path.is_empty() && !info.gpu.text.is_empty(),
            "{info:?}"
        );
        assert!(fixed_drives().iter().any(|(root, _)| root == r"C:\"));
        let (none, _) = folder_choice(r"Q:\nowhere\Koaxia TTS", o.layout());
        assert!(!none.ok && !none.why.is_empty());
    }

    #[test]
    fn the_native_window_allows_the_processor_on_first_install_and_watch() {
        let mut o = SetupOptions {
            kit: std::env::temp_dir().display().to_string(),
            fast: false,
            watch: None,
        };
        let layout = Layout::Native { need_gb: Some(3) };
        let first = info(&o, layout);
        assert!(first.asks && first.native && first.gpu.ok);
        assert_eq!(first.gpu, probes::native_voice());
        o.watch = Some(new_run().unwrap());
        let update = info(&o, layout);
        assert!(!update.asks && update.native);
        assert_eq!(update.gpu, first.gpu);
    }

    #[test]
    fn a_program_is_followed_to_its_exit_code() {
        if !run::is_admin() {
            return; // (Windows would ask)
        }
        let cmd = sys::system32("cmd.exe");
        let ended = launch(&cmd, "/d /c exit 5").unwrap().unwrap();
        assert_eq!(ended.ended_within(Duration::from_secs(20)).unwrap(), Some(5));
    }

    #[test]
    fn a_long_log_is_read_from_its_end() {
        let file = std::env::temp_dir().join(format!("kafka-setup-log-{}.txt", std::process::id()));
        let text: String = (0..9000).map(|i| format!("line {i}\r\n")).collect();
        std::fs::write(&file, text).unwrap();
        let lines = read_end(&file).unwrap();
        let _ = std::fs::remove_file(&file);
        assert_eq!(lines.last().unwrap(), "line 8999");
        assert!(lines.len() <= 200 && lines.iter().all(|l| l.starts_with("line ")));
    }
}
