//! The previews of the installer's window (`app/ui/dev/setup.json`, used by `dev/mock_setup.js` and
//! `tools/shot_installer.js`) are what the window itself shows at those moments.
//! `KAFKA_WRITE_MOCK=1 cargo test -p kafka_app_core --test mock_setup` writes the file again.

use std::path::{Path, PathBuf};

use kafka_app_core::install::options::EXIT_BUSY;
use kafka_app_core::setup::choices::{drives_with_room, folder};
use kafka_app_core::setup::probes::{self, Info};
use kafka_app_core::setup::progress::{Note, Report, Step, write};
use kafka_app_core::setup::session::Session;
use kafka_app_core::wow::Detection;
use serde_json::{Map, Value, json};

const RUN: &str = "preview00";
const T0: u64 = 1_700_000_000_000;

struct Moments {
    dir: PathBuf,
    views: Map<String, Value>,
}

impl Moments {
    /// The window's view `after` seconds into the step `make` left the installer in.
    fn at(&mut self, name: &str, after: u64, make: impl FnOnce(&mut Report)) {
        let mut report = Report::new(RUN, false, T0);
        make(&mut report);
        let file = self.dir.join("progress.json");
        let now = T0 + after * 1000;
        write(&file, &report, now).unwrap();
        let mut session = Session::watching(RUN, T0);
        session.read(&file);
        self.view(name, &mut session, now);
    }

    fn view(&mut self, name: &str, session: &mut Session, now: u64) {
        self.views.insert(name.into(), json!(session.view(now)));
    }
}

fn views() -> Value {
    let dir = std::env::temp_dir().join(format!("koaxia-mock-setup-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut m = Moments {
        dir: dir.clone(),
        views: Map::new(),
    };
    let mut asking = Session::asking(RUN, T0);
    m.view("permission", &mut asking, T0);
    asking.answered(Ok(false));
    m.view("declined", &mut asking, T0);
    let mut busy = Session::watching(RUN, T0);
    busy.gone(Some(EXIT_BUSY));
    m.view("busy", &mut busy, T0);
    let mut lost = Session::watching(RUN, T0);
    lost.gone(None);
    m.view("lost", &mut lost, T0);

    let into = |step: Step| {
        move |r: &mut Report| {
            if step > Step::Check {
                r.changes();
            }
            r.step(step, T0);
        }
    };
    m.at("game", 20, |r| r.game(true, T0));
    m.at("check", 2, into(Step::Check));
    m.at("files", 3, into(Step::Files));
    m.at("python", 144, into(Step::Python));
    m.at("app", 3, into(Step::App));
    m.at("test", 95, into(Step::Test));
    m.at("cancelled", 5, |r| r.cancelled());
    m.at("no-room", 2, |r| {
        r.stopped(
            r"Kafka needs about 13 GB free on C:\ and there is 6 GB. Empty the Recycle Bin and delete the downloaded zip (the unzipped folder is enough), then run the install again.",
            false,
        );
    });
    m.at("stopped", 144, |r| {
        into(Step::Python)(r);
        r.stopped(
            "Installing PyTorch failed: No space left on device. Make room on the disk.",
            false,
        );
    });
    m.at("stopped-long", 6, |r| {
        into(Step::App)(r);
        r.stopped(
            "The voice is installed but WoW could not use it: The voice engine's signature: Windows does not trust the certificate that kafka_sapi.dll was signed with. Do this: turn off any antivirus that checks signatures, restart the PC and install again. If it stops here again, double-click 'Kafka Doctor' on the desktop and send KafkaDoctor.txt.",
            false,
        );
    });
    m.at("full-kit", 2, |r| r.stopped("", true));
    m.at("done", 0, |r| r.done(&[]));
    m.at("done-notes", 0, |r| {
        r.done(&[Note::NotReady, Note::Restart, Note::FilesKept])
    });
    let _ = std::fs::remove_dir_all(dir);
    Value::Object(m.views)
}

fn infos() -> Value {
    let dir = r"C:\Program Files\Koaxia TTS";
    let card = ["NVIDIA GeForce RTX 3070 Ti".to_string()];
    let wow = |flavours: &[&str]| {
        probes::wow(&Detection {
            wow_flavours: flavours.iter().map(|f| f.to_string()).collect(),
            addon_flavours: Vec::new(),
        })
    };
    let first = Info {
        version: "0.14.0".into(),
        asks: true,
        installed: false,
        gpu: probes::gpu(&card),
        wow: wow(&["retail", "classic"]),
        folder: folder(dir, None, Some(200), 13),
        drives: Vec::new(),
        name: String::new(),
        start_with_windows: true,
    };
    let disks = [("C:\\", 6), ("D:\\", 340), ("E:\\", 52)].map(|(root, gb)| (root.to_string(), gb));
    json!({
        "first": first,
        "again": Info {
            installed: true,
            name: "Thrall".into(),
            start_with_windows: false,
            folder: folder(r"D:\Games and voices\Koaxia TTS", None, Some(340), 7),
            ..first.clone()
        },
        "no-space": Info {
            folder: folder(dir, None, Some(6), 13),
            drives: drives_with_room(&disks, 13),
            ..first.clone()
        },
        "no-card": Info {
            gpu: probes::gpu(&["Intel(R) UHD Graphics".into()]),
            wow: wow(&[]),
            folder: folder(dir, None, Some(6), 13),
            ..first.clone()
        },
        "update": Info { asks: false, installed: true, ..first },
        "picked": folder(r"D:\Koaxia TTS", None, Some(340), 13),
    })
}

#[test]
fn the_previews_are_what_the_window_shows() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/dev/setup.json");
    let want = json!({ "info": infos(), "views": views() });
    if std::env::var_os("KAFKA_WRITE_MOCK").is_some() {
        std::fs::write(&path, serde_json::to_string_pretty(&want).unwrap() + "\n").unwrap();
    }
    let have: Value = serde_json::from_str(&std::fs::read_to_string(&path).expect("ui/dev/setup.json")).unwrap();
    assert!(
        have == want,
        "app/ui/dev/setup.json is not what the window shows: run this test with KAFKA_WRITE_MOCK=1"
    );
}
