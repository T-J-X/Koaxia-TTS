---
name: kafka-cluster-finish
description: The checklist a Koaxia TTS session runs before its PR leaves draft and is handed to the owner, who merges it into main, and how to report. Use when you think your work is done, before asking for a merge.
---

# Finishing a cluster

Go through every item. If one fails, fix it and start the list again.

## Scope

- [ ] Everything in your brief (or your task in `docs/BETA_TASKS.md`: its "Done when") is done, or listed as left
      with a reason.
- [ ] Nothing contradicts `docs/PHASE2_DECISIONS.md`.
- [ ] Each ported behaviour names its source: the `.ps1` or the Python file it mirrors (skill `kafka-rust-review`,
      "Correctness").
- [ ] You stayed in your area's files; changes to shared files are small and listed in the PR body.

## Checks

- [ ] For `research/low-latency`, use its own locked workspace, synthetic
      checks and explicit real-model tests for a supported layout. Run
      `prepare.py` only for format 2. Record any skipped fixtures. App checks
      alone do not run this workspace.
- [ ] For a native Beta trial, use `docs/BETA_TRIAL.md`. Preview the plan
      offline with `python tools/kit_release.py --version 0.100.0 --channel alpha --small-update false --dry-run true --published-tags "$TAGS"`
      on a local file of published tags, one per line. Check the full-only
      result and refusal of the display version `0.1.0`. Leave workflow
      dispatch, opt-in Windows lifecycle tests and release approval separate.

- [ ] Core tests and clippy `-D warnings`, also with `--features test-hooks`; `cargo test` and clippy for
      `-p kafka_lux` and `-p kafka_sovits` when touched; clippy for the Windows GNU target, the cross build (skill
      `kafka-rust-app`). For `bridge/`: `cargo fmt --all -- --check`, `cargo test`, clippy,
      `python tools/bridge_dll.py check`.
- [ ] `python -m pytest server/tests install/tests tools/tests -q` (torch-only tests may skip).
- [ ] `node tools/shot_app.js` passes, and for the installer's window `node tools/shot_installer.js` and
      `node tools/ui_contrast.js --installer`; you looked at every shot (skill `kafka-ui-review`).
- [ ] CI on the PR is green on the current head: every check run, with each `windows` job that ran (`app`, `lux`,
      `sovits`) and `bridge-windows` (skill `kafka-windows-ci`).
- [ ] `main` is merged into your branch and the checks above ran after that merge.
- [ ] A change to how a voice sounds: the takes to compare are named, and the report says "not heard" until the owner
      has listened (skill `kafka-voice-listen`). A change meant to be faster: the numbers from before and after
      (skill `kafka-hot-path`).

## Reviews (the owner does not review; you do)

- [ ] `kafka-rust-review` on your Rust diff, then the platform's code-review and simplify skills on the whole diff,
      and its security-review skill for changes to `server_api`, commands, capabilities, CSP, process start or the
      installer. A skill that is not loaded runs as an agent with the same focus. Run the checks again after what
      they change.
- [ ] For UI: `kafka-ui-review`, plus the design-critique and accessibility-review skills when available.
- [ ] A review by a fresh agent that gets the diff and the plan section, not your conclusions.
- [ ] Every finding fixed, or answered in the PR body with the reason it stands.

## Hygiene

```
git log --format='%an <%ae>%n%b' origin/main..HEAD | grep -v -E '^TJX <(TJX@Ngage\.com|[0-9]+\+T-J-X@users\.noreply\.github\.com)>$' | grep -v '^$'
git diff origin/main...HEAD | grep -n -i -E '^\+.*(co-authored|C:\\Users\\)'
```

- [ ] Every commit is `TJX <TJX@Ngage.com>`, or the owner's own signed one with the GitHub noreply address (its
      committer is GitHub when they made it there), with no trailer (the first command prints nothing but merge
      message bodies).
- [ ] No AI tool names (including branch names that start with one), real names or personal paths in the diff.
- [ ] `python tools/hygiene.py origin/main HEAD` prints `hygiene: ok` (CI runs it too: the job `commits`
      of `hygiene.yml`).
      Merge messages name the work, not the branch (a default message names the branch).
- [ ] `.ps1` changes are pure ASCII with LF endings; the KIT and HERO blocks are identical in the three screens.

## When the owner signs the work branch locally

Keep a reviewed source patch outside the checkout instead of pushing an
unsigned checkpoint. Record the proposed branch, exact parent and parent
tree, `git write-tree` result, `git diff --cached --check`, test results and
remaining gates. From the root, run
`git diff --cached --full-index --binary --output="$PATCH" HEAD` with a fresh
patch path. Record its SHA-256. Check the contents for private material.
In a clean disposable checkout at that parent, verify the patch SHA-256,
then run `git apply --index --check "$PATCH"` and `git apply --index "$PATCH"`.
Compare `git write-tree` with the recorded tree. They must match.
Reconcile any new base and repeat the affected checks before
handing off. After signing, verify the signature, parent, tree and remote
head independently. Author hygiene alone cannot verify a signature.

## Report, and the owner's merge

1. PR body: what it does, what is tested where, which reviews ran and what they changed (and which ran as an agent
   because the skill was not loaded), shared files touched, what is left, what was not measured or not heard, and
   the shots artifact link for UI work.
2. When everything above holds, take the PR out of draft and tell the owner it is ready. The owner merges it (owner,
   2026-12-25): with GitHub's button, or by a squash on their PC, signed with their key. For the second, give them the
   merge paste of `docs/TASKS.md` filled in: the branch and the title. A session never merges a PR in any way: not
   with GitHub's button, not through the merge API, not by a push to `main`.
3. The button closes the PR. After a squash made on the PC, close it with a line that names the commit: GitHub does not
   mark a PR as merged after a squash made by hand. Then one short report: PR number, the commit on `main`, done and
   tested, left.
4. Never start `kit.yml`: a release needs the owner's OK.
