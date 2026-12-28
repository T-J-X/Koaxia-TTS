"""Offline verification of the exact Beta 0.1.1 dry-run artifact; no release writes."""
import argparse
import hashlib
import json
import re
import stat
import tempfile
import zipfile
from pathlib import Path

VERSION = "v0.100.1"
ZIP = f"KafkaTTS_{VERSION}.zip"
ROOT = f"KafkaTTS_{VERSION}/"
HELPER = "koaxia-phonemes-source.zip"
FIXED = {"Join-Kafka-kit.cmd", "SHA256SUMS.txt", "kit.json", "release-notes.md", HELPER}
REPO = "t-j-x/koaxia-tts"
CRITICAL = {"Install.cmd", "Install Kafka.cmd", "READ ME FIRST.txt", "install/Install.cmd", "install/install.ps1", "install/Uninstall.cmd", "app/Koaxia TTS.exe", "app/onnxruntime.dll", "app/DirectML.dll", "app/onnxruntime-licenses.txt", "bridge/dist/kafka_sapi.dll", "bridge/dist/kafka_sapi.dll.sha256", "phonemes/koaxia-phonemes.exe", "phonemes/COPYING", "vcredist/vc_redist.x64.exe", "piper/en_US-kafka-medium.onnx", "piper/en_US-kafka-medium.onnx.json", "voices/sovits-v2pro/voice.json", "voices/sovits-v2pro/sovits-onnx.json", "notices/Source.sha256", "notices/Rust-library.html", "kit-version.txt", "native-files.sha256", "kit-manifest.txt"}
RESERVED = {"con", "prn", "aux", "nul", *(f"{stem}{i}" for stem in ("com", "lpt") for i in range(1, 10))}
HEX = re.compile(r"[0-9a-f]{64}\Z")


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def require_candidate_voice(hashes):
    path = Path(__file__).resolve().parent / "kit-inputs" / "sovits-v2pro-beta-0.1.1-qualification.sha256"
    expected = {"voices/sovits-v2pro/" + n: (h, str(int(s)))
                for h, s, n in (line.split(None, 2) for line in path.read_text(encoding="ascii").splitlines())}
    actual = {n: v for n, v in hashes.items() if n.startswith("voices/sovits-v2pro/")}
    require(len(expected) == 20 and actual == expected, "wrong Beta 0.1.1 qualification voice inventory")


def verify(artifact, expected_digest, commit, run, record):
    require(re.fullmatch(r"[0-9a-f]{40}", commit), "full source SHA required")
    require(run["head_sha"] == commit and run["head_branch"] == "main" and run["path"].split("@")[0] == ".github/workflows/kit.yml" and run["event"] == "workflow_dispatch" and run["status"] == "completed" and run["conclusion"] == "success", "wrong source run provenance")
    require(run["repository"]["full_name"].casefold() == REPO and run["head_repository"]["id"] == run["repository"]["id"] and run["head_repository"]["full_name"].casefold() == REPO, "wrong repository")
    origin = record["workflow_run"]
    require(origin["repository_id"] == origin["head_repository_id"] == run["repository"]["id"], "wrong artifact repository")
    require(origin["id"] == run["id"] and origin["head_sha"] == commit and origin["head_branch"] == "main" and record["expired"] is False and record["name"] == f"KafkaTTS_{VERSION}-dry-run" and record["digest"] == "sha256:" + expected_digest, "wrong artifact provenance")
    require(HEX.fullmatch(expected_digest) and digest(artifact) == expected_digest,
            "outer artifact digest mismatch")
    with zipfile.ZipFile(artifact) as outer, tempfile.TemporaryDirectory() as tmp:
        names = outer.namelist()
        require(all(x.orig_filename == x.filename and not x.is_dir() and not (x.flag_bits & 1) and x.compress_type in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED) and stat.S_IFMT(x.external_attr >> 16) in (0, stat.S_IFREG) for x in outer.infolist()), "invalid outer file type")
        require(len(names) == len({n.casefold() for n in names}), "duplicate artifact member")
        require(all(n in FIXED or re.fullmatch(re.escape(ZIP) + r"\.[0-9]{3}", n) for n in names),
                "unexpected artifact member")
        require(FIXED.issubset(names), "missing release files")
        for name in ("kit.json", "SHA256SUMS.txt", "release-notes.md"):
            require(0 < outer.getinfo(name).file_size <= 1024 * 1024, f"invalid metadata size: {name}")
        manifest = json.loads(outer.read("kit.json"))
        require(manifest["version"] == VERSION and manifest["zip"] == ZIP, "wrong kit version")
        parts = manifest["parts"]
        require(isinstance(parts, list) and 1 <= len(parts) <= 999, "bad part count")
        require(type(manifest["size"]) is int and 0 < manifest["size"] <= 32 * 1024**3, "invalid full size")
        require(0 < outer.getinfo(HELPER).file_size <= 512 * 1024**2 and 0 < outer.getinfo("Join-Kafka-kit.cmd").file_size <= 1024**2, "invalid support file size")
        expected_names = [f"{ZIP}.{i:03d}" for i in range(1, len(parts) + 1)]
        require([p["name"] for p in parts] == expected_names and set(names) == FIXED | set(expected_names),
                "parts missing, unordered, or extra")
        require(all(type(p["size"]) is int and 0 < p["size"] <= 2 * 1024**3 and p["size"] == outer.getinfo(p["name"]).file_size for p in parts) and sum(p["size"] for p in parts) == manifest["size"], "invalid part sizes")
        sums = {}
        for line in outer.read("SHA256SUMS.txt").decode().splitlines():
            match = re.fullmatch(r"([0-9a-f]{64})  ([^\r\n]+)", line)
            require(match and match[2] not in sums, "invalid checksum list")
            sums[match[2]] = match[1]
        require(set(sums) == {ZIP, HELPER, "Join-Kafka-kit.cmd", *expected_names}, "unexpected checksum set")
        require(sums[ZIP] == manifest["sha256"], "whole checksum disagreement")
        with outer.open("Join-Kafka-kit.cmd") as src:
            require(hashlib.file_digest(src, "sha256").hexdigest() == sums["Join-Kafka-kit.cmd"], "joiner mismatch")
        whole = Path(tmp) / ZIP
        full_hash = hashlib.sha256()
        total = 0
        with whole.open("wb") as joined:
            for part in parts:
                h = hashlib.sha256()
                size = 0
                with outer.open(part["name"]) as src:
                    while chunk := src.read(1024 * 1024):
                        h.update(chunk); full_hash.update(chunk); joined.write(chunk); size += len(chunk)
                require(size == part["size"] and size > 0 and h.hexdigest() == part["sha256"] == sums[part["name"]],
                        "part integrity failure")
                total += size
        require(total == manifest["size"] and full_hash.hexdigest() == sums[ZIP], "joined ZIP mismatch")
        with outer.open(HELPER) as src:
            require(hashlib.file_digest(src, "sha256").hexdigest() == sums[HELPER], "helper source mismatch")
        require(outer.read("release-notes.md").decode().startswith("# Koaxia TTS Beta 0.1.1\n"), "wrong release title")
        with zipfile.ZipFile(whole) as kit:
            members = kit.namelist()
            require(len(members) == len({n.casefold() for n in members}), "duplicate kit member")
            require({ROOT + n for n in CRITICAL}.issubset(members), "native kit contents missing")
            nameset = {n.casefold() for n in members}
            infos = {i.filename.removeprefix(ROOT): i for i in kit.infolist()}
            require(sum(i.file_size for i in infos.values()) <= 32 * 1024**3, "unpacked kit too large")
            require(all(infos[n].file_size > 0 for n in CRITICAL), "empty critical native file")
            for info in kit.infolist():
                name = info.filename
                require(info.orig_filename == name and name.startswith(ROOT) and not info.is_dir() and
                        not (info.flag_bits & 1) and stat.S_ISREG(info.external_attr >> 16) and
                        info.compress_type in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED), "invalid native file type")
                parts = name.removeprefix(ROOT).lower().split("/")
                require(all(re.fullmatch(r"[a-z0-9_+ .-]+", x) and x == x.strip(" .") and
                            x.split(".")[0].rstrip() not in RESERVED and x not in {"venv", "wheels", "__pycache__"} and
                            not x.startswith("python") and not x.endswith((".py", ".pyw", ".pyc", ".pyo", ".pyz", ".pyd", ".whl"))
                            for x in parts), "unsafe native member")
                require(all(ROOT.casefold() + "/".join(parts[:j]) not in nameset for j in range(1, len(parts))),
                        "file/directory conflict")
            # Compare the embedded full inventory, never substitute it for the hosted verifier's independent pins.
            hashes = {}
            sizes = {}
            for filename, target, pattern in (("native-files.sha256", hashes, r"([0-9a-f]{64}) ([0-9]+) (.+)"),
                                              ("kit-manifest.txt", sizes, r"([0-9]+) (.+)")):
                require(0 < infos[filename].file_size <= 4 * 1024**2, "invalid native inventory size")
                for line in kit.read(ROOT + filename).decode("ascii").splitlines():
                    m = re.fullmatch(pattern, line)
                    require(m and m.groups()[-1] not in target, "invalid native inventory")
                    target[m.groups()[-1]] = m.groups()[:-1]
            require(set(hashes) == set(infos) - {"native-files.sha256", "kit-manifest.txt"} and
                    set(sizes) == set(infos) - {"kit-manifest.txt"}, "native inventory layout mismatch")
            require_candidate_voice(hashes)
            for name, info in infos.items():
                if name in sizes:
                    require(int(sizes[name][0]) == info.file_size, "native size mismatch")
                if name in hashes:
                    digest_expected, size = hashes[name]
                    require(int(size) == info.file_size, "native file size mismatch")
                    with kit.open(info) as src:
                        require(hashlib.file_digest(src, "sha256").hexdigest() == digest_expected, "native file digest mismatch")
            require(infos["notices/Source.sha256"].file_size <= 1024, "invalid helper receipt size")
            require(kit.read(ROOT + "notices/Source.sha256").decode("ascii").strip() == sums[HELPER] + "  " + HELPER,
                    "native helper source receipt mismatch")
            stamp = ROOT + "kit-version.txt"
            require(kit.getinfo(stamp).file_size <= 256, "invalid stamp size")
            match = re.fullmatch(re.escape(VERSION) + r" \(([0-9a-f]{7,40})\)\s*", kit.read(stamp).decode("utf-8-sig"))
            stamp_text = kit.read(stamp).decode("utf-8-sig").strip()
            require(stamp_text == VERSION or (match and commit.startswith(match[1])), "embedded source stamp mismatch")
        return {"release_tag": "beta-v0.1.1", "commit": commit, "outer_sha256": expected_digest,
                "kit_sha256": sums[ZIP], "parts": expected_names, "helper_sha256": sums[HELPER]}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("artifact", type=Path)
    parser.add_argument("--artifact-digest", required=True, help="authenticated GitHub artifact digest")
    parser.add_argument("--commit", required=True)
    parser.add_argument("--run-metadata", type=Path, required=True, help="authenticated GitHub run API JSON")
    parser.add_argument("--artifact-metadata", type=Path, required=True, help="authenticated GitHub artifact API JSON")
    args = parser.parse_args()
    try:
        print(json.dumps(verify(args.artifact, args.artifact_digest.removeprefix("sha256:"), args.commit, json.loads(args.run_metadata.read_text(encoding="utf-8-sig")), json.loads(args.artifact_metadata.read_text(encoding="utf-8-sig")))))
    except (ValueError, OSError, KeyError, TypeError, zipfile.BadZipFile) as exc:
        parser.exit(1, f"verification failed: {exc}\n")
