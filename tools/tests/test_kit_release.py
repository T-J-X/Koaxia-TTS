"""Exercise the publication checks and dry-run files without GitHub, a real install or large downloads."""

import hashlib
import json
import os
import re
import subprocess
import sys
import textwrap
import zipfile
from pathlib import Path

import pytest

TOOLS = Path(__file__).resolve().parents[1]
REPO = TOOLS.parent
sys.path.insert(0, str(TOOLS))
import kit  # noqa: E402
import kit_release as release  # noqa: E402

WORKFLOW = (REPO / ".github/workflows/kit.yml").read_text(encoding="utf-8")
TAGS = ["kit-v1", "kit-v0.13.7", "v9.0.0", "kit-v11", "kit-v0.9.10"]


def preview(tmp_path, version, *args, tags=TAGS):
    source = tmp_path / "published.txt"
    source.write_text("\n".join(tags), encoding="utf-8")
    output = tmp_path / "plan"
    result = subprocess.run(
        [sys.executable, str(TOOLS / "kit_release.py"), "--published-tags", str(source),
         "--version", version, "--dry-run", "true", "--output", str(output), *args],
        text=True, capture_output=True,
    )
    plan = dict(line.split("=", 1) for line in output.read_text().splitlines()) if output.exists() else {}
    return result, plan


@pytest.mark.parametrize("version", ["0.100.0", "v0.100.0", "kit-v0.100.0"])
def test_first_beta_preview_is_full_only(tmp_path, version):
    result, plan = preview(tmp_path, version)
    assert result.returncode == 0, result.stderr
    assert plan == {"version": "v0.100.0", "title": "Koaxia TTS Beta 0.1.0", "beta": "true", "small_update": "false"}
    assert "full kit only" in result.stdout


@pytest.mark.parametrize("version, reason", [
    ("0.1.0", "Use 0.100.0 for Beta 0.1.0"),
    ("0.13.7", "newer than the newest published kit, kit-v0.13.7"),
    ("0.9.99", "newer than the newest published kit, kit-v0.13.7"),
    ("0.150.0", "multiple of 100"),
    ("0.100", "three numbers"),
    ("0.100.0\nbeta=false", "three numbers"),
    ("0.0100.0", "three numbers"),
    ("vkit-v0.100.0", "three numbers"),
    ("0.1000000.0", "three numbers"),
])
def test_invalid_preview_writes_no_outputs(tmp_path, version, reason):
    result, plan = preview(tmp_path, version)
    assert result.returncode and reason in result.stderr
    assert plan == {}


@pytest.mark.parametrize("version, tags, channel, dry_run, reason", [
    ("0.11.0", ["kit-v11"], "alpha", True, "kit-v11"),
    ("0.14.0", ["kit-v0.100.0", "kit-v11"], "alpha", False, "kit-v0.100.0"),
    ("0.100.0", ["kit-v0.100.1"], "alpha", True, "kit-v0.100.1"),
    ("0.100.0", TAGS, "stable", True, "alpha channel"),
    ("0.14.0", TAGS, "stable", False, "alpha channel"),
    ("0.100.0", TAGS, "alpha", False, "dry-run only"),
    ("0.100.1", TAGS, "alpha", False, "dry-run only"),
    ("0.100.0", [], "alpha", True, "No published kit"),
    ("0.14.0", ["v0.12.0", "misc"], "alpha", False, "No published kit"),
])
def test_guarded_publication(version, tags, channel, dry_run, reason):
    with pytest.raises(ValueError, match=re.escape(reason)):
        release.plan(version, tags, channel=channel, dry_run=dry_run, small_update=False)


def test_alpha_keeps_its_small_update_by_default_and_can_omit_it(tmp_path):
    result, plan = preview(tmp_path, "v0.14.0")
    assert result.returncode == 0 and plan["title"] == "Koaxia TTS Alpha 0.14.0"
    assert plan["beta"] == "false" and plan["small_update"] == "true"
    full_only = release.plan("0.14.0", TAGS, channel="alpha", dry_run=False, small_update=False)
    assert not full_only.beta and not full_only.small_update
    assert kit.release_notes("a.zip", [], "00", 0, "v0.14.0").startswith("# " + plan["title"] + "\n")
    assert release.title("v0.100.1") == "Koaxia TTS Beta 0.1.1"
    assert release.title("v0.200.0") == "Koaxia TTS Beta 0.2.0"
    assert release.title("v1.0.0") == "Koaxia TTS 1.0.0"


def test_the_tag_list_includes_every_page_and_pre_release(monkeypatch):
    def listing(command, text):
        assert command[:3] == ["gh", "api", "--paginate"] and text
        assert command[3].endswith("/releases?per_page=100")
        assert "draft == false" in command[-1] and "prerelease" not in command[-1]
        return "\n".join(TAGS)
    monkeypatch.setattr(subprocess, "check_output", listing)
    assert release.published_tags() == TAGS


def test_an_invalid_number_stops_before_contacting_github(monkeypatch):
    monkeypatch.setattr(release, "published_tags", lambda: pytest.fail("Invalid input fetched the release list"))
    with pytest.raises(ValueError, match="old kit-v1"):
        release.plan("0.1.0", None, channel="alpha", small_update=True, dry_run=True)


def step(name):
    here = WORKFLOW.index("      - name: " + name)
    # A last step in a job ends at the next job, not its first step.
    boundary = re.search(r"\n(?:      - |  [\w-]+:\n)", WORKFLOW[here + 1:])
    end = here + 1 + boundary.start() if boundary else None
    return WORKFLOW[here:end]


def run_step(name, env):
    """Run a local step from kit.yml, preserving the runner's fail-fast shell settings."""
    script = textwrap.dedent(step(name).split("run: |\n", 1)[1])
    return subprocess.run(["bash", "-eo", "pipefail", "-c", script], cwd=REPO, env={**os.environ, **env},
                          text=True, capture_output=True)


def archive(tmp_path, *, extra=None, stamp="v0.100.0", missing=None):
    path = tmp_path / "KafkaTTS_v0.100.0.zip"
    with zipfile.ZipFile(path, "w") as z:
        z.writestr(path.stem + "/kit-version.txt", stamp + " (1234567)\n")
        for name in ("voice.json", "sovits-onnx.json"):
            if name != missing:
                z.writestr(path.stem + "/voices/sovits-v2pro/" + name, "{}")
        if extra:
            z.writestr(path.stem + "/" + extra, "old")
    return path


def test_checked_full_only_beta_files_and_the_release_notes(tmp_path):
    result, plan = preview(tmp_path, "0.100.0", "--small-update", "false")
    assert result.returncode == 0
    src = archive(tmp_path)
    data = src.read_bytes()
    env = {"WORK": str(tmp_path), "VERSION": plan["version"], "TITLE": plan["title"],
           "SMALL_UPDATE": plan["small_update"], "GITHUB_STEP_SUMMARY": str(tmp_path / "summary")}
    split = run_step("Cut it into parts", env)
    assert split.returncode == 0, split.stderr
    checked = run_step("Check the files", env)
    assert checked.returncode == 0, checked.stderr
    out = tmp_path / "release"
    assert {p.name for p in out.iterdir()} == {src.name + ".001", kit.JOINER, "kit.json", "SHA256SUMS.txt", "release-notes.md"}
    assert (out / (src.name + ".001")).read_bytes() == data
    assert 'set "TOTAL_GB=4"' in (out / kit.JOINER).read_text()  # joined, unpacked, installed, staging
    manifest = json.loads((out / "kit.json").read_text())
    assert (manifest["version"], manifest["zip"]) == ("v0.100.0", src.name)
    notes = (out / "release-notes.md").read_text()
    assert notes.startswith("# " + plan["title"] + "\n")
    assert "NVIDIA" not in notes and kit.JOINER in notes and hashlib.sha256(data).hexdigest() in notes
    # Stray files or notes from another version cannot pass the final check.
    for wrong in ("KafkaTTS_update.zip", "KafkaTTS_update.zip.sha256"):
        (out / wrong).write_bytes(b"stale")
        assert run_step("Check the files", env).returncode
        (out / wrong).unlink()
    assert run_step("Check the files", dict(env, TITLE="Koaxia TTS Alpha 0.100.0")).returncode


@pytest.mark.parametrize("wrong", [
    {"extra": "python/pythonw.EXE"}, {"extra": "server/kafka_server.py"}, {"extra": "wheels/a.whl"},
    {"extra": r"python\python312.DLL"}, {"extra": "server/__pycache__/kafka_server.pyc"},
    {"missing": "voice.json"}, {"missing": "sovits-onnx.json"}, {"stamp": "v0.14.0"},
])
def test_cannot_turn_an_alpha_into_a_beta_by_renaming_it(tmp_path, wrong):
    src = archive(tmp_path, **wrong)
    out = tmp_path / "release"
    assert kit.main(["split", str(src), "--version", "v0.100.0", "--remove-zip", "--out", str(out)]) == 1
    assert src.exists() and not out.exists()


def test_workflow_gates_and_artifacts():
    assert "workflow_dispatch:" in WORKFLOW and "needs: plan" in WORKFLOW
    inputs = WORKFLOW.split("    inputs:", 1)[1].split("\npermissions:", 1)[0]
    assert "default: true" in inputs.split("dry_run:", 1)[1].split("expected_commit:", 1)[0]
    assert "default: false" in inputs.split("small_update:", 1)[1].split("model_revision:", 1)[0]
    assert "expected_commit:" in inputs
    assert "persist-credentials: false" in WORKFLOW
    plan = step("Check release order")
    assert 'EXPECTED_COMMIT: ${{ inputs.expected_commit }}' in plan
    assert '"$GITHUB_REF" == refs/heads/main' in plan
    assert '"$EXPECTED_COMMIT" == "$GITHUB_SHA"' in plan
    assert "grep -qx 'small_update=true'" in plan
    assert "Alpha Python lock migration is full-kit only" in plan
    assert "tools/kit_release.py" in plan and "Only Alpha drafts can be staged" in plan
    stage = step("Stage a fresh reviewed Alpha draft")
    assert "!inputs.dry_run" in stage and "github.ref == 'refs/heads/main'" in stage
    assert "needs.plan.outputs.beta == 'false'" in stage and "tools/kit_release.py" in stage
    assert '"$EXPECTED_COMMIT" == "$GITHUB_SHA"' in stage
    assert '"$SMALL_UPDATE" == false' in stage
    assert stage.index("commits/main") < stage.index("git/refs")
    assert stage.index("A draft or release") < stage.index("git/refs")
    assert 'elif [[ "$ref" != "$GITHUB_SHA" ]]' in stage
    assert stage.index("git/refs") < stage.index("git/ref/tags") < stage.index("gh release create")
    assert WORKFLOW.index("name: Check the files for this run") < WORKFLOW.index("name: Stage a fresh reviewed Alpha draft")
    for unsafe in ("git push -f", "git tag -f", "delete-asset", "--clobber", "--draft=false", "gh release edit"):
        assert unsafe not in WORKFLOW
    native = step("Build and check the native Beta")
    assert "needs.plan.outputs.beta == 'true'" in native
    assert "tools/native_kit.py build" in native and "tools/native_kit.py verify" in native
    assert WORKFLOW.index("tools/native_kit.py verify") < WORKFLOW.index("tools/kit.py split")
    trial = step("Check both layouts with the Rust installer")
    assert "needs.plan.outputs.beta == 'true'" in trial
    assert "--small" in trial and "--example kit_preflight" in trial
    assert WORKFLOW.index("--example kit_preflight") < WORKFLOW.index("tools/kit.py split")
    assert "$WORK/release" not in trial
    assert "needs.plan.outputs.beta == 'false'" in step("Build the Alpha kit")
    assert "needs.plan.outputs.small_update == 'true'" in step("Make the optional small update")
    assert '--title "$TITLE" --draft --prerelease' in stage
    assert "KafkaTTS_update.zip" not in stage
    assert stage.index('gh release upload "$tag" "${files[@]}"') < stage.index('gh release upload "$tag" kit.json')
    assert stage.index('gh release upload "$tag" kit.json') < stage.index("isDraft,isPrerelease")
    assert "Draft only:" in stage
    trial = step("Keep the checked dry-run kit")
    assert "if: inputs.dry_run" in trial and "retention-days: 3" in trial
    assert "actions/upload-artifact" in trial and "compression-level: 0" in trial and "/release/" in trial
    for script in re.findall(r"^        run: \|\n((?:          .*\n)+)", WORKFLOW, re.MULTILINE):
        if "shell: powershell" not in WORKFLOW[:WORKFLOW.index(script)].rsplit("      - name:", 1)[-1]:
            subprocess.run(["bash", "-n"], input=textwrap.dedent(script), text=True, check=True)


@pytest.mark.parametrize("part, override, allowed", [
    ("plan", {}, True),
    ("plan", {"DRY_RUN": "false"}, True),
    ("plan", {"DRY_RUN": "false", "EXPECTED_COMMIT": "b" * 40}, False),
    ("plan", {"DRY_RUN": "false", "GITHUB_REF": "refs/heads/topic"}, False),
    ("plan", {"DRY_RUN": "false", "MOCK_MAIN": "b" * 40}, False),
    ("plan", {"MOCK_SMALL": "true"}, False),
    ("plan", {"MOCK_VERSION": "v0.100.0"}, True),
    ("plan", {"DRY_RUN": "false", "MOCK_VERSION": "v0.100.0"}, False),
    ("plan", {"MOCK_PLAN_FAILURE": "true"}, False),
    ("stage", {}, True),
    ("stage", {"MOCK_MAIN": "b" * 40}, False),
    ("stage", {"MOCK_TAG": "b" * 40}, False),
    ("stage", {"MOCK_RELEASE": "1"}, False),
])
def test_reviewed_alpha_draft_guard_without_github(tmp_path, part, override, allowed):
    """Exercise the actual workflow shell, replacing every Git, planner and GitHub operation locally."""
    sha = "a" * 40
    shell = tmp_path / "functions"
    shell.write_text(r'''
git() { printf '%s\n' "$GITHUB_SHA"; }
python() {
  if [[ "$MOCK_PLAN_FAILURE" == true ]]; then return 1; fi
  if [[ "$*" == *--output* ]]; then
    printf 'version=%s\nsmall_update=%s\n' "$MOCK_VERSION" "$MOCK_SMALL" >> "$GITHUB_OUTPUT"
  fi
}
gh() {
  printf '%s\n' "$*" >> "$MOCK_CALLS"
  case "$*" in
    *commits/main*) printf '%s\n' "$MOCK_MAIN";;
    *releases\?per_page*) printf '%s\n' "$MOCK_RELEASE";;
    *matching-refs/tags*) printf '%s\n' "$MOCK_TAG";;
    *--method\ POST*) :;;
    *git/ref/tags*) printf '%s\n' "$GITHUB_SHA";;
    *isDraft,isPrerelease*) printf 'true\n';;
    *--json\ url*) printf 'draft-url\n';;
    "release create "*| "release upload "*) :;;
    *) return 99;;
  esac
}
''', encoding="utf-8")
    out = tmp_path / "release"
    out.mkdir()
    (out / "KafkaTTS_v0.14.0.zip.001").touch()
    calls = tmp_path / "calls"
    calls.touch()
    env = {
        "BASH_ENV": str(shell), "MOCK_CALLS": str(calls), "GITHUB_SHA": sha,
        "GITHUB_REF": "refs/heads/main", "EXPECTED_COMMIT": sha, "VERSION_INPUT": "0.14.0",
        "VERSION": "v0.14.0", "CHANNEL": "alpha", "DRY_RUN": "true", "SMALL_UPDATE": "false",
        "GITHUB_OUTPUT": str(tmp_path / "outputs"), "GITHUB_STEP_SUMMARY": str(tmp_path / "summary"),
        "WORK": str(tmp_path), "TITLE": "Koaxia TTS Alpha 0.14.0", "MOCK_MAIN": sha,
        "MOCK_TAG": "", "MOCK_RELEASE": "", "MOCK_VERSION": "v0.14.0", "MOCK_SMALL": "false",
        "MOCK_PLAN_FAILURE": "false",
    }
    name = "Check release order" if part == "plan" else "Stage a fresh reviewed Alpha draft"
    result = run_step(name, dict(env, **override))
    assert (result.returncode == 0) == allowed, result.stdout + result.stderr
    operations = calls.read_text(encoding="utf-8")
    assert "release edit" not in operations and "--clobber" not in operations
    assert "--draft=false" not in operations and "KafkaTTS_update.zip" not in operations
    if part == "stage" and allowed:
        assert "release create " in operations and "--draft --prerelease" in operations
        assert "release upload " in operations and "kit.json" in operations
    else:
        assert "release create " not in operations and "release upload " not in operations
        assert "--method POST" not in operations


def test_native_lifecycle_consumes_only_the_matching_dry_run():
    job = WORKFLOW.split("  native-lifecycle:", 1)[1]
    assert "needs: [plan, kit]" in job
    assert "if: inputs.dry_run && needs.plan.outputs.beta == 'true'" in job
    assert "contents: read" in job and "write" not in job and "secrets:" not in job
    assert "uses: ./.github/workflows/native-lifecycle.yml" in job
    assert "version: ${{ needs.plan.outputs.version }}" in job
    trial = (REPO / ".github/workflows/native-lifecycle.yml").read_text(encoding="utf-8")
    assert "workflow_call:" in trial and "workflow_dispatch:" not in trial
    assert "KafkaTTS_${{ inputs.version }}-dry-run" in trial
    assert "install/tests/native_lifecycle.ps1" in trial.replace(chr(92), "/")

    check = step("Keep the native small archive")
    assert "inputs.dry_run && needs.plan.outputs.beta == 'true'" in check and "/release/" not in check
    assert "KafkaTTS_${{ needs.plan.outputs.version }}-check-small" in check
    assert "KafkaTTS_${{ inputs.version }}-check-small" in trial
    assert "sha256sum small.zip > small.zip.sha256" in step("Check both layouts")
    for filename in ("small.zip", "small.zip.sha256", "inputs/koaxia-phonemes-source.zip"):
        assert "${{ env.WORK }}/" + filename in check


def test_joiner_counts_native_files_instead_of_the_alpha_runtime():
    gb = 1 << 30
    args = ("trial.zip", [("trial.zip.001", gb + 1)], "0" * 64, gb + 1)
    assert 'set "TOTAL_GB=17"' in kit.joiner_cmd(*args)
    assert 'set "TOTAL_GB=7"' in kit.joiner_cmd(*args, native_unpacked=2 * gb)
    assert 'set "TOTAL_GB=9"' in kit.joiner_cmd(*args, native_unpacked=2 * gb + 1)
