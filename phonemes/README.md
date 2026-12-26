# koaxia-phonemes

This program turns a line of text into the IPA phonemes that Koaxia's backup voice understands. It is free
software under the GNU General Public License, version 3 or later (`COPYING`). Only this executable links
espeak-ng. It has its own Cargo project, outside `app/`.

This is the standalone helper for B3.1. Its parent process, half-second timeout, restart and
kill-on-close job belong to B3.3. The Windows review download keeps the executable and its checked English data under
`phonemes/`. Beside that directory are `COPYING`, third-party notices, `Source.sha256` and
`koaxia-phonemes-source.zip`. Extract the ZIP separately and follow `BUILD.txt` to rebuild offline.
It includes the checked-out helper and tests, pinned espeak-ng source and all crates in the lock file.

The kit build compares every member against its checkout, the pinned archive and a fresh Cargo
vendor directory. It retains the same source ZIP alongside the trial. Even if the kit job stops,
the Windows intermediate artifact already carries the source with the program.

## Build and test

Use x86-64 Windows with MSVC, or Linux with a C compiler and Make. Use current stable Rust and CMake 3.21
or newer. From `phonemes/`, with the default Cargo target folder, run these commands one at a time.

```
cmake -S native -B target/native -DCMAKE_BUILD_TYPE=Release
cmake --build target/native --config Release
cargo fmt --all -- --check
cargo clippy --release --all-targets --locked -- -D warnings
cargo build --release --locked
cargo test --release --locked
```

If `CARGO_TARGET_DIR` is set, use its `native` subfolder in both CMake commands. To use a separate native
build folder, set `KOAXIA_PHONEMES_NATIVE` to its absolute path at build time. Neither setting is read by
the helper. The tests copy the executable and its data to a temporary folder and run it over pipes. Neither
the Rust tests nor the helper require Python. CI checks the Piper 1.9.0 wheel independently on each
platform. The MSVC build must match the Windows wheel. The Linux build and a second Windows
build with the original compiler options must match every signed pair, including row 767.

To run by hand, put the whole `target/native/share/espeak-ng-data` directory beside
`target/release/koaxia-phonemes.exe` (on Linux, `koaxia-phonemes`). One way to do that is
`cmake -E copy_directory target/native/share/espeak-ng-data target/release/espeak-ng-data`.
The native build's generator, build tree and static libraries stay on the build machine.

## Input and output

Write one UTF-8 JSON object per line. The helper flushes one answer per request, in order. Here is a request
followed by its answer.

    {"id":1,"text":"hi"}
    {"id":1,"phonemes":"hˈaɪ","sentences":["hˈaɪ"]}

The joined phonemes match `server/kafkatts/phonemize_stdio.py`. The additional `sentences` field preserves
the boundaries Piper uses. Each answer is either those two fields and the id, or `{"id":1,"error":"..."}`.
Only answers go to stdout. Blank lines are ignored. Closing stdin ends the helper after any last line, even
without a final newline.

The input is stricter than the Python script. A request needs an unsigned 64-bit integer id and string text.
An embedded null, malformed input, a request over 64 KiB before the newline or a phoneme result over 1 MiB
gets an error. If the request or id could not be read, the answer's id is null. A bad line does not consume
the next one. Missing or changed English data makes each request fail instead of selecting a system voice.

## What is pinned

`native/CMakeLists.txt` uses espeak-ng `724808c5a83f9ef95fdd0db886ba7ba537ff224a`, the revision in
`CMakeLists.txt` of the piper-tts 1.9.0 source distribution. It checks the source archive's SHA-256 before
extracting it, makes the same two compatibility fixes and builds espeak-ng and ucd statically with audio
and asynchronous processing disabled. For an offline native build, pass `-DESPEAK_ARCHIVE=<file>` to the
first command with that same source archive. Keep that archive, this folder and the locked Rust dependency
sources for the corresponding source distribution.

Only the US English voice is present. The English translator itself switches dictionaries when it encounters
some scripts, even within an English sentence. Removing them changes the test answers and can crash espeak-ng
on Telugu. The build keeps the dictionaries referenced by the alphabet table in `src/libespeak-ng/tr_languages.c`,
the shared phoneme tables and the one voice file. Together they take 2,073,464 bytes. The build and the helper
check them against `native/data.sha256` before use. The helper only opens the data beside its own executable.

## The test pairs

`tests/data/pairs.jsonl` holds the lines the helper is tested with and the answer each must get: what piper-tts
1.9.0 answers today, through `server/kafkatts/phonemize_stdio.py`. One JSON object a line:

    {"kind": "chat", "text": "gg wp", "phonemes": "...", "sentences": ["..."]}

- `text` is made up for this file: game chat, names, numbers, other scripts, punctuation, markup, edge cases and
  long lines. Nothing in it was written by a real person in a chat, and it names nobody.
- `phonemes` is the answer of `phonemize_stdio.py`, started as the kit starts it.
- `sentences` is the same answer cut where espeak-ng ends a sentence; joined with nothing between, they are
  `phonemes`.
- A text that piper-tts refuses (one with a null character in it) has `error` with its reason instead.
- Characters that do not show (controls, zero-width and private-use characters, every space but the plain one) are
  written as `\u` escapes, so that a diff shows them.

They were made on Linux with Python 3.13 and the `piper-tts` 1.9.0 wheel from PyPI.

    pip install -r phonemes/tools/requirements.txt
    python phonemes/tools/make_pairs.py --write

`python phonemes/tools/make_pairs.py` without `--write` checks every answer against the installed
piper-tts 1.9.0 wheel. To add a line, append `{"kind": "...", "text": "..."}` and run with `--write` on Linux.

## Matching the Windows and Linux releases of Piper

The Windows x64 Piper 1.9.0 wheel spells the letter `a` in `tank需要治疗` as `ˈeɪ`. The Linux wheel and
the original helper builds give `ɐ`. This was the only difference in 1,295 inputs in the Windows run
of the phoneme helper workflow (job 160398981696).

The Windows wheel check requires the complete answer in `tests/data/piper-windows.jsonl` for row 767
and `tests/data/pairs.jsonl` for every other row. A change in either direction fails the check. The Linux
wheel and portable helper checks use the original file alone. Nothing in the helper reads test
pairs. There is no input-specific exception in the program.

The English dictionary gives `a` a different pronunciation at the end of a clause. In the pinned
espeak-ng, `translate.c` stores the clause in `sbuf` and replays individual letters from `number_buf`.
The end-of-clause rule in `dictionary.c` compares pointers that can refer to those separate arrays.
Their order can depend on the compiler and its optimization settings.

The first Ninja diagnostic explicitly cleared the build type. That matched the signed answers, with
the same difference from the Windows wheel (job 160405745766). Piper leaves this setting to CMake,
which defaults to Debug for MSVC with Ninja. The Windows wheel has the MSVC stack checks enabled.
In the recorded layout for `TranslateClause`, `number_buf` comes after all of `sbuf`.

With the wheel's stack checks (`/RTC1`), the static release runtime (`/MT`), the same data and a
release Rust executable, the [Windows comparison](https://github.com/T-J-X/Koaxia-TTS/actions/runs/51889220664/job/160426461977)
matched every Windows answer three times. The standard helper matched every signed answer. Median
time per 1,295 lines including startup was 0.594 s with checks on all eSpeak objects, 0.452 s without.
The two executables were 1,119,232 and 960,512 bytes. Neither imported a debug runtime.

A [second comparison](https://github.com/T-J-X/Koaxia-TTS/actions/runs/51889950664/job/160428800100)
limited the change to `translate.c`. The Windows build matched every wheel answer in all three runs.
It took 0.554 s in the median against 0.548 s in the portable build on that runner. The change added
15,872 bytes. These runs do not establish a speed difference.

MSVC now applies the stack checks to that one file by default in CMake. Every other file keeps
the normal Release options. With Ninja the compiler may report D9025 when the per-file options
override optimization. After changing compilers, start with a clean build directory. The separate
CI comparison sets `-DKOAXIA_MSVC_CLAUSES=OFF` for a portable executable only. Do not use that
option for the Windows kit. CI checks both executables for debug runtime imports, verifies all 20
data files beside each and compares three complete runs. Any difference from the relevant
reference fails.
