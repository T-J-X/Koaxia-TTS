"""A web page in a browser on the same PC must not be able to drive the voice servers.

Before this, every route answered with Access-Control-Allow-Origin: * and read any body as JSON, so
any site could switch or delete models, start downloads, free VRAM or speak, with a plain form
POST, and could read the last chat line from /health.
"""
import http.client
import json
import threading
from pathlib import Path

import pytest

from kafkatts import httpd
from kafkatts.backends import StubBackend
from kafkatts import guard
from kafkatts.guard import from_browser, health_for_page, is_loopback_host, refusal, refusal_to_log, without_paths
from kafkatts.httpd import Service, make_server
from kafkatts.textnorm import LexiconFile
from supervisors import wait_for

LEXICON = Path(__file__).resolve().parents[1] / "lexicon.txt"
JSON = {"Content-Type": "application/json"}


@pytest.mark.parametrize("host", [
    None, "127.0.0.1", "127.0.0.1:41729", "localhost", "LOCALHOST:41729", "[::1]", "[::1]:41729",
])
def test_loopback_hosts_are_ours(host):
    assert is_loopback_host(host)


@pytest.mark.parametrize("host", [
    "evil.example", "evil.example:41729", "127.0.0.1.evil.example", "localhost.evil.example:41729",
    "127.0.0.1:41729x", "[::1]x", "[::1", "192.168.1.20:41729", "",
])
def test_other_hosts_are_not(host):
    assert not is_loopback_host(host)


def test_the_rules():
    ours = {"Host": "127.0.0.1:41729", "Content-Type": "application/json", "Content-Length": "12"}
    assert refusal("POST", "/speak", ours) is None
    assert refusal("POST", "/unload", {"Host": "127.0.0.1", "Content-Type": "application/json",
                                       "Content-Length": "0"}) is None
    # an empty POST must say JSON too: a very old browser sends neither Origin nor Sec-Fetch-*
    assert refusal("POST", "/unload", {"Host": "127.0.0.1", "Content-Length": "0"})[0] == 415
    assert refusal("GET", "/hardware", {"Host": "127.0.0.1"}) is None

    # DNS rebinding: the page's own name, resolved to 127.0.0.1
    assert refusal("GET", "/health", {"Host": "evil.example:41729"})[0] == 403
    # a page posting JSON (fetch sends Origin; the preflight would fail anyway)
    assert refusal("POST", "/model/delete", {**ours, "Origin": "https://evil.example"})[0] == 403
    # a page reading anything but /health
    assert refusal("GET", "/hardware", {"Host": "127.0.0.1", "Sec-Fetch-Site": "cross-site"})[0] == 403
    # the Setup Guide over file:// reading /health
    assert refusal("GET", "/health", {"Host": "127.0.0.1:41729", "Origin": "null",
                                      "Sec-Fetch-Site": "cross-site"}) is None
    # a plain form post from an old browser that sends no Origin
    form = {"Host": "127.0.0.1", "Content-Type": "application/x-www-form-urlencoded", "Content-Length": "9"}
    assert refusal("POST", "/hf/download", form)[0] == 415
    text = {"Host": "127.0.0.1", "Content-Type": "text/plain", "Content-Length": "2"}
    assert refusal("POST", "/unload", text)[0] == 415


def test_browser_requests_are_spotted():
    assert from_browser({"Origin": "null"})
    assert from_browser({"Sec-Fetch-Mode": "no-cors"})
    assert not from_browser({"Host": "127.0.0.1", "User-Agent": "WindowsPowerShell/5.1"})


def test_a_page_reads_only_what_the_setup_guide_shows():
    full = {"state": "ready", "voice": "qwen", "speed": 2.4, "lines": 9, "lines_by_voice": {"qwen": 9},
            "last_line": {"voice": "qwen", "text": "whisper: meet me at the bank"},
            "supervisor": {"pid": 4242}, "worker": {"pid": 4343}, "model_id": "qwen3-1.7b"}
    page = health_for_page(full)
    assert page == {"state": "ready", "voice": "qwen", "speed": 2.4, "lines": 9, "lines_by_voice": {"qwen": 9}}


def call(port, method, path, body=None, headers=None):
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
    try:
        conn.request(method, path, body=body, headers=headers or {})
        reply = conn.getresponse()
        data = reply.read()
        return reply.status, dict(reply.getheaders()), data
    finally:
        conn.close()


@pytest.fixture()
def supervisor_port(supervisors, supervisor_kind):
    """A supervisor (Python or Rust) with no voice up, whose last line was a whisper."""
    if supervisor_kind == "python":
        sup = supervisors(start_worker=False)  # never started: /health reports it is not up yet
        sup.sup.last_line = {"voice": "piper", "at": 0, "text": "whisper: meet me at the bank"}
        return sup.port
    # The Rust one starts its worker: one that says a single line and exits, not started again for minutes
    sup = supervisors(fake_worker="one-line", timings={"poll": 0.2, "restart_again": 600, "restart_first": 600})
    wait_for(lambda: (sup.health() or {}).get("voice") == "qwen", 30, "the worker ready")
    status, _, _ = call(sup.port, "POST", "/speak", json.dumps({"text": "whisper: meet me at the bank"}).encode(), JSON)
    assert status == 200
    wait_for(lambda: (sup.health() or {}).get("voice") == "none", 30, "the worker gone")
    return sup.port


def test_the_supervisor_turns_pages_away(supervisor_port):
    port = supervisor_port
    for path, body in (("/model", {"id": "luxtts"}), ("/model/delete", {"id": "qwen3-1.7b"}),
                       ("/hf/download", {"repo": "owner/repo"}), ("/unload", {}), ("/speak", {"text": "hi"}),
                       ("/voice-settings", {"seed": 1})):
        raw = json.dumps(body).encode()
        status, headers, _ = call(port, "POST", path, raw, {**JSON, "Origin": "https://evil.example"})
        assert status == 403, path
        assert "Access-Control-Allow-Origin" not in headers, path
        status, _, _ = call(port, "POST", path, raw, {"Content-Type": "text/plain"})
        assert status == 415, path

    status, _, _ = call(port, "GET", "/health", headers={"Host": "evil.example:41729"})
    assert status == 403
    status, _, _ = call(port, "GET", "/hardware", headers={"Origin": "null", "Sec-Fetch-Site": "cross-site"})
    assert status == 403


def test_the_setup_guide_still_reads_health_but_not_the_chat(supervisor_port):
    status, headers, data = call(supervisor_port, "GET", "/health",
                                 headers={"Origin": "null", "Sec-Fetch-Site": "cross-site"})
    assert status == 200
    assert headers.get("Access-Control-Allow-Origin") == "*"
    page = json.loads(data)
    assert page["voice"] == "none" and "state" in page
    assert "last_line" not in page and "supervisor" not in page and "worker" not in page
    assert b"meet me at the bank" not in data

    status, headers, data = call(supervisor_port, "GET", "/health")
    assert status == 200
    assert json.loads(data)["last_line"]["text"] == "whisper: meet me at the bank"


def test_the_app_and_the_bridge_still_get_through(supervisor_port):
    # what the app sends for Free VRAM now, and an empty POST
    status, _, data = call(supervisor_port, "POST", "/unload", b"{}", JSON)
    assert status == 200 and json.loads(data)["ok"] is True
    status, _, _ = call(supervisor_port, "POST", "/unload", b"", {"Content-Length": "0", **JSON})
    assert status == 200
    status, _, _ = call(supervisor_port, "POST", "/unload", b"", {"Content-Length": "0"})
    assert status == 415
    # the bridge's own request line and headers (bridge/src/client.rs)
    status, _, _ = call(supervisor_port, "POST", "/speak", json.dumps({"text": "hi", "rate": 0}).encode(),
                        {"Host": "127.0.0.1:41729", **JSON, "Connection": "close"})
    assert status == 503  # no voice is up in this test; the point is that it was not refused


def test_the_worker_turns_pages_away_too(tmp_path, monkeypatch):
    monkeypatch.setattr(httpd, "windows_session", lambda: ("", None))
    backend = StubBackend()
    backend.ensure_loaded(background=False)
    server = make_server(Service(backend, LexiconFile(LEXICON), state_dir=tmp_path), "127.0.0.1", 0)
    threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True).start()
    port = server.server_address[1]
    try:
        status, _, _ = call(port, "POST", "/unload", b"{}", {**JSON, "Origin": "https://evil.example"})
        assert status == 403
        status, _, _ = call(port, "POST", "/unload", b"{}", {"Content-Type": "text/plain"})
        assert status == 415
        assert backend.state == "ready"
        status, _, _ = call(port, "GET", "/voice-settings", headers={"Host": "evil.example"})
        assert status == 403

        status, headers, data = call(port, "GET", "/health", headers={"Origin": "null"})
        assert status == 200 and headers.get("Access-Control-Allow-Origin") == "*"
        assert set(json.loads(data)) <= {"state", "voice", "backend", "error", "speed", "lines",
                                         "lines_by_voice", "loading_s", "last_load_s"}

        status, _, _ = call(port, "POST", "/unload", b"{}", JSON)
        assert status == 200 and backend.state == "idle"
    finally:
        server.shutdown()
        server.server_close()


@pytest.mark.parametrize("error, hidden", [
    (r"ValueError: C:\Users\First Last\AppData\Local\KafkaTTS\models\x is a 'base' model", "First Last"),
    (r"cannot open 'C:\Users\someone\ref.wav': no such file", "someone"),
    (r"share \\server\people\someone\voice.onnx is gone", "someone"),
    ("FileNotFoundError: /home/someone/.cache/model.bin", "someone"),
])
def test_a_page_never_reads_a_path(error, hidden):
    page = health_for_page({"state": "error", "error": error})
    assert hidden not in page["error"] and "<path>" in page["error"]


def test_errors_without_paths_read_the_same():
    for text in ("the stub was told to fail (--stub-fail)", "CUDA out of memory: 4.2 GB asked, 1.1 GB free",
                 "see https://huggingface.co/owner/repo for the licence", "loading took 12/40 s"):
        assert without_paths(text) == text


def test_refusals_are_logged_once_a_minute(monkeypatch):
    monkeypatch.setattr(guard, "_logged_at", None)
    monkeypatch.setattr(guard, "_held_back", 0)
    assert refusal_to_log(now=1000.0) == 0          # the first is logged
    assert refusal_to_log(now=1001.0) is None       # then held back
    assert refusal_to_log(now=1030.0) is None
    assert refusal_to_log(now=1061.0) == 2          # a minute on: logged, with how many were held back
