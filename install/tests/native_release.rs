//! A loopback-only release for the two updaters. Serve the checked artifact from this run unchanged.
//! A short-lived copy named pythonw.exe is the positive control for process-start monitoring.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::time::Duration;

const OLD: &str = "/repos/T-J-X/True-Kafka-TTS/releases";
const NEW: &str = "/repos/T-J-X/Koaxia-TTS/releases";

struct Release {
    listing: String,
    files: BTreeMap<String, PathBuf>,
}

impl Release {
    fn new(root: &Path, version: &str, port: u16) -> io::Result<Self> {
        if !version.starts_with("v0.")
            || !version[1..].bytes().all(|b| b.is_ascii_digit() || b == b'.')
            || root.join("KafkaTTS_update.zip").try_exists()?
        {
            return Err(io::Error::other("expected a full Beta trial"));
        }
        let tag = format!("kit-{version}");
        let mut assets = Vec::new();
        let mut files = BTreeMap::new();
        for part in 0..=999 {
            let name = if part == 0 {
                "kit.json".to_owned()
            } else {
                format!("KafkaTTS_{version}.zip.{part:03}")
            };
            let file = root.join(&name);
            if part > 1 && !file.try_exists()? {
                break;
            }
            let meta = file.symlink_metadata()?;
            if !meta.is_file() || meta.len() == 0 {
                return Err(io::Error::other("missing or empty release file"));
            }
            let route = format!("/dl/{tag}/{name}");
            let url = format!("http://127.0.0.1:{port}{route}");
            let size = meta.len();
            assets.push(format!(
                r#"{{"name":"{name}","size":{size},"browser_download_url":"{url}"}}"#
            ));
            files.insert(route, file);
        }
        let assets = assets.join(",");
        let listing = format!(
            r#"[{{"tag_name":"{tag}","draft":false,"prerelease":true,"published_at":"2026-01-01T00:00:00Z","assets":[{assets}]}}]"#
        );
        Ok(Self { listing, files })
    }

    /// Only exact routes on our allowlist. Nothing supplied by a request becomes a file name.
    fn serve(&self, request: impl Read, mut out: impl Write) -> io::Result<Option<String>> {
        let mut lines = BufReader::new(request).take(16384).lines();
        let first = lines.next().transpose()?.unwrap_or_default();
        let mut words = first.split_ascii_whitespace();
        let method = words.next().unwrap_or_default();
        let route = words.next().unwrap_or_default().split('?').next().unwrap_or_default();
        let mut offset = None;
        for line in lines {
            let header = line?;
            if header.is_empty() {
                break;
            }
            if let Some((key, value)) = header.split_once(':')
                && key.eq_ignore_ascii_case("range")
            {
                offset = Some(
                    value
                        .trim()
                        .strip_prefix("bytes=")
                        .and_then(|s| s.strip_suffix('-'))
                        .and_then(|s| s.parse::<u64>().ok())
                        .ok_or_else(|| io::Error::other("expected an open-ended byte range"))?,
                );
            }
        }
        if method != "GET" || !(matches!(route, NEW | OLD) || self.files.contains_key(route)) {
            out.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;
            return Ok(None);
        }
        if let Some(path) = self.files.get(route) {
            let mut file = File::open(path)?;
            let size = file.metadata()?.len();
            let start = offset.unwrap_or_default();
            if start >= size {
                write!(
                    out,
                    "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{size}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )?;
                return Ok(None);
            }
            if offset.is_some() {
                file.seek(SeekFrom::Start(start))?;
                write!(
                    out,
                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{}/{size}\r\n",
                    size - 1
                )?;
            } else {
                out.write_all(b"HTTP/1.1 200 OK\r\n")?;
            }
            let kind = if route.ends_with(".json") {
                "application/json"
            } else {
                "application/octet-stream"
            };
            let len = size - start;
            write!(
                out,
                "Content-Type: {kind}\r\nContent-Length: {len}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n"
            )?;
            if io::copy(&mut file, &mut out)? != len {
                return Err(io::Error::other("incomplete release response"));
            }
        } else {
            let len = self.listing.len();
            write!(
                out,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n{}",
                self.listing
            )?;
        }
        out.flush()?;
        Ok(Some(route.to_owned()))
    }
}

fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["--trace-control"] {
        return Ok(());
    }
    let [root, version, state] = args.as_slice() else {
        return Err(io::Error::other("expected artifact folder, version and test folder"));
    };
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let address = listener.local_addr()?;
    let release = Release::new(Path::new(root), version, address.port())?;
    let state = Path::new(state);
    let mut log = File::create_new(state.join("requests.log"))?;
    fs::write(state.join("ready.tmp"), format!("http://{address}"))?;
    fs::rename(state.join("ready.tmp"), state.join("ready.txt"))?;
    for stream in listener.incoming() {
        let stream = stream?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.set_write_timeout(Some(Duration::from_secs(90)))?;
        match release.serve(&stream, &stream) {
            Ok(Some(route)) => writeln!(log, "{route}")?,
            Ok(None) => (),
            Err(error) => eprintln!("Release response failed: {error}"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_two_repository_names_serve_only_the_real_parts() {
        let dir = std::env::temp_dir().join(format!("koaxia-release-{}", std::process::id()));
        let file = "KafkaTTS_v0.100.0.zip.001";
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("kit.json"), "{}").unwrap();
        assert!(Release::new(&dir, "v0.100.0", 41729).is_err());
        fs::write(dir.join(file), "abcdef").unwrap();
        fs::write(dir.join("other"), "outside the release").unwrap();
        let release = Release::new(&dir, "v0.100.0", 41729).unwrap();
        let get = |route: &str, extra: &str| {
            let request = format!("GET {route} HTTP/1.1\r\n{extra}\r\n");
            let mut out = Vec::new();
            let hit = release.serve(request.as_bytes(), &mut out).unwrap();
            (hit, String::from_utf8(out).unwrap())
        };
        let part = format!("/dl/kit-v0.100.0/{file}");
        for api in [OLD, NEW] {
            let (hit, listing) = get(&format!("{api}?per_page=50"), "");
            assert_eq!(hit.as_deref(), Some(api));
            assert!(listing.contains(&format!("http://127.0.0.1:41729{part}")));
            assert!(!listing.contains("other"));
        }
        assert!(get(&part, "").1.ends_with("\r\n\r\nabcdef"));
        let resumed = get(&part, "Range: bytes=3-\r\n").1;
        assert!(resumed.contains("Content-Range: bytes 3-5/6"));
        assert!(resumed.ends_with("\r\n\r\ndef"));
        assert!(get(&part, "Range: bytes=7-\r\n").0.is_none());
        assert!(get("/dl/kit-v0.100.0/other", "").0.is_none());
        assert!(get("/dl/kit-v0.100.0/../kit.json", "").0.is_none());
        fs::write(dir.join("KafkaTTS_update.zip"), "unexpected").unwrap();
        assert!(Release::new(&dir, "v0.100.0", 41729).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
