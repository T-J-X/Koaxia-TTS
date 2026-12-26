//! Lines said before, kept as they sounded (`PhraseCache` in httpd.py): raid chat repeats itself ("inc", "pull in 3"),
//! and a repeat then plays at once, without the voice. In memory, and in `phrase_cache` next to the logs, where it lasts
//! over a restart. The folder is the Python worker's too; the names of its files are hashes that never meet.

use std::collections::VecDeque;
use std::hash::Hasher;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::SystemTime;

use sha2::{Digest, Sha256};

use super::frames::SAMPLE_RATE;

/// Longer lines are not kept: 15 s.
pub const LONGEST: usize = 15 * SAMPLE_RATE as usize;

/// Which line, said how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    /// As the voice gets it.
    text: String,
    /// WoW's speed.
    rate: i64,
}

impl Key {
    /// `None` when there is nothing to say.
    pub fn of(sentences: &[String], rate: i64) -> Option<Key> {
        (!sentences.is_empty()).then(|| Key {
            text: sentences.join("\n"),
            rate: rate.clamp(-10, 10),
        })
    }
}

#[derive(Default)]
struct Kept {
    /// Everything the sound depends on besides the line ([`super::voice_worker::Voice::identity`]).
    voice: String,
    /// The one used last at the end.
    lines: VecDeque<(Key, Arc<Vec<i16>>)>,
    bytes: u64,
    hits: u64,
}

impl Kept {
    fn add(&mut self, key: Key, sound: Arc<Vec<i16>>, most: u64) {
        if self.lines.iter().any(|(k, _)| *k == key) {
            return;
        }
        self.bytes += size(&sound);
        self.lines.push_back((key, sound));
        while self.bytes > most {
            let Some((_, old)) = self.lines.pop_front() else {
                return;
            };
            self.bytes -= size(&old);
        }
    }
}

fn size(sound: &[i16]) -> u64 {
    size_of_val(sound) as u64
}

pub struct PhraseCache {
    /// For the memory and for the folder, each; 0 keeps nothing.
    most: u64,
    dir: Option<PathBuf>,
    kept: Mutex<Kept>,
}

impl PhraseCache {
    pub fn new(most: u64, dir: Option<PathBuf>) -> PhraseCache {
        PhraseCache {
            most,
            dir: dir.filter(|d| most > 0 && std::fs::create_dir_all(d).is_ok()),
            kept: Mutex::default(),
        }
    }

    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The voice that speaks from now on. Lines of any other are not found again.
    pub fn set_voice(&self, identity: String) {
        let mut kept = self.kept();
        if kept.voice != identity {
            let hits = kept.hits;
            *kept = Kept {
                voice: identity,
                hits,
                ..Kept::default()
            };
        }
    }

    /// How many lines are in memory, and how often one was found.
    pub fn counts(&self) -> (usize, u64) {
        let kept = self.kept();
        (kept.lines.len(), kept.hits)
    }

    pub fn get(&self, key: &Key) -> Option<Arc<Vec<i16>>> {
        let voice = {
            let mut kept = self.kept();
            if let Some(at) = kept.lines.iter().position(|(k, _)| k == key) {
                let line = kept.lines.remove(at)?;
                let sound = line.1.clone();
                kept.lines.push_back(line);
                kept.hits += 1;
                return Some(sound);
            }
            self.dir.as_ref()?;
            kept.voice.clone()
        };
        self.load_saved(key, &voice)
    }

    fn load_saved(&self, key: &Key, voice: &str) -> Option<Arc<Vec<i16>>> {
        let path = self.path(voice, key)?;
        // Even an interrupted write or a stray file cannot be a line longer than LONGEST.
        // Read one byte past that size to distinguish it from a valid line.
        let mut bytes = Vec::new();
        std::fs::File::open(&path)
            .ok()?
            .take((CHECK + LONGEST * 2 + 1) as u64)
            .read_to_end(&mut bytes)
            .ok()?;
        let Some(sound) = unpack(&bytes).map(Arc::new) else {
            let _ = std::fs::remove_file(&path); // it would stand in the way of a good one
            return None;
        };
        // Used now: the oldest go first.
        let _ = std::fs::File::options()
            .write(true)
            .open(&path)
            .and_then(|f| f.set_modified(SystemTime::now()));
        let mut kept = self.kept();
        // A change of voice or tuning can finish while the disk is busy. Never return the
        // old take for the new voice or let it become a hit on the next line.
        if kept.voice != voice {
            return None;
        }
        kept.hits += 1;
        kept.add(key.clone(), sound.clone(), self.most);
        Some(sound)
    }

    /// Keeps a line that was said to its end: from here on it is found. What comes back is for [`PhraseCache::save`].
    pub fn put(&self, key: Key, sound: Vec<i16>) -> Option<Unsaved> {
        if self.most == 0 || sound.is_empty() || sound.len() > LONGEST {
            return None;
        }
        let sound = Arc::new(sound);
        let mut kept = self.kept();
        let path = self.path(&kept.voice, &key);
        kept.add(key, sound.clone(), self.most);
        Some(Unsaved { path: path?, sound })
    }

    /// Writes a line to the folder. A disk may take its time, so nothing waits for this.
    pub fn save(&self, line: Unsaved) {
        if line.path.is_file() {
            return;
        }
        // Swapped in whole: the server may end this process at any moment.
        let tmp = line.path.with_extension("tmp");
        let written = std::fs::write(&tmp, pack(&line.sound)).and_then(|()| std::fs::rename(&tmp, &line.path));
        if written.is_err() {
            let _ = std::fs::remove_file(&tmp); // a full disk
        }
        self.prune();
    }

    /// Where the folder keeps a line, or would. No line is in its name.
    fn path(&self, voice: &str, key: &Key) -> Option<PathBuf> {
        let mut hash = Sha256::new();
        for part in ["1", voice, &key.rate.to_string(), &key.text] {
            hash.update((part.len() as u64).to_le_bytes());
            hash.update(part);
        }
        Some(self.dir.as_ref()?.join(format!("{}.pcm", &hex(hash)[..32])))
    }

    /// Takes the files used longest ago out of the folder while there is too much in it, and those that were never
    /// finished with them.
    fn prune(&self) {
        let Some(entries) = self.dir.as_ref().and_then(|d| std::fs::read_dir(d).ok()) else {
            return;
        };
        let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
            .flatten()
            .map(|e| (e.path(), e.metadata()))
            .filter(|(path, _)| path.extension().is_some_and(|x| x == "pcm" || x == "tmp"))
            .filter_map(|(path, about)| about.ok().and_then(|m| Some((m.modified().ok()?, m.len(), path))))
            .collect();
        files.sort();
        let mut total: u64 = files.iter().map(|(_, len, _)| len).sum();
        for (_, len, path) in files {
            if total <= self.most {
                return;
            }
            if std::fs::remove_file(path).is_ok() {
                total -= len;
            }
        }
    }
}

/// A line that is kept in memory and not yet in the folder.
pub struct Unsaved {
    path: PathBuf,
    sound: Arc<Vec<i16>>,
}

/// How many bytes of its hash stand before the sound: a crash or a power cut can leave a file short or full of zeros.
const CHECK: usize = 16;

fn pack(sound: &[i16]) -> Vec<u8> {
    let bytes: Vec<u8> = sound.iter().flat_map(|s| s.to_le_bytes()).collect();
    let mut file = Sha256::digest(&bytes)[..CHECK].to_vec();
    file.extend(bytes);
    file
}

fn unpack(file: &[u8]) -> Option<Vec<i16>> {
    let (check, bytes) = file.split_at_checked(CHECK)?;
    let (pairs, odd) = bytes.as_chunks::<2>();
    let good =
        !pairs.is_empty() && pairs.len() <= LONGEST && odd.is_empty() && Sha256::digest(bytes)[..CHECK] == *check;
    good.then(|| pairs.iter().map(|&p| i16::from_le_bytes(p)).collect())
}

fn hex(hash: Sha256) -> String {
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// What is in `files`, for [`super::voice_worker::Voice::identity`]: another content is another voice, whatever the
/// file's name, size or date. It reads them whole, while a voice loads, so the hash is a quick one and none that keeps
/// a secret. Another version of Rust may count another number: then the lines are made anew.
pub fn content_of<P: AsRef<Path>>(files: &[P]) -> std::io::Result<String> {
    let mut hash = std::hash::DefaultHasher::new();
    let mut buf = vec![0; 1 << 20];
    for file in files {
        let mut file = std::fs::File::open(file)?;
        let mut len = 0u64;
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hash.write(&buf[..n]);
            len += n as u64;
        }
        hash.write_u64(len); // where one ends and the next begins
    }
    Ok(format!("{:016x}", hash.finish()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kafka-phrases-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn key(text: &str, rate: i64) -> Key {
        Key::of(&[text.to_string()], rate).unwrap()
    }

    fn keep(c: &PhraseCache, key: Key, sound: Vec<i16>) {
        if let Some(line) = c.put(key, sound) {
            c.save(line);
        }
    }

    fn cache(most: u64, dir: &Path, voice: &str) -> PhraseCache {
        let c = PhraseCache::new(most, Some(dir.to_path_buf()));
        c.set_voice(voice.into());
        c
    }

    // test_cache_evicts_oldest_and_skips_long_lines
    #[test]
    fn the_line_used_longest_ago_goes_first_and_a_long_one_is_not_kept() {
        let c = PhraseCache::new(10, None);
        keep(&c, key("a", 0), vec![1, 2]);
        keep(&c, key("b", 0), vec![3, 4]);
        assert_eq!(*c.get(&key("a", 0)).unwrap(), [1, 2]); // now the newest
        keep(&c, key("c", 0), vec![5, 6]);
        assert!(c.get(&key("b", 0)).is_none() && c.get(&key("a", 0)).is_some() && c.get(&key("c", 0)).is_some());
        assert_eq!(c.counts(), (2, 3));
        let all = PhraseCache::new(u64::MAX, None);
        keep(&all, key("long", 0), vec![1; LONGEST + 1]);
        keep(&all, key("none", 0), vec![]);
        assert_eq!(all.counts(), (0, 0));
        let off = PhraseCache::new(0, None);
        keep(&off, key("a", 0), vec![1]);
        assert!(off.get(&key("a", 0)).is_none());
        assert_eq!(Key::of(&[], 0), None);
        assert_eq!((key("a", 99), key("a", -99)), (key("a", 10), key("a", -10)));
    }

    // test_phrase_cache_persists_to_disk_and_respects_fingerprint
    #[test]
    fn it_lasts_over_a_restart_and_belongs_to_one_voice() {
        let dir = folder("restart");
        let said = vec![258i16, -3, 7];
        keep(&cache(1 << 20, &dir, "a"), key("good game", 0), said.clone());
        let again = cache(1 << 20, &dir, "a");
        assert_eq!(*again.get(&key("good game", 0)).unwrap(), said);
        assert_eq!(again.counts(), (1, 1));
        // Another speed, another line, another voice; and the first voice again.
        assert!(again.get(&key("good game", 1)).is_none() && again.get(&key("good", 0)).is_none());
        again.set_voice("b".into());
        assert_eq!(again.counts().0, 0);
        assert!(again.get(&key("good game", 0)).is_none());
        again.set_voice("a".into());
        assert!(again.get(&key("good game", 0)).is_some());
        // A file that is cut, empty or full of zeros is no line, and makes room for a good one.
        let file = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
        let good = std::fs::read(&file).unwrap();
        assert_eq!(good[CHECK..], [2, 1, 253, 255, 7, 0]);
        for broken in [&good[..good.len() - 2], &good[..CHECK], b"123", b"", &[0; 40]] {
            std::fs::write(&file, broken).unwrap();
            let c = cache(1 << 20, &dir, "a");
            assert!(c.get(&key("good game", 0)).is_none(), "{broken:?}");
            keep(&c, key("good game", 0), said.clone());
            assert_eq!(std::fs::read(&file).unwrap(), good);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cache_miss_started_before_a_tuning_change_cannot_restore_the_old_voice() {
        let dir = folder("retuned");
        let saying = key("ready", 0);
        keep(&cache(1 << 20, &dir, "old"), saying.clone(), vec![1, 2]);
        let c = cache(1 << 20, &dir, "old");
        // Take the same snapshot as a miss, then finish the disk read after a settings change.
        let old = c.kept().voice.clone();
        c.set_voice("new".into());
        assert!(c.load_saved(&saying, &old).is_none());
        assert!(c.get(&saying).is_none());
        assert_eq!(c.counts(), (0, 0));
        keep(&c, saying.clone(), vec![3, 4]);
        assert_eq!(*c.get(&saying).unwrap(), [3, 4]);
        c.set_voice(old);
        assert_eq!(*c.get(&saying).unwrap(), [1, 2]);
        let file = c.path("old", &saying).unwrap();
        std::fs::write(&file, pack(&vec![1; LONGEST + 1])).unwrap();
        assert!(cache(1 << 20, &dir, "old").get(&saying).is_none());
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_line_that_cannot_be_written_leaves_nothing_behind() {
        let dir = folder("full");
        let c = cache(1 << 20, &dir, "a");
        let line = c.put(key("a", 0), vec![1; 4]).unwrap();
        let path = line.path.clone();
        std::fs::create_dir_all(path.join("in the way")).unwrap(); // so that the last step fails
        c.save(line);
        assert!(path.is_dir() && !path.with_extension("tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_folder_stays_small() {
        let dir = folder("small");
        let c = cache(50, &dir, "a");
        std::fs::write(dir.join("never-finished.tmp"), [0; 8]).unwrap();
        std::fs::write(dir.join("notes.txt"), [0; 100]).unwrap(); // not ours
        for (i, name) in ["a", "b", "c", "d"].into_iter().enumerate() {
            std::thread::sleep(Duration::from_millis(30)); // the files' times tell which is older
            keep(&c, key(name, 0), vec![i as i16; 4]); // 24 bytes
        }
        let fresh = || cache(50, &dir, "a");
        assert!(!dir.join("never-finished.tmp").exists() && dir.join("notes.txt").exists());
        assert!(fresh().get(&key("a", 0)).is_none() && fresh().get(&key("b", 0)).is_none());
        std::thread::sleep(Duration::from_millis(30));
        assert!(fresh().get(&key("c", 0)).is_some()); // used: now younger than d
        std::thread::sleep(Duration::from_millis(30));
        keep(&c, key("e", 0), vec![9; 4]);
        assert!(fresh().get(&key("d", 0)).is_none() && fresh().get(&key("c", 0)).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn another_content_is_another_voice() {
        let dir = folder("content");
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a"), dir.join("b"));
        let of = |x: &str, y: &str| {
            std::fs::write(&a, x).unwrap();
            std::fs::write(&b, y).unwrap();
            content_of(&[&a, &b]).unwrap()
        };
        let one = of("abc", "def");
        assert_eq!(of("abc", "def"), one);
        assert!(of("abd", "def") != one && of("abcd", "ef") != one && of("ab", "cdef") != one);
        assert!(content_of(&[dir.join("gone")]).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
