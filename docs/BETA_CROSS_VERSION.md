# Offline Beta small update preflight

This optional build-side check for [B5.10](BETA_TASKS.md) asks whether a later
small update can reuse an earlier full kit's public voice and backup. It reads
the unpacked files and runs the checkout's Rust verifier. It never starts a
kit executable, installs a voice or changes either kit.

## Inputs

Use two independently built, approved dry runs. Keep both commit IDs, run IDs
and trusted archive hashes. The versions below are examples.

- From `KafkaTTS_v0.100.0-dry-run`, verify the numbered parts and the joined
  full ZIP against `kit.json`. Extract it to a fresh local folder.
- From a later `KafkaTTS_v0.100.1-check-small`, verify `small.zip` against
  `small.zip.sha256` and extract it separately. Keep the corresponding helper
  source with each artifact. The first Beta still offers only a full download.

Use the later checkout, a trusted Rust toolchain and a populated Cargo cache.
Keep the checkout and build output outside both extracted folders. Run as an
ordinary user from the repository root. For example, with the extracted folders
in a sibling scratch directory, use Windows PowerShell 5.1 or PowerShell 7.

```powershell
& .\install\tests\native_cross_version.ps1 -EarlierFull '..\trial\KafkaTTS_v0.100.0' -LaterSmall '..\trial\KafkaTTS_update'
```

The check runs `kit_preflight` with locked dependencies and offline mode. The
installer checks both inventories, the two stamps, the checkout's pins and the
actual files, including the earlier voice and Piper files omitted from the update.
A changed pin can require a full kit. Stop on any error. Never edit a stamp,
manifest or pin to make a pair pass.

Record the final pass line and both app hashes. This trial requires a strictly
higher Beta number and different app bytes. A single dry run produces a matching
pair for [the Windows lifecycle trial](BETA_TRIAL.md), which still checks missing
and edited files, a real same-version update, speech and rollback. An offline
pass leaves the live cross-version upgrade and the B6.1 Windows gate open.

Run `& .\install\tests\native_cross_version_checks.ps1` for the tiny fixtures.
They substitute a command recorder for Cargo and provide no kit evidence.
