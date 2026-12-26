"""CPU-only comparison of two optional public reference-conditioned baselines.

Run each in a fresh build environment. Only pinned public snapshots are
accepted. No servers, V5 assets or privately trained checkpoints are needed.
"""
from __future__ import annotations

import argparse
from importlib.metadata import version
import json
import os
from pathlib import Path
import random
import resource
import sys
import threading
import time

from measure import LINES, ROOT, playout, sha, text_sha, rank
from prepare import outside_checkout

REVISIONS = {
    "qwen": "5d83992436eae1d760afd27aff78a71d676296fc",
    "cosy": "eec1ae6c79877dbd9379285cf8789c9e0879293d",
}

REF = ROOT / "refs/kafka_ref_short.wav"
if (sha(REF) != "0c137762483b3ffa7eb59a3df03c806c284bbd0772707d98222c64c2e057246b" or
        sha(REF.with_suffix(".txt")) != "3f4b9614d6798d46e4559870d731b845cea7923ef98870151120a0c179c9740b"):
    raise ValueError("use only the pinned public reference")
SCRIPT = REF.with_suffix(".txt").read_text(encoding="utf-8").strip()


def verify(name, folder):
    seen = set()
    for entry in Path(__file__).with_suffix(".tsv").read_text(encoding="utf-8").splitlines():
        model, relative, digest = entry.split("\t")
        if model == name:
            p = folder/relative
            if (relative in seen or p.resolve() != p or not p.is_relative_to(folder)
                    or not p.is_file() or sha(p) != digest):
                raise ValueError(f"expected the pinned public {relative}")
            seen.add(relative)
    if len(seen) != {"qwen": 11, "cosy": 14}[name]:
        raise ValueError("incomplete manifest")
    assets = {p.relative_to(folder).as_posix() for p in folder.rglob("*") if p.is_file()}
    if assets - seen - {"files.json", "asset/dingding.png"}:
        raise ValueError("use a clean directory containing only the verified assets")


def qwen(folder, paced):
    sys.path.insert(0, str(ROOT/"server"))
    from kafkatts.backends import QwenBackend
    voice = QwenBackend(str(folder), device="cpu", dtype="bfloat16", attn_implementation="sdpa",
                        engine="hf", ref_audio=str(REF), ref_text=SCRIPT, stream=True, seed=1234)
    # Standalone measurements call load directly so that the first utterance
    # is observable. The server also runs a pair of warm-up calls.
    voice.load()
    voice.state = "ready"

    def speak(text, emit):
        stats = voice.say(text, emit, max_wait_s=None if paced else 0)
        if not stats["stopped"]:
            raise ValueError("prompt hit the generated frame cap")
    return speak


def checked_generation(generate):
    """Observe the original generator before the model suppresses silent tokens."""
    def checked(lm_input, sampling, min_len, max_len, uuid):
        count = 0
        for token in generate(lm_input, sampling, min_len, max_len, uuid):
            count += 1
            yield token
        if not 0 < count < max_len:
            raise ValueError("empty generation or generated token cap reached")
    return checked


def fail_worker(args):
    # In the pinned CosyVoice2 implementation an exceptional producer
    # never sets its completion flag. This dedicated measurement process
    # cannot recover from that failure. Keep the partial report incomplete.
    try:
        threading.__excepthook__(args)
        sys.stderr.flush()
    finally:
        os._exit(1)


def cosy(folder):
    import io

    import torch
    import torchaudio
    import soundfile as sf
    from hyperpyyaml import load_hyperpyyaml
    from cosyvoice.cli import frontend
    from cosyvoice.cli.model import CosyVoice2Model

    # Only the necessary inference sections of the verified YAML. Do not
    # instantiate the training, data loading or GAN discriminator objects.
    yaml = (folder/"cosyvoice2.yaml").read_text(encoding="utf-8").splitlines(True)
    definition = "".join(yaml[:112]+yaml[133:137]+yaml[149:158])
    cfg = load_hyperpyyaml(io.StringIO(definition),
                           overrides={"qwen_pretrain_path": str(folder/"CosyVoice-BlankEN")})
    if cfg["sample_rate"] != 24000:
        raise ValueError("expected the pinned CosyVoice2 output rate")
    model = CosyVoice2Model(cfg["llm"], cfg["flow"], cfg["hift"])
    model.load(*(str(folder/f"{name}.pt") for name in ("llm", "flow", "hift")))
    model.llm.inference_wrapper = checked_generation(model.llm.inference_wrapper)
    front = frontend.CosyVoiceFrontEnd(cfg["get_tokenizer"], cfg["feat_extractor"],
                                       str(folder/"campplus.onnx"), str(folder/"speech_tokenizer_v2.onnx"))

    # Read the mono public WAV directly and use the same resampler.
    def read_ref(wav, sr):
        if Path(wav) != REF:
            raise ValueError("expected public short reference")
        clip, rate = sf.read(wav, dtype="float32")
        signal = torch.from_numpy(clip[None])
        return torchaudio.functional.resample(signal, rate, sr) if rate != sr else signal

    original = frontend.load_wav
    try:
        frontend.load_wav = read_ref
        prompt = front.frontend_zero_shot("Hello.", SCRIPT, str(REF), cfg["sample_rate"], "")
    finally:
        frontend.load_wav = original
    del prompt["text"], prompt["text_len"]
    front.spk2info["public"] = prompt
    hop = model.token_hop_len
    if hop != 25:
        raise ValueError("check the CosyVoice2 source revision")

    def speak(text, emit):
        args = front.frontend_zero_shot(text, SCRIPT, str(REF), cfg["sample_rate"], "public")
        # Reset the upstream growing hop between requests so that each starts
        # with 25 tokens, as a fresh engine would.
        model.token_hop_len = hop
        for result in model.tts(**args, stream=True):
            emit(result["tts_speech"].detach().float().cpu().numpy().ravel())
    return speak


def encode(audio, used):
    import numpy as np
    signal = np.asarray(audio, dtype=np.float32).reshape(-1)
    if used + 2*len(signal) > 2*24000*90:
        raise ValueError("speech exceeds test limit")
    if not np.isfinite(signal).all():
        raise ValueError("non-finite PCM")
    return np.rint(np.clip(signal, -1, 1)*32767).astype("<i2").tobytes()


def summarize(group):
    fields = ("first_ms", "active_ms", "wall_ms", "rtf", "cpu_s_per_s",
              "prebuffer_ms", "playable_ms", "onset_0_ms", "onset_80_ms",
              "dry_0_ms", "dry_80_ms")
    out = {k: [round(rank([t[k] for t in group], p), 5) for p in (50, 95, 100)]
           for k in fields}
    out.update(n=len(group), over_4800_ms=sum(t["first_ms"] > 4800 for t in group),
               aggregate_rtf=sum(t["wall_ms"] for t in group) / 1000 / sum(t["seconds"] for t in group),
               underruns_0=sum(t["dry_0_ms"] > 0 for t in group),
               underruns_80=sum(t["dry_80_ms"] > 0 for t in group))
    return out


def run(a):
    folder = outside_checkout(a.folder)
    dest = outside_checkout(a.dest)
    if dest.is_relative_to(folder):
        raise ValueError("keep results separate from the model")
    verify(a.model, folder)
    manifest, reference, transcript = sha(Path(__file__).with_suffix(".tsv")), sha(REF), sha(REF.with_suffix(".txt"))
    dest.mkdir(parents=True, mode=0o700)
    # Import core numerical libraries before timing model load.
    import numpy as np
    import soundfile as sf
    import torch
    from piper_bench import pcm_metrics
    torch.set_num_threads(a.threads)
    torch.set_num_interop_threads(1)
    if torch.cuda.is_available():
        raise ValueError("use the CPU-only host")
    versions = dict(torch=torch.__version__, transformers=version("transformers"),
                    numpy=np.__version__, soundfile=sf.__version__)
    started = time.perf_counter()
    speak = cosy(folder) if a.model == "cosy" else qwen(folder, a.paced)
    load = 1000 * (time.perf_counter() - started)
    print("loaded", round(load), flush=True)
    rows = []
    hashes = {}
    for r in range(a.rounds + 1):
        for i in range(a.lines):
            chunks, arrivals, used = [], [], 0

            def emit(audio):
                nonlocal used
                data = encode(audio, used)
                if data:
                    used += len(data)
                    chunks.append(data)
                    arrivals.append((time.perf_counter()-start)*1000)

            random.seed(1234)
            np.random.seed(1234)
            torch.manual_seed(1234)
            cpu = time.process_time()
            start = time.perf_counter()
            with torch.inference_mode():
                speak(LINES[i], emit)
            wall_ms = (time.perf_counter() - start)*1000
            cpu_s = time.process_time() - cpu
            pcm, metrics = pcm_metrics(chunks, arrivals)
            seconds = len(pcm) / 48000
            row = dict(line=i, round=r, seconds=seconds, wall_ms=wall_ms, rtf=wall_ms/(1000*seconds),
                       cpu_s_per_s=cpu_s/seconds, **metrics)
            rows.append(row)
            print(r, i, round(metrics["first_ms"]), round(wall_ms), round(row["rtf"], 3), flush=True)
            row["playable_ms"] = metrics["first_ms"] + metrics["prebuffer_ms"] + metrics["onset_ms"]
            for hold in (0, 80):
                onset, dry = playout(metrics["arrivals"], metrics["energy_sample"], hold)
                row[f"onset_{hold}_ms"] = onset
                row[f"dry_{hold}_ms"] = dry
            if r < 2:
                path = dest / (("cold-" if r == 0 else "") + f"line{i}.wav")
                sf.write(path, np.frombuffer(pcm, dtype="<i2"), 24000, subtype="PCM_16")
                row["wav_sha256"] = sha(path)
                hashes[path.name] = row["wav_sha256"]
            record = dict(mode=a.model, threads=a.threads, device="CPU", load_ms=load, seed=1234,
                          revision=REVISIONS[a.model], versions=versions, reference=reference, transcript=transcript,
                          manifest=manifest,
                          hashes=hashes, lines_sha256=text_sha(LINES[:a.lines]), suite="parity",
                          paced=a.paced, affinity=sorted(os.sched_getaffinity(0)),
                          peak_rss_mib=resource.getrusage(resource.RUSAGE_SELF).ru_maxrss/1024,
                          complete=False, takes=rows)
            group = [item for item in rows if item["round"]]
            if group and i+1 == a.lines:
                record["summary"] = summarize(group)
            (dest/"report.json").write_text(json.dumps(record, allow_nan=False), encoding="utf-8")
    verify(a.model, folder)
    if (reference != sha(REF) or transcript != sha(REF.with_suffix(".txt"))
            or manifest != sha(Path(__file__).with_suffix(".tsv"))):
        raise ValueError("reference or manifest changed during the run")
    record["complete"] = True
    (dest/"report.json").write_text(json.dumps(record, allow_nan=False), encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("model", choices=["cosy", "qwen"])
    parser.add_argument("folder", type=Path)
    parser.add_argument("dest", type=Path)
    parser.add_argument("--threads", type=int, choices=range(1, 5), default=2)
    parser.add_argument("--paced", action="store_true", help="use Qwen's automatic start buffer")
    parser.add_argument("--rounds", type=int, choices=range(0, 21), default=1)
    parser.add_argument("--lines", type=int, choices=range(1, 7), default=6)
    options = parser.parse_args()
    os.environ["HF_HUB_OFFLINE"] = "1"
    os.environ["TRANSFORMERS_OFFLINE"] = "1"
    os.environ["TOKENIZERS_PARALLELISM"] = "false"
    os.environ["OMP_NUM_THREADS"] = str(options.threads)
    os.environ["MKL_NUM_THREADS"] = str(options.threads)
    os.environ["OPENBLAS_NUM_THREADS"] = "1"
    if options.paced and options.model != "qwen":
        parser.error("--paced is specific to Qwen")
    if options.model == "cosy":
        threading.excepthook = fail_worker
    run(options)
