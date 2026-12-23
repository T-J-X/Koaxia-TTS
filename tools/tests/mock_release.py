"""A stand-in for GitHub's releases API and downloads, for testing get-kafka.ps1 without GitHub.

    python mock_release.py <folder> <port> <log>

<folder> holds one sub-folder per release, named by its tag (kit-v1, ...), with the release's files.
GET /repos/T-J-X/True-Kafka-TTS/releases and /releases/tags/<tag> answer as the API does (a later name,
kit-v2 after kit-v1, is a newer release); GET /dl/<tag>/<file> serves a file, with Range requests (resumed downloads). Every
request goes to <log>. Faults, read from <folder>/faults.json at each request:
    {"drop": ["<file>"]}     the first full download of that file stops half way (the connection drops)
    {"corrupt": ["<file>"]}  that file comes with one byte changed (same size), every time
    {"longer": ["<file>"]}   that file comes with more bytes than the list says (replaced since the list was read)
    {"prerelease": ["<tag>"]}  no fault: these releases are pre-releases (the alpha channel's)
"""

import json
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(sys.argv[1]).resolve()
PORT = int(sys.argv[2])
LOG = Path(sys.argv[3]).resolve()
dropped: set = set()


def faults() -> dict:
    try:
        return json.loads((ROOT / "faults.json").read_text())
    except (OSError, ValueError):
        return {}


def release(tag: str, order: int) -> dict:
    folder = ROOT / tag
    return {"tag_name": tag, "draft": False, "prerelease": tag in faults().get("prerelease", []),
            "published_at": f"2026-12-{order + 1:02d}T00:00:00Z",
            "assets": [{"name": f.name, "size": f.stat().st_size,
                        "browser_download_url": f"http://127.0.0.1:{PORT}/dl/{tag}/{f.name}"}
                       for f in sorted(folder.iterdir()) if f.is_file()]}


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        with open(LOG, "a") as f:
            f.write(f"{self.command} {self.path} range={self.headers.get('Range')}\n")

    def send_json(self, status: int, body) -> None:
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        path = self.path.split("?")[0]
        tags = sorted(p.name for p in ROOT.iterdir() if p.is_dir())  # later names are newer releases
        if path == "/repos/T-J-X/True-Kafka-TTS/releases":
            self.send_json(200, [release(t, i) for i, t in reversed(list(enumerate(tags)))])
            return
        if path.startswith("/repos/T-J-X/True-Kafka-TTS/releases/tags/"):
            tag = path.rsplit("/", 1)[1]
            if tag in tags:
                self.send_json(200, release(tag, tags.index(tag)))
            else:
                self.send_json(404, {"message": "Not Found"})
            return
        if path.startswith("/dl/"):
            _, _, tag, name = path.split("/", 3)
            file = ROOT / tag / name
            if not file.is_file():
                self.send_json(404, {"message": "Not Found"})
                return
            data = bytearray(file.read_bytes())
            if name in faults().get("corrupt", []):
                data[len(data) // 2] ^= 0xFF
            if name in faults().get("longer", []):
                data += b"x" * 1000
            start = 0
            ranged = self.headers.get("Range", "")
            if ranged.startswith("bytes="):
                start = int(ranged[6:].split("-")[0] or 0)
                if start >= len(data):
                    self.send_response(416)
                    self.send_header("Content-Range", f"bytes */{len(data)}")
                    self.send_header("Content-Length", "0")
                    self.end_headers()
                    return
                self.send_response(206)
                self.send_header("Content-Range", f"bytes {start}-{len(data) - 1}/{len(data)}")
            else:
                self.send_response(200)
            body = bytes(data[start:])
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Accept-Ranges", "bytes")
            self.end_headers()
            key = f"{tag}/{name}"
            if start == 0 and name in faults().get("drop", []) and key not in dropped:
                dropped.add(key)
                self.wfile.write(body[: len(body) // 2])
                self.wfile.flush()
                self.close_connection = True
                self.connection.shutdown(2)
                return
            self.wfile.write(body)
            return
        self.send_json(404, {"message": "Not Found"})


if __name__ == "__main__":
    ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
