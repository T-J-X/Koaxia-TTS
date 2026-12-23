//! The kit version rule, as `Get-KitVersion`, `Format-KitVersion`, `Get-InstalledKitTag` and
//! `Select-KitUpdate` in `install/common.ps1` (and `kafka_tray.py`'s copy) have it.
//!
//! A release tag `kit-v0.12.2` reads "Alpha 0.12.2"; the first kits, `kit-v1` .. `kit-v11`, count as
//! 0.1.0 .. 0.11.0 and sort below it. The test vectors are shared with the PowerShell and Python copies:
//! `app/core/tests/version_vectors.json`, which `install/tests/test_version_rule.py` checks against its own
//! tables.

use std::fs;
use std::path::Path;

use serde_json::Value;

/// (major, minor, patch). Tuples compare in that order, as `[version]` does.
pub type KitVersion = (u32, u32, u32);

/// Reads a tag or a `kit-version.txt` line: the first `v` that does not follow a letter or digit, then
/// 1 to 6 digits, then up to two more `.digits` parts. One number alone is an old kit: `kit-v11` is
/// 0.11.0. No version: (0, 0, 0). (The regex `(?<![A-Za-z0-9])v(\d{1,6})(?:\.(\d{1,6}))?(?:\.(\d{1,6}))?`,
/// any case.)
pub fn parse_kit_version(tag: &str) -> KitVersion {
    let bytes = tag.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b != b'v' && b != b'V' {
            continue;
        }
        if i > 0 && bytes[i - 1].is_ascii_alphanumeric() {
            continue;
        }
        let Some((first, mut at)) = digits(bytes, i + 1) else {
            continue;
        };
        let mut more = Vec::with_capacity(2);
        while more.len() < 2 && bytes.get(at) == Some(&b'.') {
            match digits(bytes, at + 1) {
                Some((n, end)) => {
                    more.push(n);
                    at = end;
                }
                None => break,
            }
        }
        return match more.as_slice() {
            [] => (0, first, 0),
            [minor] => (first, *minor, 0),
            [minor, patch, ..] => (first, *minor, *patch),
        };
    }
    (0, 0, 0)
}

/// 1 to 6 ASCII digits at `start`: their value and where they end.
fn digits(bytes: &[u8], start: usize) -> Option<(u32, usize)> {
    let mut end = start;
    while end < bytes.len() && end - start < 6 && bytes[end].is_ascii_digit() {
        end += 1;
    }
    if end == start {
        return None;
    }
    let n = std::str::from_utf8(&bytes[start..end]).ok()?.parse().ok()?;
    Some((n, end))
}

/// "Alpha 0.12.0" (a 1.x or later is just "1.2.0"); "" when the tag has no version.
pub fn format_kit_version(tag: &str) -> String {
    let v = parse_kit_version(tag);
    if v == (0, 0, 0) {
        return String::new();
    }
    let num = format!("{}.{}.{}", v.0, v.1, v.2);
    if v.0 == 0 { format!("Alpha {num}") } else { num }
}

/// What the installer in the exe writes into `kit-version.txt` while it works; the kit's version comes only at the end. An
/// install that stopped part way is then no version, older than any kit: Download update offers the newest one again.
pub const UNFINISHED: &str = "unfinished";

/// What is installed: the install folder's `kit-version.txt` (install.ps1 writes it while installing),
/// else get-kafka.ps1's note `<local_appdata>\KafkaKit\installed.txt` (written only once the installer
/// window closes, so it lags behind an update). The first line, trimmed, without a byte-order mark;
/// "" when neither says anything.
pub fn installed_kit_tag(install_dir: &Path, local_appdata: &Path) -> String {
    for candidate in [
        install_dir.join("kit-version.txt"),
        local_appdata.join("KafkaKit").join("installed.txt"),
    ] {
        let Ok(raw) = fs::read(&candidate) else { continue };
        let text = String::from_utf8_lossy(&raw);
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let line = text.split(['\r', '\n']).next().unwrap_or("").trim();
        if !line.is_empty() {
            return line.to_string();
        }
    }
    String::new()
}

/// `Select-KitUpdate`: the tag of the newest ready kit in GitHub's releases list that is newer than
/// `installed`, or `None`. Ready: not a draft, a `kit-*` tag (any case), `kit.json` uploaded (the last
/// file a build publishes); the `stable` channel skips pre-releases. Between two tags of the same version
/// the later upload wins. Tags with no version (test kits) count only when nothing installed has one, and
/// then any other tag is an update.
pub fn select_kit_update(releases: &Value, installed: &str, channel: &str) -> Option<String> {
    let have = parse_kit_version(installed);
    let stable = channel.trim().eq_ignore_ascii_case("stable");
    let mut best: Option<(String, KitVersion, f64)> = None;
    for rel in releases.as_array().map(Vec::as_slice).unwrap_or_default() {
        let Some(rel) = rel.as_object() else { continue };
        if rel.get("draft").is_some_and(crate::health::truthy) {
            continue;
        }
        let tag = match rel.get("tag_name") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => String::new(),
            Some(other) => other.to_string(),
        };
        if !tag.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("kit-")) {
            continue;
        }
        if stable && rel.get("prerelease").is_some_and(crate::health::truthy) {
            continue;
        }
        let ready = rel.get("assets").and_then(Value::as_array).is_some_and(|assets| {
            assets
                .iter()
                .any(|a| a.get("name").and_then(Value::as_str) == Some("kit.json"))
        });
        if !ready {
            continue;
        }
        let ver = parse_kit_version(&tag);
        let published = rel
            .get("published_at")
            .and_then(Value::as_str)
            .and_then(parse_iso8601)
            .unwrap_or(f64::NEG_INFINITY);
        let better = match &best {
            None => true,
            Some((_, best_ver, best_pub)) => ver > *best_ver || (ver == *best_ver && published > *best_pub),
        };
        if better {
            best = Some((tag, ver, published));
        }
    }
    let (best_tag, best_ver, _) = best?;
    if best_ver > (0, 0, 0) {
        return (have == (0, 0, 0) || best_ver > have).then_some(best_tag);
    }
    if have > (0, 0, 0) {
        return None;
    }
    (!best_tag.eq_ignore_ascii_case(installed.trim())).then_some(best_tag)
}

/// Seconds since 1970 for an ISO 8601 time as GitHub writes it (`2026-01-01T00:00:00Z`), with optional
/// fractional seconds and a `Z` or `+hh:mm` offset; a time with no zone is read as UTC.
pub fn parse_iso8601(text: &str) -> Option<f64> {
    let t = text.trim();
    // Fixed-width digits only.
    let num = |s: &str, width: usize| -> Option<i64> {
        (s.len() == width && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse().ok())
            .flatten()
    };
    let (date, time) = t.split_once(['T', 't', ' '])?;
    let mut d = date.split('-');
    let (year, month, day) = (num(d.next()?, 4)?, num(d.next()?, 2)?, num(d.next()?, 2)?);
    if d.next().is_some() || !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return None;
    }
    let (clock, offset) = if let Some(c) = time.strip_suffix(['Z', 'z']) {
        (c, 0)
    } else if let Some(at) = time.rfind(['+', '-']) {
        let (c, off) = time.split_at(at);
        let sign = if off.starts_with('-') { -1 } else { 1 };
        let off = &off[1..];
        let (oh, om) = match off.split_once(':') {
            Some((h, m)) => (num(h, 2)?, num(m, 2)?),
            None if off.len() == 4 => (num(off.get(..2)?, 2)?, num(off.get(2..)?, 2)?),
            None => (num(off, 2)?, 0),
        };
        if oh > 23 || om > 59 {
            return None;
        }
        (c, sign * (oh * 3600 + om * 60))
    } else {
        (time, 0)
    };
    let mut c = clock.split(':');
    let (hour, minute) = (num(c.next()?, 2)?, num(c.next()?, 2)?);
    let seconds: f64 = match c.next() {
        Some(s) => {
            let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
            let frac = if frac.is_empty() {
                0.0
            } else if frac.bytes().all(|b| b.is_ascii_digit()) && frac.len() <= 9 {
                format!("0.{frac}").parse::<f64>().ok()?
            } else {
                return None;
            };
            num(whole, 2)? as f64 + frac
        }
        None => 0.0,
    };
    if c.next().is_some() || hour > 23 || minute > 59 || seconds >= 60.0 {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some((days * 86400 + hour * 3600 + minute * 60 - offset) as f64 + seconds)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01 in the proleptic Gregorian calendar (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_built_in_checks_of_version_checks_ps1() {
        for (tag, num, shown) in [
            ("kit-v0.12.2", (0, 12, 2), "Alpha 0.12.2"),
            ("kit-v11", (0, 11, 0), "Alpha 0.11.0"),
            ("kit-v9", (0, 9, 0), "Alpha 0.9.0"),
            ("v0.12.0 (abc1234)", (0, 12, 0), "Alpha 0.12.0"),
            ("kit-v1.0.0", (1, 0, 0), "1.0.0"),
            ("dev", (0, 0, 0), ""),
        ] {
            assert_eq!(parse_kit_version(tag), num, "{tag}");
            assert_eq!(format_kit_version(tag), shown, "{tag}");
        }
        let mut tags = ["kit-v0.12.2", "kit-v9", "kit-v11", "kit-v10", "kit-v0.12.0"];
        tags.sort_by_key(|t| parse_kit_version(t));
        assert_eq!(tags, ["kit-v9", "kit-v10", "kit-v11", "kit-v0.12.0", "kit-v0.12.2"]);

        let releases = json!([
            {"tag_name": "kit-v11", "draft": false, "prerelease": false, "published_at": "2026-05-01T00:00:00Z", "assets": [{"name": "kit.json"}]},
            {"tag_name": "kit-v0.12.2", "draft": false, "prerelease": true, "published_at": "2026-04-01T00:00:00Z", "assets": [{"name": "kit.json"}]},
            {"tag_name": "kit-v0.12.3", "draft": false, "prerelease": false, "published_at": "2026-06-01T00:00:00Z", "assets": []}
        ]);
        assert_eq!(
            select_kit_update(&releases, "kit-v9", "alpha").as_deref(),
            Some("kit-v0.12.2")
        );
        assert_eq!(select_kit_update(&releases, "kit-v0.12.2", "alpha"), None);
        assert_eq!(
            select_kit_update(&releases, "kit-v9", "stable").as_deref(),
            Some("kit-v11")
        );
    }

    /// An install that stopped part way must not pass for the new kit, or the app would have nothing to offer.
    #[test]
    fn an_unfinished_install_is_older_than_any_kit() {
        let releases = json!([{"tag_name": "kit-v0.13.5", "draft": false, "prerelease": false,
            "published_at": "2026-12-20T00:00:00Z", "assets": [{"name": "kit.json"}]}]);
        assert_eq!(
            select_kit_update(&releases, UNFINISHED, "stable").as_deref(),
            Some("kit-v0.13.5")
        );
        assert_eq!(select_kit_update(&releases, "kit-v0.13.5", "stable"), None);
        // The note get-kafka.ps1 keeps in the player's folder does not speak for it
        let d = std::env::temp_dir().join(format!("kafka-unfinished-{}", std::process::id()));
        std::fs::create_dir_all(d.join("KafkaKit")).unwrap();
        std::fs::write(d.join("KafkaKit").join("installed.txt"), "kit-v0.13.5").unwrap();
        std::fs::write(d.join("kit-version.txt"), format!("{UNFINISHED}\r\n")).unwrap();
        assert_eq!(installed_kit_tag(&d, &d), UNFINISHED);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn edge_tags() {
        assert_eq!(parse_kit_version("kit-v1."), (0, 1, 0));
        assert_eq!(parse_kit_version("kit-v1.2.3.4"), (1, 2, 3));
        assert_eq!(parse_kit_version("navv7"), (0, 0, 0));
        assert_eq!(parse_kit_version("x v2 v3"), (0, 2, 0));
        assert_eq!(parse_kit_version("kit-vx v0.13"), (0, 13, 0));
        assert_eq!(parse_kit_version("é-v0.12.1"), (0, 12, 1));
        assert_eq!(parse_kit_version("kit-v0.1234567.1"), (0, 123456, 0));
    }

    #[test]
    fn iso_times() {
        assert_eq!(parse_iso8601("1970-01-01T00:00:00Z"), Some(0.0));
        assert_eq!(parse_iso8601("2026-01-01T00:00:00Z"), Some(1_767_225_600.0));
        assert_eq!(parse_iso8601("2026-01-01T01:00:00+01:00"), Some(1_767_225_600.0));
        assert_eq!(parse_iso8601("2026-01-01T00:00:00.5Z"), Some(1_767_225_600.5));
        assert_eq!(parse_iso8601("2024-02-29T12:00:00Z"), Some(1_709_208_000.0));
        assert_eq!(parse_iso8601("not a date"), None);
        assert_eq!(parse_iso8601(""), None);
        assert_eq!(parse_iso8601("2026-13-01T00:00:00Z"), None);
        assert_eq!(parse_iso8601("2026-01-01T01:00:00+0100"), Some(1_767_225_600.0));
        assert_eq!(parse_iso8601("2025-12-31T23:00:00-01:00"), Some(1_767_225_600.0));
        assert_eq!(parse_iso8601("2026-02-31T00:00:00Z"), None);
        assert_eq!(parse_iso8601("2023-02-29T00:00:00Z"), None);
        assert_eq!(parse_iso8601("9999999999999999999-01-01T00:00:00Z"), None);
        assert_eq!(parse_iso8601("2026-01-01T00:00:00+99:00"), None);
        // A four-byte offset that is not four ASCII digits is no time, not a panic (GitHub's data reaches this)
        assert_eq!(parse_iso8601("2026-01-01T00:00+a\u{e9}1"), None);
        assert_eq!(parse_iso8601("2026-01-01T00:00:00+\u{e9}\u{e9}"), None);
    }

    #[test]
    fn a_non_list_has_no_update() {
        assert_eq!(
            select_kit_update(&json!({"message": "rate limited"}), "kit-v9", "alpha"),
            None
        );
        assert_eq!(select_kit_update(&json!([1, null, "x"]), "kit-v9", "alpha"), None);
    }

    /// `if ($rel.draft)` as PowerShell reads it: any object is true, so a release whose `draft` is not a plain
    /// false is never offered.
    #[test]
    fn draft_and_prerelease_read_as_powershell_reads_them() {
        let offered = |draft: Value, pre: Value, channel: &str| {
            let one = json!([{"tag_name": "kit-v0.13.0", "draft": draft, "prerelease": pre,
                "assets": [{"name": "kit.json"}]}]);
            select_kit_update(&one, "kit-v9", channel)
        };
        assert_eq!(offered(json!({}), json!(false), "alpha"), None);
        assert_eq!(offered(json!(1), json!(false), "alpha"), None);
        assert_eq!(offered(json!({}), json!({}), "alpha"), None);
        assert_eq!(offered(json!(false), json!({}), "stable"), None);
        let plain = offered(json!(null), json!(""), "stable");
        assert_eq!(plain.as_deref(), Some("kit-v0.13.0"));
    }
}
