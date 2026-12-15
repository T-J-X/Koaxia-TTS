"""Tests for R5 Qwen3-TTS consistency presets, PredictorGraph rebuild, CLI/API persistence, and cache keys."""

from __future__ import annotations

import http.client
import json
import sys
import threading
import types
from pathlib import Path

import numpy as np

import kafka_server
from kafkatts.backends import (
    CONSISTENCY_PRESETS,
    DEFAULT_CONSISTENCY,
    DEFAULT_SEED,
    QwenBackend,
    StubBackend,
    resolve_sampling_config,
)
from kafkatts.httpd import PhraseCache, Service, make_server
from kafkatts.prosody import Prosody
from kafkatts.streaming import sanitize_hf_gen_kwargs, stream_line
from kafkatts.supervisor import replace_worker_model_args, worker_command
from kafkatts.textnorm import LexiconFile


def test_consistency_presets_and_deterministic_sanitization():
    assert DEFAULT_CONSISTENCY == "consistent"
    assert set(CONSISTENCY_PRESETS.keys()) == {"consistent", "deterministic", "expressive"}
    c = resolve_sampling_config("consistent")
    assert c["do_sample"] is True and c["temperature"] == 0.45 and c["subtalker_temperature"] == 0.35

    d = resolve_sampling_config("deterministic")
    assert d["do_sample"] is False and d["temperature"] == 1.0 and d["subtalker_dosample"] is False
    sanitized = sanitize_hf_gen_kwargs(d)
    assert sanitized["do_sample"] is False and sanitized["temperature"] == 1.0
    assert "top_k" not in sanitized and "top_p" not in sanitized
    assert sanitized["subtalker_dosample"] is False and sanitized["subtalker_temperature"] == 1.0
    assert "subtalker_top_k" not in sanitized and "subtalker_top_p" not in sanitized


def test_load_fast_rebuilds_predictor_graph_with_preset_before_warmup(monkeypatch):
    rebuilt_calls = []

    class FakePredictorGraph:
        def __init__(self, code_predictor, pred_config, talker_hidden_size, **kwargs):
            self.kwargs = kwargs
            rebuilt_calls.append(kwargs)

    class FakeFaster:
        @classmethod
        def from_pretrained(cls, *args, **kwargs):
            pred_cfg = types.SimpleNamespace()
            talker = types.SimpleNamespace(code_predictor=types.SimpleNamespace(model=types.SimpleNamespace(config=pred_cfg)))
            talker_cfg = types.SimpleNamespace(hidden_size=1024)
            inner = types.SimpleNamespace(talker=talker, config=types.SimpleNamespace(talker_config=talker_cfg))
            model = types.SimpleNamespace(model=inner)
            pg = FakePredictorGraph(None, pred_cfg, 1024, do_sample=True, top_k=50, temperature=0.9)
            return types.SimpleNamespace(model=model, predictor_graph=pg, talker_graph=object())

    fake_pkg = types.ModuleType("faster_qwen3_tts")
    fake_pkg.FasterQwen3TTS = FakeFaster
    fake_pg_mod = types.ModuleType("faster_qwen3_tts.predictor_graph")
    fake_pg_mod.PredictorGraph = FakePredictorGraph
    monkeypatch.setitem(sys.modules, "faster_qwen3_tts", fake_pkg)
    monkeypatch.setitem(sys.modules, "faster_qwen3_tts.predictor_graph", fake_pg_mod)

    import torch
    monkeypatch.setattr(torch.cuda, "is_available", lambda: True)

    backend = QwenBackend("ckpt", device="cuda:0", consistency="consistent")
    fast = backend._load_fast()
    assert fast is not None
    # Initial from_pretrained + rebuild with consistent preset subtalker values
    assert len(rebuilt_calls) == 2
    assert rebuilt_calls[-1]["do_sample"] is True
    assert rebuilt_calls[-1]["temperature"] == 0.35
    assert rebuilt_calls[-1]["top_k"] == 15
    assert rebuilt_calls[-1]["top_p"] == 0.80

    # Deterministic rebuild
    backend_det = QwenBackend("ckpt", device="cuda:0", consistency="deterministic")
    fast_det = backend_det._load_fast()
    assert fast_det is not None
    assert rebuilt_calls[-1]["do_sample"] is False
    assert rebuilt_calls[-1]["temperature"] == 1.0


def test_hf_stream_line_forwards_subtalker_and_omits_greedy_sampling_keys(monkeypatch):
    import torch

    seen = {}

    class FakeTalker:
        def register_forward_hook(self, _fn):
            return types.SimpleNamespace(remove=lambda: None)

    class FakeModel:
        config = types.SimpleNamespace(talker_config=types.SimpleNamespace(codec_eos_token_id=2150))
        talker = FakeTalker()

        def generate(self, **kwargs):
            seen.update(kwargs)

    class FakeTTS:
        model = FakeModel()

        def _tokenize_texts(self, texts):
            return [torch.tensor([[1, 2, 3]])]

        def _build_assistant_text(self, text):
            return text

        def _merge_generate_kwargs(self, **kw):
            base = {
                "do_sample": True,
                "temperature": 0.9,
                "top_k": 50,
                "top_p": 1.0,
                "repetition_penalty": 1.05,
                "subtalker_dosample": True,
                "subtalker_temperature": 0.9,
                "subtalker_top_k": 50,
                "subtalker_top_p": 1.0,
            }
            for k, v in kw.items():
                if v is not None:
                    base[k] = v
            return base

    fake_decoder = types.SimpleNamespace()
    fake_pacer = types.SimpleNamespace(ready=lambda *a: False)

    # Consistent preset forwards subtalker_* to HF generate()
    stream_line(
        FakeTTS(), "Hello.", "kafka", lambda _wav: None, fake_pacer, fake_decoder,
        gen_overrides=CONSISTENCY_PRESETS["consistent"],
    )
    assert seen["temperature"] == 0.45
    assert seen["subtalker_temperature"] == 0.35
    assert seen["subtalker_top_k"] == 15
    assert seen["subtalker_top_p"] == 0.80

    # Deterministic omits top_k/top_p and sets temperature=1.0
    seen.clear()
    stream_line(
        FakeTTS(), "Hello.", "kafka", lambda _wav: None, fake_pacer, fake_decoder,
        gen_overrides=CONSISTENCY_PRESETS["deterministic"],
    )
    assert seen["do_sample"] is False and seen["temperature"] == 1.0
    assert "top_k" not in seen and "top_p" not in seen
    assert seen["subtalker_dosample"] is False and seen["subtalker_temperature"] == 1.0
    assert "subtalker_top_k" not in seen and "subtalker_top_p" not in seen


def test_cli_flags_precedence_swap_preservation_and_cache_fp(tmp_path):
    state_dir = tmp_path / "state"
    state_dir.mkdir()
    (state_dir / "voice-settings.json").write_text(
        json.dumps({"consistency": "deterministic", "seed": 42}), encoding="utf-8"
    )

    # Without explicit CLI flags -> voice-settings.json wins
    args_default = kafka_server.parse_args(["--stub"])
    assert args_default.consistency == "consistent" and args_default.seed == 1234
    cons, seed, ov = kafka_server.resolve_startup_voice_settings(args_default, state_dir)
    assert (cons, seed, ov) == ("deterministic", 42, {})

    # With explicit CLI flags -> CLI wins over voice-settings.json
    args_cli = kafka_server.parse_args([
        "--stub", "--consistency", "expressive", "--seed", "999",
        "--temperature", "0.7", "--top-k", "30", "--top-p", "0.9", "--repetition-penalty", "1.1",
    ])
    cons2, seed2, ov2 = kafka_server.resolve_startup_voice_settings(args_cli, state_dir)
    assert cons2 == "expressive" and seed2 == 999
    assert ov2 == {"temperature": 0.7, "top_k": 30, "top_p": 0.9, "repetition_penalty": 1.1}

    # worker_command forwards consistency/seed/sampling flags & replace_worker_model_args preserves them
    raw_argv = [
        "--checkpoint", "C:\\old", "--piper", "p.onnx", "--port", "41729",
        "--consistency", "deterministic", "--seed", "42", "--temperature", "0.5",
    ]
    w_cmd = worker_command(raw_argv, "kafka_server.py", "python.exe")
    assert "--consistency" in w_cmd and "deterministic" in w_cmd
    assert "--seed" in w_cmd and "42" in w_cmd
    assert "--temperature" in w_cmd and "0.5" in w_cmd
    swapped = replace_worker_model_args(w_cmd, "C:\\new", "luxtts")
    assert "--consistency" in swapped and "deterministic" in swapped
    assert "--seed" in swapped and "42" in swapped
    assert "--temperature" in swapped and "0.5" in swapped

    # PhraseCache fingerprint changes when preset/seed/overrides change
    pros = Prosody()
    fp1 = kafka_server.build_cache_fingerprint(args_default, pros, "consistent", 1234, {})
    fp2 = kafka_server.build_cache_fingerprint(args_default, pros, "deterministic", 1234, {})
    fp3 = kafka_server.build_cache_fingerprint(args_default, pros, "consistent", 77, {})
    fp4 = kafka_server.build_cache_fingerprint(args_default, pros, "consistent", 1234, {"temperature": 0.3})
    assert len({fp1, fp2, fp3, fp4}) == 4

    c1 = PhraseCache(disk_dir=tmp_path / "pc", fingerprint=fp1)
    c1.put(("hello", 0), b"1234")
    c2 = PhraseCache(disk_dir=tmp_path / "pc", fingerprint=fp2)
    assert c2.get(("hello", 0)) is None


def test_voice_settings_http_endpoints_and_health(tmp_path):
    state_dir = tmp_path / "state"
    lex = Path(__file__).resolve().parents[1] / "lexicon.txt"

    # 1. Direct Service endpoints
    backend = StubBackend()
    backend.ensure_loaded(background=False)
    svc = Service(backend, LexiconFile(lex), state_dir=state_dir)
    srv_s = make_server(svc, "127.0.0.1", 0)
    threading.Thread(target=srv_s.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True).start()
    try:
        conn = http.client.HTTPConnection("127.0.0.1", srv_s.server_address[1], timeout=5)
        conn.request("GET", "/health")
        h = json.loads(conn.getresponse().read().decode())
        assert h["consistency"] == DEFAULT_CONSISTENCY and h["seed"] == DEFAULT_SEED
        conn.close()

        conn = http.client.HTTPConnection("127.0.0.1", srv_s.server_address[1], timeout=5)
        conn.request("GET", "/voice-settings")
        vs = json.loads(conn.getresponse().read().decode())
        assert vs == {
            "consistency": "consistent",
            "seed": 1234,
            "idle_unload_minutes": 0.0,
            "presets": ["deterministic", "consistent", "expressive"],
        }
        conn.close()

        # POST /voice-settings updates idle_unload_s live & POST /unload frees backend
        conn = http.client.HTTPConnection("127.0.0.1", srv_s.server_address[1], timeout=5)
        conn.request("POST", "/voice-settings",
                     body=json.dumps({"idle_unload_minutes": 3.0}).encode(),
                     headers={"Content-Type": "application/json"})
        r_idle = json.loads(conn.getresponse().read().decode())
        conn.close()
        assert r_idle["ok"] is True and r_idle["idle_unload_minutes"] == 3.0
        assert svc.idle_unload_s == 180.0

        conn = http.client.HTTPConnection("127.0.0.1", srv_s.server_address[1], timeout=5)
        conn.request("POST", "/unload", body=b"{}", headers={"Content-Type": "application/json"})
        r_unl = json.loads(conn.getresponse().read().decode())
        conn.close()
        assert r_unl == {"ok": True, "state": "unloaded", "backend_state": "idle"}
        assert backend.state == "idle"
    finally:
        srv_s.shutdown()
        srv_s.server_close()

    # 2. The supervisor's endpoints (Python and Rust): test_supervisor.py,
    # test_supervisor_voice_settings_persist_restart_the_worker_and_unload.


def test_qwen_warm_ram_offload_and_reload_without_disk_reinit(monkeypatch):
    import torch

    disk_loads = []
    empty_cache_calls = []

    class FakeModule:
        def __init__(self):
            self.moves = []
            self.speech_tokenizer = types.SimpleNamespace(model=self)

        def to(self, dev, **kwargs):
            self.moves.append((dev, kwargs))
            return self

    class FakePredictorGraph:
        def __init__(self, *args, **kwargs):
            self.kwargs = kwargs

    class FakeTalkerGraph:
        def __init__(self, *args, **kwargs):
            self.kwargs = kwargs

    fake_pg_mod = types.ModuleType("faster_qwen3_tts.predictor_graph")
    fake_pg_mod.PredictorGraph = FakePredictorGraph
    fake_tg_mod = types.ModuleType("faster_qwen3_tts.talker_graph")
    fake_tg_mod.TalkerGraph = FakeTalkerGraph
    monkeypatch.setitem(sys.modules, "faster_qwen3_tts.predictor_graph", fake_pg_mod)
    monkeypatch.setitem(sys.modules, "faster_qwen3_tts.talker_graph", fake_tg_mod)
    monkeypatch.setattr(torch.cuda, "is_available", lambda: True)
    sync_calls = []
    monkeypatch.setattr(torch.cuda, "synchronize", lambda *_a, **_kw: sync_calls.append(1))
    monkeypatch.setattr(torch.cuda, "empty_cache", lambda: empty_cache_calls.append(1))

    backend = QwenBackend("ckpt", device="cuda:0", consistency="consistent")
    mod = FakeModule()
    pred_cfg = types.SimpleNamespace()
    talker = types.SimpleNamespace(model=mod, code_predictor=types.SimpleNamespace(model=types.SimpleNamespace(config=pred_cfg)))
    talker_cfg = types.SimpleNamespace(hidden_size=1024)
    mod.talker = talker
    mod.config = types.SimpleNamespace(talker_config=talker_cfg)

    backend.tts = types.SimpleNamespace(model=mod)
    backend.fast = types.SimpleNamespace(
        model=backend.tts,
        predictor_graph=FakePredictorGraph(),
        talker_graph=FakeTalkerGraph(),
        _warmed_up=True,
    )
    backend.decoder = types.SimpleNamespace(device=torch.device("cpu"), decoder=types.SimpleNamespace(parameters=lambda: iter(())))
    backend.state = "ready"
    backend.load = lambda: disk_loads.append(1)
    warmups = []
    backend.warm_up = lambda: warmups.append(1)

    # 1. Warm offload -> moves weights to CPU, invalidates CUDA graphs, clears cache
    backend.unload(full=False)
    assert backend.state == "idle"
    assert backend._warm_in_ram is True
    assert backend.fast.predictor_graph is None
    assert backend.fast.talker_graph is None
    assert backend.fast._warmed_up is False
    assert any(dev == "cpu" for dev, _ in mod.moves)
    assert len(empty_cache_calls) >= 1

    # say() while warm-offloaded / idle must raise RuntimeError("model not loaded") and trigger reload
    reloads = []
    monkeypatch.setattr(backend, "ensure_loaded", lambda *a, **kw: reloads.append(1))
    import pytest
    with pytest.raises(RuntimeError, match="model not loaded"):
        backend.say("Should trigger reload.", lambda _w: None)
    assert reloads == [1]

    # 2. Reload -> moves weights back without disk re-init, calls cuda.synchronize, rebuilds CUDA graphs before warm_up()
    monkeypatch.undo()
    monkeypatch.setitem(sys.modules, "faster_qwen3_tts.predictor_graph", fake_pg_mod)
    monkeypatch.setitem(sys.modules, "faster_qwen3_tts.talker_graph", fake_tg_mod)
    monkeypatch.setattr(torch.cuda, "is_available", lambda: True)
    monkeypatch.setattr(torch.cuda, "synchronize", lambda *_a, **_kw: sync_calls.append(1))
    monkeypatch.setattr(torch.cuda, "empty_cache", lambda: empty_cache_calls.append(1))
    backend.ensure_loaded(background=False)
    assert backend.state == "ready"
    assert backend._warm_in_ram is False
    assert disk_loads == []
    assert warmups == [1]
    assert len(sync_calls) >= 1
    assert backend.fast.predictor_graph is not None
    assert backend.fast.talker_graph is not None
    assert backend.fast.predictor_graph.kwargs["temperature"] == 0.35
    assert any(dev == "cuda:0" and kw.get("non_blocking") is True for dev, kw in mod.moves)

    # 3. Full unload clears RAM objects completely
    backend.unload(full=True)
    assert backend.state == "idle"
    assert backend._warm_in_ram is False
    assert backend.tts is None and backend.fast is None


def test_standalone_service_set_voice_settings_refreshes_cache_and_graphs(tmp_path):
    lex = Path(__file__).resolve().parents[1] / "lexicon.txt"
    cache = PhraseCache(disk_dir=tmp_path / "pc", fingerprint="qwen|ckpt|consistent|1234")
    cache.put(("inc", 0), b"old_consistent_pcm")

    refreshed = []

    class FakeBackend(StubBackend):
        def refresh_sampling_graphs(self):
            refreshed.append(self.consistency)

    backend = FakeBackend()
    backend.ensure_loaded(background=False)
    svc = Service(
        backend,
        LexiconFile(lex),
        cache=cache,
        state_dir=tmp_path,
        consistency="consistent",
        seed=1234,
        cache_fingerprint_fn=lambda c, s: f"qwen|ckpt|{c}|{s}",
    )
    assert svc.cache.get(("inc", 0)) == b"old_consistent_pcm"

    status, payload = svc.set_voice_settings(consistency="deterministic", seed=77)
    assert status == 200 and payload["restarting"] is False
    assert svc.cache.fingerprint == "qwen|ckpt|deterministic|77"
    assert len(svc.cache.lines) == 0
    assert svc.cache.get(("inc", 0)) is None
    assert refreshed == ["deterministic"]


def test_phrase_cache_on_disk_is_keyed_by_preset_and_seed(tmp_path):
    """The worker's phrase cache (as main() builds it, one per process) must never replay a line said
    under another preset or seed: a fresh process with other settings misses it on disk, and going back
    to the first settings finds it again. The preset or seed changed live (/voice-settings on a worker
    alone) re-keys the cache the same way."""
    args = kafka_server.parse_args(["--checkpoint", str(tmp_path / "ckpt"), "--ref-audio", __file__])
    pros = Prosody.for_clone()
    disk = tmp_path / "phrase_cache"
    key = ("pull in three", 0)

    def cache_for(consistency, seed):
        return PhraseCache(disk_dir=disk, fingerprint=kafka_server.build_cache_fingerprint(args, pros, consistency, seed, {}))

    first = cache_for("consistent", 1234)
    first.put(key, b"consistent-1234")
    assert cache_for("consistent", 1234).get(key) == b"consistent-1234"   # a restart with the same settings
    for consistency, seed in (("consistent", 99), ("expressive", 1234), ("deterministic", 1234), ("consistent", -1)):
        fp = kafka_server.build_cache_fingerprint(args, pros, consistency, seed, {})
        assert consistency in fp and str(seed) in fp
        assert cache_for(consistency, seed).get(key) is None, (consistency, seed)
    other = cache_for("expressive", 99)
    other.put(key, b"expressive-99")
    assert cache_for("consistent", 1234).get(key) == b"consistent-1234"
    assert cache_for("expressive", 99).get(key) == b"expressive-99"

    # Live change on a standalone worker: the same fingerprint function, memory cleared, disk re-keyed.
    backend = StubBackend()
    backend.ensure_loaded(background=False)
    svc = Service(backend, LexiconFile(Path(__file__).resolve().parents[1] / "lexicon.txt"),
                  cache=cache_for("consistent", 1234), state_dir=tmp_path / "state", consistency="consistent", seed=1234,
                  cache_fingerprint_fn=lambda c, s: kafka_server.build_cache_fingerprint(args, pros, c, s, {}))
    assert svc.cache.get(key) == b"consistent-1234"
    assert svc.set_voice_settings(seed=99)[0] == 200
    assert svc.cache.get(key) is None
    assert svc.set_voice_settings(consistency="expressive")[0] == 200
    assert svc.cache.get(key) == b"expressive-99"
