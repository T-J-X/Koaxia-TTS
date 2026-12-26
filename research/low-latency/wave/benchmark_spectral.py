"""Paired Linux CPU comparison of three cropped FP32 waveform generators."""

import argparse
from contextlib import ExitStack
import json
import os
from pathlib import Path

import numpy as np
import onnxruntime as ort

from benchmark import compare, connected, fixture
from measure import rank, sha, verify
from prepare import outside_checkout

# Cyclic permutations followed by the reverse cycles. All three workers stay
# warm. Only one receives a request at a time.
ORDER = (("trim", "stage1", "both"), ("both", "trim", "stage1"), ("stage1", "both", "trim"),
         ("both", "stage1", "trim"), ("trim", "both", "stage1"), ("stage1", "trim", "both"))
PIECES = ("first23", "middle38", "middle56", "middle50", "tail23")


def window(first, end, seed=1234):
    left, right = min(first, 11), min(190 - end, 11)
    return seed, first - left, end - first + left + right, left, right


CUTS = (0, 23, 61, 117, 167, 190)
PLAN = {"full": window(0, 190),
        **{key: window(a, b) for key, a, b in zip(PIECES, CUTS[:-1], CUTS[1:], strict=True)},
        "middle86": window(36, 122, 1240), "last1": window(189, 190, 1241)}


def summarize(rounds):
    report = {}
    for case in rounds[0]:
        report[case] = {}
        for arm in ORDER[0]:
            measurements = [r[case][arm] for r in rounds]
            entry = {"peak_mib": max(v[2] for v in measurements)}
            for i, metric in enumerate(("wall", "cpu")):
                values = [v[i] for v in measurements]
                entry[metric + "_ms"] = [rank(values, p) for p in (50, 95)]
                if arm != "trim":
                    savings = [1 - v / r[case]["trim"][i] for v, r in zip(values, rounds, strict=True)]
                    entry[metric + "_reduction_pct"] = 100 * rank(savings, 50)
                    entry[metric + "_wins"] = sum(s > 0 for s in savings)
            report[case][arm] = entry
    return report


def run(graphs, latents, reference, threads, rounds):
    # A fresh worker per graph and per memory regime. A single untimed pass
    # through the streaming sizes measures peak RSS before a full-line call.
    warm, drift, startup = [], {}, {}

    def check(key, expected, actual):
        drift[key] = max(drift.get(key, 0), compare(expected, actual)["max_abs"])

    with ExitStack() as stack:
        workers = {}
        for arm, path in graphs.items():
            workers[arm] = stack.enter_context(connected(path, latents, threads, True))
            startup[arm] = workers[arm].recv()
        for i in range(rounds + 1):
            times, pcm = {}, {}
            for j, case in enumerate(latents):
                if i and case == "last1":
                    continue
                samples, costs = {}, {}
                for arm in ORDER[(i + j) % len(ORDER)]:
                    workers[arm].send(case)
                    ms, cpu, peak, samples[arm] = workers[arm].recv()
                    costs[arm] = (ms, cpu, peak)
                for arm in graphs:
                    check(f"{case}/{arm}", samples["trim"], samples[arm])
                    if case == "full":
                        check(f"pytorch/{arm}", reference, samples[arm])
                times[case], pcm[case] = costs, samples
            times["windows"] = {}
            for arm in graphs:
                if "full" in pcm:
                    joined = np.concatenate([pcm[key][arm] for key in PIECES])
                    check(f"joined/{arm}", pcm["full"][arm], joined)
                    check(f"joined_vs_full_trim/{arm}", pcm["full"]["trim"], joined)
                wall, cpu, rss = zip(*(times[key][arm] for key in PIECES))
                times["windows"][arm] = (sum(wall), sum(cpu), max(rss))
            if i:
                warm.append(times)
    if not rounds:
        return {arm: max(case[arm][2] for case in times.values()) for arm in graphs}
    return {"startup": startup, "max_abs": drift, "stats": summarize(warm)}


def main():
    import onnx

    parser = argparse.ArgumentParser(description=__doc__)
    for name in ORDER[0]:
        parser.add_argument(name, type=Path)
    parser.add_argument("--threads", type=int, choices=range(1, 5), default=2)
    parser.add_argument("--rounds", type=int, choices=range(1, 101), default=20)
    args = parser.parse_args()
    split = outside_checkout(Path(os.environ["SPEECH_GRAPHS"]))
    hashes = verify(["pipeline"], "fp32")
    graphs = {}
    for arm, products in (("trim", 0), ("stage1", 8), ("both", 16)):
        root = outside_checkout(getattr(args, arm))
        if ((root / "source.sha256").read_text(encoding="ascii").strip() != hashes["vits.onnx"]
                or any(sha(root / f"{key}.onnx") != hashes[key] for key in ("speaker", "language", "acoustic"))):
            raise ValueError("mismatched source or conditioning graph")
        graphs[arm] = root / "wave.onnx"
        model = onnx.load(graphs[arm], load_external_data=False)
        if sum(node.op_type == "MatMul" for node in model.graph.node) != products:
            raise ValueError(f"unexpected graph for {arm}")
        del model
    digests = {arm: sha(path) for arm, path in graphs.items()}
    if len(set(digests.values())) != 3:
        raise ValueError("expected three distinct generator graphs")
    latents, reference = fixture(split, PLAN)
    report = {"ort": ort.__version__, "affinity": sorted(os.sched_getaffinity(0)), "sha256": digests,
              "threads": args.threads, "rounds": args.rounds, "plan": PLAN}
    report.update(run(graphs, latents, reference, args.threads, args.rounds))
    streaming = {k: latents[k] for k in (*PIECES, "middle86")}
    report["streaming_peak_mib"] = run(graphs, streaming, reference, args.threads, 0)
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
