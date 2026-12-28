//! The bridge is loaded into the game. Only a machine install can choose the layout.
//! A saved switch still works on Alpha, including after its virtual environment went missing.

use std::path::Path;

use crate::client::{self, Switch, Transport};

pub(crate) struct Route {
    pub transport: Transport,
    pub hand_over: bool,
}

fn native(dir: &Path) -> bool {
    dir.is_absolute()
        && matches!(dir.join("server").join("kafka_server.py").try_exists(), Ok(false))
        && dir.join("Koaxia TTS.exe").is_file()
}

/// In the installed native kit even a saved per-user Python choice must stay unread.
/// A Rust supervisor can give way to Python only in a kit that still has both.
pub(crate) fn choose(
    dir: Option<&Path>,
    transport: Switch,
    read_engine: impl FnOnce() -> (Option<String>, Option<String>),
) -> Route {
    if dir.is_some_and(native) {
        return Route {
            transport: client::transport_for(transport, (Some("rust"), None)),
            hand_over: false,
        };
    }
    let (user, machine) = read_engine();
    let engine = (user.as_deref(), machine.as_deref());
    Route {
        transport: client::transport_for(transport, engine),
        hand_over: client::engine_is_rust(engine),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn only_the_script_matters_during_an_update() {
        let root = std::env::temp_dir().join(format!("kit with spaces {}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let script = root.join("server").join("kafka_server.py");
        fs::create_dir(root.join("server")).unwrap();
        let saved = || (Some("python".to_owned()), Some("rust".to_owned()));
        let auto = (None, None);
        assert_eq!(choose(Some(&root), auto, saved).transport, Transport::Http);
        fs::write(root.join("Koaxia TTS.exe"), []).unwrap();
        fs::write(&script, []).unwrap();
        let alpha = choose(Some(&root), auto, saved);
        assert!(!alpha.hand_over);
        assert_eq!(alpha.transport, Transport::Http);
        let alpha = choose(Some(&root), auto, || (None, None));
        assert!(alpha.hand_over);
        assert_eq!(alpha.transport, Transport::Pipe);
        fs::remove_file(script).unwrap();
        let unexpected = || panic!("read ServerEngine on a kit without Python");
        assert_eq!(choose(Some(&root), auto, unexpected).transport, Transport::Pipe);
        fs::create_dir_all(root.join("venv/Scripts")).unwrap();
        fs::write(root.join("venv/Scripts/pythonw.exe"), []).unwrap();
        let beta = choose(Some(&root), (Some(" http "), Some("pipe")), unexpected);
        assert!(!beta.hand_over);
        assert_eq!(beta.transport, Transport::Http);
        assert_eq!(choose(Some(&root), auto, unexpected).transport, Transport::Pipe);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_missing_or_relative_install_keeps_the_switches() {
        for dir in [None, Some(Path::new(".")), Some(Path::new("server"))] {
            let route = choose(dir, (Some("pipe"), None), || (None, Some("python".into())));
            assert_eq!(route.transport, Transport::Http);
            assert!(!route.hand_over);
        }
    }
}
