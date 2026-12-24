---
name: kafka-cluster-finish
description: The checklist a Koaxia TTS session runs before its PR leaves draft and is merged into the phase branch, and how to report. Use when you think your work is done, before asking for or doing a merge.
---

# Finishing a cluster

Go through every item. If one fails, fix it and start the list again.

## Scope

- [ ] Everything in your brief (or your cluster's section of `docs/PHASE2_PLAN.md`) is done, or listed as left with a
      reason.
- [ ] Nothing contradicts `docs/PHASE2_DECISIONS.md`.
- [ ] Each ported behaviour names its source in `install/helper-ui.ps1` or `install/common.ps1`.
- [ ] You stayed in your area's files; changes to shared files are small and listed in the PR body.

## Checks

- [ ] Core tests, clippy `-D warnings` for Linux and the Windows GNU target,
      the cross build (skill `kafka-rust-app`).
- [ ] `python -m pytest server/tests install/tests tools/tests -q` (torch-only tests may skip).
- [ ] `node tools/shot_app.js` passes; you looked at every shot (skill `kafka-ui-review`).
- [ ] CI on the PR is green on the current head, including the `windows` job (skill `kafka-windows-ci`).
- [ ] The phase branch is merged into yours and the checks above ran after that merge.

## Reviews (the owner does not review; you do)

- [ ] `kafka-rust-review` on your Rust diff, and the platform's code-review skill on the whole diff.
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
- [ ] `python tools/hygiene.py origin/<phase branch> HEAD` prints `hygiene: ok` (CI's `hygiene` job runs it too).
      Merge messages name the cluster, not the branch (a default message names the branch).
- [ ] `.ps1` changes are pure ASCII with LF endings; the KIT and HERO blocks are identical in the three screens.

## Report and merge

1. PR body: what it does, what is tested where, shared files touched, what is left, and the shots artifact
   link for UI work.
2. Send the Rust orchestrator a short report (PR number, what it changes) when you open or update the PR.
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
4. Send the phase 2 session one short message: PR number, merge SHA, done and tested, left.
5. Never push to `main` and never start `kit.yml`: a release needs the owner's OK.
