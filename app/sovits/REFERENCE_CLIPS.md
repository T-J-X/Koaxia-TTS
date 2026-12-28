# Check a reference recording before making a voice

Use the original WAV at its recorded rate. The encoder accepts 24 kHz and resamples the audio itself.
For the main clip, choose one complete line at a natural pace, 3 to 10 seconds long (ideally 5 to 6).
Copy its words exactly and trim in pauses. Extra clips set the timbre by default, so check those too.

Use a starter pack built from this revision. In its folder, run these lines in PowerShell. Enter paths
without quotes when prompted so they stay out of command history. Keep private recordings outside
every checkout. For one WAV, skip the second prompt and omit `$copy` from the command.

```powershell
$original = Read-Host 'Original WAV path'
$copy = Read-Host 'Higher-rate copy WAV path'
.\sovits-say.exe --check-clips $original $copy
```

From a source checkout, try the public examples from `app/`.

```sh
cargo run --locked -p kafka_sovits --bin sovits-say -- --check-clips ../refs/kafka_ref_clean.wav ../refs/kafka_ref_short.wav
```

Both public recordings are 24 kHz. On Linux, the check counted zero flat peaks and zero samples near
full scale in both clips.

| Clip | Length | RMS | Peak | Quiet / loud tenths |
| :-- | --: | --: | --: | --: |
| 1 | 9.515 s | −17.5 dBFS | −0.7 dBFS | −47.3 / −12.4 dBFS |
| 2 | 4.750 s | −16.9 dBFS | −0.7 dBFS | −39.7 / −11.8 dBFS |

The check runs locally on the CPU without a model, ONNX Runtime or Python. It reads one WAV at a time
(up to 60 seconds and 96 MiB), averages channels to mono as the encoder does and prints results in order.
No names or paths appear in the report, even on errors. The command writes no files. Advice leaves the
exit code at zero. An unreadable or unsupported clip gives a nonzero exit after the remaining checks.

- **Level.** RMS is the average signal level, peak is the loudest sample. Zero dBFS is full scale.
  Silence displays as −180 dBFS. A peak below −45 dBFS prompts a level check. The quiet and loud
  tenths are the RMS levels of the quietest and loudest 10% of 20 ms windows. Pauses affect both.
- **Clipping.** Samples at or above 99.9% of full scale can occur in clean audio. A flat peak is at least
  three equal samples at the highest positive or lowest negative value. The warning requires at least
  three such runs lasting at least 0.25 ms each and covering at least 0.5% of the clip in total. These
  are screening thresholds. A clipped take turned down later can still trigger the warning. Low bit depth
  can also leave flat peaks. Mixing channels can hide clipping or cancel the voice.
- **Higher-rate copy.** For a WAV with a higher rate than clip 1, the check reports the fraction of
  power above half the first rate, in dB, using half-overlapping 2,048-sample Hann windows. It skips this
  measurement without a full window or any power. Compare copies of the same line. Noise, filtering
  and spectral leakage affect the result. The number cannot identify how a clip was made.

For example, a three-second, half-scale 1 kHz sine in PCM16 measured −9.0 dBFS RMS in two 48 kHz
files. On Linux, the tone generated at 48 kHz had −95.3 dB of power above 12 kHz relative to total
power. Duplicating each 24 kHz sample to reach 48 kHz gave −23.7 dB.

These checks leave the voice and encoder unchanged. To test whether the recording explains robotic speech,
make a pair with [the same line, seed and settings](../../docs/SOVITS_COMPARE.md), changing only the clip.
Listen for natural phrasing and likeness before choosing.
