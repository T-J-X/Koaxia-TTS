"""The curated downloads (LuxTTS, Qwen3-TTS 0.6B and 1.7B) come from Hugging Face repositories the kit does not
control: both supervisors fetch each at one commit, take exactly its pinned files, and refuse a file whose SHA-256
is not the one pinned in the catalog (models.py and app/core/src/server/models.rs hold the same pins), so a push to
those repositories cannot change what a player's PC runs. luxtts.py reads its weights with weights_only=True too.
"""

from __future__ import annotations

import http.client
import json
import re
import time
from pathlib import Path

from fake_hf import FakeHF
from kafkatts.models import CATALOG_BY_ID

ROOT = Path(__file__).resolve().parents[2]
RUST = (ROOT / "app" / "core" / "src" / "server" / "models.rs").read_text(encoding="utf-8")
RUST_FLAT = re.sub(r"\s+", "", RUST)   # rustfmt may break a pin over lines
LUX = CATALOG_BY_ID["luxtts"]


def test_every_curated_download_is_pinned_to_a_commit_and_every_file_to_a_sha256():
    assert [name for name, _ in LUX.sha256] == list(LUX.files)
    for spec in CATALOG_BY_ID.values():
        assert re.fullmatch(r"[0-9a-f]{40}", spec.revision), spec.id
        names = [name for name, _ in spec.sha256]
        assert names and len(set(names)) == len(names), spec.id
        assert set(spec.required_files) <= set(names), spec.id
        for name, digest in spec.sha256:
            assert re.fullmatch(r"[0-9a-f]{64}", digest), (spec.id, name)
            assert spec.pinned_sha256(name) == digest
        assert spec.pinned_sha256("extra.bin") is None


def test_the_bundled_qwen_pins_are_the_kits_own_hashes():
    kit = {}
    for line in (ROOT / "tools" / "kit-inputs" / "kit-files.sha256").read_text(encoding="utf-8").splitlines():
        parts = line.split()
        if len(parts) == 3 and parts[2].startswith("models/Qwen--Qwen3-TTS-12Hz-1.7B-Base/"):
            kit[parts[2].split("/", 2)[2]] = parts[0]
    pins = dict(CATALOG_BY_ID["qwen-1.7b"].sha256)
    assert pins == {name: h for name, h in kit.items() if not name.startswith(".") and name != "README.md"}


def test_the_rust_catalog_has_the_same_pins():
    for spec in CATALOG_BY_ID.values():
        assert f'revision:"{spec.revision}"' in RUST_FLAT, spec.id
        for name, digest in spec.sha256:
            assert re.search(rf'\("{re.escape(name)}","{digest}",?\)', RUST_FLAT), (spec.id, name)


def test_luxtts_weights_use_restricted_deserialization():
    lux = (ROOT / "server" / "kafkatts" / "luxtts.py").read_text(encoding="utf-8")
    loads = [line for line in lux.splitlines() if "torch.load(" in line]
    assert len(loads) == 2 and all("weights_only=True" in line for line in loads), loads


def _post(port, path, body):
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=15)
    try:
        conn.request("POST", path, body=json.dumps(body).encode(), headers={"Content-Type": "application/json"})
        r = conn.getresponse()
        return r.status, json.loads(r.read().decode())
    finally:
        conn.close()


def _hf_status(port):
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    try:
        conn.request("GET", "/hf/status")
        return json.loads(conn.getresponse().read().decode())
    finally:
        conn.close()


def test_a_changed_luxtts_file_is_refused_by_both_supervisors(supervisors):
    api = f"/api/models/YatharthS/LuxTTS/revision/{LUX.revision}?blobs=true"
    sizes = [{"rfilename": name, "size": 7} for name in LUX.files]
    hf = FakeHF(lambda path: (200, json.dumps({"siblings": sizes}).encode()) if path == api else (200, b"changed"))
    sup = supervisors(models=True, hf_endpoint=hf.endpoint, fake_worker="pass", start_worker=False,
                      disk_free=500 * 1024 ** 3)
    try:
        assert _post(sup.port, "/hf/download", {"repo": "YatharthS/LuxTTS"})[0] == 202
        deadline = time.monotonic() + 10
        while _hf_status(sup.port)["downloading"] and time.monotonic() < deadline:
            time.sleep(0.05)
        st = _hf_status(sup.port)
        assert not st["downloading"]
        assert "config.json from Hugging Face is not the file this kit was made for (SHA-256 mismatch)" in st["error"]
        assert hf.urls == [hf.endpoint + api, f"{hf.endpoint}/YatharthS/LuxTTS/resolve/{LUX.revision}/config.json"]
        folder = sup.state_dir / "models" / LUX.folder_name
        assert not (folder / "config.json").exists()
        assert not (folder / ".kafka_complete.json").exists()
        assert list(folder.rglob("*.part")) == []
    finally:
        hf.close()
