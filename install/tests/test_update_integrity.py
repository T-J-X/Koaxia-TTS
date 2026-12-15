"""The fast update in get-kafka.ps1 is checked before it is unpacked, and the check fails closed.

The unpacked kit then runs install.ps1 as administrator, so an archive nothing checked must never get there:
no fast update without the release's KafkaTTS_update.zip.sha256 (the full kit, checked against kit.json, is
taken instead), never the release's source zipball, and a checksum file that holds no SHA-256 stops the update.
"""

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
TEXT = (ROOT / "get-kafka.ps1").read_text(encoding="ascii")


def _fast_update_block():
    start = TEXT.index("if ($fastUpdateMode) {")
    end = TEXT.index("Step 'Unpacking fast update'", start)
    return TEXT[start:end]


def test_no_fast_update_without_its_checksum():
    line = next(l for l in TEXT.splitlines() if re.match(r"\s*\$fastZipUrl\s*=", l))
    assert "$updateAsset -and $updateShaAsset" in line, line
    assert "zipball" not in line


def test_the_source_zipball_is_never_downloaded():
    code = "\n".join(l.split("#", 1)[0] for l in TEXT.splitlines())
    assert "zipball_url" not in code


def test_the_checksum_is_not_optional():
    block = _fast_update_block()
    assert "if ($updateShaAsset)" not in block, "the SHA-256 check must not be skipped when the asset is missing"
    assert "could not be read" in block, "an unreadable checksum file must stop the update"
    assert "SHA-256 mismatch" in block
