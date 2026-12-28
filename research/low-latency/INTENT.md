# Can listeners recognize the intended punctuation?

Use only public research speech already rendered from [the prosody suite](prosody.txt).
Each trial presents identical words from one system. A statement is paired with a
question in three trials and with an exclamation in three. The listener is told the
target intent and chooses which take conveys it more clearly. This does not compare
questions directly with exclamations, measure naturalness or test speaker identity.

## Create a private pack

From the research directory, choose a fresh absolute path in private scratch for
`PACK`. Use the student holdout's zero-based `prosody/<mode>` directories, or
the Rust V2 CPU harness's warm `<mode>-0-0` directories rendered with
`--suite prosody`. Include one frozen student fit per experiment. Use the
same V2 settings and set of seeds for all V2 systems being compared. The program
checks suite and WAV hashes, not the underlying source of a voice. Never use
private voices or put packs, keys, notes or recordings in a checkout or artifact.

```sh
python -B -m pytest -q test_intent.py
python -B intent.py build "$PACK" "$STUDENT/prosody/word_ids" \
  "$STUDENT/prosody/voiced_contour" "$V2/sentence-0-0" "$V2/pipeline-0-0"
```

Use any subset of these inputs. Each directory adds six trials and twelve WAVs.
The builder verifies the suite with `score.checked_paths`. It expects local,
mono 24 kHz PCM16 files and a matching `report.json`. A duplicate student mode
or duplicate V2 system and effective 32-bit seed is refused. The V2 system
label includes mode, precision and the opening size where it applies. The
student model and binary hashes must match across all student arms. Use
the current holdout renderer to record both. Other experimental conditions
must be held constant by the operator.

The shared `blind.match` computes RMS over 20 ms frames above −45 dBFS, with
zero padding at the end. It sets both active levels to −23 dBFS or backs both
down by the same amount for −1 dBFS peak headroom. This removes differences
in overall active level while preserving timing and within-line dynamics.

The marked take is A three times and B three times per input. Each intent
gets a 2-to-1 split, with opposite majority sides, alternating across input
folders. The program shuffles those assignments and then all trials. The
randomization seed, system, renderer seed where applicable, source report
digest and answer map stay in `key.json`. The opaque trial IDs identify a
single pack. Keep the key separate. Discard an interrupted build without a key.

## Collect one listener's answers

Give the listener only `listen/`, containing neutral WAV files, instructions
and a blank `ratings.csv`. Keep playback level fixed. A and B select one take,
`equally` means both convey the target equally well, and `neither` means neither
does. Optional timestamps are seconds from the start of the specified take.
Record additional issues in notes. Save the original CSV columns and trial IDs.
Use a fresh pack for each listener. Keep all answers private and withhold every
key until ratings are locked.

Only after a listener completes the sheet, place it at `$PACK/listen/ratings.csv`
and run this command in the same private environment.

```sh
python -B intent.py tally "$PACK"
```

The command checks the entire sheet and matched audio before printing counts
by system and punctuation. Correct and incorrect refer to the intended label.
Unclear includes both equally and neither, each also reported separately.
Count unclear answers in the denominator. Report individual listener counts
and the number of distinct prompts. Repeating seeds reuses the same words.
Keep conclusions exploratory because each intent has only three distinct
texts, the suite has informed earlier hypotheses, and a listener can use
timing as well as pitch. **Not heard.** No human ratings are supplied.
