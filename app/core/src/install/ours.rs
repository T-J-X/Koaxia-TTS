//! What in an install folder is the kit's, by its name: an install, an update and an uninstall take away only that. Anything
//! else in one is the player's or another program's, whatever kind of file it is. The names are every kit's, kit-v1 to today,
//! and the same as in `install/common.ps1` (`$KitFolderNames` and the lists below it), whose tests hold them against every
//! kit that was released.
//!
//! These functions only look. `is_link` says whether a path is a junction or link itself.

use std::path::{Path, PathBuf};

use super::names::{APP_EXE, BRIDGE, BRIDGE_NEW, KIT_TOOL_FILES, LEGACY_APP_EXES};

/// `$KitFolderNames`.
pub const KIT_FOLDERS: [&str; 7] = ["models", "piper", "refs", "python", "venv", "server", "assets"];
/// `$KitFileNames`, beside the app's names and [`KIT_TOOL_FILES`].
const KIT_FILES: [&str; 3] = [BRIDGE, "kit-version.txt", "start-server.cmd"];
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
/// `$KitVoiceFiles`: the Piper voice and the reference clips every kit brings, in `piper\` and `refs\`.
const VOICE_FILES: [&str; 6] = [
    "en_US-kafka-medium.onnx",
    "en_US-kafka-medium.onnx.json",
    "kafka_ref_clean.wav",
    "kafka_ref_clean.txt",
    "kafka_ref_short.wav",
    "kafka_ref_short.txt",
];
/// Explorer's own, in any folder.
const WINDOWS_FILES: [&str; 2] = ["desktop.ini", "Thumbs.db"];
/// `$SetAsideName`: where the player's code goes when a folder others could change is locked.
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

/// A file right in an install folder that a kit put there (`Test-KitName`).
pub fn kit_file(name: &str) -> bool {
    let whole = whole_name(name);
    whole.eq_ignore_ascii_case(APP_EXE)
        || among(whole, &LEGACY_APP_EXES)
        || among(whole, &KIT_FILES)
        || among(whole, &KIT_TOOL_FILES)
        || kit_left(name)
}

/// The kit's code in `server\`.
pub fn kit_server(name: &str) -> bool {
    among(whole_name(name), &KIT_SERVER)
}

/// What an install keeps in `server\`.
pub fn server_kept(name: &str) -> bool {
    among(name, &SERVER_KEPT)
}

/// The kit's own in `piper\` and `refs\`.
pub fn kit_voice_file(name: &str) -> bool {
    among(whole_name(name), &VOICE_FILES)
}

/// `$KitModelNames`: in `models\`, the voice model the kit brings.
fn kit_model(name: &str) -> bool {
    starts(name, "Qwen--Qwen3-TTS-") && !name.contains('\\')
}

/// `$ModelNames`: a model as the installer names any, owner--name.
fn model_name(name: &str) -> bool {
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

/// Something in a folder: its name, its path, and whether it is a folder (a link to one too).
struct Entry {
    name: String,
    path: PathBuf,
    folder: bool,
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
    let kits = |e: &Entry| {
        let whole = if ends(&e.name, COPYING) {
            &e.name[..e.name.len() - COPYING.len()]
        } else {
            &e.name
        };
        match e.folder {
            true => among(whole, &KIT_FOLDERS) || (e.name.eq_ignore_ascii_case("install") && kit_scripts(&e.path)),
            false => kit_file(&e.name) || among(&e.name, &WINDOWS_FILES),
        }
    };
    entries.into_iter().filter(|e| !kits(e)).map(|e| e.name).collect()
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
            .filter(|e| !kit_server(&e.name) && !server_kept(&e.name) && !among(&e.name, &WINDOWS_FILES))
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
            if !kits_folder && !kit_asset(&name) && !among(&entry.name, &WINDOWS_FILES) {
                found.push(format!(r"{dir}\{name}"));
            }
        }
    }
    found
}

/// `Get-NotKept`: the names in a folder without the kit's program that are not what an install keeps there (voice models,
/// Piper voices, clips, the lexicon and voice engines, or a Python environment with the kit's mark). With none, it is a
/// folder to install into again; with any, it is somebody else's.
pub fn not_kept(folder: &Path) -> Vec<String> {
    let python = folder.join("venv").join(".kafka-ok").is_file();
    let kept = |e: &Entry| {
        let all = |is: &dyn Fn(&str) -> bool| read_or_none(&e.path).iter().all(|inner| is(&inner.name));
        match e.name.to_ascii_lowercase().as_str() {
            _ if !e.folder => kit_file(&e.name) || among(&e.name, &WINDOWS_FILES),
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

/// `Test-KitsAlone`: whether an install folder holds only what a kit or a player puts in one: nothing else right in it, and
/// in `models\` nothing that is not named as the installer names a model. (Somebody who typed the folder of their other voice
/// models has the kit among them.) Never a drive's root.
pub fn kits_alone(folder: &Path) -> bool {
    folder.parent().is_some()
        && others_inside(folder).is_empty()
        && read_or_none(&folder.join("models")).iter().all(|m| model_name(&m.name))
}

/// `Get-PlayersThings`: what in an install folder is not the kit's own, by its path in there: what no kit put in it, and among
/// the kit's folders voice models, clips and Piper voices that are not the kit's, lexicon edits, voice engines, and other
/// files in `server\`. A folder of those that is a link is named, never looked into.
pub fn players_things(folder: &Path, is_link: &dyn Fn(&Path) -> bool) -> Vec<String> {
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
        for entry in read_or_none(&path) {
            let kits = match dir {
                "models" => kit_model(&entry.name) || ends(&entry.name, COPYING), // (a copy that was stopped)
                r"server\engines" => false,
                _ => kit_voice_file(&entry.name),
            };
            if !kits {
                mine.push(format!(r"{dir}\{}", entry.name));
            }
        }
    }
    if direct(&folder.join("server"), is_link) && lexicon_edited(folder) {
        mine.push(r"server\lexicon.txt".into());
    }
    mine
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

/// Whether `python\` in an install folder is the kit's: the one its environment was made from, or nobody else has anything in
/// the folder.
pub fn kits_python(folder: &Path) -> bool {
    let python = folder.join("python").display().to_string();
    let cfg = std::fs::read_to_string(folder.join("venv").join("pyvenv.cfg")).unwrap_or_default();
    super::rules::venv_home(&cfg).is_some_and(|home| super::folder::same_dir(&home, &python))
        || others_inside(folder).is_empty()
}

/// `Remove-KitParts`' list: the kit's own in an install folder that stays, each thing by its name and only when it is the
/// kit's. What [`players_things`] names is not in it, nor what is reached through a link.
pub fn kit_parts(folder: &Path, is_link: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mine = players_things(folder, is_link);
    let others = others_inside(folder);
    let mut go: Vec<PathBuf> = Vec::new();
    for entry in read_or_none(folder) {
        let kits = match entry.folder {
            true => ends(&entry.name, COPYING) && !others.contains(&entry.name),
            false => kit_file(&entry.name),
        };
        if kits {
            go.push(entry.path);
        }
    }
    let venv = folder.join("venv");
    if venv.join("pyvenv.cfg").is_file() {
        go.push(venv);
    }
    let python = folder.join("python");
    if python.is_dir() && kits_python(folder) {
        go.push(python);
    }
    for dir in ["models", "piper", "refs", "server"] {
        let path = folder.join(dir);
        if !path.is_dir() || !direct(&path, is_link) {
            continue;
        }
        for entry in read_or_none(&path) {
            let named = format!(r"{dir}\{}", entry.name);
            if !mine.contains(&named) && !entry.name.eq_ignore_ascii_case("engines") {
                go.push(entry.path);
            }
        }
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
    go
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
        assert!(kit_voice_file("KAFKA_REF_CLEAN.wav.new") && !kit_voice_file("mine.wav"));
        assert!(server_kept("Lexicon.Default.txt") && server_kept("engines"));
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
        // The kit's environment only with its mark
        std::fs::remove_file(under(&voices, r"venv\.kafka-ok")).unwrap();
        assert_eq!(not_kept(&voices), vec!["python".to_string(), "venv".into()]);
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

    #[test]
    fn uninstall_takes_a_folder_whole_only_when_it_is_the_kits_alone() {
        let root = scratch("alone");
        let alone = root.join("Alone");
        new_kit(&alone);
        add_mine(&alone);
        assert!(kits_alone(&alone), "the player's own among the kit's");
        let mixed = root.join("Mixed Game");
        game(&mixed);
        new_kit(&mixed);
        assert!(!kits_alone(&mixed));
        let models = root.join("Other voices");
        new_kit(&models);
        write(&models, r"models\checkpoints\big.safetensors", "of another program");
        assert!(!kits_alone(&models));
        assert!(!kits_alone(Path::new("/")), "a drive's root");
        assert!(!kits_alone(&root.join("not there")), "it cannot be read");
        assert_eq!(
            others_inside(&root.join("not there")),
            vec!["(it cannot be read)".to_string()]
        );
        // The kit unpacked as it is in git has an install folder; any other program's is not the kit's
        write(&alone, r"install\setup.log", "theirs");
        assert_eq!(others_inside(&alone), vec!["install".to_string()]);
        write(&alone, r"install\install.ps1", "the kit's");
        write(&alone, r"install\common.ps1", "the kit's");
        assert!(kits_alone(&alone));
        // A move to another drive that was stopped
        write(&alone, r"models.copying\x\y.bin", "half");
        assert!(kits_alone(&alone));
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
        for part in kit_parts(&mixed, &link) {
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
        assert!(!kit_parts(&theirs, &link).contains(&theirs.join("python")));
        assert!(kit_parts(&theirs, &link).contains(&theirs.join("venv")));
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
        let parts = kit_parts(&kit, &link);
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
