"""Measure public decoder replay on Linux. Results exclude the GPT, playback and the transport."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import resource
import sys
from pathlib import Path
from tempfile import TemporaryDirectory
from time import perf_counter, process_time

import numpy as np
import soundfile as sf
import torch

sys.path.insert(0, str(Path(__file__).resolve().parent))
from assets import REPO, scratch, stage
from decoder import CORE, FUTURE, Pro, V5, projection_names, tabulate
import format3

VARIANTS = ("pro", "turbo", "table", "compact", "int8", "prefix", "short", "short-int8", "dev", "dev-table")
PROMPT_SHA256 = "9b33353de45be7749b796c9039dbe9b70fca99164e4afe730e74ac7badc9cec4"
DEFAULTS = ("Settings { sampling: Sampling { top_k: 15, top_p: 0.85, temperature: 0.85, "
            "repetition_penalty: 1.35 }, speed: 0.95, split: Periods, fragment_interval: 0.3 }")

VELVET = DEFAULTS.replace("speed: 0.95,", "speed: 0.9,")


def validate(base, prompt, version=2):
    if hashlib.sha256(prompt.astype("<i8").tobytes()).hexdigest() != PROMPT_SHA256:
        raise ValueError("This benchmark accepts the public reference only")
    requests = ("early_requested", "padded_decoder_requested", "early")
    legacy = "chunks" in base
    if legacy:
        if (version != 2 or base["chunks"] is not None
                or any(k in base for k in (*requests, "decoder_format"))):
            raise ValueError("Expected a historical unchunked format 2 report")
    elif (type(base.get("decoder_format")) is not int or version not in (2, 3)
          or base["decoder_format"] != version or any(base.get(k) is not False for k in requests)):
        raise ValueError("Expected a matching whole-sentence decoder report")
    if (base["device"] != "CPU" or "error" in base or "unfinished" in base
            or any(base.get(k) is not False for k in ("fp16", "int8", "padded_decoder", "fixed_cache", "out_of_time"))
            or not (base["settings"] == DEFAULTS or version == 3 and base["settings"] == VELVET)
            or type(base["seed"]) is not int or base["seed"] not in (1234, 1235, 1236)):
        raise ValueError("Expected the CPU fp32 baseline, seed 1234 to 1236, default or format 3 Velvet settings")
    texts = (REPO / "app/sovits/tests/data/lines.txt").read_text(encoding="utf-8").splitlines()
    if [line["text"] for line in base["lines"]] != texts:
        raise ValueError("Use the six public lines in their original order")
    for line in base["lines"]:
        if legacy and any(k in line for k in ("blends_s", "early_pieces_per_run", "handoffs_per_run")):
            raise ValueError("Mixed baseline schemas")
        if not legacy:
            runs = line.get("runs")
            if (type(runs) is not int or runs < 1 or line.get("blends_s") != [] or line.get("joins_s") != []
                    or any(type(line.get(k)) is not list or len(line[k]) != runs
                           or any(type(n) is not int or n != 0 for n in line[k])
                           for k in ("early_pieces_per_run", "handoffs_per_run"))):
                raise ValueError("Expected complete unpadded sentence takes")
        if not 1 <= len(line["fragments"]) <= 6:
            raise ValueError("A line has the wrong fragment count")
        for part in line["fragments"]:
            if (legacy and "cut" in part) or part.get("cut", False if legacy else None) is not False:
                raise ValueError("Incomplete fragment")
            for field, limit in (("tokens", 1024), ("ids", 486)):
                if (type(part[field]) is not list or not 0 < len(part[field]) <= 2048
                        or any(type(n) is not int or not 0 <= n < limit for n in part[field])):
                    raise ValueError(f"Invalid {field}")
    return 0.9 if base["settings"] == VELVET else 0.95


def take(decoder, line, seed):
    """Time until float PCM is ready. Only utterance-internal work belongs in the clock."""
    blocks, arrivals, joins = [], [], []
    samples = 0
    cpu_start = process_time()
    start = perf_counter()
    for i, part in enumerate(line["fragments"]):
        before = samples
        for j, block in enumerate(decoder.decode(part["tokens"], part["ids"], seed + i)):
            if block.ndim != 1 or not block.size or not np.isfinite(block).all():
                raise ValueError("Invalid PCM")
            if j:
                joins.append(samples)
            arrivals.append((perf_counter() - start, samples))
            blocks.append(block)
            samples += len(block)
        pause = np.zeros(round(decoder.rate * 0.3), dtype=np.float32)
        blocks.append(pause)
        samples += len(pause)
        if samples - before != round(part["audio_s"] * decoder.rate):
            raise ValueError("Unexpected number of samples from replay")
    audio = np.concatenate(blocks)
    elapsed = perf_counter() - start
    cpu_s = process_time() - cpu_start
    first = arrivals[0][0]
    deficit = max(t - first - pos / decoder.rate for t, pos in arrivals)
    if np.mean(audio ** 2) < 1e-6:
        raise ValueError("Silent line")
    return audio, {"first_s": first, "elapsed_s": elapsed, "cpu_s": cpu_s, "audio_s": samples / decoder.rate,
                   "rtf": elapsed / (samples / decoder.rate), "playout_deficit_s": deficit,
                   "joins": joins, "arrivals": arrivals}


def spread(values):
    xs = list(values)
    p50, p95 = np.percentile(xs, [50, 95])
    return {"n": len(xs), "median": float(p50), "p95": float(p95)}


def paired(**calls):
    timings = {k: [] for k in calls}
    for _ in range(20):
        for name, fn in calls.items():
            start = perf_counter()
            fn()
            timings[name].append((perf_counter() - start) * 1000)
    return {k: spread(v) for k, v in timings.items()}


@torch.inference_mode()
def profile_mask(estimator, frames):
    """Isolate mask handling at the first prefix length with fixed synthetic activations."""
    layer = estimator.transformer_blocks[0].attn
    mask = torch.ones(1, frames, dtype=torch.bool)
    x = torch.randn(1, frames, layer.dim, generator=torch.Generator().manual_seed(1234))
    rope = estimator.rotary_embed.forward_from_seq_len(frames)

    def masked():
        return layer(x, mask=mask, rope=rope)

    def compact():
        return layer(x, mask=None, rope=rope)

    error = (masked() - compact()).abs().max().item()
    return {"frames": frames, "max_abs": error, **paired(masked_ms=masked, compact_ms=compact)}


@torch.inference_mode()
def profile_tables(estimator, steps):
    """After recording the full-run peak, isolate the one part changed by the lookup."""
    times = [torch.tensor([j / steps]) for j in range(steps)]

    def snapshot():
        norms = [estimator.get_submodule(n) for n in projection_names(estimator)]
        modules = [(n.silu, n.linear) for n in norms]
        embed = estimator.time_embed

        def sweep():
            out = []
            for t in times:
                step = embed(t)
                out.extend(linear(act(step)) for act, linear in modules)
            return out

        return sweep

    original = snapshot()
    tabulate(estimator, {"cfm.estimator." + k: x for k, x in estimator.state_dict().items()}, steps)
    lookup = snapshot()
    if not all(torch.equal(a, b) for a, b in zip(original(), lookup(), strict=True)):
        raise ValueError("A projection changed")
    return paired(original_ms=original, lookup_ms=lookup)


def resident_mib():
    pages = int(Path("/proc/self/statm").read_text().split()[1])
    return pages * os.sysconf("SC_PAGESIZE") / 2**20


def run(args, isolated):
    torch.set_num_threads(args.threads)
    torch.set_num_interop_threads(1)
    config = json.loads((args.onnx / "sovits-onnx.json").read_text(encoding="utf-8"))
    version = config["format"]
    if (type(version) is not int or version not in (2, 3)
            or (config["version"], config["noise_scale"]) != ("v2Pro", 0.5)):
        raise ValueError("Use the public v2 Pro export")
    if args.export_vocoder and (version != 3 or args.variant != "turbo" or len(args.lines) != 1):
        raise ValueError("Vocoder export requires one public format 3 Turbo line")
    fixture_path = args.fixtures / "ref.npz"
    if version == 3:
        if args.fixture_sha256 is None or format3.sha(fixture_path) != args.fixture_sha256:
            raise ValueError("Supply the independent format 3 fixture SHA-256")
        format3.public(args.onnx)
    elif args.fixture_sha256 is not None:
        raise ValueError("The format 3 receipt cannot be used with format 2")
    base = json.loads(args.report.read_text(encoding="utf-8"))
    fixture = json.loads((args.fixtures / "lines.json").read_text(encoding="utf-8"))
    with np.load(fixture_path, allow_pickle=False) as ref:
        speed = validate(base, ref["prompt"], version)
        if args.export_vocoder and len(base["lines"][args.lines[0]]["fragments"]) != 1:
            raise ValueError("Use a line with one complete sentence for the waveform oracle")
        if fixture["prompt"] != ref["prompt"].tolist() or len(fixture["ref_ids"]) != 40:
            raise ValueError("Expected matching public test fixtures")
        if version == 3:
            voice = json.loads((args.onnx / "voice.json").read_bytes())
            format3.match(args.onnx, voice, ref, fixture["ref_ids"])
        if args.variant != "pro":
            checkpoint = "v5dev" if args.variant.startswith("dev") else "v5turbo"
            weights = stage(scratch(args.assets), isolated, checkpoint)
            sys.path[1:1] = [str(isolated), str(isolated / "GPT_SoVITS")]
        args.out.mkdir(mode=0o700, parents=True, exist_ok=False)
        started = perf_counter()
        with torch.no_grad():
            decoder = (Pro(args.onnx, ref, args.threads, version=version, speed=speed) if args.variant == "pro" else
                       V5(weights, args.variant, ref, fixture["ref_ids"], speed=speed))
        report = {"variant": args.variant, "threads": args.threads, "load_s": perf_counter() - started,
                  "decoder_format": version, "fixture_sha256": format3.sha(fixture_path),
                  "cpu_affinity": sorted(os.sched_getaffinity(0)),
                  "device": "CPU", "seed": base["seed"], "settings": base["settings"],
                  "resident_after_load_mib": resident_mib(), "sample_rate": decoder.rate, **decoder.info}
    lines = base["lines"]
    parts = [line["fragments"] for line in lines]
    report["inputs_sha256"] = hashlib.sha256(json.dumps(parts, sort_keys=True).encode("utf-8")).hexdigest()
    report["warmup"] = None
    report["runs"] = []
    hashes = {}
    with torch.inference_mode():
        if not args.no_warm_up:
            _, report["warmup"] = take(decoder, lines[args.lines[0]], base["seed"])
            report["warmup"]["line"] = args.lines[0]
        for cycle in range(args.rounds):
            for index in args.lines:
                audio, row = take(decoder, lines[index], base["seed"])
                digest = hashlib.sha256(audio.astype("<f4", copy=False).tobytes()).hexdigest()
                if hashes.setdefault(index, digest) != digest:
                    raise ValueError("Audio changed between repetitions")
                if cycle == 0:
                    path = args.out / f"line{index}.wav"
                    sf.write(path, audio, decoder.rate, subtype="PCM_16")
                    row["wav_sha256"] = hashlib.sha256(path.read_bytes()).hexdigest()
                report["runs"].append({"line": index, "cycle": cycle, "fp32_sha256": digest, **row})
                print(f"{args.variant} line {index} first {row['first_s']:.3f} s, total {row['elapsed_s']:.3f} s, "
                      f"RTF {row['rtf']:.3f}, playout deficit {row['playout_deficit_s']:.3f} s", flush=True)
    if version == 3:
        if report["fixture_sha256"] != args.fixture_sha256 or format3.sha(fixture_path) != args.fixture_sha256:
            raise ValueError("Public fixture changed during the run")
        format3.public(args.onnx)
    report["peak_rss_mib"] = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / 1024
    report["resident_after_run_mib"] = resident_mib()
    report["summary"] = {key: spread([r[key] for r in report["runs"]])
                         for key in ("first_s", "elapsed_s", "rtf", "playout_deficit_s")}
    report["overall_rtf"] = sum(r["elapsed_s"] for r in report["runs"]) / sum(r["audio_s"] for r in report["runs"])
    def save():
        (args.out / "timings.json").write_text(json.dumps(report, indent=2, allow_nan=False) + "\n", encoding="utf-8")

    save()
    if args.export_vocoder:
        import vocoder
        report["vocoder_receipt_sha256"] = vocoder.export(
            decoder, parts[args.lines[0]][0], base["seed"], report["runs"][0]["fp32_sha256"], args.out / "vocoder")
        save()
    if args.profile:
        estimator = decoder.model.cfm.estimator
        report["attention"] = profile_mask(estimator, report["reference_frames"] + CORE + FUTURE)
        report["projections"] = profile_tables(estimator, decoder.steps)
        save()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("variant", choices=VARIANTS)
    parser.add_argument("--fixture-sha256", help="independent ref.npz receipt, required for public format 3")
    for name in ("assets", "fixtures", "onnx", "report", "out"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--lines", type=int, choices=range(6), nargs="+", default=list(range(6)))
    parser.add_argument("--threads", type=int, choices=range(1, 9), default=2)
    parser.add_argument("--rounds", type=int, default=1)
    parser.add_argument("--export-vocoder", action="store_true",
                        help="after timing, export public Turbo waveform graphs and a private Rust test fixture")
    parser.add_argument("--profile", action="store_true", help="also isolate attention and projections on turbo or dev")
    parser.add_argument("--no-warm-up", action="store_true", help="skip warm-up, include first line after load")
    args = parser.parse_args()
    if not sys.flags.isolated or not 1 <= args.rounds <= 100 or len(set(args.lines)) != len(args.lines):
        parser.error("Run with python -I, 1 to 100 rounds and distinct lines")
    if args.profile and args.variant not in ("turbo", "dev"):
        parser.error("--profile requires unmodified turbo or dev")
    args.out = format3.destination(args.out, args.onnx, args.assets, args.fixtures)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=args.out.parent) as directory:
        run(args, Path(directory))


if __name__ == "__main__":
    main()
