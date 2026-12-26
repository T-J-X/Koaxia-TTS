"""Plan one release, without making a tag, uploading files or publishing anything.

The build and the final publish step both ask GitHub for all published releases.
Tests and local previews may pass a text file of published tags instead.
"""

from __future__ import annotations

import argparse
import subprocess
import sys
import zipfile
from dataclasses import dataclass
from pathlib import Path, PureWindowsPath

# The existing Python reader shares version vectors with Rust and both PowerShell readers.
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "install"))
from kafka_tray import format_kit_version, parse_kit_version  # noqa: E402


def _tag(version: str) -> str:
    return version if version.lower().startswith(("v", "kit-v")) else "v" + version


def title(version: str) -> str:
    """The same words for the GitHub release and the first line of its notes."""
    return "Koaxia TTS " + (format_kit_version(_tag(version)) or version)


def is_beta(version: str) -> bool:
    """A Beta minor encodes its display number in hundreds (docs/VERSIONING.md)."""
    major, minor, _ = parse_kit_version(_tag(version))
    return major == 0 and minor >= 100 and minor % 100 == 0


def check_beta_zip(path: Path, version: str) -> None:
    """Keep the shared splitter from labelling an Alpha zip as a Beta, even outside the workflow.

    The native verifier checks all required files, licences and pinned inputs before this step.
    """
    if not is_beta(version):
        return
    tag = "v" + version.removeprefix("kit-").removeprefix("v")
    root = f"KafkaTTS_{tag}/"
    with zipfile.ZipFile(path) as archive:
        names = archive.namelist()
        for name in names:
            file = PureWindowsPath(name).name.lower()
            if file.endswith((".py", ".pyc", ".whl")) or (file.startswith("python") and file.endswith((".exe", ".dll"))):
                raise ValueError("Beta requires a native kit. The archive still contains Python files.")
        voice = root + "voices/sovits-v2pro/"
        if not {voice + "voice.json", voice + "sovits-onnx.json", root + "kit-version.txt"}.issubset(names):
            raise ValueError("The Beta kit is missing its public voice or version file.")
        stamp = archive.getinfo(root + "kit-version.txt")
        if stamp.file_size > 256 or parse_kit_version(archive.read(stamp).decode("utf-8-sig")) != parse_kit_version(tag):
            raise ValueError("The Beta archive and its kit-version.txt disagree.")


@dataclass(frozen=True)
class Plan:
    version: str
    beta: bool
    small_update: bool

    def outputs(self) -> str:
        return (f"version={self.version}\ntitle={title(self.version)}\n"
                f"beta={str(self.beta).lower()}\nsmall_update={str(self.small_update).lower()}\n")


def plan(version: str, tags: list[str] | None, *, channel: str, small_update: bool, dry_run: bool) -> Plan:
    """Use the updater's numeric order, including single-number tags such as kit-v11."""
    number = version.removeprefix("kit-v") if version.startswith("kit-v") else version.removeprefix("v")
    parts = number.split(".")
    if len(parts) != 3 or not all(p.isascii() and p.isdecimal() and len(p) <= 6 and str(int(p)) == p for p in parts):
        raise ValueError("Use three numbers such as 0.14.0 or 0.100.0, with no leading zeroes.")
    raw = "v" + number
    requested = parse_kit_version(raw)
    major, minor, _ = requested
    if requested == (0, 1, 0):
        raise ValueError("0.1.0 already means the old kit-v1. Use 0.100.0 for Beta 0.1.0.")
    if major == 0 and channel != "alpha":
        raise ValueError("Both Alpha and Beta are pre-releases on the alpha channel. Stable starts at 1.0.0.")
    beta = is_beta(raw)
    if major == 0 and minor >= 100 and not beta:
        raise ValueError("Alpha minor numbers stay below 100. Use a multiple of 100 for a Beta, such as 0.100.0.")
    if beta and not dry_run:
        raise ValueError("Beta is dry-run only until gates B through D and the owner's approval for the release.")
    if tags is None:
        tags = published_tags()
    newest = max(((parse_kit_version(tag), tag) for tag in tags if tag.lower().startswith("kit-")), default=None)
    if not newest or newest[0] == (0, 0, 0):
        raise ValueError("No published kit version could be read. Check the release list before building.")
    if requested <= newest[0]:
        raise ValueError(f"kit-{raw} must be newer than the newest published kit, {newest[1]}.")
    # Older updaters choose the small archive before looking for the new voice. They need the whole Beta.
    return Plan(raw, beta, small_update and not beta)


def published_tags() -> list[str]:
    return subprocess.check_output([
        "gh", "api", "--paginate", "repos/{owner}/{repo}/releases?per_page=100",
        "--jq", ".[] | select(.draft == false) | .tag_name",
    ], text=True).splitlines()


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True)
    parser.add_argument("--channel", choices=("alpha", "stable"), default="alpha")
    parser.add_argument("--small-update", choices=("true", "false"), default="true")
    parser.add_argument("--dry-run", choices=("true", "false"), required=True)
    parser.add_argument("--published-tags", type=Path, help="offline preview, one published release tag per line")
    parser.add_argument("--output", type=Path, help="write the plan to a GitHub Actions output file")
    args = parser.parse_args(argv)
    try:
        tags = args.published_tags.read_text(encoding="utf-8").splitlines() if args.published_tags else None
        release = plan(args.version, tags, channel=args.channel, small_update=args.small_update == "true",
                       dry_run=args.dry_run == "true")
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.error(str(error))
    if args.output:
        with args.output.open("a", encoding="utf-8") as output:
            output.write(release.outputs())
    files = "full kit and small update" if release.small_update else "full kit only"
    print(f"{title(release.version)} (kit-{release.version}), {files}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
