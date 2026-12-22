//! The app's Download update with `InstallerEngine` `rust`: get-kafka.ps1 steps 1 to 7 without PowerShell. The
//! release the update check chose is downloaded into `%LOCALAPPDATA%\KafkaKit` (Windows' own `curl.exe`, which
//! carries on after a dropped connection), each file checked against its SHA-256, unpacked with Windows' own
//! `tar.exe` and checked against `kit-manifest.txt`; then the kit's own exe is started elevated with
//! `--install --kit <folder>` (it closes this app first). Progress goes to the same `ui\progress.json` the
//! banner's bar reads for get-kafka.ps1 (`kit_progress`).

use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{python, run::file_sha256, sys};
use crate::install::fetch::{self, HashSource, Hashes, Plan};
use crate::install::names::{APP_EXE, PIPER_VOICE, SETTINGS_KEY};
use crate::install::rules;
use crate::update::Channel;

/// `%LOCALAPPDATA%\KafkaKit` (get-kafka.ps1's `$Root`).
fn root() -> io::Result<PathBuf> {
    Ok(PathBuf::from(sys::known_folder(&windows::Win32::UI::Shell::FOLDERID_LocalAppData)?).join("KafkaKit"))
}

/// Windows' own `curl.exe`, without a window: `-q` first (no curlrc of anyone's), https only (redirects too).
fn curl(args: &[&str]) -> (i32, String) {
    use std::os::windows::process::CommandExt;
    let mut all = vec!["-q", "--proto", "=https", "--proto-redir", "=https"];
    all.extend_from_slice(args);
    match std::process::Command::new(sys::system32("curl.exe"))
        .args(&all)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(crate::win::CREATE_NO_WINDOW)
        .output()
    {
        Ok(o) => (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).into_owned(),
        ),
        Err(_) => (-1, String::new()),
    }
}

/// Writes the progress the banner's bar reads (`Set-DownloadHud`).
fn hud(root: &Path, data: Value) {
    let dir = root.join("ui");
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join("progress.json");
    let tmp = dir.join("progress.json.tmp");
    if std::fs::write(&tmp, data.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &file);
    }
}

fn get_text(url: &str) -> io::Result<String> {
    let (code, out) = curl(&[
        "-L",
        "--fail",
        "-sS",
        "--retry",
        "3",
        "--connect-timeout",
        "30",
        "--max-time",
        "120",
        "-H",
        "User-Agent: kafka-kit-installer",
        url,
    ]);
    if code != 0 {
        return Err(io::Error::other(format!(
            "could not read {url} (curl exit code {code})"
        )));
    }
    Ok(out)
}

/// Where a download stands in the whole update, for the bar.
struct Progress<'a> {
    root: &'a Path,
    done: u64,
    total: u64,
    title: String,
}

/// Downloads `url` into `file`, carrying on from a `.partial` left by a stop; checks its SHA-256 when given.
fn download(url: &str, file: &Path, size: u64, sha: Option<&str>, at: &Progress<'_>) -> io::Result<()> {
    let (root, done, total, title) = (at.root, at.done, at.total, at.title.as_str());
    // A file from an earlier try is used only once its SHA-256 is checked again
    if file.is_file() && (size == 0 || std::fs::metadata(file)?.len() == size) {
        match sha {
            Some(want) if file_sha256(file)? != want.to_ascii_uppercase() => {
                let _ = std::fs::remove_file(file);
            }
            _ => return Ok(()),
        }
    }
    let partial = PathBuf::from(format!("{}.partial", file.display()));
    for attempt in 1..=2 {
        hud(
            root,
            json!({ "stage": 2, "doneBytes": done, "totalBytes": total, "partialPath": partial.display().to_string(), "title": title }),
        );
        if size > 0 && std::fs::metadata(&partial).is_ok_and(|m| m.len() > size) {
            let _ = std::fs::remove_file(&partial);
        }
        let p = partial.display().to_string();
        let mut got_before = std::fs::metadata(&partial).map(|m| m.len()).unwrap_or(0);
        for _ in 0..6 {
            let _ = curl(&[
                "-L",
                "--fail",
                "-sS",
                "--retry",
                "5",
                "--retry-delay",
                "5",
                "--connect-timeout",
                "30",
                "--speed-limit",
                "1024",
                "--speed-time",
                "60",
                "-C",
                "-",
                "-H",
                "User-Agent: kafka-kit-installer",
                "-o",
                &p,
                url,
            ]);
            let got = std::fs::metadata(&partial).map(|m| m.len()).unwrap_or(0);
            if size == 0 || got >= size || got <= got_before {
                break;
            }
            got_before = got;
        }
        let got = std::fs::metadata(&partial).map(|m| m.len()).unwrap_or(0);
        if size > 0 && got != size {
            return Err(io::Error::other(format!(
                "the download stopped at {got} of {size} bytes: check the internet connection and try again"
            )));
        }
        if let Some(want) = sha {
            hud(
                root,
                json!({ "stage": 4, "pct": 82, "title": format!("Checking {} (SHA-256)", file.file_name().unwrap_or_default().to_string_lossy()) }),
            );
            if file_sha256(&partial)? != want.to_ascii_uppercase() {
                let _ = std::fs::remove_file(&partial);
                if attempt == 1 {
                    continue;
                }
                return Err(io::Error::other(
                    "the download came down damaged twice (its SHA-256 does not match)",
                ));
            }
        }
        std::fs::rename(&partial, file)?;
        return Ok(());
    }
    Err(io::Error::other("the download did not finish"))
}

/// Unpacks a zip with Windows' `tar.exe` into a fresh folder.
fn unpack(zip: &Path, into: &Path) -> io::Result<()> {
    if into.exists() {
        sys::remove_tree(into)?;
    }
    std::fs::create_dir_all(into)?;
    let (code, _) = python::capture(
        &sys::system32("tar.exe"),
        &["-xf", &zip.display().to_string(), "-C", &into.display().to_string()],
    );
    if code != 0 {
        return Err(io::Error::other(format!(
            "unpacking {} failed (tar exit code {code}): make room on the disk and try again",
            zip.display()
        )));
    }
    Ok(())
}

/// Whether this PC can take the fast update (`$canFastUpdate`): a whole venv with the kit's pins, the voice
/// model and the Piper voice in the install folder.
fn can_fast_update() -> bool {
    let Some(dir) = crate::win::settings::read_string(sys::HKLM, SETTINGS_KEY, "InstallDir") else {
        return false;
    };
    let d = Path::new(&dir);
    let venv = d.join("venv");
    let venv_whole = venv.join(".kafka-ok").is_file()
        && venv.join(r"Scripts\python.exe").is_file()
        && std::fs::read_to_string(venv.join("pyvenv.cfg"))
            .ok()
            .and_then(|c| rules::venv_home(&c))
            .is_some_and(|h| Path::new(&h).join("python.exe").is_file());
    // The packages from the venv's own folders (as the installer reads them), without running its Python
    let pins_ok = venv_whole
        && rules::pin_mismatch(
            &python::installed_packages(&venv.join(r"Lib\site-packages")),
            rules::kit_pins(),
        )
        .is_none();
    fetch::can_fast_update(
        venv_whole,
        pins_ok,
        d.join(r"models\Qwen--Qwen3-TTS-12Hz-1.7B-Base\model.safetensors")
            .is_file(),
        d.join("piper").join(PIPER_VOICE).is_file(),
    )
}

/// The whole update: download, check, unpack, start the kit's installer elevated. Runs on a thread of its own;
/// errors are written to the progress file (the banner says the download stopped) and returned.
pub fn run_update(channel: Channel) -> io::Result<()> {
    let root = root()?;
    std::fs::create_dir_all(&root)?;
    let r = update(&root, channel);
    if let Err(e) = &r {
        hud(
            &root,
            json!({ "stage": 2, "error": e.to_string(), "title": "Download stopped", "detail": "Try Download update again: it carries on where it stopped." }),
        );
    }
    r
}

fn update(root: &Path, channel: Channel) -> io::Result<()> {
    hud(root, json!({ "stage": 1, "pct": 2, "title": "Connecting to GitHub" }));
    let releases = crate::update::fetch_releases().map_err(io::Error::other)?;
    let installed = crate::win::settings::read_string(sys::HKLM, SETTINGS_KEY, "InstallDir")
        .map(|d| {
            crate::version::installed_kit_tag(Path::new(&d), &root.parent().map(Path::to_path_buf).unwrap_or_default())
        })
        .unwrap_or_default();
    let tag = crate::version::select_kit_update(&releases, &installed, channel.as_str())
        .ok_or_else(|| io::Error::other("there is no newer kit on this channel"))?;
    let release =
        fetch::release(&releases, &tag).ok_or_else(|| io::Error::other(format!("GitHub did not list {tag}")))?;
    let fast = can_fast_update();
    let plan = fetch::plan(release, fast, fetch::own_repo).map_err(io::Error::other)?;
    let downloads = root.join(format!("download-{tag}"));
    std::fs::create_dir_all(&downloads)?;
    let staging = root.join("kit.new");
    let kit_dir = root.join("kit");
    let (kit_folder, fast_mode) = match plan {
        Plan::Fast { zip, sha_url } => {
            let want = rules::sha256_from_text(&get_text(&sha_url)?)
                .ok_or_else(|| io::Error::other("the fast update checksum could not be read"))?;
            let file = downloads.join(&zip.name);
            download(
                &zip.url,
                &file,
                zip.size,
                Some(&want),
                &Progress {
                    root,
                    done: 0,
                    total: zip.size.max(1),
                    title: format!("Fast update to {tag}"),
                },
            )?;
            hud(
                root,
                json!({ "stage": 5, "pct": 92, "title": "Unpacking the fast update" }),
            );
            unpack(&file, &staging)?;
            let top = std::fs::read_dir(&staging)?
                .flatten()
                .find(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .map(|e| e.file_name())
                .ok_or_else(|| io::Error::other("the fast update archive is empty"))?;
            if !staging.join(&top).join(r"install\install.ps1").is_file() {
                return Err(io::Error::other(
                    r"the fast update archive did not contain install\install.ps1",
                ));
            }
            if !staging.join(&top).join("kit-version.txt").is_file() {
                std::fs::write(staging.join(&top).join("kit-version.txt"), &tag)?;
            }
            (top.to_string_lossy().to_string(), true)
        }
        Plan::Full {
            parts,
            zip_name,
            zip_size,
            hashes,
        } => {
            let h: Hashes = match hashes {
                HashSource::KitJson(u) => fetch::parse_kit_json(&get_text(&u)?),
                HashSource::Sums(u) => fetch::parse_sums(&get_text(&u)?, &zip_name),
            }
            .map_err(io::Error::other)?;
            let zip = downloads.join(&zip_name);
            if !std::fs::metadata(&zip).is_ok_and(|m| m.len() == zip_size) {
                let mut done = 0u64;
                for (i, p) in parts.iter().enumerate() {
                    let title = format!("Downloading part {} of {} ({})", i + 1, parts.len(), p.name);
                    download(
                        &p.url,
                        &downloads.join(&p.name),
                        p.size,
                        h.part(&p.name),
                        &Progress {
                            root,
                            done,
                            total: zip_size,
                            title,
                        },
                    )?;
                    done += p.size;
                }
                hud(
                    root,
                    json!({ "stage": 3, "pct": 76, "title": format!("Joining {} parts", parts.len()) }),
                );
                let mut out = std::fs::File::create(&zip)?;
                for p in &parts {
                    io::copy(&mut std::fs::File::open(downloads.join(&p.name))?, &mut out)?;
                }
            }
            hud(
                root,
                json!({ "stage": 4, "pct": 86, "title": "Checking the kit (SHA-256)" }),
            );
            if file_sha256(&zip)? != h.zip {
                let _ = std::fs::remove_file(&zip);
                return Err(io::Error::other(
                    "the joined kit is damaged (its SHA-256 does not match): try again",
                ));
            }
            for p in &parts {
                let _ = std::fs::remove_file(downloads.join(&p.name));
            }
            hud(root, json!({ "stage": 5, "pct": 92, "title": "Unpacking the kit" }));
            unpack(&zip, &staging)?;
            let top = fetch::kit_folder_name(&zip_name);
            let manifest = std::fs::read_to_string(staging.join(&top).join("kit-manifest.txt"))
                .map_err(|_| io::Error::other("the unpacked kit has no kit-manifest.txt"))?;
            for (size, path) in rules::manifest_entries(&manifest) {
                let f = staging.join(&top).join(path.replace('/', "\\"));
                if !std::fs::metadata(&f).is_ok_and(|m| m.len() == size) {
                    let _ = sys::remove_tree(&staging);
                    return Err(io::Error::other(format!(
                        "unpacking the kit failed at {path} (antivirus, or the disk is full)"
                    )));
                }
            }
            (top, false)
        }
    };
    if kit_dir.exists() {
        sys::remove_tree(&kit_dir)?;
    }
    std::fs::rename(&staging, &kit_dir)?;
    let _ = sys::remove_tree(&downloads);
    let kit = kit_dir.join(&kit_folder);
    let exe = kit.join("app").join(APP_EXE);
    if !exe.is_file() {
        return Err(io::Error::other(format!("the kit {tag} has no app\\{APP_EXE}")));
    }
    hud(
        root,
        json!({ "stage": 5, "pct": 100, "done": true, "title": "Ready: opening the installer" }),
    );
    let mut params = format!("--install --kit \"{}\"", kit.display());
    if fast_mode {
        params.push_str(" --fast-update");
    }
    run_elevated(&exe, &params)?;
    hud(root, json!({ "close": true, "done": true }));
    Ok(())
}

/// Starts a program elevated (Windows asks to allow changes) without waiting for it.
pub fn run_elevated(exe: &Path, params: &str) -> io::Result<()> {
    use windows::Win32::UI::Shell::{SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, w};
    let file = HSTRING::from(exe.as_os_str());
    let p = HSTRING::from(params);
    let dir = HSTRING::from(exe.parent().map(Path::as_os_str).unwrap_or_default());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: windows::core::PCWSTR(file.as_ptr()),
        lpParameters: windows::core::PCWSTR(p.as_ptr()),
        lpDirectory: windows::core::PCWSTR(dir.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: the strings outlive the call.
    unsafe { ShellExecuteExW(&mut info) }.map_err(|e| {
        io::Error::other(format!(
            "the installer needs administrator rights, and Windows did not give them ({})",
            e.message()
        ))
    })
}
