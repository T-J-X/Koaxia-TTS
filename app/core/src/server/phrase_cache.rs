//! Lines said before, kept as they sounded (`PhraseCache` in httpd.py): raid chat repeats itself ("inc", "pull in 3"),
//! and a repeat then plays at once, without the voice. In memory, and in `phrase_cache` next to the logs, where it lasts
//! over a restart. The folder is the Python worker's too; the names of its files are hashes that never meet.

use std::collections::VecDeque;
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
        let path = {
            let mut kept = self.kept();
            if let Some(at) = kept.lines.iter().position(|(k, _)| k == key) {
                let line = kept.lines.remove(at)?;
                let sound = line.1.clone();
                kept.lines.push_back(line);
                kept.hits += 1;
                return Some(sound);
            }
            self.path(&kept.voice, key)?
        };
        let bytes = std::fs::read(&path).ok()?;
        let (pairs, odd) = bytes.as_chunks::<2>();
        if pairs.is_empty() || !odd.is_empty() || pairs.len() > LONGEST {
            return None;
        }
        let sound = Arc::new(pairs.iter().map(|&p| i16::from_le_bytes(p)).collect::<Vec<_>>());
        // Used now: the oldest go first.
        let _ = std::fs::File::options()
            .write(true)
            .open(&path)
            .and_then(|f| f.set_modified(SystemTime::now()));
        let mut kept = self.kept();
        kept.hits += 1;
        kept.add(key.clone(), sound.clone(), self.most);
        Some(sound)
    }

    /// Keeps a line that was said to its end.
    pub fn put(&self, key: Key, sound: Vec<i16>) {
        if self.most == 0 || sound.is_empty() || sound.len() > LONGEST {
            return;
        }
        let sound = Arc::new(sound);
        let path = {
            let mut kept = self.kept();
            let path = self.path(&kept.voice, &key);
            kept.add(key, sound.clone(), self.most);
            path
        };
        let Some(path) = path.filter(|p| !p.exists()) else {
            return;
        };
        let bytes: Vec<u8> = sound.iter().flat_map(|s| s.to_le_bytes()).collect();
        // Swapped in whole: the server may end this process at any moment.
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, bytes).is_ok() && std::fs::rename(&tmp, &path).is_ok() {
            self.prune();
        }
    }

    /// Where the folder keeps a line, or would. The name tells nothing about what is said.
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

fn hex(hash: Sha256) -> String {
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// What is in `files`, for [`super::voice_worker::Voice::identity`]: another content is another voice, whatever the
/// file's name, size or date. It reads them whole.
pub fn content_of<P: AsRef<Path>>(files: &[P]) -> std::io::Result<String> {
    let mut hash = Sha256::new();
    let mut buf = vec![0; 1 << 20];
    for file in files {
        let mut file = std::fs::File::open(file)?;
        let mut len = 0u64;
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
            len += n as u64;
        }
        hash.update(len.to_le_bytes()); // where one ends and the next begins
    }
    Ok(hex(hash))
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

    fn cache(most: u64, dir: &Path, voice: &str) -> PhraseCache {
        let c = PhraseCache::new(most, Some(dir.to_path_buf()));
        c.set_voice(voice.into());
        c
    }

    // test_cache_evicts_oldest_and_skips_long_lines
    #[test]
    fn the_line_used_longest_ago_goes_first_and_a_long_one_is_not_kept() {
        let c = PhraseCache::new(10, None);
        c.put(key("a", 0), vec![1, 2]);
        c.put(key("b", 0), vec![3, 4]);
        assert_eq!(*c.get(&key("a", 0)).unwrap(), [1, 2]); // now the newest
        c.put(key("c", 0), vec![5, 6]);
        assert!(c.get(&key("b", 0)).is_none() && c.get(&key("a", 0)).is_some() && c.get(&key("c", 0)).is_some());
        assert_eq!(c.counts(), (2, 3));
        let all = PhraseCache::new(u64::MAX, None);
        all.put(key("long", 0), vec![1; LONGEST + 1]);
        all.put(key("none", 0), vec![]);
        assert_eq!(all.counts(), (0, 0));
        let off = PhraseCache::new(0, None);
        off.put(key("a", 0), vec![1]);
        assert!(off.get(&key("a", 0)).is_none());
        assert_eq!(Key::of(&[], 0), None);
        assert_eq!((key("a", 99), key("a", -99)), (key("a", 10), key("a", -10)));
    }

    // test_phrase_cache_persists_to_disk_and_respects_fingerprint
    #[test]
    fn it_lasts_over_a_restart_and_belongs_to_one_voice() {
        let dir = folder("restart");
        let said = vec![258i16, -3, 7];
        cache(1 << 20, &dir, "a").put(key("good game", 0), said.clone());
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
        // A file that somebody cut is no line.
        let file = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
        assert_eq!(std::fs::read(&file).unwrap(), [2, 1, 253, 255, 7, 0]);
        for broken in [&b"123"[..], b""] {
            std::fs::write(&file, broken).unwrap();
            assert!(cache(1 << 20, &dir, "a").get(&key("good game", 0)).is_none());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_folder_stays_small() {
        let dir = folder("small");
        let c = cache(20, &dir, "a");
        std::fs::write(dir.join("never-finished.tmp"), [0; 8]).unwrap();
        std::fs::write(dir.join("notes.txt"), [0; 100]).unwrap(); // not ours
        for (i, name) in ["a", "b", "c", "d"].into_iter().enumerate() {
            std::thread::sleep(Duration::from_millis(30)); // the files' times tell which is older
            c.put(key(name, 0), vec![i as i16; 4]);
        }
        let fresh = || cache(20, &dir, "a");
        assert!(!dir.join("never-finished.tmp").exists() && dir.join("notes.txt").exists());
        assert!(fresh().get(&key("a", 0)).is_none() && fresh().get(&key("b", 0)).is_none());
        std::thread::sleep(Duration::from_millis(30));
        assert!(fresh().get(&key("c", 0)).is_some()); // used: now younger than d
        std::thread::sleep(Duration::from_millis(30));
        c.put(key("e", 0), vec![9; 4]);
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
