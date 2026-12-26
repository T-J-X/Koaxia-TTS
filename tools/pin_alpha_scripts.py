"""Rebuild the installer's Alpha script pins from Git, never from a working copy.

Run after fetching the release tags. Use --check for review, --write to regenerate.
This is a build tool only. Nothing from an earlier kit is run or imported.
"""

import argparse
import hashlib
import re
import subprocess
from functools import cache
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TABLE = ROOT / "tools/kit-inputs/alpha-scripts.sha256"
RELEASES = {
    "kit-v0.13.6": "1456cf595cb7c8548489ee787d10381e9ebb2267",
    "kit-v0.13.7": "f1882d2b86da075be5c1d8cba4d6882204fd3693",
    "kit-v0.13.8": "0e5130207b9ef7e61cfae4934ae104a05cb547e1",
}
# The only changed file in the Alpha candidate's installed script set since 0.13.8.
# Pin its blob so the table stays reproducible after the work branch is squashed.
CANDIDATE = {"install/common.ps1": "d4a051e7a637c955e30580f12db5e36c4e52c277"}

# install/install.ps1 step 2. Neither the player's lexicon nor the engines are code
# to retire. The native kit still uses Uninstall.cmd and tutorial.html.
FILES = {
    "server/kafka_server.py",
    "server/requirements.txt",
    "server/requirements-fast.txt",
    "install/common.ps1",
    "install/uninstall.ps1",
    "install/test-voice.ps1",
    "install/simulate-wow.ps1",
    "install/Test Kafka Voice.cmd",
    "install/doctor.ps1",
    "install/Kafka Doctor.cmd",
    "install/kafka_tray.py",
    "install/tray-helper.ps1",
    "install/helper-ui.ps1",
}


def git(*args):
    return subprocess.check_output(["git", "--no-replace-objects", *args], cwd=ROOT)


def files(ref):
    commit = git("rev-parse", "--verify", "--end-of-options", f"{ref}^{{commit}}").decode().strip()
    if ref in RELEASES and commit != RELEASES[ref]:
        raise SystemExit(f"{ref} does not point at the reviewed release")
    tree = git("ls-tree", "-r", "-z", commit, "--", *sorted(FILES), "server/kafkatts/")
    found = {}
    for record in tree.decode("ascii").rstrip("\0").split("\0"):
        info, path = record.split("\t")
        mode, kind, blob = info.split()
        if kind != "blob" or mode not in ("100644", "100755"):
            raise SystemExit(f"Unexpected type for {ref} {path}")
        if path not in FILES and not re.fullmatch(r"server/kafkatts/(zipvoice_arch/)?\w+\.py", path):
            raise SystemExit(f"Review added file in {ref} {path}")
        found[path] = blob
    if FILES - found.keys() or "server/kafkatts/__init__.py" not in found:
        raise SystemExit(f"Missing installed files in {ref}")
    return found


@cache
def variants(blob):
    data = git("cat-file", "blob", blob).replace(b"\r\n", b"\n")
    if b"\r" in data or b"\0" in data:
        raise SystemExit(f"Unexpected script encoding in {blob}")
    return {(len(b), hashlib.sha256(b).hexdigest()) for b in (data, data.replace(b"\n", b"\r\n"))}


def table(alpha_ref):
    versions = [files(tag) for tag in RELEASES]
    current = versions[-1] | CANDIDATE
    if alpha_ref and files(alpha_ref) != current:
        raise SystemExit(f"Review changed Alpha scripts in {alpha_ref} before updating the pins")
    rows = set()
    for version in [*versions, current]:
        for source, blob in version.items():
            name = source.removeprefix("install/")
            rows.update((name, size, sha) for size, sha in variants(blob))
    return "".join(f"{sha} {size} {name}\n" for name, size, sha in sorted(rows)).encode("ascii")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("--write", action="store_true")
    action.add_argument("--check", action="store_true")
    parser.add_argument("--alpha-ref", help="also check every installed script in this Alpha revision")
    args = parser.parse_args()
    data = table(args.alpha_ref)
    if args.write:
        TABLE.write_bytes(data)
    elif TABLE.read_bytes().replace(b"\r\n", b"\n") != data:
        raise SystemExit("Alpha script pins differ. Review before running --write.")
    print(f"Verified {len(data.splitlines())} Alpha script hashes.")


if __name__ == "__main__":
    main()
