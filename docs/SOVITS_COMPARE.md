# Comparing two SoVITS pipelines

Use [sovits_compare.py](../tools/sovits_compare.py) on a build machine with Python, NumPy and SciPy. It reads
local WAVs and reports, measures the differences on the CPU and makes a blind listening set. The optional speaker comparison uses local public weights. Neither path downloads a model or calls a
service. Nothing here runs in the player kit.

**Keep the inputs, listening set, transcripts and results in private scratch outside every checkout.** Do not
upload private takes or put their names, locations, text or tokens in logs. Use only the public weights in CI.

## Make a fair pair

1. For graph or engine work, run the export's `--verify` and the Rust parity test with its fixtures first
   ([instructions](skills/kafka-onnx-voice/SKILL.md)). Keep those checks even if every listening pair agrees.
2. Start with the full-precision CPU, whole sentences, the default recipe and the same voice. Change one
   thing. For example, use the same executable with and without `--stream-chunks` to isolate chunking.
   For a new implementation, use the two release builds with identical options. Name the provider and
   threads. Check the actual `device` field and settings in both runs.
3. Use all [six lines](../app/sovits/tests/data/lines.txt) and three fixed seeds. Add held-out lines with
   names, short commands, questions, numbers and long vowels before drawing conclusions about new text.

Example in PowerShell 5.1 from the repository root. Set `$Say` to the release binary, `$Model` to the export,
`$Work` to a fresh private scratch folder and `ORT_DYLIB_PATH` to the runtime library. The second run adds
only the chunk switch.

```powershell
$compare = @()
foreach ($seed in 1234, 4321, 5678) {
    $base = Join-Path $Work "whole-$seed"
    $test = Join-Path $Work "pieces-$seed"
    $common = @('--model', $Model, '--provider', 'cpu', '--threads', '4', '--seed', $seed,
                '--lines', 'app/sovits/tests/data/lines.txt')
    & $Say @common --out $base --json "$base.json"
    if ($LASTEXITCODE) { throw 'Baseline failed' }
    & $Say @common --stream-chunks --out $test --json "$test.json"
    if ($LASTEXITCODE) { throw 'Candidate failed' }
    $compare += @('--pair', $base, $test)
}
python tools/sovits_compare.py @compare --out (Join-Path $Work 'comparison')
```

In a paired starter pack run, each numbered idle folder holds the WAVs and their private
`report.json`. Pass one complete pair of folders directly to `--pair`. Both repeats use seed
1234, so compare the second pair separately. Only `report.txt` is intended for sharing.

For a full-precision decoder regression test add `--check-padding`. Supply the default format 3
run first and the same run with only `--pad-decoder` second. The test requires identical phonemes,
tokens, sample rate and sample count, and a maximum absolute sample difference below 0.005.
It rejects half precision, int8 and any fragment that reached the generation limit. A normal
listening comparison reports the number of cut fragments on each side. A null means the
older report lacks that information.
The comparison of different performances with `--early` has no such equivalence claim.

For existing takes, a single pair works too.

```sh
python tools/sovits_compare.py --pair "$base" "$test" --out "$work/comparison"
```

Each input directory needs `line0.wav`, `line1.wav`, ... and either `report.json` inside it or a sibling
named by appending `.json` to the directory name. These are `sovits-say --out` and `--json` from **one run**.
With `--bench`, the saved WAVs come from the warm-up. The tool checks the line count, duration, prompt order
and seed, and rejects incomplete runs. A report cannot prove that a same-length file belongs with it, or
which weights, clip, hardware or executable made the take. Use fresh directories and record those choices
privately. The output directory must be new.

## Listen before opening the key

Open only `listen/`. Play each numbered A/B pair at the same playback volume. In `ratings.csv` record A,
B, tie or unsure separately for clearer words, natural delivery and likeness to the original recording.
Use a recording you have permission to use, ideally a different line held out from training and conditioning.
Mark missing or repeated words, flat vowels, clicks, changes of tone at joins and cut-off endings for each side.
Skip likeness if no suitable recording is available.

The trial order is shuffled. The candidate appears on each side equally often, within one for an odd set.
Both copies are mono PCM16 at 24 kHz, with source metadata removed. The louder copy is attenuated to match
whole-line RMS, with headroom for both peaks. This can change how differences in pauses or loudness are
perceived. Check the untouched files separately for those. Keep the scores before reading `metrics.json`.
Its `candidate_side`, zero-based `line` and synthesis `seed` identify each trial. To reproduce the order, repeat
the same command with the same input order, a new output directory and `--blind-seed N` from `blind_seed`.

## Read the measurements

| Field | Meaning |
| :-- | :-- |
| `summary` | Counts of exact matches, median and 95th percentile of distances across pairs, and names of run settings that differed. Check for unintended changes. |
| `same_phones`, `same_tokens` | Exact IDs by fragment, including boundaries. A phoneme change points to the front end. Equal token sequences with different audio isolate a difference downstream of token generation. |
| `same_pcm`, `native_max_abs` | Exact rate, length and original PCM16 samples. Largest absolute difference as a fraction of full scale, or null if rates or lengths differ. Rounding can hide small changes in the decoder's floating-point output. |
| `distance_24k` | Both takes use the same polyphase resampling method, then [compare_wavs.py](../tools/compare_wavs.py) measures max absolute sample error, mel-cepstral distortion, log-mel difference and correlation on the **common prefix**. Always check duration too. |
| `rate`, `samples`, `seconds`, `near_full_scale` | Original WAV, including samples at or above 0.999 in magnitude. A high count warrants checking for clipping. |
| `rms_dbfs`, `peak_dbfs`, `listen_gain_db`, `pauses` | Level at 24 kHz before playback matching, the gain applied only to the listening copy, and the engine's count of internal pauses of at least 0.2 s. |
| `pitch` | Autocorrelation in 40 ms frames every 10 ms. A 70–400 Hz peak above half the zero-lag energy and a frame above −45 dBFS count as voiced. `spread_st` is the 10th to 90th percentile span in semitones. A missing estimate is null. Harmonics can fool this check. |
| `joins` | At each handoff in the saved take, absolute sample step divided by the local median step in 20 ms, floored at one PCM unit. Compare with the 95th percentile at up to 100 control points away from joins. Large ratios flag places to listen. |
| `blends` | The actual overlapping decoder intervals in the saved take, and the largest sample step and its time in each. A natural consonant may also produce a large step. |

For different timing add `--dtw` for time-aligned distortion across the full takes. Alignment can hide timing
errors and costs time and memory. The tool refuses more than four million frame pairs. All distances measure
drift from the baseline. A small distance says nothing about how accurately either take conveys the words
or resembles the speaker.

**Word errors.** For each input directory, put one independent, unaided transcription per WAV in
`transcripts.txt` in line order, UTF-8. Use a blank line for no words. Use the same listener protocol or the
same local recogniser on both sides. Add `--transcripts` to pool insertions, deletions and substitutions
against the entered prompts. `wer` is total errors divided by total reference words and can exceed 1. The tool
folds case, retains internal apostrophes and splits on punctuation. Use English prompts with numbers written
out. Review names and spellings such as “L G D” versus “LGD” separately. Recogniser errors are possible.
Only the owner can judge likeness. Record **not heard** until the owner has listened.

**Speed.** Time the release builds separately. Alternate runs on the same machine and device, one warm-up
and 20 measured takes per line per run. Report first sound and time per second of speech at the median and
95th percentile, plus load and memory ([procedure](skills/kafka-hot-path/SKILL.md)). Changed words, duration
or a different device can confound the speed comparison.

## Measure likeness to the reference

In the export environment, add `--speaker-model <folder made by fetch_sovits_weights.py> --reference <recording>`
to the comparison. Both paths stay local. The tool checks the public ERes2NetV2 weights against the pinned
digest before loading them. It resamples each recording to 16 kHz, computes 80 Kaldi filterbank channels and
compares the 20,480 mean features that v2 Pro uses for conditioning. For each line it reports cosine similarity
to the same reference. The summary includes the median of the paired differences. A positive value means the
candidate is closer by this particular measure.

This encoder also conditions the model, so it can favour v2 Pro. A score of 1 would mean parallel feature
vectors. It cannot establish identity, correct words or natural speech. Use a clean held-out recording for a
second comparison when available. Keep the reference, both sets of takes and the key on the same machine.
Have listeners enter their ratings before seeing the key. For intelligibility, use independent transcripts.

## Compare the decoder on Windows

The starter pack's ordinary speed test still measures the default voice. To test a format 3 export on the
graphics card, run one of these in Windows PowerShell 5.1 in the unpacked pack. Omit `-Own` and its value
to test the public voice. The commands leave the installed app's settings alone.

```powershell
.\speed-test.ps1 -Own $VoiceFolder -CompareDecoder padding
.\speed-test.ps1 -Own $VoiceFolder -CompareDecoder chunks
.\speed-test.ps1 -Own $VoiceFolder -CompareDecoder both
```

Each comparison uses DirectML and the same precision throughout. In each state it measures the default, the
trial twice, then the default again, in fresh processes. Each run targets ten takes per line after warm-up.
Compare ordinary first sound, long-line first sound, seconds of work per second of speech and peak card memory.
The report and local WAVs are under `Koaxia voices\Measured\Decoder <time>`. Check the effective settings,
the per-line handoff counts, and whether every run finished. A missing card reading, timeout, precision change
or incomplete set cannot prove a win. A short line may finish before early playback starts.

A decoder blend and a handoff can occur at different times. The JSON includes `blends_s` for the
overlaps and `joins_s` for the handoffs within the saved WAV. With a benchmark that WAV is the
warm-up. For each measured take use `early_pieces_per_run` (predictions made with limited context)
and `handoffs_per_run` (parts sent before the end of a sentence). A slow device may make several
pieces and hold all of them. Padding alone can cause handoffs with no blends. Card memory is sampled
every 100 ms *after* loading. A brief spike or a larger load-time allocation can go unobserved.

### Will speech keep playing?

For each take the CLI timestamps each nonempty delivery from the engine. If a piece arrives at 1.4 s
and 0.9 s of speech came before it, playback has to start at 0.5 s or later to avoid a gap there.
The latest of those limits over the whole line is `continuous_start_s`. The extra wait after the
first audio is `extra_buffer_s`. A line delivered all at once needs no extra wait.

The report gives the median and 95th percentile across takes. Look at these alongside first audio
and total cost. A lower time to first audio can hide a pause in the middle of a word. This
calculation stops at the engine boundary. It excludes resampling, the worker link, the audio
device and the game's rate setting. It adds no playback delay to the app.
