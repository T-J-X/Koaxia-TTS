//! Who may talk to the supervisor: a port of `server/kafkatts/guard.py`.
//!
//! It listens on loopback only, but any web page open in a browser on the same PC can still send it
//! requests. A page cannot read a reply without CORS, yet a plain form POST still arrives and runs. So:
//!
//! * A request whose Host header is not a loopback name is refused (a DNS-rebinding page sends its own name).
//! * A request from a browser (one that carries Origin or Sec-Fetch-* headers) may only read /health, which
//!   the Setup Guide polls over file://, and then gets only the fields the guide shows.
//! * Every POST must say Content-Type: application/json, which a browser cannot send to another site without
//!   a CORS preflight that this server never grants.
//! * Refusals are logged at most once a minute.

use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use fancy_regex::Regex;

use super::http::{Conn, Headers};
use super::log::Log;
use super::pyjson::Json;
use super::supervisor::py_repr;

pub const LOOPBACK_NAMES: [&str; 3] = ["127.0.0.1", "localhost", "::1"];

/// What a web page may read from /health: what `install/tutorial.html` shows, nothing more.
pub const PAGE_HEALTH_FIELDS: [&str; 9] = [
    "state",
    "voice",
    "backend",
    "error",
    "speed",
    "lines",
    "lines_by_voice",
    "loading_s",
    "last_load_s",
];

/// The one route a browser may use.
pub const PAGE_ROUTES: [&str; 1] = ["/health"];

pub const LOG_EVERY: Duration = Duration::from_secs(60);

/// A file path in an error a page may read (guard.py's `_PATHS`, the same pattern).
static PATHS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:(?<!\w)[A-Za-z]:|\\\\[^\\\s'"]+)[\\/][^'"\r\n)\]>]*|(?<![\w.:/])/[\w.\-]+/[^'"\s)\]>]*"#)
        .expect("the path pattern compiles")
});

/// Whether a Host header names this PC. No Host at all (HTTP/1.0) never comes from a browser.
pub fn is_loopback_host(host: Option<&str>) -> bool {
    let Some(host) = host else {
        return true;
    };
    let value = py_strip(host).to_lowercase();
    let name: &str;
    if let Some(rest) = value.strip_prefix('[') {
        let Some(end) = rest.find(']') else {
            return false;
        };
        name = &rest[..end];
        let after = &rest[end + 1..];
        if !after.is_empty() && !(after.starts_with(':') && is_py_digits(&after[1..])) {
            return false;
        }
    } else {
        match value.split_once(':') {
            Some((n, port)) => {
                if !is_py_digits(port) {
                    return false;
                }
                name = n;
            }
            None => name = &value,
        }
        return LOOPBACK_NAMES.contains(&name);
    }
    LOOPBACK_NAMES.contains(&name)
}

/// Python's `str.isdigit()` for a port: at least one character, every one a digit.
fn is_py_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// Python's `str.strip()`: Unicode white space off both ends.
pub fn py_strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

/// Browsers add Origin to every POST and to cross-site fetches, and Sec-Fetch-* to everything they send to
/// localhost. Nothing of ours sends either.
pub fn from_browser(headers: &Headers) -> bool {
    ["Origin", "Sec-Fetch-Site", "Sec-Fetch-Mode", "Sec-Fetch-Dest"]
        .iter()
        .any(|name| headers.get(name).is_some())
}

/// (status, reason) when the request must be turned away, else None.
pub fn refusal(method: &str, route: &str, headers: &Headers) -> Option<(u16, &'static str)> {
    if !is_loopback_host(headers.get("Host")) {
        return Some((403, "this server answers only requests addressed to 127.0.0.1"));
    }
    if from_browser(headers) && !(method == "GET" && PAGE_ROUTES.contains(&route)) {
        return Some((403, "web pages may only read /health"));
    }
    if method == "POST" {
        let ctype = headers.get("Content-Type").unwrap_or("");
        let ctype = py_strip(ctype.split(';').next().unwrap_or("")).to_lowercase();
        if ctype != "application/json" {
            return Some((415, "send the body as Content-Type: application/json"));
        }
    }
    None
}

/// `text` with every file path replaced, so a page cannot read the Windows user name in it.
pub fn without_paths(text: &str) -> String {
    // A pattern that runs out of backtracking leaves nothing a page may not read: the whole text goes.
    super::textnorm::try_sub(&PATHS, text, |_| "<path>".to_string()).unwrap_or_else(|| "<path>".to_string())
}

/// The once-a-minute note of refusals.
pub struct RefusalLog {
    inner: Mutex<(Option<Instant>, u64)>,
}

impl Default for RefusalLog {
    fn default() -> Self {
        RefusalLog {
            inner: Mutex::new((None, 0)),
        }
    }
}

impl RefusalLog {
    /// None when this refusal goes unlogged (one was logged under a minute ago); otherwise how many went
    /// unlogged since the last one that was.
    pub fn to_log(&self, now: Instant) -> Option<u64> {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(at) = g.0
            && now.saturating_duration_since(at) < LOG_EVERY
        {
            g.1 += 1;
            return None;
        }
        let held = g.1;
        *g = (Some(now), 0);
        Some(held)
    }
}

/// Answers a refused request: `status` with `reason`, and a note in the log, once a minute.
pub fn turn_away(conn: &mut Conn, log: &Log, refusals: &RefusalLog, status: u16, reason: &str) {
    if let Some(held) = refusals.to_log(Instant::now()) {
        let h = &conn.request.headers;
        let opt = |v: Option<&str>| v.map_or("None".to_string(), py_repr);
        let more = if held > 0 {
            format!(" ({held} more refused since the last note)")
        } else {
            String::new()
        };
        log.warning(&format!(
            "refused {} {} (Host {}, Origin {}): {reason}{more}",
            conn.request.method,
            conn.request.route(),
            opt(h.get("Host")),
            opt(h.get("Origin"))
        ));
    }
    // Read what the refused request sent before answering it: closing a socket with unread data makes Windows
    // reset the connection, and the caller then never sees the refusal.
    conn.skip_body(64 * 1024);
    conn.send_json(status, &Json::obj().with("ok", false).with("error", reason));
}

/// The /health a web page gets: the guide's fields, with no file paths in the error.
pub fn health_for_page(health: &Json) -> Json {
    let mut page = Json::obj();
    for key in PAGE_HEALTH_FIELDS {
        if let Some(v) = health.get(key) {
            page.set(key, v.clone());
        }
    }
    if let Some(Json::Str(e)) = page.get("error") {
        let clean = without_paths(e);
        page.set("error", Json::Str(clean));
    }
    page
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> Headers {
        let mut h = Headers::default();
        for (k, v) in pairs {
            h.push(k, v);
        }
        h
    }

    // The cases of server/tests/test_guard.py.
    #[test]
    fn loopback_hosts_are_ours() {
        for host in [
            None,
            Some("127.0.0.1"),
            Some("127.0.0.1:41729"),
            Some("localhost"),
            Some("LOCALHOST:41729"),
            Some("[::1]"),
            Some("[::1]:41729"),
        ] {
            assert!(is_loopback_host(host), "{host:?}");
        }
    }

    #[test]
    fn other_hosts_are_not() {
        for host in [
            "evil.example",
            "evil.example:41729",
            "127.0.0.1.evil.example",
            "localhost.evil.example:41729",
            "127.0.0.1:41729x",
            "[::1]x",
            "[::1",
            "192.168.1.20:41729",
            "",
        ] {
            assert!(!is_loopback_host(Some(host)), "{host}");
        }
    }

    #[test]
    fn the_rules() {
        let json = [("Content-Type", "application/json")];
        assert_eq!(refusal("POST", "/speak", &headers(&json)), None);
        assert_eq!(
            refusal(
                "POST",
                "/speak",
                &headers(&[("Content-Type", "application/json; charset=utf-8")])
            ),
            None
        );
        assert_eq!(
            refusal("POST", "/speak", &headers(&[("Content-Type", " Application/JSON ")])),
            None
        );
        assert_eq!(
            refusal("POST", "/speak", &headers(&[("Content-Type", "text/plain")]))
                .unwrap()
                .0,
            415
        );
        assert_eq!(refusal("POST", "/speak", &headers(&[])).unwrap().0, 415);
        assert_eq!(refusal("GET", "/health", &headers(&[])), None);
        assert_eq!(
            refusal("GET", "/health", &headers(&[("Host", "evil.example")])).unwrap(),
            (403, "this server answers only requests addressed to 127.0.0.1")
        );
        let page = [("Origin", "null"), ("Content-Type", "application/json")];
        assert_eq!(
            refusal("POST", "/speak", &headers(&page)).unwrap(),
            (403, "web pages may only read /health")
        );
        assert_eq!(
            refusal("GET", "/models", &headers(&[("Sec-Fetch-Site", "cross-site")]))
                .unwrap()
                .0,
            403
        );
        assert_eq!(refusal("GET", "/health", &headers(&[("Sec-Fetch-Mode", "cors")])), None);
        assert_eq!(
            refusal("GET", "/health?x=1", &headers(&[("Origin", "null")]))
                .unwrap()
                .0,
            403
        );
    }

    #[test]
    fn a_page_reads_only_what_the_setup_guide_shows() {
        let health = Json::obj()
            .with("state", "error")
            .with("voice", "piper")
            .with("error", r"OSError: D:\Games\First Last\KafkaTTS\models\x missing")
            .with("last_line", Json::obj().with("text", "secret"))
            .with("supervisor", Json::obj().with("pid", 5))
            .with("loading_s", 3);
        let page = health_for_page(&health);
        let keys: Vec<&str> = page.as_object().unwrap().iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["state", "voice", "error", "loading_s"]);
        assert_eq!(page.get("error").unwrap().as_str(), Some("OSError: <path>"));
    }

    #[test]
    fn a_page_never_reads_a_path() {
        for (error, hidden) in [
            (
                r"ValueError: D:\Games\First Last\KafkaTTS\models\x is a 'base' model",
                "First Last",
            ),
            (r"cannot open 'E:\Clips\someone\ref.wav': no such file", "someone"),
            (r"share \\server\people\someone\voice.onnx is gone", "someone"),
            ("FileNotFoundError: /home/someone/.cache/model.bin", "someone"),
            (r"model at D:/Games/Kafka/models (bad)", "Games"),
        ] {
            let out = without_paths(error);
            assert!(!out.contains(hidden), "{out}");
            assert!(out.contains("<path>"), "{out}");
        }
        for plain in [
            "the stub was told to fail (--stub-fail)",
            "CUDA out of memory: 4.2 GB asked, 1.1 GB free",
            "see https://huggingface.co/owner/repo for the licence",
            "loading took 12/40 s",
        ] {
            assert_eq!(without_paths(plain), plain);
        }
    }

    #[test]
    fn refusals_are_logged_once_a_minute() {
        let log = RefusalLog::default();
        let t = Instant::now();
        assert_eq!(log.to_log(t), Some(0));
        assert_eq!(log.to_log(t + Duration::from_secs(1)), None);
        assert_eq!(log.to_log(t + Duration::from_secs(59)), None);
        assert_eq!(log.to_log(t + Duration::from_secs(61)), Some(2));
    }
}
