# CPU contention on Linux

This experiment asks two questions. Does a periodic task delay warm speech?
Does speaking cause the periodic task to miss deadlines? The task is synthetic.
It measures scheduling and CPU competition on this host. It provides no game
frame rate, GPU, Windows, audio device or listening evidence.

## Run

Use the [public V2 Pro preparation and parity checks](../README.md) first.
Run from `research/low-latency` with `S` outside every checkout and `BIN` the
release hybrid binary. Keep the command and other work on the machine fixed.
Pick three available logical CPUs with separate L1/L2 caches where possible
using `lscpu -e=CPU,CORE,CACHE,ONLINE`. Both children inherit this same mask.

```sh
rustc --edition=2024 -Dwarnings --test contention/periodic.rs -o "$S/test-periodic"
"$S/test-periodic"
python -m pytest -q -p no:cacheprovider contention/test_contention.py
rustc --edition=2024 -Dwarnings -O contention/periodic.rs -o "$S/periodic"
taskset -c 0,2,4 python contention/bench.py --probe "$S/periodic" --work 1000000 --seconds 10
taskset -c 0,2,4 python contention/bench.py "$S/contention" --bin "$BIN" \
  --probe "$S/periodic" --work 1000000 --first 12 --modes sentence pipeline \
  --rounds 20 --blocks 2 --seconds 20
```

The first invocation measures the task alone. Choose a fixed work count
that leaves ample idle time on this machine before comparing modes. Report
the count and the standalone times. To test other schedules, substitute
`adaptive` or `staged` for `pipeline` or append them. For a smoke check use one block and
one round. Only the longer repeated measurements support a comparison.

## Protocol

- [code] At each 16,666,667 ns release one Rust thread updates a 64 KiB
  table a fixed number of times. It sleeps until the next release, keeping
  the original phase and dropping any slots passed during an overrun.
  A blocked reader starts the task on one byte and stops it at EOF, after
  completing any tick in flight. Output is buffered until the trial ends.
- [code] Each block measures the task alone, then each mode alone and with
  the task, using fresh processes. Both speech runs discard all six warm-up
  lines. Stderr progress after warm-up starts the task, and progress after
  the last measured line stops it. Delivery of the two signals has scheduler
  jitter. Task times include between-line bookkeeping such as WAV hashing.
  The controller refuses a task interval shorter than 99% of the summed
  synthesis times. There is no cold-start comparison here.
- [code] Both arms use three model threads, CPU int8 GPT, seed 1234 and the
  same public voice. The controller reuses `measure.py` for model checks,
  timing, nearest-rank statistics and parity. It requires identical semantic
  tokens and sample counts by text. Matching lengths do not establish
  waveform identity. Adaptive windows can change when the machine is busy.

## Read the result

Keep `summary.json`, reports and all WAVs in scratch. Compare individual
`blocks` as well as the pooled values. Report the CPU, affinity, date,
runtime and any cgroup quota alongside the numbers.

- `speech` uses [the parent benchmark definitions](../README.md#read-the-timings).
  The `+task` suffix marks concurrent runs. Arrays are p50, p95, maximum.
  `gaps` counts takes with a positive retrospective buffer requirement if
  playback started at first PCM. `over_4800_ms` counts first PCM beyond
  4.8 seconds. CPU seconds per audio second and process peak RSS exclude
  the competing task. Peak RSS includes worker load and warm-up.
- `periodic` compares `alone` with the named concurrent speech mode. Arrays
  are p50, p95, p99, maximum over completed ticks. `wake_ms` is measured
  from scheduled release to work start, `work_ms` measures elapsed work
  including preemption, and `response_ms` covers both. `late` counts
  completions after one period. `skipped` counts omitted releases.
  `missed_pct` divides their sum by completed plus skipped releases. A late
  completion and a dropped successor are two distinct affected slots.
  Compare percentages across unequal trial lengths. Repeat any apparent
  gain within the variation between blocks.
