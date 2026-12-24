"""The bridge DLL the kit ships is built from the bridge's current source (tools/bridge_dll.py): kits 0.13.2 to
0.13.4 shipped one from before the named pipe, and nothing noticed."""

from __future__ import annotations

import hashlib
import shutil
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import bridge_dll  # noqa: E402


def test_the_committed_dll_is_built_from_the_source_beside_it():
    assert bridge_dll.problems() == []


@pytest.fixture()
def bridge(tmp_path):
    """A small bridge/ with a DLL that carries its fingerprint."""
    root = tmp_path / "bridge"
    (root / "src").mkdir(parents=True)
    (root / ".cargo").mkdir()
    (root / "dist").mkdir()
    (root / "Cargo.toml").write_text("[package]\n")
    (root / "Cargo.lock").write_text("version = 4\n")
    (root / ".cargo" / "config.toml").write_text("[target]\n")
    (root / "build.rs").write_text("fn main() {}\n")
    (root / "src" / "lib.rs").write_text("pub mod pipe;\n")
    (root / "src" / "pipe.rs").write_text("pub fn open() {}\n\n#[cfg(test)]\nmod tests {\n    fn one() {}\n}\n")
    ship(root, bridge_dll.fingerprint(root))
    return root


def ship(root: Path, stamp: str) -> None:
    data = b"MZ\0\0Kafka voice engine (source " + stamp.encode() + b") loaded into \0"
    (root / "dist" / "kafka_sapi.dll").write_bytes(data)
    (root / "dist" / "kafka_sapi.dll.sha256").write_text(f"{hashlib.sha256(data).hexdigest()}  kafka_sapi.dll\n")


def test_a_change_of_the_source_makes_the_dll_stale(bridge):
    assert bridge_dll.problems(bridge) == []
    for name in ("src/pipe.rs", "src/lib.rs", "Cargo.lock", ".cargo/config.toml", "Cargo.toml"):
        path = bridge / name
        kept = path.read_text()
        path.write_text(kept.replace("\n", " \n", 1))
        (why,) = bridge_dll.problems(bridge)
        assert "was built from other source" in why, name
        path.write_text(kept)
    (bridge / "src" / "new.rs").write_text("pub fn more() {}\n")
    assert bridge_dll.problems(bridge)


def test_a_change_of_the_tests_or_of_the_line_ends_does_not(bridge):
    pipe = bridge / "src" / "pipe.rs"
    pipe.write_text(pipe.read_text().replace("fn one", "fn two"))
    assert bridge_dll.problems(bridge) == []
    for path in bridge_dll.source_files(bridge):
        path.write_bytes(path.read_bytes().replace(b"\n", b"\r\n"))
    assert bridge_dll.problems(bridge) == []


def test_a_dll_without_a_fingerprint_or_with_another_checksum_does_not_ship(bridge):
    dll = bridge / "dist" / "kafka_sapi.dll"
    dll.write_bytes(b"MZ\0\0Kafka voice 0.1.0 loaded into \0")   # as built before build.rs
    assert any("no fingerprint" in why for why in bridge_dll.problems(bridge))
    assert any("its .sha256 file says" in why for why in bridge_dll.problems(bridge))


def test_only_a_dll_of_this_source_is_taken(bridge, tmp_path):
    good = tmp_path / "good.dll"
    shutil.copy(bridge / "dist" / "kafka_sapi.dll", good)
    digest = bridge_dll.put(good, bridge)
    assert (bridge / "dist" / "kafka_sapi.dll.sha256").read_text() == f"{digest}  kafka_sapi.dll\n"
    (bridge / "src" / "lib.rs").write_text("pub mod pipe; // more\n")
    with pytest.raises(SystemExit, match="other source"):
        bridge_dll.put(good, bridge)


@pytest.mark.parametrize("more, why", [
    ("\nimpl Drop for State {\n    fn drop(&mut self) {}\n}\n", "code after the test module"),
    ("\npub fn later() {}\n", "code after the test module"),
    ("\n#[cfg(test)]\nmod more_tests {\n}\n", "code after the test module"),
])
def test_nothing_that_ships_hides_behind_a_test_module(bridge, more, why):
    """The fingerprint stops at a file's test module, so that module has to be the end of the file: `check` says so,
    which bridge.yml runs on every change of bridge/ (this file runs only when tools/ changes, and in kit.yml)."""
    path = bridge / "src" / "pipe.rs"
    path.write_text("pub fn open() {}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn it_opens() {}\n}\n")
    assert not any(path.name in line for line in bridge_dll.problems(bridge) if "test module" in line)
    path.write_text(path.read_text() + more)
    assert any(line.startswith("src/pipe.rs: " + why) for line in bridge_dll.problems(bridge))
    path.write_text("#[cfg(test)]\nfn helper() {}\n\n#[cfg(test)]\nmod tests {\n}\n")
    assert any("a test-only item before the test module" in line for line in bridge_dll.problems(bridge))
    path.write_text("#[cfg(test)]\nmod checks {\n}\n")
    assert any("is not `#[cfg(test)]` and `mod tests {`" in line for line in bridge_dll.problems(bridge))
