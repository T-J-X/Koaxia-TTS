"""Kafka's Piper voice in a process of its own, for the supervisor in Rust (Koaxia TTS.exe --server).

Piper and espeak-ng are GPL-3.0: they are never linked into the exe, so the Rust supervisor runs them here and
talks over this process's stdin and stdout. The voice is supervisor.PiperFallback, unchanged: the same load, the
same warm-up line before "ready", the same 24 kHz frames.

    python -m kafkatts.piper_proc --piper piper/en_US-kafka-medium.onnx

stdout carries messages, each a little-endian u32 length and that many bytes:
  * first, one JSON message: {"state": "ready"} or {"state": "error", "error": "..."};
  * then, for each line asked for, its PCM frames exactly as /speak sends them (a length and 16-bit samples),
    a zero length, and one JSON message: {"ok": true, "samples": n}, {"ok": false, "cancelled": true} or
    {"ok": false, "error": "..."}.
stdin carries one JSON object a line: {"id": n, "text": "...", "speed": 1.0, "hurry": false} asks for a line (text
already cleaned by the supervisor; "hurry" when the bridge has waited long for it: PiperFallback.say), {"cancel": n}
stops line n between sentences (the bridge hung up). The process ends when stdin closes.
"""

from __future__ import annotations

import argparse
import json
import logging
import os
import queue
import struct
import sys
import threading

from .launch import die_on_crash
from .pacing import Cancelled
from .supervisor import PiperFallback

log = logging.getLogger("kafkatts")


def message(out, payload: bytes) -> None:
    out.write(struct.pack("<I", len(payload)) + payload)
    out.flush()


def json_message(out, body: dict) -> None:
    message(out, json.dumps(body).encode("utf-8"))


def serve(piper: PiperFallback, inp, out) -> None:
    """Answers lines from `inp` until it closes. Lines are said one at a time, in order."""
    lines: "queue.Queue[dict | None]" = queue.Queue()
    current = {"id": None}
    cancelled = threading.Event()

    def read() -> None:
        for raw in inp:
            try:
                req = json.loads(raw.decode("utf-8"))
            except (ValueError, UnicodeDecodeError):
                continue
            if not isinstance(req, dict):
                continue
            if "cancel" in req:
                if req["cancel"] == current["id"]:
                    cancelled.set()
                continue
            lines.put(req)
        lines.put(None)

    threading.Thread(target=read, name="kafkatts-piper-stdin", daemon=True).start()
    while True:
        req = lines.get()
        if req is None:
            return
        cancelled.clear()
        current["id"] = req.get("id")
        try:
            sent = piper.say(str(req.get("text") or ""), float(req.get("speed") or 1.0),
                             lambda frame: out.write(frame), lambda: not cancelled.is_set(),
                             hurry=bool(req.get("hurry")))
            out.flush()
            message(out, b"")
            json_message(out, {"ok": True, "samples": sent})
        except Cancelled:
            message(out, b"")
            json_message(out, {"ok": False, "cancelled": True})
        except (BrokenPipeError, OSError):
            return  # the supervisor is gone
        except Exception as exc:  # noqa: BLE001 - the supervisor logs it, the caller gets no end frame
            log.exception("a line failed in Piper")
            message(out, b"")
            json_message(out, {"ok": False, "error": f"{type(exc).__name__}: {exc}"})
        finally:
            current["id"] = None


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--piper", required=True, help="Kafka's Piper voice (.onnx)")
    args = p.parse_args(argv)
    logging.basicConfig(level=logging.INFO, stream=sys.stderr, format="%(asctime)s %(levelname)s %(message)s")
    out = os.fdopen(os.dup(1), "wb")
    inp = os.fdopen(os.dup(0), "rb")
    # Nothing else may write to the frames: what Python code and native libraries print goes to stderr.
    os.dup2(2, 1)
    sys.stdout = sys.stderr
    die_on_crash()
    piper = PiperFallback(args.piper)
    piper.load()
    if piper.state != "ready":
        json_message(out, {"state": "error", "error": piper.error or "the Piper voice did not load"})
        return 1
    json_message(out, {"state": "ready"})
    serve(piper, inp, out)
    return 0


if __name__ == "__main__":
    sys.exit(main())
