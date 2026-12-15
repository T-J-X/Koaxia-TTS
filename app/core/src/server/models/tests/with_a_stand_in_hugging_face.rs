//! Downloads and search against a stand-in Hugging Face (a small HTTP server on 127.0.0.1), reached through the
//! `KAFKA_TTS_TEST_HF_ENDPOINT` hook, with the disk's free space from `KAFKA_TTS_TEST_DISK_FREE`: the Python
//! tests that monkeypatch `urlopen` and `shutil.disk_usage`. The hooks are process-wide, so each test holds
//! the hooks' lock.

use super::*;
use std::io::{BufRead, BufReader};
use std::net::{TcpListener, TcpStream};
use std::sync::Condvar;
use std::sync::mpsc;
use std::time::Instant;

/// A gate the slow answer waits at.
#[derive(Default)]
struct Gate {
    open: Mutex<bool>,
    cv: Condvar,
}

impl Gate {
    fn open(&self) {
        *self.open.lock().unwrap() = true;
        self.cv.notify_all();
    }

    fn wait(&self) {
        let mut open = self.open.lock().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !*open && Instant::now() < deadline {
            open = self.cv.wait_timeout(open, Duration::from_millis(50)).unwrap().0;
        }
    }
}

enum Answer {
    Ok(Vec<u8>),
    Status(u16),
    Redirect(String),
    /// `first`, then (once the gate opens) `rest`, under one Content-Length.
    Slow {
        first: Vec<u8>,
        rest: Vec<u8>,
        gate: Arc<Gate>,
    },
}

type Route = Arc<dyn Fn(&str) -> Answer + Send + Sync>;

struct FakeHf {
    base: String,
    seen: Arc<Mutex<Vec<String>>>,
    route: Arc<Mutex<Route>>,
}

impl FakeHf {
    fn start() -> FakeHf {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        let route: Arc<Mutex<Route>> = Arc::new(Mutex::new(Arc::new(|_: &str| Answer::Status(404))));
        let (seen2, route2) = (seen.clone(), route.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (seen, route) = (seen2.clone(), route2.clone());
                std::thread::spawn(move || answer(stream, &seen, &route));
            }
        });
        FakeHf { base, seen, route }
    }

    fn route(&self, f: impl Fn(&str) -> Answer + Send + Sync + 'static) {
        *self.route.lock().unwrap() = Arc::new(f);
        self.seen.lock().unwrap().clear();
    }

    fn clear_seen(&self) {
        self.seen.lock().unwrap().clear();
    }

    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

fn answer(stream: TcpStream, seen: &Mutex<Vec<String>>, route: &Mutex<Route>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
    }
    let path = request_line.split(' ').nth(1).unwrap_or("").to_string();
    seen.lock().unwrap().push(path.clone());
    let route = route.lock().unwrap().clone();
    let mut out = stream;
    let head = |code: u16, len: usize, extra: &str| {
        format!(
            "HTTP/1.1 {code} {}\r\nContent-Length: {len}\r\n{extra}Connection: close\r\n\r\n",
            hf_http::reason_phrase(code)
        )
    };
    let _ = match route(&path) {
        Answer::Ok(body) => out
            .write_all(head(200, body.len(), "").as_bytes())
            .and_then(|()| out.write_all(&body)),
        Answer::Status(code) => out
            .write_all(head(code, 2, "").as_bytes())
            .and_then(|()| out.write_all(b"{}")),
        Answer::Redirect(to) => out.write_all(head(302, 0, &format!("Location: {to}\r\n")).as_bytes()),
        Answer::Slow { first, rest, gate } => out
            .write_all(head(200, first.len() + rest.len(), "").as_bytes())
            .and_then(|()| out.write_all(&first))
            .and_then(|()| out.flush())
            .and_then(|()| {
                gate.wait();
                out.write_all(&rest)
            }),
    };
}

fn ok_json(v: &Json) -> Answer {
    Answer::Ok(v.dumps().into_bytes())
}

fn siblings(files: &[(&str, i64)]) -> Json {
    Json::obj().with("siblings", Json::Array(files.iter().map(|(n, s)| sib(n, *s)).collect()))
}

/// Sets a test hook (the caller holds the hooks' lock).
fn set_env(name: &str, value: &str) {
    // SAFETY: every test that sets or reads the hooks holds `hooks::env_lock()`.
    unsafe { std::env::set_var(name, value) };
}

/// Holds the hooks' lock with the stand-in endpoint and plenty of disk; clears the hooks when dropped.
struct Hooks(#[allow(dead_code)] MutexGuard<'static, ()>);

impl Hooks {
    fn new(hf: &FakeHf) -> Hooks {
        let guard = hooks::env_lock();
        set_env("KAFKA_TTS_TEST_HF_ENDPOINT", &hf.base);
        set_env("KAFKA_TTS_TEST_DISK_FREE", &(500u64 << 30).to_string());
        Hooks(guard)
    }
}

impl Drop for Hooks {
    fn drop(&mut self) {
        for name in [
            "KAFKA_TTS_TEST_HF_ENDPOINT",
            "KAFKA_TTS_TEST_DISK_FREE",
            "KAFKA_TTS_TEST_HARDWARE",
        ] {
            // SAFETY: the hooks' lock is still held (it is released after this).
            unsafe { std::env::remove_var(name) };
        }
    }
}

fn wait_until(what: &str, f: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn part_files(dir: &Path) -> Vec<PathBuf> {
    let mut entries = Vec::new();
    walk(dir, &mut entries);
    entries
        .into_iter()
        .filter(|(_, name, _)| name.ends_with(".part"))
        .map(|(p, _, _)| p)
        .collect()
}

fn downloading(mm: &ModelManager) -> bool {
    mm.hf_status().get("downloading").unwrap().truthy()
}

#[test]
fn hf_download_security_locking_progress_and_cancel() {
    let hf = FakeHf::start();
    let _hooks = Hooks::new(&hf);
    let tmp = TempDir::new("dl");
    let mm = ModelManager::new(&tmp.path().join("state"), None, None);

    // Traversal inside the siblings list.
    hf.route(|_| ok_json(&siblings(&[("../../etc/passwd", 10)])));
    let (status, payload) = mm.start_hf_download("owner/traversal-test");
    assert_eq!(status, 400);
    assert!(str_of(&payload, "error").to_lowercase().contains("traversal"));
    assert_eq!(hf.seen(), ["/api/models/owner/traversal-test?blobs=true"]);

    // HTTP 403 for the details: gated.
    hf.route(|_| Answer::Status(403));
    let (status, payload) = mm.start_hf_download("owner/gated-repo");
    assert_eq!(status, 403);
    assert_eq!(payload.get("gated"), Some(&Json::Bool(true)));
    assert_eq!(payload.get("needs_login"), Some(&Json::Bool(true)));

    // A 404 or a server error: unreachable (502), with Python's HTTPError words.
    hf.route(|_| Answer::Status(500));
    let (status, payload) = mm.start_hf_download("owner/broken");
    assert_eq!(status, 502);
    assert_eq!(
        str_of(&payload, "error"),
        "Hugging Face unreachable: HTTP Error 500: Internal Server Error"
    );
    assert_eq!(
        str_of(&mm.hf_status(), "error"),
        "HTTPError: HTTP Error 500: Internal Server Error"
    );

    // Not enough disk space.
    hf.route(|_| ok_json(&siblings(&[("model.safetensors", 500 * GIB_I)])));
    set_env("KAFKA_TTS_TEST_DISK_FREE", &(1u64 << 30).to_string());
    let (status, payload) = mm.start_hf_download("owner/too-big");
    assert_eq!(status, 400);
    assert_eq!(
        str_of(&payload, "error"),
        "insufficient disk space: need ~500.50 GB (including 512 MB buffer), have 1.00 GB free"
    );
    set_env("KAFKA_TTS_TEST_DISK_FREE", &(500u64 << 30).to_string());
    assert!(!downloading(&mm));

    // A slow download: the lock is shared (409), and cancel stops it mid-stream with no .part left.
    let gate = Arc::new(Gate::default());
    let gate2 = gate.clone();
    hf.route(move |path| {
        if path.starts_with("/api/models/") {
            ok_json(&siblings(&[("config.json", 10), ("model.safetensors", 2 << 20)]))
        } else if path.ends_with("config.json") {
            Answer::Ok(br#"{"tts_model_type":"base"}"#.to_vec())
        } else {
            Answer::Slow {
                first: vec![b'A'; 1 << 20],
                rest: vec![b'B'; 16],
                gate: gate2.clone(),
            }
        }
    });
    let (status, payload) = mm.start_hf_download("owner/slow-repo");
    assert_eq!(status, 202);
    assert_eq!(
        payload.dumps(),
        r#"{"ok": true, "repo": "owner/slow-repo", "status": "Downloading owner/slow-repo..."}"#
    );
    wait_until("the first chunk", || {
        str_of(&mm.hf_status(), "status").starts_with("Downloading model.safetensors (")
            && str_of(&mm.hf_status(), "status").ends_with(" MB)")
    });
    let summary = mm.downloading_summary().unwrap();
    assert_eq!(str_of(&summary, "id"), "hf:owner/slow-repo");
    assert_eq!(str_of(&summary, "name"), "slow-repo");

    let (status, payload) = mm.start_hf_download("owner/other");
    assert_eq!(status, 409);
    assert_eq!(
        str_of(&payload, "error"),
        "another download is already active (owner/slow-repo)"
    );
    assert_eq!(
        mm.start_download(spec("luxtts"), None),
        (
            false,
            "wait for hf:owner/slow-repo to finish downloading first".to_string()
        )
    );
    assert_eq!(
        mm.delete_model("hf:owner/slow-repo"),
        (false, "slow-repo is currently downloading".to_string())
    );

    assert!(mm.cancel_download());
    assert_eq!(str_of(&mm.hf_status(), "status"), "Cancelling download...");
    gate.open();
    wait_until("the cancel", || !downloading(&mm));
    let st = mm.hf_status();
    assert_eq!(str_of(&st, "error"), "cancelled");
    assert_eq!(st.get("pct"), Some(&Json::Int(0)));
    let dl_dir = mm.models_dir().join("owner--slow-repo");
    assert_eq!(part_files(&dl_dir), Vec::<PathBuf>::new());
    assert!(dl_dir.join(".kafka_downloading").exists());
    assert!(!is_hf_complete(&dl_dir));

    // A full download, the weights through a redirect: it shows in installed_hf.
    hf.route(|path| {
        if path.starts_with("/api/models/") {
            ok_json(&siblings(&[
                ("config.json", 25),
                ("model.safetensors", 12),
                (".gitattributes", 5),
                ("README.md", 3),
            ]))
        } else if path.ends_with("config.json") {
            Answer::Ok(br#"{"tts_model_type":"base"}"#.to_vec())
        } else if path.starts_with("/cdn/") {
            Answer::Ok(b"modelweights".to_vec())
        } else {
            Answer::Redirect("/cdn/weights".into())
        }
    });
    let (status, _) = mm.start_hf_download("owner/good-qwen");
    assert_eq!(status, 202);
    wait_until("the download", || !downloading(&mm));
    let st = mm.hf_status();
    assert_eq!(str_of(&st, "error"), "");
    assert_eq!(str_of(&st, "status"), "good-qwen ready");
    assert_eq!(st.get("pct"), Some(&Json::Int(100)));
    let installed = st.get("installed_hf").unwrap().as_array().unwrap();
    assert!(
        installed
            .iter()
            .any(|x| str_of(x, "repo") == "owner/good-qwen" && str_of(x, "runtime_support") == "native_qwen")
    );
    let good = mm.models_dir().join("owner--good-qwen");
    assert_eq!(fs::read(good.join("model.safetensors")).unwrap(), b"modelweights");
    assert_eq!(part_files(&good), Vec::<PathBuf>::new());
    assert!(!good.join(".kafka_downloading").exists());
    assert!(!good.join("README.md").exists() && !good.join(".gitattributes").exists());
    assert_eq!(
        fs::read_to_string(good.join(".kafka_complete.json")).unwrap(),
        "{\n  \"repo\": \"owner/good-qwen\",\n  \"files\": [\n    \"config.json\",\n    \"model.safetensors\"\n  ]\n}"
    );
    assert_eq!(
        hf.seen(),
        [
            "/api/models/owner/good-qwen?blobs=true",
            "/owner/good-qwen/resolve/main/config.json",
            "/owner/good-qwen/resolve/main/model.safetensors",
            "/cdn/weights",
        ]
    );

    // Again: every file is there at its size, so nothing is fetched.
    hf.clear_seen();
    let (status, _) = mm.start_hf_download("owner/good-qwen");
    assert_eq!(status, 202);
    wait_until("the check", || !downloading(&mm));
    assert_eq!(hf.seen(), ["/api/models/owner/good-qwen?blobs=true"]);
    assert_eq!(str_of(&mm.hf_status(), "status"), "good-qwen ready");
}

#[test]
fn hf_download_of_a_gated_repo_says_it_needs_a_login() {
    let hf = FakeHf::start();
    let _hooks = Hooks::new(&hf);
    let tmp = TempDir::new("gated");
    let mm = ModelManager::new(&tmp.path().join("state"), None, None);

    hf.route(|path| {
        if path.starts_with("/api/models/") {
            let mut meta = siblings(&[("config.json", 25), ("model.safetensors", 12)]);
            meta.set("id", Json::from("owner/gated-tts"));
            meta.set("gated", Json::from("manual"));
            ok_json(&meta)
        } else {
            Answer::Status(401)
        }
    });
    let (status, body) = mm.start_hf_download("owner/gated-tts");
    assert_eq!(status, 403);
    assert_eq!(body, GatedModelError::new("owner/gated-tts", "").payload());
    assert_eq!(str_of(&body, "url"), "https://huggingface.co/owner/gated-tts");
    assert!(str_of(&body, "error").contains("needs a Hugging Face login"));
    assert_eq!(hf.seen(), ["/api/models/owner/gated-tts?blobs=true"]);
    assert!(!mm.models_dir().join("owner--gated-tts").exists());
    let st = mm.hf_status();
    assert_eq!(st.get("downloading"), Some(&Json::Bool(false)));
    assert_eq!(st.get("needs_login"), Some(&Json::Bool(true)));
    assert_eq!(str_of(&st, "error_kind"), NEEDS_HF_LOGIN);

    // "gated": false (and its spellings) is not gated.
    for not_gated in ["false", "0", "\"\"", "\"False\"", "null"] {
        let not_gated = j(not_gated);
        hf.route(move |path| {
            if path.starts_with("/api/models/") {
                let mut meta = siblings(&[("config.json", 2)]);
                meta.set("gated", not_gated.clone());
                ok_json(&meta)
            } else {
                Answer::Ok(b"{}".to_vec())
            }
        });
        assert_eq!(mm.start_hf_download("owner/open-tts").0, 202);
        wait_until("the download", || !downloading(&mm));
    }

    // A private repository whose files answer 401: the background download ends with the same words.
    hf.route(|path| {
        if path.starts_with("/api/models/") {
            ok_json(&siblings(&[("model.safetensors", 12)]))
        } else {
            Answer::Status(401)
        }
    });
    assert_eq!(mm.start_hf_download("owner/private-tts").0, 202);
    wait_until("the refusal", || !downloading(&mm));
    let st = mm.hf_status();
    assert_eq!(st.get("needs_login"), Some(&Json::Bool(true)));
    assert!(str_of(&st, "error").starts_with("owner/private-tts needs a Hugging Face login"));
    assert_eq!(
        part_files(&mm.models_dir().join("owner--private-tts")),
        Vec::<PathBuf>::new()
    );

    // The next download starts clean: no stale login error.
    hf.route(|path| {
        if path.starts_with("/api/models/") {
            ok_json(&siblings(&[("config.json", 2)]))
        } else {
            Answer::Ok(b"{}".to_vec())
        }
    });
    assert_eq!(mm.start_hf_download("owner/open-tts").0, 202);
    assert_eq!(str_of(&mm.hf_status(), "error_kind"), "");
    assert_eq!(mm.hf_status().get("needs_login"), Some(&Json::Bool(false)));
    wait_until("the download", || !downloading(&mm));
    assert_eq!(mm.hf_status().get("needs_login"), Some(&Json::Bool(false)));
    // This stand-in has no weights: the download ends as incomplete.
    assert_eq!(
        str_of(&mm.hf_status(), "error"),
        "RuntimeError: download of open-tts did not include all required files"
    );
}

#[test]
fn a_catalog_download_calls_on_ready() {
    let hf = FakeHf::start();
    let _hooks = Hooks::new(&hf);
    let tmp = TempDir::new("catalog");
    let mm = ModelManager::new(&tmp.path().join("state"), None, None);
    hf.route(|path| {
        if path.starts_with("/api/models/YatharthS/LuxTTS") {
            ok_json(&siblings(&[
                ("config.json", 2),
                ("tokens.txt", 3),
                ("model.pt", 4),
                ("vocoder/vocos.bin", 5),
                ("extra.bin", 6),
            ]))
        } else {
            let name = path.rsplit('/').next().unwrap_or("");
            Answer::Ok(name.as_bytes().to_vec())
        }
    });
    let (tx, rx) = mpsc::channel();
    let (ok, msg) = mm.start_download(
        pinned_to_stand_in(spec("luxtts")),
        Some(Box::new(move |ready: ModelSpec| tx.send(ready.id).unwrap())),
    );
    assert!(ok);
    assert_eq!(msg, "downloading LuxTTS Turbo from Hugging Face");
    assert_eq!(
        mm.start_download(pinned_to_stand_in(spec("luxtts")), None),
        (true, "already downloading LuxTTS Turbo".to_string())
    );
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), "luxtts");
    wait_until("the download", || !downloading(&mm));
    let lux = mm.user_folder(&spec("luxtts"));
    assert_eq!(mm.resolve_path(&spec("luxtts")), Some(lux.clone()));
    assert_eq!(fs::read(lux.join("vocoder").join("vocos.bin")).unwrap(), b"vocos.bin");
    assert!(!lux.join("extra.bin").exists());
    let row = mm
        .list_models()
        .into_iter()
        .find(|r| str_of(r, "id") == "luxtts")
        .unwrap();
    assert_eq!(row.get("installed"), Some(&Json::Bool(true)));
    assert_eq!(row.get("can_delete"), Some(&Json::Bool(true)));
    assert_eq!(mm.downloading_summary(), None);
}

/// `spec` with each file pinned to what the stand-in serves for it (its own name, as bytes).
fn pinned_to_stand_in(mut spec: ModelSpec) -> ModelSpec {
    spec.sha256 = spec
        .files
        .iter()
        .map(|rel| {
            let name = rel.rsplit('/').next().unwrap_or("");
            (rel.clone(), hex(&Sha256::digest(name.as_bytes())))
        })
        .collect();
    spec
}

/// LuxTTS comes from a repository the kit does not control: it is fetched at the pinned commit, a file whose
/// SHA-256 is not the pinned one never takes its place, and a file already there with the right size but not the
/// right bytes is fetched again rather than kept.
#[test]
fn a_pinned_model_is_fetched_at_its_commit_and_refused_when_changed() {
    let hf = FakeHf::start();
    let _hooks = Hooks::new(&hf);
    let tmp = TempDir::new("pinned");
    let mm = ModelManager::new(&tmp.path().join("state"), None, None);
    let lux = spec("luxtts");
    assert_eq!(lux.revision.len(), 40, "LuxTTS is pinned to a full commit");
    for rel in &lux.files {
        let pin = lux.pinned_sha256(rel).unwrap_or_else(|| panic!("{rel} has no SHA-256"));
        assert!(pin.len() == 64 && pin.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
    }
    let api = format!("/api/models/YatharthS/LuxTTS/revision/{}?blobs=true", lux.revision);
    let file = |rel: &str| format!("/YatharthS/LuxTTS/resolve/{}/{rel}", lux.revision);

    // The repository now serves other bytes: refused, nothing kept.
    let api_c = api.clone();
    hf.route(move |path| {
        if path == api_c {
            ok_json(&siblings(&[
                ("config.json", 7),
                ("tokens.txt", 7),
                ("model.pt", 7),
                ("vocoder/vocos.bin", 7),
            ]))
        } else {
            Answer::Ok(b"changed".to_vec())
        }
    });
    assert!(mm.start_download(lux.clone(), None).0);
    wait_until("the refusal", || !downloading(&mm));
    let folder = mm.user_folder(&lux);
    assert_eq!(
        str_of(&mm.hf_status(), "error"),
        "ValueError: config.json from Hugging Face is not the file this kit was made for (SHA-256 mismatch): not used"
    );
    assert_eq!(hf.seen(), [api.clone(), file("config.json")]);
    assert!(!folder.join("config.json").exists());
    assert!(!folder.join(".kafka_complete.json").exists());
    assert_eq!(part_files(&folder), Vec::<PathBuf>::new());
    assert_eq!(mm.resolve_path(&lux), None);

    // A config.json of the right size but other bytes is not taken as verified: it is fetched again.
    fs::write(folder.join("config.json"), b"CONFIG.JSON").unwrap();
    let api_c = api.clone();
    hf.route(move |path| {
        if path == api_c {
            ok_json(&siblings(&[
                ("config.json", 11),
                ("tokens.txt", 10),
                ("model.pt", 8),
                ("vocoder/vocos.bin", 9),
            ]))
        } else {
            Answer::Ok(path.rsplit('/').next().unwrap_or("").as_bytes().to_vec())
        }
    });
    let pinned = pinned_to_stand_in(lux.clone());
    assert!(mm.start_download(pinned.clone(), None).0);
    wait_until("the download", || !downloading(&mm));
    assert_eq!(str_of(&mm.hf_status(), "error"), "");
    assert!(hf.seen().contains(&file("config.json")), "{:?}", hf.seen());
    assert_eq!(fs::read(folder.join("config.json")).unwrap(), b"config.json");
    assert_eq!(mm.resolve_path(&pinned), Some(folder.clone()));

    // Now every file is there with its pinned bytes: nothing is fetched again.
    hf.clear_seen();
    assert!(mm.start_download(pinned, None).0);
    wait_until("the check", || !downloading(&mm));
    assert_eq!(hf.seen(), [api]);
}

/// A pinned model takes exactly its pinned files, at its commit: a file the listing adds is never fetched.
#[test]
fn a_pinned_plan_is_its_pinned_files() {
    let hf = FakeHf::start();
    let _hooks = Hooks::new(&hf);
    let tmp = TempDir::new("pinned-plan");
    let mm = ModelManager::new(&tmp.path().join("state"), None, None);
    let qwen = spec("qwen-0.6b");
    hf.route(|path| {
        if path.starts_with("/api/models/") {
            ok_json(&siblings(&[
                ("config.json", 2),
                ("model.safetensors", 3),
                ("evil.py", 4),
            ]))
        } else {
            Answer::Status(404)
        }
    });
    let plan = mm.fetch_repo_plan(&qwen).unwrap();
    let pinned: Vec<String> = qwen.sha256.iter().map(|(name, _)| name.clone()).collect();
    assert_eq!(plan.wanted, pinned);
    assert!(!plan.wanted.iter().any(|n| n == "evil.py"));
    assert_eq!(
        hf.seen(),
        [format!(
            "/api/models/Qwen/Qwen3-TTS-12Hz-0.6B-Base/revision/{}?blobs=true",
            qwen.revision
        )]
    );
    for spec in catalog() {
        assert_eq!(spec.revision.len(), 40, "{} is pinned to a full commit", spec.id);
        assert!(
            spec.required_files.iter().all(|f| spec.pinned_sha256(f).is_some()),
            "{}",
            spec.id
        );
    }
}

#[test]
fn search_scores_results_and_fails_offline() {
    let hf = FakeHf::start();
    let _hooks = Hooks::new(&hf);
    let hw = j(
        r#"{"gpu": {"name": "RTX 4080", "vram_total_gb": 16.0, "vram_free_gb": 12.0, "cuda_available": true, "driver": "560", "count": 1},
                   "cpu": {"name": "Ryzen 7", "physical_cores": 8, "logical_threads": 16},
                   "ram": {"total_gb": 32.0, "available_gb": 24.0}, "disk_free_gb": 120.0}"#,
    );
    let sample = Json::Array(vec![
        j(&format!(
            r#"{{"id": "Qwen/Qwen3-TTS-12Hz-0.6B-Base", "author": "Qwen", "downloads": 50000, "likes": 400,
                "tags": ["text-to-speech", "qwen3_tts"], "gated": false,
                "siblings": [{{"rfilename": "model.safetensors", "size": {}}}]}}"#,
            (1.4 * GIB_I as f64) as i64
        )),
        j(&format!(
            r#"{{"id": "hexgrad/Kokoro-82M", "downloads": 90000, "likes": 900, "tags": ["text-to-speech"],
                "gated": false, "siblings": [{{"rfilename": "kokoro.pth", "size": {}}}]}}"#,
            (0.3 * GIB_I as f64) as i64
        )),
        j(r#"{"id": "no-slash"}"#),
        j("42"),
    ]);
    hf.route(move |_| ok_json(&sample));

    let installed: BTreeSet<String> = ["hexgrad/kokoro-82m".to_string()].into();
    let results = search_hf_models(
        " qwen tts ",
        &hw,
        10,
        &installed,
        Some("Qwen/Qwen3-TTS-12Hz-1.7B-Base"),
        Some("qwen/qwen3-tts-12hz-0.6b-base"),
        37,
    )
    .unwrap();
    assert_eq!(
        hf.seen(),
        ["/api/models?pipeline_tag=text-to-speech&sort=downloads&direction=-1&limit=10&search=qwen+tts&full=true"]
    );
    assert_eq!(results.len(), 2);
    assert_eq!(
        results[0].dumps(),
        r#"{"repo": "Qwen/Qwen3-TTS-12Hz-0.6B-Base", "author": "Qwen", "name": "Qwen3-TTS-12Hz-0.6B-Base", "downloads": 50000, "likes": 400, "tags": ["text-to-speech", "qwen3_tts"], "gated": false, "weights_gb": 1.4, "est_vram_gb": 2.15, "compat_level": "fits", "compat_label": "FITS VRAM", "compat_reason": "~2.1 GB VRAM (1.40 GB weights + CUDA context/KV cache) fits 16.0 GB GPU with WoW headroom", "lightweight": false, "zero_vram": false, "runtime_support": "native_qwen", "runtime_label": "1-Click Hot-Swap Supported", "installed": false, "active": false, "downloading": true, "download_pct": 37, "local_id": "qwen-0.6b"}"#
    );
    let kokoro = &results[1];
    assert_eq!(str_of(kokoro, "author"), "hexgrad");
    assert_eq!(str_of(kokoro, "runtime_support"), "external_only");
    assert_eq!(str_of(kokoro, "local_id"), "hf:hexgrad/Kokoro-82M");
    assert_eq!(kokoro.get("installed"), Some(&Json::Bool(true)));
    assert_eq!(kokoro.get("download_pct"), Some(&Json::Int(100)));

    // The limit is clamped, and an empty query sends no search.
    search_hf_models("", &hw, 500, &BTreeSet::new(), None, None, 0).unwrap();
    search_hf_models("", &hw, 0, &BTreeSet::new(), None, None, 0).unwrap();
    assert_eq!(
        hf.seen()[1..],
        [
            "/api/models?pipeline_tag=text-to-speech&sort=downloads&direction=-1&limit=50&full=true",
            "/api/models?pipeline_tag=text-to-speech&sort=downloads&direction=-1&limit=15&full=true"
        ]
    );

    // Not a list: no results. Not JSON: a ValueError.
    hf.route(|_| Answer::Ok(b"{}".to_vec()));
    assert_eq!(
        search_hf_models("x", &hw, 5, &BTreeSet::new(), None, None, 0).unwrap(),
        Vec::<Json>::new()
    );
    hf.route(|_| Answer::Ok(b"<html>".to_vec()));
    assert!(matches!(
        search_hf_models("x", &hw, 5, &BTreeSet::new(), None, None, 0),
        Err(HfError::Invalid(_))
    ));

    // Offline.
    let closed = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    set_env("KAFKA_TTS_TEST_HF_ENDPOINT", &format!("http://127.0.0.1:{closed}"));
    let err = search_hf_models("qwen", &hw, 5, &BTreeSet::new(), None, None, 0).unwrap_err();
    assert_eq!(err.type_name(), "URLError");
    assert!(err.to_string().starts_with("<urlopen error "), "{err}");

    // The hardware hook.
    set_env("KAFKA_TTS_TEST_HARDWARE", &hw.dumps());
    assert_eq!(crate::server::hardware::detect_hardware(None), hw);
    set_env("KAFKA_TTS_TEST_DISK_FREE", &(3u64 << 29).to_string());
    assert_eq!(crate::server::hardware::detect_disk_free_gb(None), 1.5);
}
