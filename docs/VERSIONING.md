# Version numbers (Alpha and Beta)

## The policy

- **Alpha.** A `0.x.y` release is an Alpha, and the UI shows it as **Alpha 0.x.y** (for example "Alpha 0.12.2").
- **Beta.** Beta 0.X.Y is tagged `kit-v0.(X times 100).Y`, and the UI shows it as **Beta 0.X.Y**: `kit-v0.100.0` is
  Beta 0.1.0, `kit-v0.100.1` is Beta 0.1.1, `kit-v0.200.0` is Beta 0.2.0. The updater compares numbers, and `kit-v1`
  already is 0.1.0, so a kit tagged 0.1.0 would never be offered to anyone; this way a Beta sorts above every Alpha.
  An Alpha never gets a MINOR of 100 or more. Where a version is typed
  (`KAFKA_KIT_VERSION`, the release workflow) it is the tag's number: 0.100.0, not 0.1.0. Apps up to 0.13.7 call it "Alpha 0.100.0" in their update card.
- The first release that is neither will be `1.0.0`, and it shows as plain `1.0.0`.
- **Version: `0.MINOR.PATCH`.**
  - Bump **MINOR** for features. That means anything a player can see or use that was not there before:
    a new tab, a new model backend, a new installer step, a changed default. PATCH goes back to 0.
  - Bump **PATCH** for fixes only: no new features, no new settings.
- **Release tag: `kit-v0.MINOR.PATCH`** (for example `kit-v0.13.4`). The kit folder is `KafkaTTS_v0.13.4`, and the
  GitHub release is titled "Koaxia TTS Alpha 0.13.4" (up to 0.13.3: "True Kafka TTS Alpha 0.13.3").
- **Legacy tags:** `kit-v1` .. `kit-v11` read as `0.1.0` .. `0.11.0`, so they always sort below `0.12.x`.
  Never publish a new single-number tag.
- **No version number in the source.** The release workflow's `version` input sets it, and from there it
  goes into the tag, the kit folder name and `kit-version.txt`.

## How a version is read

There are four readers, and they must agree. If you change the rule, change all four:

- `parse_kit_version` / `format_kit_version` in `app/core/src/version.rs` (the app and its update check).
- `Get-KitVersion` / `Format-KitVersion` in `install/common.ps1` (the installer).
- The copy of those functions in `get-kafka.ps1`. That file is fetched on its own, so it cannot dot-source
  `common.ps1`.
- `parse_kit_version` / `format_kit_version` in `install/kafka_tray.py` (the Python tray of kits before 0.12.3).

`app/core/tests/version_vectors.json` holds the test table they share (`install/tests/test_version_rule.py`).

The rule:

- Find a `v` that is not preceded by a letter or digit. Read one to three dot-separated numbers after it.
- One number `N` means `0.N.0` (legacy). Two or three numbers are read as written, and a missing PATCH
  is 0.
- No match means `0.0.0`, which is shown as nothing.
- Accepted examples: `kit-v0.12.2`, `v0.12.0 (abc1234)` (a `kit-version.txt` line), `kit-v11`.
- Display: major 0 with a MINOR of 100 or more that divides by 100 shows as `Beta 0.(MINOR / 100).PATCH`, every other
  major 0 as `Alpha 0.x.y`. Major 1 or higher shows the bare number. Parsing and order know nothing of names.
- Badges with the number alone (the logo, both installers) take the name off what is shown, never the number from the tag.
  The app's page has only the tag of an update that is ready: `versionOf` in `app/ui/js/update.js` follows the same rule.

## Which version is installed

1. **First: `kit-version.txt` in the install folder** (`C:\Program Files\Koaxia TTS` by default,
   `C:\Program Files\KafkaTTS` before 0.13.4; its path is `InstallDir` under `HKLM\SOFTWARE\KafkaTTS`).
   - The installer copies it from the kit once WoW can use the voice, so it is always a version that is whole. An install that
     stopped before that is no newer version, and the next update goes on with it.
   - A full kit writes a line like `v0.12.2 (abc1234)`. The fast-update zip writes
     `kit-v0.12.2 (abc1234)`.
2. **Only if that file is missing: `%LOCALAPPDATA%\KafkaKit\installed.txt`.**
   - This is `get-kafka.ps1`'s note about what it last downloaded and unpacked, a download-cache note.
   - It is written only after the installer window closes, so it can lag behind or go stale. The app
     once showed V9 with v11 installed because it read this file first.
   - Never prefer it over `kit-version.txt`.
   - `get-kafka.ps1` deletes it before the installer starts and writes it again once that has finished, so an install that
     stopped does not count. It asks it only where an install has finished once (`TokenKey` under
     `HKLM\SOFTWARE\KafkaTTS`): the note may be of one that has been uninstalled since.

`installed_kit_tag` (`version.rs`), `Get-InstalledKitTag` (`common.ps1`), `installed_kit_version()`
(`kafka_tray.py`) and the "Already there?" step of `get-kafka.ps1` all use this order.

## Update channel

- The setting is `UpdateChannel` under `HKCU\SOFTWARE\KafkaTTS`: `alpha` (default) or `stable`. The channel button in
  the app's update card switches it.
- For the one-liner, `$env:KAFKA_UPDATE_CHANNEL` overrides it for one run.
- `alpha` takes pre-releases. `stable` skips them.
- On `stable` the one-liner also skips every 0.x kit, because `kit-v1` .. `kit-v8` were published without the pre-release
  mark. Until 1.0.0 it says that there is no stable version yet and how to use Alpha. On neither channel does it offer a
  kit older than the installed one.
- An update is the newest release that:
  - is not a draft,
  - has a `kit-*` tag,
  - already has `kit.json` attached (the last file a build uploads),
  - and is newer than the installed version (`select_kit_update` in `version.rs`, `Select-KitUpdate` in `common.ps1`).
- While the major version is 0, publish **only on the alpha channel**. A 0.x release published as
  `stable` would reach stable users as a "Latest" release but still show as an Alpha or a Beta everywhere.
  `stable` waits for 1.0.0.

## Release flow

Open **Build the full kit** in Actions. For a trial, leave **Dry run** selected (the default) and enter the tag number.
Both Alpha and Beta use the `alpha` channel. The workflow checks every page of published kit releases,
including pre-releases and legacy single-number tags, before it builds the app. A candidate must be newer
than all of them. A missing release list stops the build.

| Enter | What the owner sees | Files |
| --- | --- | --- |
| `0.14.0` | Koaxia TTS Alpha 0.14.0 | Full kit only while Python lock migration and both installers remain unqualified. |
| `0.100.0` | Koaxia TTS Beta 0.1.0 | Full kit only, even if `small_update` is selected. Older updaters need the new voice and runtime. |
| `0.1.0` | Refused before the build | This already means `kit-v1`. Enter `0.100.0` for Beta 0.1.0. |

`version` takes three numbers, optionally prefixed by `v` or `kit-v`. A trial creates no tag or GitHub release.
Download `KafkaTTS_v0.X.Y-dry-run` from the run summary within three days. Extract the artifact into an
empty folder before running `Join-Kafka-kit.cmd`. The notes and checksums are in that folder too.
`model_revision` (default `main`) selects the Qwen3-TTS download for the Alpha only. A Beta trial requires
the Windows phoneme helper and the native kit checks. It stops if either is missing.

The Beta job gives the Windows test a second artifact, `KafkaTTS_v0.X.Y-check-small`. It contains
the small update, its checksum and the corresponding helper source. Only the full trial goes to
the two Alpha updaters. The small archive exercises an update over an existing native installation.
It must never be offered to an Alpha installation. The Windows test runs unattended as administrator.
A person still needs to check the setup window, elevation prompt and audible playback.

To check a candidate offline, put one published tag per line in `published.txt` and run
`python tools/kit_release.py --published-tags published.txt --version 0.100.0 --dry-run true`.
This checks the number, label and choice of files without downloading or building anything.

### Publishing an approved kit

Stage only from `main` with the owner's approval to stage the exact reviewed commit. Beta publication remains
disabled until gates B through D and the owner's decision. For an Alpha draft, explicitly set
`dry_run=false` and enter `expected_commit`, the full 40-character SHA of the reviewed current main.
The workflow checks that SHA before and after the build, rechecks release order, refuses any tag at another
commit or existing draft or release, then stages a new prerelease draft. It does not publish the draft.

Alpha requires the full kit during Python lock migration. Both installer engines must rebuild or reconcile
the existing venv against the complete reviewed lock and verify forbidden vulnerable packages are absent.
No fast-update zip is staged until that migration is qualified. The Beta private native-small test artifact
remains separate and must not be offered to Alpha installations.

Before publishing, confirm current advisory closure, all automated checks in `ALPHA_TODO.md` section 10
green on the exact signed commit, and full-kit and migration qualification. Confirm the draft's title,
pre-release mark, all `KafkaTTS_v0.X.Y.zip.NNN` parts, `Join-Kafka-kit.cmd`, `SHA256SUMS.txt` and `kit.json`.
The owner must separately approve publication of the reviewed draft. The owner checks the offer on the
previous Alpha and tries the published kit. A draft is not a release-ready installer.
