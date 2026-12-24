//! What in an install folder is the kit's, by its name: an install, an update and an uninstall take away only that. Anything
//! else in one is the player's or another program's, whatever kind of file it is. Where players put their own in the place of
//! the kit's (a clip, a Piper voice, a voice model), its content says whose it is. The names and contents are every kit's,
//! kit-v1 to today, and the same as in `install/common.ps1` (`$KitFolderNames` and the lists below it), whose tests hold them
//! against every kit that was released.
//!
//! These functions only look. `is_link` says whether a path is a junction or link itself.

use std::path::{Path, PathBuf};

use super::names::{APP_EXE, BRIDGE, BRIDGE_NEW, KIT_TOOL_FILES, LEGACY_APP_EXES, RUNTIME_DLLS, RUNTIME_LICENSES};

/// `$KitFolderNames`.
pub const KIT_FOLDERS: [&str; 7] = ["models", "piper", "refs", "python", "venv", "server", "assets"];
/// `$KitFileNames`, beside the app's names and [`KIT_TOOL_FILES`].
const KIT_FILES: [&str; 4] = [BRIDGE, "kit-version.txt", "start-server.cmd", RUNTIME_LICENSES];
/// `$KitServerNames`: the kit's in `server\`.
const KIT_SERVER: [&str; 6] = [
    "kafka_server.py",
    "kafkatts",
    "requirements.txt",
    "requirements-fast.txt",
    "__pycache__",
    "engines-copying",
];
/// `$KitServerKept`: in `server\` too, and the player's once they change it.
const SERVER_KEPT: [&str; 3] = ["lexicon.txt", "lexicon.default.txt", "engines"];
/// `$KitContent`: what a kit brings that a player may put their own in the place of: its Piper voice, the clips Kafka is cloned
/// from, [`RUNTIME_DLLS`], which games have beside their exe too, and the voice model (its `model.safetensors`). Each with its size and SHA-256. The same in every kit so far, the text
/// files also with Windows' line ends.
const KIT_CONTENT: [(&str, &[(u64, &str)]); 9] = [
    (
        RUNTIME_DLLS[0],
        &[(
            21_111_832,
            "302c69f9779d63ef4ab90316e59444c4acbaca7fe3455020d79d10bcfcb00715",
        )],
    ),
    (
        RUNTIME_DLLS[1],
        &[(
            18_527_776,
            "b73972115320e906a49602f2027a3266622881b0d325ba685e0f165a9482a8d7",
        )],
    ),
    (
        r"piper\en_US-kafka-medium.onnx",
        &[(
            63_516_050,
            "4e77730294ebd545f26aea4e3c3396c21c763fbd9be97a80492a67e73056e71c",
        )],
    ),
    (
        r"piper\en_US-kafka-medium.onnx.json",
        &[
            (5944, "c62411701a5a8c32cd775f273e111c754d0e52b79581d1db7f9690f84b5eb62b"),
            (6523, "524626a2d85258745039a8154f03f2126bded219e79d1e169ea68c54505ae73b"),
        ],
    ),
    (
        r"refs\kafka_ref_clean.wav",
        &[(
            456_748,
            "68b3569034f9291df6a9c6d86d3668f53840d5451f54f445de22ca3b30bbd980",
        )],
    ),
    (
        r"refs\kafka_ref_clean.txt",
        &[
            (113, "906560f237f6402d5a8d3e9613af812686d91d1224cc4beefe12fde3f01f1fef"),
            (114, "c9d45b3b97fb2548a76187da08791ae15eb4a51056259186bfe18b69b3f326d2"),
        ],
    ),
    (
        r"refs\kafka_ref_short.wav",
        &[(
            228_046,
            "0c137762483b3ffa7eb59a3df03c806c284bbd0772707d98222c64c2e057246b",
        )],
    ),
    (
        r"refs\kafka_ref_short.txt",
        &[
            (61, "3f4b9614d6798d46e4559870d731b845cea7923ef98870151120a0c179c9740b"),
            (62, "5d022cd5649ed765a6a7cfd12b4ee2ac7ff04c27f1a0736d4b71543f35514ba0"),
        ],
    ),
    (
        KIT_MODEL,
        // (a model trained further has the same size)
        &[(
            3_857_413_744,
            "38fc7fc51c5e776e840414b6fd443962e9411b9654888fd7913e4da643cb857c",
        )],
    ),
];
/// The voice model a kit brings, in an install folder.
pub const KIT_MODEL: &str = r"models\Qwen--Qwen3-TTS-12Hz-1.7B-Base";
/// The file with a voice model's weights.
pub const WEIGHTS: &str = "model.safetensors";
/// What this installer copies the kit's weights to first.
pub const WEIGHTS_NEW: &str = "model.safetensors.new";
/// Explorer's own, in any folder.
const WINDOWS_FILES: [&str; 2] = ["desktop.ini", "Thumbs.db"];
/// `$SetAsideName`: where an install puts what must not run, or stay, where it is.
pub const SET_ASIDE: &str = "set aside";
/// What a stopped move to another drive leaves (`models.copying`, `models\X.copying`).
pub const COPYING: &str = ".copying";
/// How the name starts that the installer's own exe gets when it has to go while it runs (`win::install::run::set_aside`).
pub const REMOVED: &str = "removed-";

fn among(name: &str, names: &[&str]) -> bool {
    names.iter().any(|n| n.eq_ignore_ascii_case(name))
}

fn starts(name: &str, with: &str) -> bool {
    name.get(..with.len()).is_some_and(|s| s.eq_ignore_ascii_case(with))
}

fn ends(name: &str, with: &str) -> bool {
    name.len()
        .checked_sub(with.len())
        .and_then(|at| name.get(at..))
        .is_some_and(|e| e.eq_ignore_ascii_case(with))
}

/// A file's name without what an install that was still writing it when it stopped has put behind it.
fn whole_name(name: &str) -> &str {
    let part = [".new", COPYING].into_iter().find(|end| ends(name, end));
    &name[..name.len() - part.map_or(0, str::len)]
}

/// What a stopped install or an uninstall by the app's own installer leaves (`$KitLeftNames`): the bridge DLL that was not
/// signed yet, and its own exe ([`REMOVED`], two numbers).
fn kit_left(name: &str) -> bool {
    let numbers = name
        .get(REMOVED.len()..name.len().saturating_sub(4))
        .filter(|_| starts(name, REMOVED) && ends(name, ".exe"))
        .and_then(|two| two.split_once('-'));
    let digits = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    name.eq_ignore_ascii_case(BRIDGE_NEW) || numbers.is_some_and(|(a, b)| digits(a) && digits(b))
}

/// A file right in an install folder that a kit put there: by its name, and [`RUNTIME_DLLS`] by their content
/// (`Test-KitRuntime`).
pub fn kits_file(folder: &Path, name: &str) -> bool {
    let whole = whole_name(name);
    kit_file(name) || (among(whole, &RUNTIME_DLLS) && brought(whole, &folder.join(name)))
}

/// A name that only a kit's file has right in an install folder (`Test-KitName`).
fn kit_file(name: &str) -> bool {
    let whole = whole_name(name);
    whole.eq_ignore_ascii_case(APP_EXE)
        || among(whole, &LEGACY_APP_EXES)
        || among(whole, &KIT_FILES)
        || among(whole, &KIT_TOOL_FILES)
        || kit_left(name)
}

/// Explorer's own, in any folder.
pub fn of_windows(name: &str) -> bool {
    among(name, &WINDOWS_FILES)
}

/// The kit's code in `server\`.
pub fn kit_server(name: &str) -> bool {
    among(whole_name(name), &KIT_SERVER)
}

/// What an install keeps in `server\`.
pub fn server_kept(name: &str) -> bool {
    among(name, &SERVER_KEPT)
}

/// Whether a kit brings something by this path in an install folder that a player may have put their own in the place of.
pub fn kit_brings(rel: &str) -> bool {
    KIT_CONTENT.iter().any(|(name, _)| name.eq_ignore_ascii_case(rel))
}

/// `Test-KitContent`: whether `rel` in an install folder is what a kit brings by that name. With anything else in it, it is the
/// player's own. A model folder without any weights is what a stopped install left, and so is a copy that was stopped
/// ([`half_copy`]). It reads the voice model to its end, 4 GB: [`kit_model`] is enough where nothing goes that may be the
/// player's.
pub fn kit_content(folder: &Path, rel: &str) -> bool {
    let (model, there) = (rel.eq_ignore_ascii_case(KIT_MODEL), under(folder, rel));
    let path = if model { there.join(WEIGHTS) } else { there.clone() };
    match std::fs::symlink_metadata(&path) {
        Ok(_) => brought(rel, &path),
        Err(_) => model && !has_weights(&there),
    }
}

/// `Test-SameContent`: whether the file at `path` is what a kit brings by the path `rel` in an install folder (of its voice model,
/// the weights), or a copy of that which was stopped ([`half_copy`]).
fn brought(rel: &str, path: &Path) -> bool {
    let Some((_, known)) = KIT_CONTENT.iter().find(|(name, _)| name.eq_ignore_ascii_case(rel)) else {
        return false;
    };
    #[cfg(any(test, feature = "test-hooks"))]
    if stand_in::known(rel, path) {
        return true;
    }
    // (a link is the player's: no kit makes one)
    let file = std::fs::symlink_metadata(path).ok().filter(|file| file.is_file());
    let size = file.map(|file| file.len());
    let mut sum = None;
    let mut is = |its: &str, size: u64| {
        let sum = sum.get_or_insert_with(|| sha256(path, size));
        sum.as_deref().is_some_and(|sum| sum.eq_ignore_ascii_case(its))
    };
    // (a small one is never half there)
    let half = |size: u64| size > 1 << 20 && half_copy(path);
    known
        .iter()
        .any(|(kits, its)| size == Some(*kits) && (half(*kits) || is(its, *kits)))
}

/// Whether the voice model in an install folder is the kit's by its name and the size of its weights.
pub fn kit_model(folder: &Path) -> bool {
    let path = under(folder, KIT_MODEL).join(WEIGHTS);
    #[cfg(any(test, feature = "test-hooks"))]
    if stand_in::known(KIT_MODEL, &path) {
        return true;
    }
    let sizes = KIT_CONTENT.iter().filter(|(name, _)| *name == KIT_MODEL);
    std::fs::symlink_metadata(&path)
        .is_ok_and(|file| file.is_file() && sizes.flat_map(|(_, known)| *known).any(|(size, _)| *size == file.len()))
}

/// Whether a voice model in an install folder is somebody's own: there are weights in it, whole or in parts, that no kit brought,
/// whatever else a voice needs may be missing.
pub fn own_model(folder: &Path, rel: &str) -> bool {
    has_weights(&under(folder, rel)) && !kit_content(folder, rel)
}

/// Whether weights are in a model's folder, those a voice is loaded from or any other ([`other_weights`]).
fn has_weights(model: &Path) -> bool {
    std::fs::symlink_metadata(model.join(WEIGHTS)).is_ok() || other_weights(model)
}

/// `Test-OtherWeights`: whether weights are in a model's folder beside [`WEIGHTS`]: a model saved in parts, one the player
/// switches to by renaming, or some in folders of their own, however deep, as training saves them. They are known by their names
/// ([`weights`]), and anything big is none of the kit's either, whatever it is called. In a folder that cannot be read there may
/// be some, and in one that is a link, which no kit makes and nothing looks behind. `model.safetensors.new` is what this installer
/// leaves of the kit's when it is closed while it copies them, unless something else is in it ([`own_new`]).
fn other_weights(model: &Path) -> bool {
    let half_written = |entry: &Entry| entry.name.eq_ignore_ascii_case(WEIGHTS_NEW) && !own_new(model);
    let mut todo = vec![model.to_path_buf()];
    while let Some(at) = todo.pop() {
        let inside = match read(&at) {
            Ok(inside) => inside,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return true,
        };
        for entry in inside {
            if at == model && (among(&entry.name, &[WEIGHTS, "speech_tokenizer", ".cache"]) || half_written(&entry)) {
                continue;
            }
            let theirs = match entry.folder {
                true => entry.link,
                false => weights(&entry.name) || big(&entry.path),
            };
            if theirs {
                return true;
            }
            if entry.folder {
                todo.push(entry.path);
            }
        }
    }
    false
}

/// Whether [`WEIGHTS_NEW`] in a voice model's folder is somebody's own, and not what is left of a copy of the kit's.
pub fn own_new(model: &Path) -> bool {
    let rel = format!(r"models\{}", model.file_name().unwrap_or_default().to_string_lossy());
    let new = model.join(WEIGHTS_NEW);
    std::fs::symlink_metadata(&new).is_ok_and(|file| file.len() > 0 || !file.is_file()) && !brought(&rel, &new)
}

/// `$WeightsNames`: a name that a voice model's weights are saved under, also with more behind it, as in one that was put aside
/// by renaming (`model.safetensors.bak`).
fn weights(name: &str) -> bool {
    let kinds = [".safetensors", ".bin", ".pt", ".pth", ".ckpt", ".gguf", ".onnx"];
    let name = name.to_ascii_lowercase();
    let ends_there = |at: usize| !name[at..].starts_with(|c: char| c.is_ascii_alphanumeric());
    let named = |kind: &&str| name.match_indices(*kind).any(|(at, _)| ends_there(at + kind.len()));
    kinds.iter().any(named)
}

/// More than any file that a kit brings beside a model's weights has (3 MB).
fn big(file: &Path) -> bool {
    std::fs::symlink_metadata(file).is_ok_and(|file| file.len() > 10 << 20)
}

/// Whether the player's weights are in the folder of the kit's voice model too. (The server loads only that folder, so who has two
/// may keep both in there.)
fn weights_beside(folder: &Path) -> bool {
    other_weights(&under(folder, KIT_MODEL))
}

/// Whether the voice model in an install folder is a copy of the kit's that was stopped.
pub fn half_model(folder: &Path) -> bool {
    kit_model(folder) && half_copy(&under(folder, KIT_MODEL).join(WEIGHTS))
}

/// `Test-HalfCopy`: whether a file is a copy that was stopped, by the PowerShell installer or a power cut: it has its whole size as
/// soon as Windows begins to copy it, and its end is written last.
fn half_copy(path: &Path) -> bool {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let end = || -> std::io::Result<Vec<u8>> {
        let mut file = std::fs::File::open(path)?;
        let from = file.metadata()?.len().saturating_sub(1 << 16);
        file.seek(SeekFrom::Start(from))?;
        let mut end = Vec::new();
        file.read_to_end(&mut end)?;
        Ok(end)
    };
    end().is_ok_and(|end| end.iter().all(|byte| *byte == 0))
}

/// The SHA-256 of a file of this size. That of a voice model is remembered: it takes a while, and is asked for more than once.
fn sha256(path: &Path, size: u64) -> Option<String> {
    use std::{collections::BTreeMap, sync::Mutex, time::SystemTime};
    static MODELS: Mutex<BTreeMap<(PathBuf, SystemTime), String>> = Mutex::new(BTreeMap::new());
    let read = || super::rules::file_sha256(path).ok();
    if size < 1 << 30 {
        return read();
    }
    let changed = std::fs::metadata(path).and_then(|file| file.modified()).ok()?;
    let mut known = MODELS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let key = (path.to_path_buf(), changed);
    if let Some(sum) = known.get(&key) {
        return Some(sum.clone());
    }
    let sum = read()?;
    known.insert(key, sum.clone());
    Some(sum)
}

/// What the tests have in the place of a kit's 4 GB.
#[cfg(any(test, feature = "test-hooks"))]
mod stand_in {
    use std::path::Path;

    /// Whether this is such a stand-in. In the unit tests a file that says so is one. The Windows checks name theirs in
    /// `KAFKA_APP_TEST_KIT_CONTENT` (`rel=size sha256;rel=size`), as they change `$KitContent` for the PowerShell installer.
    pub fn known(rel: &str, path: &Path) -> bool {
        #[cfg(test)]
        {
            use std::io::Read as _;
            let mut says = [0; 9];
            if std::fs::File::open(path).is_ok_and(|mut file| file.read_exact(&mut says).is_ok())
                && says == *b"the kit's"
            {
                return true;
            }
        }
        let table = std::env::var("KAFKA_APP_TEST_KIT_CONTENT").unwrap_or_default();
        let is = |said: &str| {
            let (size, sum) = said.split_once(' ').unwrap_or((said, ""));
            std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len().to_string() == size)
                && (sum.is_empty() || super::sha256(path, 0).is_some_and(|s| s.eq_ignore_ascii_case(sum)))
        };
        table
            .split(';')
            .filter_map(|row| row.split_once('='))
            .any(|(name, said)| name.eq_ignore_ascii_case(rel) && is(said))
    }
}

/// `$ModelNames`: a model as the installer names any, owner--name.
pub fn model_name(name: &str) -> bool {
    let plain = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '-');
    let two = name.char_indices().skip(1).any(|(at, _)| {
        let rest = &name[at..];
        rest.starts_with("--") && rest.len() > 2
    });
    two && name.chars().all(plain) && !starts(name, "models--") && !starts(name, "datasets--")
}

/// `$KitAssetNames`: the kit's in `assets\`, by the path in there.
fn kit_asset(path: &str) -> bool {
    let (dir, name) = path.rsplit_once('\\').unwrap_or(("", path));
    let name = whole_name(name);
    // Something between the start of the name and its end, as `[^\\]+` asks for
    let is = |start: &str, end: &str| name.len() > start.len() + end.len() && starts(name, start) && ends(name, end);
    let any = |starts: &[&str], ends: &[&str]| starts.iter().any(|s| ends.iter().any(|e| is(s, e)));
    match dir.to_ascii_lowercase().as_str() {
        "" => any(&["kafka_", "koaxia_", "tjx_"], &[".png", ".jpg", ".ico", ".svg"]),
        "voice" => is("Kafka_", ".wav"),
        "fonts" => {
            any(
                &["JetBrainsMono-", "Exo2-", "Sora-", "Geist-", "GeistMono-"],
                &[".ttf", ".woff2"],
            ) || is("OFL-", ".txt")
        }
        _ => false,
    }
}

/// Something in a folder: its name, its path, whether it is a folder (a link to one too), and whether it is a link.
struct Entry {
    name: String,
    path: PathBuf,
    folder: bool,
    link: bool,
}

/// What is right in a folder, in the order of its names; an error when it cannot be read whole.
fn read(folder: &Path) -> std::io::Result<Vec<Entry>> {
    let mut found = std::fs::read_dir(folder)?
        .map(|entry| {
            let entry = entry?;
            let kind = entry.file_type()?;
            Ok(Entry {
                name: entry.file_name().to_string_lossy().into_owned(),
                path: entry.path(),
                folder: kind.is_dir() || leads_to_folder(&entry.path(), kind),
                link: kind.is_symlink(),
            })
        })
        .collect::<std::io::Result<Vec<Entry>>>()?;
    found.sort_by_key(|entry| entry.name.to_lowercase());
    Ok(found)
}

#[cfg(windows)]
fn leads_to_folder(_: &Path, kind: std::fs::FileType) -> bool {
    use std::os::windows::fs::FileTypeExt as _;
    kind.is_symlink_dir()
}

#[cfg(not(windows))]
fn leads_to_folder(path: &Path, kind: std::fs::FileType) -> bool {
    kind.is_symlink() && path.is_dir()
}

fn read_or_none(folder: &Path) -> Vec<Entry> {
    read(folder).unwrap_or_default()
}

/// Whether nothing on the way to `path` is a link (`Test-NoReparsePoint`).
fn direct(path: &Path, is_link: &dyn Fn(&Path) -> bool) -> bool {
    !path.ancestors().any(|p| !p.as_os_str().is_empty() && is_link(p))
}

/// Names for the screen: all of them, or the first `most` and how many more there are.
pub fn join_names(names: &[String], most: usize) -> String {
    match names.len() {
        n if n > most => format!("{} and {} more", names[..most].join(", "), n - most),
        _ => names.join(", "),
    }
}

/// `Get-OthersInside`: the names right in an install folder that no kit put there. One that cannot be read is an answer too.
pub fn others_inside(folder: &Path) -> Vec<String> {
    let Ok(entries) = read(folder) else {
        return vec!["(it cannot be read)".into()];
    };
    let kits = |e: &Entry| match e.folder {
        true => {
            among(&e.name, &KIT_FOLDERS)
                || half_folder(e)
                || (e.name.eq_ignore_ascii_case("install") && kit_scripts(&e.path))
        }
        false => kits_file(folder, &e.name) || of_windows(&e.name),
    };
    entries.into_iter().filter(|e| !kits(e)).map(|e| e.name).collect()
}

/// Whether something right in an install folder is what a stopped move of a whole folder left there (`models.copying`).
fn half_folder(entry: &Entry) -> bool {
    let whole = entry.name.len().checked_sub(COPYING.len());
    let whole = whole
        .filter(|_| ends(&entry.name, COPYING))
        .map(|len| &entry.name[..len]);
    entry.folder && whole.is_some_and(|name| among(name, &KIT_FOLDERS) || name.eq_ignore_ascii_case(SET_ASIDE))
}

/// `Get-HalfCopies`: half copies in an install folder, up to all the voice models: a move to there was stopped, and the next one
/// did not go on with it (it came from another folder first, say).
pub fn half_copies(folder: &Path, is_link: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    let whole = read_or_none(folder).into_iter().filter(half_folder);
    let dirs = ["models", "piper", "refs", "server"].map(|dir| folder.join(dir));
    let direct = dirs.iter().filter(|dir| direct(dir, is_link));
    let inside = direct.flat_map(|dir| read_or_none(dir));
    let half = |e: &Entry| ends(&e.name, COPYING);
    whole.chain(inside.filter(half)).map(|half| half.path).collect()
}

/// The folders among [`others_inside`]: other programs' (`set aside` is the installer's own).
pub fn other_folders(folder: &Path) -> Vec<String> {
    others_inside(folder)
        .into_iter()
        .filter(|name| !name.eq_ignore_ascii_case(SET_ASIDE) && folder.join(name).is_dir())
        .collect()
}

/// An `install\` folder is the kit's only with its scripts in it.
fn kit_scripts(install: &Path) -> bool {
    install.join("install.ps1").is_file() && install.join("common.ps1").is_file()
}

/// `Get-ExtrasInside`: what in `server` or `assets` of an install folder no kit put there, by its path in the install folder: a
/// copy of the lexicon, say. Nothing for one that is, or is reached through, a link.
pub fn extras_inside(folder: &Path, dir: &str, is_link: &dyn Fn(&Path) -> bool) -> Vec<String> {
    let path = folder.join(dir);
    if !path.is_dir() || !direct(&path, is_link) {
        return Vec::new();
    }
    if dir == "server" {
        return read_or_none(&path)
            .into_iter()
            .filter(|e| !kit_server(&e.name) && !server_kept(&e.name) && !of_windows(&e.name))
            .map(|e| format!(r"{dir}\{}", e.name))
            .collect();
    }
    let mut found = Vec::new();
    for inner in ["", "voice", "fonts"] {
        let here = path.join(inner);
        if is_link(&here) {
            continue; // (named with what is right in `assets`)
        }
        for entry in read_or_none(&here) {
            let name = match inner {
                "" => entry.name.clone(),
                _ => format!(r"{inner}\{}", entry.name),
            };
            let kits_folder = among(&name, &["voice", "fonts"]) && !is_link(&entry.path);
            if !kits_folder && !kit_asset(&name) && !of_windows(&entry.name) {
                found.push(format!(r"{dir}\{name}"));
            }
        }
    }
    found
}

/// `Get-NotKept`: the names in a folder without the kit's program that are not what an install keeps there (voice models,
/// Piper voices, clips, the lexicon and voice engines, or a Python environment with the kit's mark, or what is left of one). With
/// none, it is a folder to install into again; with any, it is somebody else's.
pub fn not_kept(folder: &Path) -> Vec<String> {
    let venv = folder.join("venv");
    let python = marked(&venv) || left_of_a_venv(&venv);
    let kept = |e: &Entry| {
        let all = |is: &dyn Fn(&str) -> bool| {
            let inside = read_or_none(&e.path);
            inside.iter().all(|inner| is(&inner.name) || of_windows(&inner.name))
        };
        match e.name.to_ascii_lowercase().as_str() {
            _ if !e.folder => kits_file(folder, &e.name) || of_windows(&e.name),
            "models" => all(&model_name),
            "server" => all(&|name| server_kept(name) || kit_server(name)),
            "python" | "venv" => python,
            "piper" | "refs" | SET_ASIDE => true,
            _ => false,
        }
    };
    read_or_none(folder)
        .into_iter()
        .filter(|e| !kept(e))
        .map(|e| e.name)
        .collect()
}

/// `Get-PlayersThings`: what in an install folder is not the kit's own, by its path in there: what no kit put in it, and among
/// the kit's folders voice models, clips and Piper voices that are not the kit's (also one by the name of the kit's), lexicon
/// edits, voice engines, and other files in `server\`. A folder of those that is a link is named, never looked into. With none
/// of these, an uninstall takes the folder away whole.
pub fn players_things(folder: &Path, is_link: &dyn Fn(&Path) -> bool) -> Vec<String> {
    all_but(folder, is_link, &|dir, name| kits_own(folder, dir, name))
}

/// [`players_things`] of a folder that nothing goes from: a voice model of the kit's size is taken for the kit's, and not read.
pub fn players_things_unread(folder: &Path, is_link: &dyn Fn(&Path) -> bool) -> Vec<String> {
    let model = |rel: &str| rel.eq_ignore_ascii_case(KIT_MODEL) && kit_model(folder) && !weights_beside(folder);
    all_but(folder, is_link, &|dir, name| {
        model(&format!(r"{dir}\{name}")) || kits_own(folder, dir, name)
    })
}

/// What is in an install folder, but for the kit's own: `kits` says it of a name in one of the kit's folders.
fn all_but(folder: &Path, is_link: &dyn Fn(&Path) -> bool, kits: &dyn Fn(&str, &str) -> bool) -> Vec<String> {
    let mut mine = others_inside(folder);
    mine.extend(extras_inside(folder, "server", is_link));
    mine.extend(extras_inside(folder, "assets", is_link));
    for dir in ["models", "piper", "refs", r"server\engines"] {
        let path = under(folder, dir);
        if std::fs::symlink_metadata(&path).is_err() {
            continue;
        }
        if !direct(&path, is_link) {
            mine.push(dir.into());
            continue;
        }
        let Ok(inside) = read(&path) else {
            mine.push(dir.into()); // (it cannot be read: what is in it is not known)
            continue;
        };
        let theirs = inside.into_iter().filter(|e| !kits(dir, &e.name));
        mine.extend(theirs.map(|e| format!(r"{dir}\{}", e.name)));
    }
    if direct(&folder.join("server"), is_link) && lexicon_edited(folder) {
        mine.push(r"server\lexicon.txt".into());
    }
    mine
}

/// Whether something in one of the kit's folders for models, voices, clips and code is the kit's: by its name, and by its content
/// where players put their own in the place of the kit's. What an uninstall takes away is asked here, thing by thing: a name
/// that is not known is the player's.
fn kits_own(folder: &Path, dir: &str, name: &str) -> bool {
    if of_windows(name) {
        return true;
    }
    if dir == "server" {
        let is = |its: &str| name.eq_ignore_ascii_case(its);
        return kit_server(name) || is("lexicon.default.txt") || (is("lexicon.txt") && !lexicon_edited(folder));
    }
    let rel = format!(r"{dir}\{name}");
    if rel.eq_ignore_ascii_case(KIT_MODEL) && weights_beside(folder) {
        return false;
    }
    // (what a copy left when it was stopped)
    let whole = whole_name(name);
    let half = (dir == "models" && ends(name, COPYING)) || (whole != name && kit_brings(&format!(r"{dir}\{whole}")));
    half || kit_content(folder, &rel)
}

/// A path in an install folder from the `\` form these functions name things in.
pub fn under(folder: &Path, rel: &str) -> PathBuf {
    rel.split('\\').fold(folder.to_path_buf(), |at, part| at.join(part))
}

/// `Test-LexiconEdited`: whether `server\lexicon.txt` is not the one its kit brought (or there is none to compare it with).
pub fn lexicon_edited(folder: &Path) -> bool {
    let read = |name: &str| std::fs::read(folder.join("server").join(name)).ok();
    let yours = read("lexicon.txt");
    yours.is_some() && yours != read("lexicon.default.txt")
}

/// `Get-Contents`: what is in an install folder, by its path in there: right in it, and in its folders for models, voices,
/// clips and code.
pub fn contents(folder: &Path, is_link: &dyn Fn(&Path) -> bool) -> Vec<String> {
    let mut found = Vec::new();
    for entry in read_or_none(folder) {
        if !entry.folder || !among(&entry.name, &["models", "piper", "refs", "server"]) || is_link(&entry.path) {
            found.push(entry.name);
            continue;
        }
        let inside = read_or_none(&entry.path);
        found.extend(
            inside
                .into_iter()
                .map(|inner| format!(r"{}\{}", entry.name, inner.name)),
        );
    }
    found
}

/// Whether an environment has one of the kit's marks.
fn marked(venv: &Path) -> bool {
    [VENV_OK, VENV_MADE].iter().any(|mark| venv.join(mark).is_file())
}

/// Whether an environment is what was left of the kit's when a file in it was in use: that has no `pyvenv.cfg` any more. Nor have
/// those that conda or an old virtualenv makes, but there is a Python in them.
fn left_of_a_venv(venv: &Path) -> bool {
    let has = |name: &str| std::fs::symlink_metadata(under(venv, name)).is_ok();
    let any = |names: &[&str]| names.iter().any(|name| has(name));
    !has("pyvenv.cfg") && any(&["Scripts", "Lib"]) && !any(&["python.exe", "conda-meta", r"Lib\os.py"])
}

/// The folder of the Python that an environment was made from (`Get-VenvHome`).
fn home(venv: &Path) -> Option<String> {
    super::rules::venv_home(&std::fs::read_to_string(venv.join("pyvenv.cfg")).ok()?)
}

/// Whether the Python environment in an install folder was made from this Python: from the one in there (`python\`), or from
/// another, which has moved or has to come along.
pub fn made_from(folder: &Path, python: &Path) -> bool {
    home(&folder.join("venv")).is_some_and(|from| super::folder::same_dir(&from, &python.display().to_string()))
}

/// What a folder has to do with the kit: that tells whose an environment without the kit's mark in there is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kit {
    /// Nothing in it is the kit's by its name.
    None,
    /// The kit has left it: only what marks it is still there, because a file was in use.
    Left,
    /// The kit's files are in it.
    There,
}

/// Which of the two in an install folder that have the name of the kit's Python and of its environment are not the kit's, or may
/// not be. Asked before anything in there moves or goes, and before anything says that the kit is installed there: the
/// environment tells whose the Python is, and where it is tells whose the environment is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Theirs {
    pub python: bool,
    pub venv: bool,
}

/// `Test-TheirVenv` and `Test-TheirPython`. An environment with one of the kit's marks is the kit's, and so is what is left of one
/// ([`left_of_a_venv`]). One without a mark that is not finished (install.ps1, or an old kit, has begun it) is the kit's where
/// nothing else is, and in a folder that the kit has left only when it was made from the Python there. Beside other programs'
/// things it may be another's, also where the kit is installed: a program there may have made it since. A Python beside those is the
/// kit's when the kit's environment was made from it.
pub fn theirs(folder: &Path, kit: Kit) -> Theirs {
    let (python, venv) = (folder.join("python"), folder.join("venv"));
    let there = |path: &Path| std::fs::symlink_metadata(path).is_ok();
    let others = others_inside(folder)
        .iter()
        .any(|name| !name.eq_ignore_ascii_case(SET_ASIDE));
    let from_there = made_from(folder, &python);
    let begun = || match kit {
        Kit::None => false,
        Kit::Left => from_there && !others,
        Kit::There => !others,
    };
    let empty = || read(&venv).is_ok_and(|inside| inside.is_empty());
    let kits = marked(&venv) || left_of_a_venv(&venv) || empty() || (there(&venv.join("pyvenv.cfg")) && begun());
    Theirs {
        python: there(&python) && others && !(kits && from_there),
        venv: there(&venv) && !kits,
    }
}

/// `Test-WholeVenv`: whether a Python environment is whole: every package went in (the kit's mark), its programs are there (what
/// is left of one that was in use may lack one), and so is the Python it was made from. That is looked for on this PC's drives only:
/// anybody may have written the file that names it, and this may run as an administrator.
pub fn whole_venv(venv: &Path) -> bool {
    let programs = ["python.exe", "pythonw.exe"].map(|name| venv.join("Scripts").join(name));
    let here = |from: &str| Path::new(from).is_absolute() && !(cfg!(windows) && from.starts_with(['\\', '/']));
    venv.join(VENV_OK).is_file()
        && programs.iter().all(|program| program.is_file())
        && home(venv).is_some_and(|from| here(&from) && Path::new(&from).join("python.exe").is_file())
}

/// `Get-KitParts`: the kit's own in an install folder that stays, each thing only when it is the kit's. What [`players_things`]
/// names is not in it, nor what `theirs` says of its Python and environment, what is reached through a link, or what is in the
/// folder `keep` in there. The [`LAST`] come last: when it is closed half way, the next run still knows the folder.
pub fn kit_parts(folder: &Path, keep: Option<&str>, theirs: Theirs, is_link: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    let others = others_inside(folder);
    let mut go: Vec<PathBuf> = Vec::new();
    let mut last: Vec<PathBuf> = Vec::new();
    for entry in read_or_none(folder) {
        let kits = match entry.folder {
            true => half_folder(&entry),
            false => kits_file(folder, &entry.name),
        };
        let list = if among(&entry.name, &LAST) { &mut last } else { &mut go };
        if kits {
            list.push(entry.path);
        }
    }
    // (the Python before the environment that says whose it is)
    for (name, theirs) in [("python", theirs.python), ("venv", theirs.venv)] {
        let path = folder.join(name);
        if path.is_dir() && !theirs {
            go.push(path);
        }
    }
    for dir in ["models", "piper", "refs", "server"] {
        let path = folder.join(dir);
        if !path.is_dir() || !direct(&path, is_link) || keep == Some(dir) {
            continue;
        }
        let mut inside = read_or_none(&path);
        inside.sort_by_key(|e| e.name.eq_ignore_ascii_case("lexicon.default.txt")); // (last: it tells that the other is the kit's)
        let kits = inside.into_iter().filter(|e| kits_own(folder, dir, &e.name));
        go.extend(kits.map(|e| e.path));
    }
    let install = folder.join("install");
    if install.is_dir() && !others.iter().any(|o| o.eq_ignore_ascii_case("install")) && direct(&install, is_link) {
        go.push(install);
    }
    for inner in ["", "voice", "fonts"] {
        let here = folder.join("assets").join(inner);
        if !here.is_dir() || !direct(&here, is_link) {
            continue;
        }
        for entry in read_or_none(&here) {
            let name = match inner {
                "" => entry.name.clone(),
                _ => format!(r"{inner}\{}", entry.name),
            };
            if !entry.folder && kit_asset(&name) {
                go.push(entry.path);
            }
        }
    }
    last.sort_by_key(|part| LAST.iter().position(|name| part.ends_with(name)));
    go.extend(last);
    go
}

/// The last things to go from an install folder, in this order: what takes the rest away when the player runs it again, and what
/// tells an install folder from any other (`Test-KitFolder`, beside the server).
pub const LAST: [&str; 5] = [
    "Uninstall.cmd",
    "uninstall.ps1",
    "common.ps1",
    BRIDGE,
    "kit-version.txt",
];
/// The kit's mark in a Python environment that is finished, in every kit since the first.
pub const VENV_OK: &str = ".kafka-ok";
/// The mark of the app's own installer in one from the moment it is begun.
pub const VENV_MADE: &str = ".kafka-made";
/// What tells the kit's Python environment from any other folder by that name.
pub const VENV_MARKS: [&str; 3] = ["pyvenv.cfg", VENV_MADE, VENV_OK];

/// Whether something in an install folder is one of the [`LAST`].
pub fn goes_last(folder: &Path, part: &Path) -> bool {
    let name = part.file_name().unwrap_or_default().to_string_lossy();
    part.parent() == Some(folder) && among(&name, &LAST)
}

/// The kit's folders that go when they are empty, the innermost first.
pub const EMPTIED: [&str; 8] = [
    r"assets\voice",
    r"assets\fonts",
    "assets",
    "models",
    "piper",
    "refs",
    r"server\engines",
    "server",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn write(folder: &Path, rel: &str, text: &str) {
        let file = under(folder, rel);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    /// A folder of its own for one test, without a link on the way to it.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kafka-ours-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// An install as a kit leaves it, small (`New-Kit` in install/tests/keep_files_checks.ps1).
    fn new_kit(folder: &Path) {
        for name in [
            "kafka_sapi.dll",
            "common.ps1",
            "uninstall.ps1",
            "doctor.ps1",
            "Uninstall.cmd",
            "start-server.cmd",
            "kafka_tray.py",
            "tutorial.html",
            "Koaxia TTS.exe",
            "onnxruntime.dll",
            "DirectML.dll",
            "onnxruntime-licenses.txt",
            "kit-version.txt",
            r"server\kafka_server.py",
            r"server\requirements.txt",
            r"server\kafkatts\engine.py",
            r"models\Qwen--Qwen3-TTS-12Hz-1.7B-Base\config.json",
            r"piper\en_US-kafka-medium.onnx",
            r"piper\en_US-kafka-medium.onnx.json",
            r"refs\kafka_ref_clean.wav",
            r"refs\kafka_ref_clean.txt",
            r"assets\kafka_hero.png",
            r"assets\voice\Kafka_03_dungeon_run.wav",
            r"assets\fonts\Geist-Regular.ttf",
            r"python\python.exe",
            r"venv\Scripts\python.exe",
            r"venv\.kafka-ok",
        ] {
            write(folder, name, "the kit's");
        }
        let home = folder.join("python").display().to_string();
        write(
            folder,
            r"venv\pyvenv.cfg",
            &format!("home = {home}\r\nversion = 3.12.10\r\n"),
        );
        for name in [r"server\lexicon.txt", r"server\lexicon.default.txt"] {
            write(folder, name, "raid=rayd\n");
        }
    }

    /// What a player may have in one (`Add-Mine`).
    fn add_mine(folder: &Path) {
        write(folder, r"models\My--Voice\model.safetensors", "my voice");
        write(folder, r"refs\mine.wav", "my clip");
        write(folder, r"server\lexicon.txt", "raid=rayd\nmine=myne\n");
        write(folder, r"server\lexicon - Copy.txt", "mine=myne\n");
        write(folder, r"server\engines\mine\engine.json", "{}");
    }

    fn game(folder: &Path) {
        for rel in ["Game.exe", r"Data\maps.bin", r"_retail_\Interface\AddOns\Mine\Mine.lua"] {
            write(folder, rel, "the game");
        }
    }

    fn link(path: &Path) -> bool {
        path.is_symlink()
    }

    fn their_python(folder: &Path) -> bool {
        theirs(folder, Kit::There).python
    }

    fn kit_parts(folder: &Path, keep: Option<&str>, is_link: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
        super::kit_parts(folder, keep, theirs(folder, Kit::There), is_link)
    }

    fn sorted(mut names: Vec<String>) -> Vec<String> {
        names.sort();
        names
    }

    #[test]
    fn a_name_says_whose_it_is() {
        for kits in [
            "Koaxia TTS.exe",
            "true kafka tts.exe",
            "KIT-VERSION.TXT",
            "kit-version.txt.new",
            "kafka_sapi.new.dll",
            "Koaxia TTS.exe.new",
            "doctor.ps1",
            "tutorial.html.copying",
            "removed-4711-1766489000000.exe",
        ] {
            assert!(kit_file(kits), "{kits}");
        }
        // Never by the kind of file
        for theirs in [
            "Game.exe",
            "my.ps1",
            "start.cmd",
            "notes.txt",
            "removed-old stuff.exe",
            "removed-1-.exe",
            "removed-.exe",
            ".new",
        ] {
            assert!(!kit_file(theirs), "{theirs}");
        }
        for model in [
            "Qwen--Qwen3-TTS-12Hz-1.7B-Base",
            "My--Voice",
            "a--b",
            "Owner--name.v2_x",
        ] {
            assert!(model_name(model), "{model}");
        }
        for theirs in [
            "checkpoints",
            "loras",
            "models--Qwen--Qwen3-TTS",
            "datasets--x--y",
            "my voice",
            "--b",
            "a--",
            "my--other voice",
        ] {
            assert!(!model_name(theirs), "{theirs}");
        }
        for kits in [
            "kafka_app.ico",
            "Koaxia_mark.svg",
            r"voice\Kafka_01.wav",
            r"fonts\GeistMono-Bold.woff2",
            r"fonts\OFL-Sora.txt",
            "kafka_app.ico.new",
        ] {
            assert!(kit_asset(kits), "{kits}");
        }
        for theirs in [
            "kafka_.png",
            "of the game.png",
            r"voice\mine.wav",
            r"fonts\Arial.ttf",
            r"other\kafka_x.png",
            "kafka_notes.txt",
        ] {
            assert!(!kit_asset(theirs), "{theirs}");
        }
        assert!(kit_server("kafkatts") && kit_server("engines-copying") && kit_server("requirements.txt.new"));
        assert!(!kit_server("engines") && !kit_server("lexicon.txt") && !kit_server("my.py"));
        assert!(!kit_server("lexicon.txt.new"), "it may hold a player's edits");
        assert!(
            kit_brings(r"refs\KAFKA_REF_CLEAN.wav")
                && !kit_brings(r"refs\mine.wav")
                && !kit_brings("kafka_ref_clean.wav")
        );
        assert!(server_kept("Lexicon.Default.txt") && server_kept("engines"));
    }

    /// Many a game has a DirectML.dll of its own beside its exe.
    #[test]
    fn the_runtime_is_the_kits_by_its_content() {
        let root = scratch("runtime");
        new_kit(&root);
        assert!(others_inside(&root).is_empty() && players_things(&root, &link).is_empty());
        let goes = |name: &str| kit_parts(&root, None, &link).contains(&root.join(name));
        assert!(goes("onnxruntime.dll") && goes("DirectML.dll") && goes("onnxruntime-licenses.txt"));
        write(&root, "DirectML.dll", "a game's");
        write(&root, "onnxruntime.dll.new", "the kit's, half there");
        write(&root, "DirectML.dll.new", "a game's");
        assert_eq!(
            sorted(others_inside(&root)),
            vec!["DirectML.dll".to_string(), "DirectML.dll.new".into()]
        );
        assert!(!goes("DirectML.dll") && !goes("DirectML.dll.new") && goes("onnxruntime.dll.new"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_folder_to_install_into_again_has_only_what_an_install_keeps() {
        let root = scratch("kept");
        let voices = root.join("Voices");
        new_kit(&voices);
        add_mine(&voices);
        write(&voices, r"set aside\My Tool.exe", "mine");
        assert_eq!(not_kept(&voices), vec!["assets".to_string(), "server".into()]);
        std::fs::remove_dir_all(voices.join("assets")).unwrap();
        std::fs::remove_file(under(&voices, r"server\lexicon - Copy.txt")).unwrap();
        assert!(not_kept(&voices).is_empty());
        // The kit's environment only with its mark, or what an uninstall has left of it
        std::fs::remove_file(under(&voices, r"venv\.kafka-ok")).unwrap();
        assert_eq!(not_kept(&voices), vec!["python".to_string(), "venv".into()]);
        std::fs::remove_file(under(&voices, r"venv\pyvenv.cfg")).unwrap();
        assert!(not_kept(&voices).is_empty());
        let theirs = root.join("Some Game");
        game(&theirs);
        assert_eq!(
            not_kept(&theirs),
            vec!["_retail_".to_string(), "Data".into(), "Game.exe".into()]
        );
        let models = root.join("Other voices");
        write(&models, r"models\checkpoints\big.safetensors", "of another program");
        assert_eq!(not_kept(&models), vec!["models".to_string()]);
        assert!(not_kept(&root.join("not there")).is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// With nothing of the player's or another program's in it, an uninstall takes the folder away whole.
    #[test]
    fn an_install_as_a_kit_leaves_it_is_the_kits_alone() {
        let root = scratch("alone");
        let alone = root.join("Alone");
        new_kit(&alone);
        let theirs = |folder: &Path| players_things(folder, &link);
        for of_explorer in [r"models\desktop.ini", r"refs\desktop.ini", "Thumbs.db"] {
            write(&alone, of_explorer, "of Explorer");
        }
        // What an install, or a move to another drive, leaves when it is stopped
        for half in [
            "kit-version.txt.new",
            "kafka_sapi.new.dll",
            "removed-4711-1766489000123.exe",
            r"server\kafka_server.py.new",
            r"assets\kafka_hero.png.new",
            r"refs\kafka_ref_clean.wav.copying",
            r"models\My--Voice.copying\half.bin",
            r"models.copying\x\y.bin",
            r"set aside.copying\notes.txt",
        ] {
            write(&alone, half, "half written");
        }
        assert_eq!(theirs(&alone), Vec::<String>::new());
        let halves = half_copies(&alone, &link);
        let wanted = [
            "models.copying",
            "set aside.copying",
            r"models\My--Voice.copying",
            r"refs\kafka_ref_clean.wav.copying",
        ];
        assert_eq!(halves, wanted.map(|half| under(&alone, half)));
        let parts = kit_parts(&alone, None, &link);
        assert!(halves.iter().all(|half| parts.contains(half)));
        // The kit unpacked as it is in git has an install folder; any other program's is not the kit's
        write(&alone, r"install\setup.log", "theirs");
        write(&alone, r"install\install.ps1", "theirs");
        assert_eq!(theirs(&alone), vec!["install".to_string()]);
        write(&alone, r"install\common.ps1", "the kit's");
        assert!(theirs(&alone).is_empty());
        assert_eq!(theirs(&root.join("not there")), vec!["(it cannot be read)".to_string()]);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The player may put a clip, a Piper voice or a model of their own in the place of the kit's, by the same name.
    #[test]
    fn what_has_the_name_of_the_kits_and_something_else_in_it_is_the_players() {
        let root = scratch("content");
        new_kit(&root);
        let model = |name: &str| format!(r"models\{name}\model.safetensors");
        let named_alike = "Qwen--Qwen3-TTS-12Hz-1.7B-CustomVoice-mine";
        write(&root, r"refs\kafka_ref_clean.wav", "my own voice");
        write(&root, r"piper\en_US-kafka-medium.onnx", "my own Piper voice");
        write(&root, &model("Qwen--Qwen3-TTS-12Hz-1.7B-Base"), "my own fine-tuned one");
        write(&root, &model(named_alike), "another of mine");
        let mine = [
            KIT_MODEL.to_string(),
            format!(r"models\{named_alike}"),
            r"piper\en_US-kafka-medium.onnx".into(),
            r"refs\kafka_ref_clean.wav".into(),
        ];
        assert_eq!(players_things(&root, &link), mine);
        let parts = kit_parts(&root, None, &link);
        assert!(mine.iter().all(|rel| !parts.contains(&under(&root, rel))));
        assert!(parts.contains(&under(&root, r"refs\kafka_ref_clean.txt")));
        // Without any weights a model is what a stopped install left. Saved in parts it has some
        let weights = under(&root, &model("Qwen--Qwen3-TTS-12Hz-1.7B-Base"));
        std::fs::remove_file(&weights).unwrap();
        assert!(kit_content(&root, KIT_MODEL) && !own_model(&root, KIT_MODEL));
        let part = weights.with_file_name("Model-00001-of-00002.SAFETENSORS");
        std::fs::write(&part, "mine, in parts").unwrap();
        assert!(!kit_content(&root, KIT_MODEL) && own_model(&root, KIT_MODEL));
        assert!(players_things(&root, &link).contains(&KIT_MODEL.to_string()));
        std::fs::remove_file(part).unwrap();
        // ... or as training saves them, in folders of their own: the kit's must not go on top of what is beside those
        let run = weights.parent().unwrap().join("my run");
        write(&run, r"logs\checkpoint-500\pytorch_model.bin", "mine");
        assert!(!kit_content(&root, KIT_MODEL) && own_model(&root, KIT_MODEL));
        std::fs::remove_dir_all(run).unwrap();
        assert!(kit_content(&root, KIT_MODEL) && !own_model(&root, KIT_MODEL));
        // The player's weights beside the kit's keep the folder, and its name on the list, but are no model to set aside. What a
        // download from Hugging Face leaves beside it keeps nothing
        std::fs::write(&weights, "the kit's").unwrap();
        for of_the_kit in [
            r"speech_tokenizer\model.safetensors",
            r".cache\huggingface\x.bin",
            "README.md",
            "model.binary.txt",
            "model.safetensors.new", // (what an install leaves that is stopped as it begins to copy the model)
        ] {
            write(&root, &format!(r"{KIT_MODEL}\{of_the_kit}"), "");
        }
        assert!(kits_own(&root, "models", "Qwen--Qwen3-TTS-12Hz-1.7B-Base"));
        let big = |name: &str| name.ends_with(".zip");
        for of_the_player in [
            "model.mine.safetensors",
            "model.safetensors.bak",
            "Model.SAFETENSORS_old",
            "model.safetensors (2)",
            "my run.zip",
            r"checkpoint-500\MODEL.SAFETENSORS",
            r"my run\checkpoint-500\model.safetensors",
            r"my run\speech_tokenizer\model.safetensors",
        ] {
            let theirs = under(weights.parent().unwrap(), of_the_player);
            std::fs::create_dir_all(theirs.parent().unwrap()).unwrap();
            with_a_hole(&theirs)
                .set_len(if big(of_the_player) { 11 << 20 } else { 4 })
                .unwrap();
            assert!(!own_model(&root, KIT_MODEL) && !kit_parts(&root, None, &link).contains(&under(&root, KIT_MODEL)));
            for named in [players_things(&root, &link), players_things_unread(&root, &link)] {
                assert!(named.contains(&KIT_MODEL.to_string()), "{of_the_player}: {named:?}");
            }
            std::fs::remove_file(theirs).unwrap();
        }
        // One of the same size as the kit's is known by what is in it, and one whose end a stopped copy did not write is nobody's
        let a_model = |weights: &Path, end: &[u8]| {
            use std::io::{Seek as _, Write as _};
            let mut file = with_a_hole(weights);
            file.write_all(b"mine").unwrap();
            file.set_len(KIT_CONTENT.last().unwrap().1[0].0).unwrap();
            file.seek(std::io::SeekFrom::End(-(end.len() as i64))).unwrap();
            file.write_all(end).unwrap();
        };
        // (so is one by the name that this installer copies the kit's under)
        let new = weights.with_file_name(WEIGHTS_NEW);
        let model = weights.parent().unwrap();
        a_model(&new, b"");
        assert!(kits_own(&root, "models", "Qwen--Qwen3-TTS-12Hz-1.7B-Base") && !own_new(model));
        std::fs::write(&new, "a fine-tune of mine").unwrap();
        assert!(!kits_own(&root, "models", "Qwen--Qwen3-TTS-12Hz-1.7B-Base") && own_new(model));
        std::fs::remove_file(new).unwrap();
        let model_of = |end: &[u8]| a_model(&weights, end);
        model_of(b"");
        assert!(kit_model(&root) && kit_content(&root, KIT_MODEL) && !own_model(&root, KIT_MODEL));
        assert!(half_model(&root));
        model_of(b"its end");
        assert!(kit_model(&root) && !half_model(&root));
        // (where nothing goes, its size is enough to tell)
        assert!(!players_things_unread(&root, &link).contains(&KIT_MODEL.to_string()));
        // Of any other size it is no copy of the kit's, whatever it ends in
        std::fs::write(&weights, [0; 100]).unwrap();
        assert!(!half_model(&root) && !kit_content(&root, KIT_MODEL) && own_model(&root, KIT_MODEL));
        std::fs::remove_file(&weights).unwrap();
        // The same for the kit's Piper voice; a clip is never half there
        for (rel, half) in [
            (r"piper\en_US-kafka-medium.onnx", true),
            (r"refs\kafka_ref_clean.wav", false),
        ] {
            let size = KIT_CONTENT.iter().find(|(name, _)| *name == rel).unwrap().1[0].0;
            with_a_hole(&under(&root, rel)).set_len(size).unwrap();
            assert_eq!(kit_content(&root, rel), half, "{rel}");
        }
        // A folder by a clip's name is no clip
        std::fs::remove_file(under(&root, r"refs\kafka_ref_short.wav")).ok();
        assert!(!kit_content(&root, r"refs\kafka_ref_short.wav"), "there is none");
        write(&root, r"refs\kafka_ref_short.wav\x", "a folder");
        assert!(!kit_content(&root, r"refs\kafka_ref_short.wav"));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A new file that takes no space where nothing is written. Windows has to be told: else it writes all the zeros, and 4 GB
    /// of them kept its disk from every other test for 20 seconds.
    fn with_a_hole(path: &Path) -> std::fs::File {
        let file = std::fs::File::create(path).unwrap();
        #[cfg(windows)]
        {
            let fsutil = crate::win::install::sys::system32("fsutil.exe");
            let said = std::process::Command::new(fsutil)
                .args(["sparse", "setflag"])
                .arg(path)
                .output();
            assert!(said.as_ref().is_ok_and(|o| o.status.success()), "{said:?}");
        }
        file
    }

    /// The same size as the kit's voice model, and something else in it: 4 GB to read, so only when asked for (5 s with
    /// `cargo test --release -- --ignored same_size`).
    #[test]
    #[ignore]
    fn a_model_of_the_same_size_is_known_by_what_is_in_it() {
        let root = scratch("same-size");
        let weights = under(&root, KIT_MODEL).join(WEIGHTS);
        std::fs::create_dir_all(weights.parent().unwrap()).unwrap();
        let mut file = with_a_hole(&weights);
        file.set_len(KIT_CONTENT.last().unwrap().1[0].0).unwrap();
        std::io::Seek::seek(&mut file, std::io::SeekFrom::End(-4)).unwrap();
        std::io::Write::write_all(&mut file, b"mine").unwrap();
        drop(file);
        assert!(kit_model(&root) && !kit_content(&root, KIT_MODEL) && own_model(&root, KIT_MODEL));
        assert_eq!(players_things(&root, &link), [KIT_MODEL]);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Windows takes LEXICON.TXT for lexicon.txt, and a player may have saved it so.
    #[test]
    fn whose_a_file_is_does_not_hang_on_its_letter_case() {
        let root = scratch("letters");
        new_kit(&root);
        let kits = |dir: &str, name: &str| kits_own(&root, dir, name);
        assert!(kits("server", "Lexicon.txt") && kits("server", "LEXICON.DEFAULT.TXT"));
        write(&root, r"server\lexicon.txt", "raid=rayd\nmine=myne\n");
        assert!(!kits("server", "Lexicon.txt") && !kits("server", "LEXICON.TXT"));
        assert!(!kits("server", "ENGINES") && !kits("server", "My.py") && kits("server", "KafkaTTS"));
        assert!(kits("refs", "DESKTOP.INI") && !kits("refs", "Mine.wav") && kits("models", "My--Voice.COPYING"));
        assert!(!kits(r"server\engines", "Mine") && !kits(r"server\engines", "engine.json.new"));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// `install/common.ps1` has the same names and contents: whoever changes one changes the other. The three patterns are ported
    /// by hand ([`model_name`], [`kit_asset`], [`kit_left`]).
    #[test]
    fn the_installer_script_has_the_same_names_and_contents() {
        let script = include_str!("../../../../install/common.ps1").replace("\r\n", "\n");
        // What is quoted in a statement, which goes on while its lines are indented
        let quoted = |name: &str| -> Vec<String> {
            let from = script
                .find(&format!("\n${name} = "))
                .unwrap_or_else(|| panic!("no ${name}"));
            let mut lines = script[from + 1..].lines();
            let first = lines.next().into_iter();
            let all = first.chain(lines.take_while(|line| line.starts_with(' ')));
            let code: Vec<&str> = all.map(|line| line.split(" # ").next().unwrap_or_default()).collect();
            code.join("\n")
                .split('\'')
                .skip(1)
                .step_by(2)
                .map(String::from)
                .collect()
        };
        let same = |name: &str, mine: &[&str]| {
            let mine: Vec<String> = mine.iter().map(|n| n.to_string()).collect();
            assert_eq!(sorted(quoted(name)), sorted(mine), "${name}");
        };
        same("AppExeName", &[APP_EXE]);
        same("LegacyAppExeNames", &LEGACY_APP_EXES);
        same("KitFolderNames", &KIT_FOLDERS);
        same("KitFileNames", &[&KIT_FILES[..], &KIT_TOOL_FILES[..]].concat());
        same("KitRuntimeNames", &RUNTIME_DLLS);
        same("KitServerNames", &KIT_SERVER);
        same("KitServerKept", &SERVER_KEPT);
        same("WindowsFileNames", &WINDOWS_FILES);
        same("SetAsideName", &[SET_ASIDE]);
        let mut kept = crate::install::folder::kept_items();
        kept.retain(|name| *name != SET_ASIDE); // (by its variable there)
        same("KitKeptItems", &kept);
        let contents: Vec<String> = KIT_CONTENT
            .iter()
            .flat_map(|(name, known)| {
                let known = known.iter().map(|(size, sum)| format!("{size} {sum}"));
                std::iter::once(name.to_string()).chain(known)
            })
            .collect();
        assert_eq!(quoted("KitContent"), contents);
        same("ModelNames", &[r"^(?!(models|datasets)--)[\w.-]+--[\w.-]+$"]);
        same("KitLeftNames", &[r"^(kafka_sapi\.new\.dll|removed-\d+-\d+\.exe)$"]);
        same(
            "KitAssetNames",
            &[concat!(
                r"^((kafka|koaxia|tjx)_[^\\]+\.(png|jpg|ico|svg)|voice\\Kafka_[^\\]+\.wav|",
                r"fonts\\((JetBrainsMono|Exo2|Sora|Geist|GeistMono)-[^\\]+\.(ttf|woff2)|OFL-[^\\]+\.txt))$"
            )],
        );
    }

    /// Against the voice files of this kit, as an install copies them.
    #[test]
    fn what_this_kit_brings_is_known_by_its_content() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for (name, _) in KIT_CONTENT.iter().filter(|(name, _)| {
            *name != KIT_MODEL && !RUNTIME_DLLS.contains(name) // (not in the repository: test_keep_files.py)
        }) {
            assert!(
                kit_content(&repo, name),
                "{name} has changed: add its size and SHA-256, and keep the old ones"
            );
        }
        let root = scratch("this-kit");
        std::fs::create_dir_all(root.join("refs")).unwrap();
        let clip = std::fs::read(repo.join("refs/kafka_ref_clean.wav")).unwrap();
        let there = root.join("refs").join("kafka_ref_clean.wav");
        let ours = |bytes: &[u8]| {
            std::fs::write(&there, bytes).unwrap();
            kit_content(&root, r"refs\kafka_ref_clean.wav")
        };
        let mut other = clip.clone();
        *other.last_mut().unwrap() ^= 1;
        assert!(ours(&clip) && !ours(&other) && !ours(&clip[1..]));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_python_beside_other_things_is_the_kits_when_its_environment_was_made_from_it() {
        let root = scratch("python");
        new_kit(&root);
        assert!(!their_python(&root), "nobody else has anything in there");
        // ... nor in what an install has set aside: a stopped one may have taken the environment away already
        write(&root, r"set aside\refs\kafka_ref_clean.wav", "my own voice");
        std::fs::remove_file(under(&root, r"venv\pyvenv.cfg")).unwrap();
        assert!(!their_python(&root));
        new_kit(&root);
        write(&root, "Another.exe", "another program");
        assert!(!their_python(&root));
        write(&root, r"venv\pyvenv.cfg", "home = C:\\Python312\r\n");
        assert!(their_python(&root));
        std::fs::remove_dir_all(root.join("python")).unwrap();
        assert!(!their_python(&root), "there is none");
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Beside another program's things the environment is the kit's by its mark, or while it is made where the kit is installed.
    #[test]
    fn whose_an_environment_is() {
        let root = scratch("environment");
        let (in_there, elsewhere) = (root.join("python").display().to_string(), r"C:\Python312".to_string());
        // (the kit's mark, the Python it was made from, whether anything else is in it)
        let marked = (VENV_OK, Some(&elsewhere), true);
        let begun = (VENV_MADE, Some(&in_there), true);
        let without_a_mark = ("", Some(&in_there), true);
        let from_the_pcs = ("", Some(&elsewhere), true);
        let left_over = ("", None, true);
        let empty = ("", None, false);
        let kinds = [marked, begun, without_a_mark, from_the_pcs, left_over, empty];
        // Whose each of them is, in this order: `k`, the kit's
        for (kit, others, whose) in [
            (Kit::There, false, "kkkkkk"),
            (Kit::Left, false, "kkk-kk"),
            (Kit::None, false, "kk--kk"),
            (Kit::There, true, "kk--kk"),
            (Kit::Left, true, "kk--kk"),
            (Kit::None, true, "kk--kk"),
        ] {
            for ((mark, home, files), whose) in kinds.into_iter().zip(whose.chars()) {
                let _ = std::fs::remove_dir_all(&root);
                std::fs::create_dir_all(root.join("venv")).unwrap();
                write(&root, r"python\python.exe", "a Python");
                if others {
                    write(&root, "Game.exe", "the game");
                }
                if !mark.is_empty() {
                    write(&root, &format!(r"venv\{mark}"), "");
                }
                if let Some(home) = home {
                    write(&root, r"venv\pyvenv.cfg", &format!("home = {home}\r\n"));
                }
                if files {
                    write(&root, r"venv\Lib\site-packages\torch\lib\c10.dll", "");
                }
                let now = theirs(&root, kit);
                let what = format!("{kit:?}, others: {others}, {mark}, {home:?}, {files}: {now:?}");
                assert_eq!(now.venv, whose != 'k', "{what}");
                let kits_python = !others || (whose == 'k' && home == Some(&in_there));
                assert_eq!(now.python, !kits_python, "{what}");
            }
        }
        // One that conda or an old virtualenv made has no pyvenv.cfg either, but a Python in it
        for of_another in [r"venv\python.exe", r"venv\conda-meta\history", r"venv\Lib\os.py"] {
            std::fs::remove_dir_all(&root).unwrap();
            write(&root, r"venv\Scripts\pip.exe", "");
            assert!(!theirs(&root, Kit::There).venv);
            write(&root, of_another, "");
            assert!(theirs(&root, Kit::There).venv, "{of_another}");
        }
        // What is no environment, whatever its name, is the player's
        std::fs::remove_dir_all(&root).unwrap();
        write(&root, r"venv\notes.txt", "mine");
        assert!(theirs(&root, Kit::There).venv);
        std::fs::remove_dir_all(root.join("venv")).unwrap();
        assert_eq!(theirs(&root, Kit::There), Theirs::default(), "there is none");
        write(&root, "venv", "a file of mine");
        assert!(theirs(&root, Kit::There).venv);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// What is left of an environment that was in use lacks something, and one is no good without the Python it was made from.
    #[test]
    fn an_environment_is_whole_with_all_it_needs() {
        let root = scratch("whole");
        let venv = root.join("venv");
        let python = root.join("python");
        write(&root, r"venv\pyvenv.cfg", &format!("home = {}\r\n", python.display()));
        let needs = [
            r"venv\.kafka-ok",
            r"venv\Scripts\python.exe",
            r"venv\Scripts\pythonw.exe",
            r"python\python.exe",
        ];
        needs.iter().for_each(|file| write(&root, file, ""));
        assert!(whole_venv(&venv));
        for file in needs {
            std::fs::remove_file(under(&root, file)).unwrap();
            assert!(!whole_venv(&venv), "without {file}");
            write(&root, file, "");
        }
        std::fs::remove_file(venv.join("pyvenv.cfg")).unwrap();
        assert!(!whole_venv(&venv));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_the_kits_own_goes_from_a_folder_that_stays() {
        let root = scratch("parts");
        let mixed = root.join("Mixed Game");
        game(&mixed);
        new_kit(&mixed);
        add_mine(&mixed);
        write(&mixed, r"assets\of the game.png", "the game");
        write(&mixed, r"piper.copying\half.onnx", "half");
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut expected: Vec<String> = [
            "Data",
            "Game.exe",
            "_retail_",
            r"assets\of the game.png",
            r"models\My--Voice",
            r"refs\mine.wav",
            r"server\engines\mine",
            r"server\lexicon - Copy.txt",
            r"server\lexicon.txt",
        ]
        .map(String::from)
        .to_vec();
        #[cfg(unix)]
        {
            let far = root.join("far");
            write(&far, "one.txt", "far away");
            std::os::unix::fs::symlink(&far, mixed.join("piper").join("link")).unwrap();
            expected.push(r"piper\link".into());
        }
        assert_eq!(sorted(players_things(&mixed, &link)), sorted(expected));
        let parts = kit_parts(&mixed, None, &link);
        let last = parts[parts.len() - LAST.len()..]
            .iter()
            .map(|part| part.file_name().unwrap());
        assert!(
            last.eq(LAST),
            "until then it can be run again, and the folder is known as the kit's"
        );
        let at = |name: &str| parts.iter().position(|part| *part == under(&mixed, name));
        assert!(at("python").unwrap() < at("venv").unwrap(), "that says whose it is");
        let (tells, other) = (r"server\lexicon.default.txt", r"server\requirements.txt");
        assert!(at(tells).unwrap() > at(other).unwrap(), "it tells whose lexicon.txt is");
        assert!(
            !kit_parts(&mixed, Some("models"), &link)
                .iter()
                .any(|p| p.starts_with(mixed.join("models")))
        );
        for part in parts {
            if part.is_dir() && !part.is_symlink() {
                std::fs::remove_dir_all(&part).unwrap();
            } else {
                std::fs::remove_file(&part).unwrap();
            }
        }
        let mut left = Vec::new();
        let mut todo = vec![mixed.clone()];
        while let Some(dir) = todo.pop() {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                if entry.file_type().unwrap().is_dir() {
                    todo.push(entry.path());
                } else if !entry.path().is_symlink() {
                    let rel = entry.path().strip_prefix(&mixed).unwrap().display().to_string();
                    left.push(rel.replace('/', r"\"));
                }
            }
        }
        assert_eq!(
            sorted(left),
            sorted(
                [
                    r"Data\maps.bin",
                    "Game.exe",
                    r"_retail_\Interface\AddOns\Mine\Mine.lua",
                    r"assets\of the game.png",
                    r"models\My--Voice\model.safetensors",
                    r"refs\mine.wav",
                    r"server\engines\mine\engine.json",
                    r"server\lexicon - Copy.txt",
                    r"server\lexicon.txt",
                ]
                .map(String::from)
                .to_vec()
            )
        );
        assert!(!mixed.join("venv").exists() && !mixed.join("python").exists());
        // Nothing of the player's in it: nothing is left but empty folders
        let plain = root.join("Plain");
        new_kit(&plain);
        assert!(players_things(&plain, &link).is_empty());
        // A Python beside other programs' things that the kit's environment was not made from is theirs
        let theirs = root.join("Theirs");
        game(&theirs);
        new_kit(&theirs);
        write(&theirs, r"venv\pyvenv.cfg", "home = C:\\Python312\r\n");
        assert!(!kit_parts(&theirs, None, &link).contains(&theirs.join("python")));
        assert!(kit_parts(&theirs, None, &link).contains(&theirs.join("venv")));
        // ... and so is an environment that has not the kit's mark
        std::fs::remove_file(under(&theirs, r"venv\.kafka-ok")).unwrap();
        assert!(!kit_parts(&theirs, None, &link).contains(&theirs.join("venv")));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_of_the_kits_that_is_a_link_is_named_and_never_looked_into() {
        let root = scratch("links");
        let kit = root.join("Kit");
        new_kit(&kit);
        let far = root.join("far");
        write(&far, r"Qwen--Qwen3-TTS-x\model.bin", "far away");
        write(&far, "kafka_server.py", "far away");
        for dir in ["models", "server"] {
            std::fs::remove_dir_all(kit.join(dir)).unwrap();
            std::os::unix::fs::symlink(&far, kit.join(dir)).unwrap();
        }
        assert_eq!(players_things(&kit, &link), vec!["models".to_string()]);
        let parts = kit_parts(&kit, None, &link);
        assert!(
            parts
                .iter()
                .all(|p| !p.starts_with(kit.join("models")) && !p.starts_with(kit.join("server")))
        );
        assert!(others_inside(&kit).is_empty(), "their names are the kit's");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn what_stays_is_named() {
        let root = scratch("named");
        write(&root, r"models\My--Voice\model.safetensors", "mine");
        write(&root, r"server\lexicon.txt", "mine");
        write(&root, "Game.exe", "the game");
        write(&root, r"Data\maps.bin", "the game");
        assert_eq!(
            contents(&root, &link),
            vec![
                "Data".to_string(),
                "Game.exe".into(),
                r"models\My--Voice".into(),
                r"server\lexicon.txt".into()
            ]
        );
        let names: Vec<String> = (1..=5).map(|n| n.to_string()).collect();
        assert_eq!(join_names(&names, 5), "1, 2, 3, 4, 5");
        assert_eq!(join_names(&names, 3), "1, 2, 3 and 2 more");
        assert_eq!(join_names(&[], 3), "");
        std::fs::remove_dir_all(root).unwrap();
    }
}
