---
name: kafka-cluster-finish
description: The checklist a Koaxia TTS session runs before its PR leaves draft and is merged into the phase branch, and how to report. Use when you think your work is done, before asking for or doing a merge.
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

- [ ] Core tests and clippy `-D warnings`, also with `--features test-hooks`; `cargo test` and clippy for
      `-p kafka_lux` and `-p kafka_sovits` when touched; clippy for the Windows GNU target, the cross build (skill
      `kafka-rust-app`). For `bridge/`: `cargo fmt --all -- --check`, `cargo test`, clippy,
      `python tools/bridge_dll.py check`.
- [ ] `python -m pytest server/tests install/tests tools/tests -q` (torch-only tests may skip).
- [ ] `node tools/shot_app.js` passes, and for the installer's window `node tools/shot_installer.js` and
      `node tools/ui_contrast.js --installer`; you looked at every shot (skill `kafka-ui-review`).
- [ ] CI on the PR is green on the current head: every check run, with each `windows` job that ran (`app`, `lux`,
      `sovits`) and `bridge-windows` (skill `kafka-windows-ci`).
- [ ] The phase branch is merged into yours and the checks above ran after that merge.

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
git log --format='%an <%ae>%n%b' origin/<phase branch>..HEAD | grep -v '^TJX <TJX@Ngage.com>$' | grep -v '^$'
git diff origin/<phase branch>...HEAD | grep -n -i -E '^\+.*(co-authored|C:\\Users\\)'
```

- [ ] Every commit is `TJX <TJX@Ngage.com>` with no trailer (the first command prints nothing but merge
      message bodies).
- [ ] No AI tool names (including branch names that start with one), real names or personal paths in the diff.
- [ ] `python tools/hygiene.py origin/<phase branch> HEAD` prints `hygiene: ok` (CI runs it too: the job `commits`
      of `hygiene.yml`).
      Merge messages name the cluster, not the branch (a default message names the branch).
- [ ] `.ps1` changes are pure ASCII with LF endings; the KIT and HERO blocks are identical in the three screens.

## Report and merge

1. PR body: what it does, what is tested where, which reviews ran and what they changed (and which ran as an agent
   because the skill was not loaded), shared files touched, what is left, and the shots artifact link for UI work.
2. Send the Manager a short report (PR number, what it changes) when you open or update the PR.
3. When everything above holds, merge into the phase branch **locally, as TJX**. Never use GitHub's merge
   button or the merge API: GitHub authors those merge commits with the account owner's personal email.

   ```
   git fetch origin
   git checkout -B phase origin/<phase branch>
   git -c user.name=TJX -c user.email=TJX@Ngage.com merge --no-ff -m "Merge <cluster>: <what it adds>" origin/<your branch>
   git log -1 --format='%an <%ae> | %cn <%ce>'   # must print TJX <TJX@Ngage.com> twice
   # run the checks again on the result, then:
   git push origin phase:<phase branch>
   ```

   GitHub marks the PR merged when the push lands. If the push is refused because the phase branch moved,
   fetch and do it again. If it conflicts, or you cannot push, ask the merge orchestrator.
4. Send the Manager one short message: PR number, merge SHA, done and tested, left.
5. Never push to `main` and never start `kit.yml`: a release needs the owner's OK.
