"""Linux setup with a local Git remote and stand-ins for the package installers."""

import json
import os
import subprocess
import sys
import venv
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
SETUP = ROOT / ".agents/setup.sh"
pytestmark = pytest.mark.skipif(sys.platform != "linux", reason="Linux cloud setup")


def test_fetch_in_a_linked_single_branch_clone(tmp_path):
    def git(folder, *args):
        who = ["-c", "user.name=TJX", "-c", "user.email=TJX@Ngage.com", "-c", "commit.gpgsign=false"]
        return subprocess.run(["git", *who, *args], cwd=folder, check=True, text=True, capture_output=True).stdout.strip()

    source, clone, work = [tmp_path / name for name in ("source", "clone", "linked tree")]
    git(tmp_path, "init", "-b", "main", source)
    git(source, "commit", "--allow-empty", "-m", "base")
    git(source, "switch", "-c", "topic")
    git(source, "commit", "--allow-empty", "-m", "change")
    tip = git(source, "rev-parse", "HEAD")
    git(source, "tag", "kit-v1")
    git(source, "tag", "unrelated")
    git(tmp_path, "clone", "--single-branch", "-b", "main", "--no-tags", source, clone)
    git(clone, "worktree", "add", "-b", "topic", work, "HEAD")
    config = (clone / ".git/config").read_bytes()
    head = git(work, "rev-parse", "HEAD")
    fetch_head = work / git(work, "rev-parse", "--git-path", "FETCH_HEAD")
    fetch_head.write_text("keep this")

    run = ["bash", SETUP, "refs"]
    subprocess.run(run, cwd=work, check=True)
    assert git(work, "rev-parse", "origin/topic") == tip
    assert git(work, "tag") == "kit-v1"
    assert git(work, "rev-parse", "kit-v1") == tip
    assert git(work, "rev-parse", "--is-shallow-repository") == "false"
    assert git(work, "branch", "--show-current") == "topic"
    assert git(work, "rev-parse", "HEAD") == head
    assert (clone / ".git/config").read_bytes() == config
    assert fetch_head.read_text() == "keep this"

    # A moved release tag must stop the entire fetch and leave the old tag intact.
    git(source, "commit", "--allow-empty", "-m", "another change")
    git(source, "tag", "-f", "kit-v1")
    assert subprocess.run(run, cwd=work).returncode != 0
    assert git(work, "rev-parse", "kit-v1") == git(work, "rev-parse", "origin/topic") == tip


def test_install_and_activate_without_changing_the_host(tmp_path):
    home = tmp_path / "home"
    home.mkdir()
    (home / ".bashrc").write_text("case $- in\nesac\n")
    cache = tmp_path / "test cache"
    dev = cache / "koaxia"
    env = dict(os.environ, HOME=str(home), XDG_CACHE_HOME=str(cache), NODE_PATH="existing")
    # A real venv, with a recorder in place of pip. No downloads or system tools.
    venv.EnvBuilder(symlinks=True).create(dev / "venv")
    site = next((dev / "venv/lib").glob("python*/site-packages"))
    (site / "pip.py").write_text("import sys\nprint(*sys.argv[1:])\n")
    runtime = site / "onnxruntime/capi/libonnxruntime.so.1"
    runtime.parent.mkdir(parents=True)
    runtime.touch()
    install = json.loads((ROOT / ".agents/environment.json").read_text())["install"]
    assert install == "bash .agents/setup.sh"
    result = subprocess.run(install.split(), env=env, cwd=ROOT, check=True, capture_output=True, text=True)
    assert "https://download.pytorch.org/whl/cpu" in result.stdout
    assert "pytest" in result.stdout
    assert (home / ".bashrc").read_text() == "case $- in\nesac\n"
    assert not (home / ".gitconfig").exists()

    client = dev / "pw/node_modules/.bin/playwright"
    client.parent.mkdir(parents=True)
    client.touch(mode=0o700)
    command = ('source .agents/activate.sh && source .agents/activate.sh && '
               'printf "%s\\n" "$VIRTUAL_ENV" "$ORT_DYLIB_PATH" "$NUMBA_CACHE_DIR" "$NODE_PATH" "$PLAYWRIGHT_BROWSERS_PATH"')
    values = subprocess.check_output(["bash", "-c", command], cwd=ROOT, env=env, text=True)
    assert values.splitlines() == [str(dev / "venv"), str(runtime), str(dev / "numba"),
                                   f"{dev}/pw/node_modules:existing", str(dev / "browsers")]
