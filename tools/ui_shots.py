#!/usr/bin/env python3
"""Fetch the renders of the three WPF screens from the "ui screens" CI run.

install/tests/ui_checks.ps1 -EmitShots prints every render into the job log as base64 JPEG between
KAFKA-SHOT-BEGIN / KAFKA-SHOT-END lines. This reads the log of the newest finished run for a branch
(or of one run) through `gh api` and writes the images to a folder, so the Windows screens can be
looked at from any machine.

    python3 tools/ui_shots.py                    # newest run for the current branch -> .ui-shots/
    python3 tools/ui_shots.py --branch main
    python3 tools/ui_shots.py --run 123456789 --out /tmp/shots
"""
import argparse
import base64
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WORKFLOW = "ui.yml"


def gh(path: str, raw: bool = False):
    out = subprocess.run(["gh", "api", path], check=True, capture_output=True).stdout
    return out.decode("utf-8", "replace") if raw else json.loads(out)


def current_branch() -> str:
    return subprocess.run(["git", "-C", str(ROOT), "rev-parse", "--abbrev-ref", "HEAD"],
                          check=True, capture_output=True, text=True).stdout.strip()


def repo_slug() -> str:
    url = subprocess.run(["git", "-C", str(ROOT), "remote", "get-url", "origin"],
                         check=True, capture_output=True, text=True).stdout.strip()
    m = re.search(r"[:/]([^/:]+)/([^/]+?)(?:\.git)?$", url)
    if not m:
        sys.exit(f"cannot tell the GitHub repository from the origin URL: {url}")
    return f"{m.group(1)}/{m.group(2)}"


def strip_stamp(line: str) -> str:
    """Job log lines start with a timestamp; the script's own text follows the first space."""
    return re.sub(r"^\S*\d{4}-\d\d-\d\dT[\d:.]+Z ", "", line.rstrip("\r\n"))


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--branch", help="branch whose newest finished run to read (default: the current branch)")
    ap.add_argument("--run", help="a run id, instead of the newest run of a branch")
    ap.add_argument("--repo", help="owner/name (default: from the origin remote)")
    ap.add_argument("--out", default=str(ROOT / ".ui-shots"), help="folder for the images (default: .ui-shots)")
    args = ap.parse_args()
    repo = args.repo or repo_slug()

    if args.run:
        run = gh(f"repos/{repo}/actions/runs/{args.run}")
    else:
        branch = args.branch or current_branch()
        runs = gh(f"repos/{repo}/actions/workflows/{WORKFLOW}/runs?branch={branch}&per_page=20")["workflow_runs"]
        # A run that a newer push replaced also ends as "completed", with no renders in it
        done = [r for r in runs if r["status"] == "completed" and r["conclusion"] != "cancelled"]
        if not done:
            waiting = [r for r in runs if r["status"] != "completed"]
            sys.exit(f"no finished '{WORKFLOW}' run for {branch}" + (f" ({len(waiting)} still running)" if waiting else ""))
        run = done[0]
    print(f"run {run['id']}  {run['head_branch']}  {run['head_sha'][:8]}  {run['status']}/{run['conclusion']}  {run['html_url']}")

    jobs = gh(f"repos/{repo}/actions/runs/{run['id']}/jobs")["jobs"]
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    saved, failed = 0, 0
    for job in jobs:
        log = gh(f"repos/{repo}/actions/jobs/{job['id']}/logs", raw=True)
        name, chunks = None, []
        for raw_line in log.splitlines():
            line = strip_stamp(raw_line)
            if line.startswith("KAFKA-SHOT-BEGIN "):
                name, chunks = line.split(" ", 1)[1].strip(), []
            elif line.startswith("KAFKA-SHOT-DATA ") and name:
                chunks.append(line.split(" ", 1)[1].strip())
            elif line.startswith("KAFKA-SHOT-END ") and name:
                target = out / f"{re.sub(r'[^A-Za-z0-9_.-]', '_', name)}.jpg"
                target.write_bytes(base64.b64decode("".join(chunks)))
                print(f"  saved {target}")
                saved += 1
                name, chunks = None, []
            elif line.startswith(("ok    ", "FAIL  ")) or "check(s) failed" in line or line == "all UI checks passed":
                print(f"  {line}")
                failed += line.startswith("FAIL  ")
    print(f"{saved} image(s) in {out}" + (f", {failed} failed check(s)" if failed else ""))
    return 1 if failed or run["conclusion"] != "success" else 0


if __name__ == "__main__":
    sys.exit(main())
