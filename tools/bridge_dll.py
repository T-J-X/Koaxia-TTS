"""The bridge DLL the kit ships, bridge/dist/kafka_sapi.dll: is it built from bridge/ as it is now?

The kit does not build the DLL. It packs the committed file, so a change in bridge/src reaches players only when
that file is built again and committed. Alpha 0.13.2 to 0.13.4 shipped a DLL without the named pipe because nothing
checked. Now build.rs puts a fingerprint of the bridge's source into every DLL (its first log line shows it), and
`check` compares the one in the committed DLL with the source beside it. bridge.yml runs it on every change of bridge/,
and kit.yml, through tools/tests, before it packs anything: a stale DLL stops a release.

  python tools/bridge_dll.py check          is bridge/dist current? (exit 1 and the reason when it is not)
  python tools/bridge_dll.py build          build it (MinGW, as every DLL so far) into bridge/dist, with its .sha256
  python tools/bridge_dll.py take FILE.dll  put a DLL built elsewhere (bridge.yml's kafka_sapi-dll-dist) there
  python tools/bridge_dll.py fingerprint    the source's fingerprint
"""

from __future__ import annotations

import argparse
import hashlib
import re
import subprocess
import sys
from pathlib import Path
from typing import Optional

ROOT = Path(__file__).resolve().parent.parent
BRIDGE = ROOT / "bridge"
TARGET = "x86_64-pc-windows-gnu"
# The line announce() in bridge/src/exports.rs logs first, with the fingerprint build.rs computed.
STAMP = re.compile(rb"Kafka voice engine \(source ([0-9a-f]{16})\)")


def source_files(bridge: Path = BRIDGE) -> list[Path]:
    """What the DLL is built from, in the order build.rs takes it: by path, as text with "/"."""
    files = [bridge / "Cargo.toml", bridge / "Cargo.lock", bridge / ".cargo" / "config.toml", bridge / "build.rs"]
    files += (bridge / "src").rglob("*.rs")
    return sorted(files, key=lambda p: p.relative_to(bridge).as_posix())


TEST_MODULE = "\n#[cfg(test)]\nmod tests {"


def shipped_text(path: Path) -> str:
    """The part of a source file that ends up in the DLL: LF line ends, and in a .rs file nothing from its test
    module on (a change of the tests alone needs no new DLL)."""
    text = path.read_text(encoding="utf-8").replace("\r\n", "\n")
    if path.suffix == ".rs":
        text = text.split(TEST_MODULE, 1)[0]
    return text


def behind_the_tests(path: Path) -> Optional[str]:
    """Why the fingerprint would miss a part of this source file: it stops at the test module, so that has to be the
    file's end, and in the form it is looked for. None when it misses nothing."""
    text = path.read_text(encoding="utf-8").replace("\r\n", "\n")
    if "#[cfg(test)]" not in text:
        return None
    before, _, tests = text.partition(TEST_MODULE)
    if not tests:
        return "its test module is not `#[cfg(test)]` and `mod tests {` at the start of a line"
    if "#[cfg(test)]" in before:
        return "a test-only item before the test module"
    body = tests.rstrip("\n").split("\n")
    if body[-1] != "}" or any(line and not line[0].isspace() for line in body[1:-1]):
        return "code after the test module"
    return None


def fingerprint(bridge: Path = BRIDGE) -> str:
    """FNV-1a (64 bits) over each file's path, a NUL, its shipped text and a NUL, as bridge/build.rs has it. It tells
    a stale DLL from a current one; it is no protection against a forged one (the .sha256 file is no more)."""
    value = 0xCBF29CE484222325
    for path in source_files(bridge):
        data = path.relative_to(bridge).as_posix().encode() + b"\0" + shipped_text(path).encode() + b"\0"
        for byte in data:
            value = ((value ^ byte) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return f"{value:016x}"


def stamp_of(dll: bytes) -> Optional[str]:
    """The fingerprint in a built DLL; None in one from before build.rs had it."""
    found = STAMP.search(dll)
    return found.group(1).decode() if found else None


def problems(bridge: Path = BRIDGE) -> list[str]:
    """Why bridge/dist/kafka_sapi.dll must not ship; empty when it may."""
    dll, sums = bridge / "dist" / "kafka_sapi.dll", bridge / "dist" / "kafka_sapi.dll.sha256"
    data = dll.read_bytes()
    out = []
    want, got = sums.read_text(encoding="ascii").split()[0].lower(), hashlib.sha256(data).hexdigest()
    if want != got:
        out.append(f"bridge/dist/kafka_sapi.dll is {got}, its .sha256 file says {want}")
    for path in sorted((bridge / "src").rglob("*.rs")):
        why = behind_the_tests(path)
        if why:
            out.append(f"{path.relative_to(bridge).as_posix()}: {why}, where a change would not show in the fingerprint")
    stamp, now = stamp_of(data), fingerprint(bridge)
    if stamp != now:
        out.append(f"bridge/dist/kafka_sapi.dll was built from other source ({stamp or 'no fingerprint'}) than bridge/ "
                   f"has now ({now}): the kit would ship the old bridge. Build it again: python tools/bridge_dll.py build")
    return out


def put(dll: Path, bridge: Path = BRIDGE) -> str:
    """Copies `dll` into bridge/dist with its .sha256 file. Refuses one built from other source."""
    data = dll.read_bytes()
    stamp, now = stamp_of(data), fingerprint(bridge)
    if stamp != now:
        raise SystemExit(f"{dll} was built from other source ({stamp or 'no fingerprint'}) than bridge/ has now ({now})")
    digest = hashlib.sha256(data).hexdigest()
    (bridge / "dist" / "kafka_sapi.dll").write_bytes(data)
    (bridge / "dist" / "kafka_sapi.dll.sha256").write_bytes(f"{digest}  kafka_sapi.dll\n".encode("ascii"))
    return digest


def main(argv: Optional[list[str]] = None) -> int:
    parser = argparse.ArgumentParser(description="The bridge DLL the kit ships: is it current, and building it.")
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("check")
    sub.add_parser("build")
    sub.add_parser("take").add_argument("dll", type=Path)
    sub.add_parser("fingerprint")
    args = parser.parse_args(argv)
    if args.command == "fingerprint":
        print(fingerprint())
        return 0
    if args.command == "build":
        subprocess.run(["cargo", "build", "--release", "--locked", "--target", TARGET], cwd=BRIDGE, check=True)
        print(f"built and copied to bridge/dist: {put(BRIDGE / 'target' / TARGET / 'release' / 'kafka_sapi.dll')}")
    elif args.command == "take":
        print(f"copied to bridge/dist: {put(args.dll)}")
    found = problems()
    for line in found:
        print(line, file=sys.stderr)
    if not found:
        print(f"bridge/dist/kafka_sapi.dll is built from bridge/ as it is now (source {fingerprint()})")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
