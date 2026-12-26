# Beta 0.1.0 candidate checks

Use this with [the task list](BETA_TASKS.md) and [the owner's release checklist](ALPHA_TODO.md#10-checks-for-a-release).
The candidate includes the Alpha changes. Review the Beta additions separately with
`git diff candidate/alpha-0.14.0...candidate/beta-0.1.0`. A checked box still requires the
evidence specified in the task list on the intended commit.

## What a player would get

The full kit installs the public GPT-SoVITS v2 Pro voice. The Rust supervisor and voice
worker run on the player's PC. A healthy primary keeps the line. A separate backup process
can rescue a failure before audio starts. Once speech has started, a failure must never
repeat the words in the backup voice. Check the selected engine and actual backend in the
app after each change.

The candidate excludes the Python interpreter, wheels and player-side Python scripts. Qwen,
LuxTTS and added Python engines still need Alpha. Keep a snapshot of the Alpha test machine
and a copy of any personal voices, settings and lexicon before testing. Restore that snapshot
to return to Alpha. A failed update's automatic recovery is a separate check.

## Build and installation evidence

1. Record the full commit ID, installer and app workflow links, toolchain and verified
   artifact hashes. The ordinary app job exercises the executable, a separate helper
   and Windows integration tests. Its app download alone cannot install a working voice.
2. After the owner's approval for a **dry run**, the full kit workflow uses version
   `0.100.0`, channel `alpha`, dry run on and small update off. `0.1.0` already belongs
   to an old Alpha tag. Keep the full numbered download together with its checksums,
   joiner, notes and `koaxia-phonemes-source.zip`. The separately archived small update
   is a test fixture for the next Beta. No existing Alpha should install it.
3. Require `native-lifecycle` on that same build. The hosted runner takes Python off
   the player's path and watches process starts. It must reject Python execution.
   Confirm both clean entry points, actual SAPI speech, full repair, a real small
   update, refusal with changed voice data, rollback, both Alpha upgrade fixtures,
   uninstall and preservation of personal files. Check the final trace even after a failure.
4. Review the network route separately. The loopback upgrade exercises a 0.13.6 layout.
   The historical Rust updaters in 0.13.6 and 0.13.7 accept the old repository address
   only. The tagged updater tests cover this distinction. Use the full download on those
   versions. Their update card may call it Alpha 0.100.0. Test a current Alpha too.
5. Test the actual trial on a disposable Windows PC with Python absent. Confirm the
   offline installer can start without a network, then try a registered SAPI voice
   outside the app. Repeat after reboot. Check WoW with the game in front, the pause
   and speed controls, a skip, a long line, a custom voice, idle unloading, primary loss
   and restoration. Check the published upgrade path independently before signing.

## Rebuild the public voice alone

From a Linux x86-64 checkout with Python 3.12, run
`bash tools/prepare_native_kit.sh --check-voice "$HOME/koaxia-voice-check"` with a new
destination outside the checkout. The dedicated pull request check runs the same export.
It downloads the ten pinned public inputs needed by v2 Pro and leaves out the Plus model.
There is no voice, executable or installer upload from this check.

The builder compares the speaking graphs to PyTorch, then checks all 20 files against
`tools/kit-inputs/sovits-v2pro.sha256`. Review any mismatch before considering a new pin.
The two reference files also have their own pins. A single thread alone gave different
speaker vectors on different CPU instruction sets. The builder selects baseline x86
kernels before importing PyTorch and disables oneDNN for this export. The starter pack
and the player's inference settings are independent of that choice.

In a CPU comparison with the preceding kit export, 19 files matched byte for byte.
Only `voice.json` changed. Its 133 prompt tokens were identical. The largest change in the
1,024 speaker values was below 0.00019. On the six test lines, seeds 1234, 4321 and 5678
at FP32 and INT8, all 36 pairs matched in duration and all 4,953 generated tokens agreed.
The largest absolute difference was 14 PCM16 units. The comparison checks the effect of
the build recipe on these samples. Listening and the Windows checks remain separate.

## Collect comparable measurements

Use the same PC, power setting, driver and lines for Alpha and Beta. Record the model,
precision, software and GPU versions. Separate first launch, a new line on a warm worker
and an exact cache repeat. Keep speech files and logs private.

| Measurement | Where to read it | Limit |
|---|---|---|
| First PCM at the bridge | `install/tests/native_speech.ps1` on the disposable runner | From pipe request setup or TCP connect until the first complete samples, before the SAPI write. Rounded to the unit printed by the bridge. TCP omits an earlier failed pipe attempt. |
| Entire SAPI call | Stopwatch around synchronous `Speak` to memory | Excludes speaker playback. Require at least 200 ms of PCM and a signal, one new primary line and no new backup line. |
| Installed size and idle use | After speech, `& .\install\tests\native_measures.ps1` from this checkout | Logical bytes at known paths. Ten seconds of process CPU as a share of one core. Working sets can double count shared pages. Repeat on a clean Alpha and a clean Beta. |
| Worker connection | Windows link test in the app workflow | Protocol overhead only. Keep the shared-memory comparison in tests. |
| Backup after a reset | Windows 100-line load overlap test | A warm backup and a forced failure before sound. Check at least 95 on time within 1.2 s and all 100 overlaps. The separate stalled-primary trial waits out 4.8 s and reports when a frame exceeds 64 PCM counts relative to 6 s from send. This excludes connection and SAPI setup. Also try a cold launch. |
| Game playback and VRAM | Target PC with WoW running | Use a local recording or measured playback trace, peak dedicated memory and a listening verdict. Report gaps, missing words, identity, cadence and focus changes. |

The separate scheduling diagnostic uses the test build and a temporary copy of the
backup graph with fixed noise seeds. It alternates the default and sleeping CPU workers,
checks the paired PCM and reports first sound and load overlap. The release test still
uses the original graph and the real supervisor. Its 100-line gate is unchanged.

The lifecycle test uses a different sentence after each installation or recovery.
Before and after each line it waits for the worker to report the same primary count
as the supervisor. Fresh synthesis must leave the cache hit count unchanged. The
first sentence repeats once after the idle sample and must add one hit. These
checks establish which path served a line. The Alpha upgrade fixtures cannot
provide an Alpha speed baseline. Use matching lines on two complete installations
for the comparison.

Record unavailable values as missing. Save counts and distributions with the machine
description. The public health endpoint deliberately withholds the text over TCP in pipe
mode. The test reads its own short-lived bridge log and prints only measurements.

## Dependencies kept separate

- The SAPI DLL is Rust and implements the Windows COM interface. The GNU Windows
  build includes MinGW support and GCC exception handling. The checked inventories
  include the runtime exception, MinGW terms and public-domain disclaimer.
- The production app, phoneme client and backup voice are Rust. The separate GPL
  helper links the pinned upstream eSpeak NG C library. Both the Windows helper download
  and the trial carry the source with its vendored dependencies, build instructions
  and notices. Rebuild the extracted source offline before approving the exact artifact.
- Windows SAPI, WebView2, ONNX Runtime, DirectML, the Visual C++ runtime and their
  native dependencies remain. The existing one-line PowerShell bootstrap and download
  window retain their Windows console and shell interop. Build and model export tools
  still use Python on the builder.
- Record D5 separately from third-party terms. Confirm redistribution of the Windows
  runtime, models, reference and encoded voice, English data and artwork before
  offering a kit. Keep personal voices, test takes and permissions outside the public tree.

Gate A needs target-device sound and speed, B needs the owner's voice in the game,
C needs Windows lifecycle evidence, and D needs the remaining release checks and
approval. An owner-signed integration and an approved release are separate actions.
