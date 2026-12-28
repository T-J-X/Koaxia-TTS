# Manual Beta distribution (0.1.1)

Alpha remains the normal updater lane. Do not create `kit-v0.100.1` or any new
`kit-v0.<100 or higher>.*` release. Beta 0.1.1 uses release tag `beta-v0.1.1`,
internal full-kit stamp `v0.100.1`, and manual opt-in download/install only. The
existing `beta-v0.1.0` and `kit-v0.14.0` immutable releases remain unchanged.
This policy supersedes the Beta-to-Alpha updater offer described in VERSIONING,
BETA_PLAN, BETA_TASKS and BETA_TRIAL; current updater code remains unchanged.
Do not use the standard bootstrap or app update button for Beta. After manual
Beta installation use a saved machine snapshot to restore Alpha, not an updater
downgrade. Beta automatic updates are not yet supported.

## Staging contract (not an authorization to publish)

* Gates A (target sound and speed), B (qualified Alpha, personal voice in WoW), C
  (native lifecycle on the exact candidate), D (security/third-party licence,
  packaging review, actual user checklist and separate owner approval) and strict
  Intel/AMD parity must all have evidence. The existing AMD voice inventory pins remain fixed; do not repin to conceal a mismatch or claim cross-CPU qualification until independently proven. This manual beta policy does not waive any gate.
* Freeze and sign the exact reviewed main commit. Dispatch existing `kit.yml`
  with version `0.100.1`, channel `alpha`, dry_run=true, small_update=false.
  This is a build parameter, not permission for an Alpha updater release.
* Read the authenticated GitHub run and jobs API. Require workflow path
  `.github/workflows/kit.yml`, event workflow_dispatch, head_branch main, exact
  reviewed SHA, success conclusion, and successful native-lifecycle on that run.
  Confirm every other required check on the exact SHA, plus external gate records.
* Select exactly one nonexpired `KafkaTTS_v0.100.1-dry-run` artifact by run ID.
  Require its authenticated SHA256 digest, verify the raw downloaded artifact ZIP
  before extraction, and reject the separate `-check-small` artifact. Run the
  offline verifier against the exact SHA using the authenticated run and artifact API JSON, not a user-created metadata file. The existing native kit only embeds its numeric version; the full source SHA is bound through trusted run metadata and the artifact digest. A later embedded commit stamp must agree if present. Do not use an older run or repack an
  artifact from a different commit.
* Once verified, create only a fresh owner-approved draft prerelease at
  `beta-v0.1.1`, at the exact signed reviewed SHA. Require neither existing tag
  nor release, no overwrite, and recheck main and signature before staging.
  Upload only the numbered parts, joiner, SHA256SUMS, helper source, and kit.json
  last. Read back all names/sizes/digests; never attach fast-update assets.
  Title: Koaxia TTS Beta 0.1.1. Notes must explicitly describe manual opt-in,
  native-only limitations, snapshot restoration and no automatic update path.
  The owner must separately approve final publishing after reviewing the draft.

The offline verifier validates the archive digest, namespace, repository/run relationship, split parts, critical native file layout, embedded inventories and the GPL source receipt. It does not recreate the original builder inputs, independently authenticate JSON, validate PE executable semantics, or certify pinned voice bytes. Require the successful hosted native_kit.py verify and all external evidence; an internally consistent archive is not release qualification. The existing 0.100.0 dry run is on a review branch and therefore deliberately cannot be staged as 0.1.1; a fresh main dry run is required.

A future staging workflow must expose an owner-only manual dispatch, verify the
run/artifact provenance, and enforce the above gates; if protected approval enforcement
cannot be configured, keep staging manual under owner control. This file does not
create a workflow, a tag, a release or change the updater.
