"""A stand-in for the voice server, for the app's lifecycle test on Windows CI (lifecycle.ps1).

Named kafka_server.py so that the app finds it by command line as it finds the real one. It answers
GET /health on 127.0.0.1:--port, writes what it is to --info (its pid, its Python prefix, and the pid of a
child it starts), and starts one child of its own in a job that ends the child with it: the supervisor's
own KillWithMe class, read from server/kafkatts/supervisor.py, so the test shows that the app's job and the
supervisor's job nest and that nothing is left when the app ends.
"""

from __future__ import annotations

import argparse
import ast
import json
import logging
import os
import subprocess
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parents[4]
SUPERVISOR = ROOT / "server" / "kafkatts" / "supervisor.py"


def kill_with_me_class():
    """The KillWithMe class from supervisor.py, without importing the supervisor (it needs numpy)."""
    tree = ast.parse(SUPERVISOR.read_text(encoding="utf-8"))
    node = next(n for n in tree.body if isinstance(n, ast.ClassDef) and n.name == "KillWithMe")
    scope = {"sys": sys, "subprocess": subprocess, "log": logging.getLogger("stub")}
    exec(compile(ast.Module(body=[node], type_ignores=[]), str(SUPERVISOR), "exec"), scope)  # noqa: S102 - our own file
    return scope["KillWithMe"]


class Health(BaseHTTPRequestHandler):
    def do_GET(self):  # noqa: N802 - the http.server name
        if self.path.split("?")[0] != "/health":
            self.send_error(404)
            return
        body = json.dumps({"state": "ready", "voice": "qwen", "model_name": "Stub", "lines": 0}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):  # noqa: N802
        length = int(self.headers.get("Content-Length") or 0)
        self.rfile.read(length)
        body = b"{}"
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):  # pythonw has no console
        pass


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int, required=True)
    parser.add_argument("--info", required=True)
    args = parser.parse_args()

    server = ThreadingHTTPServer(("127.0.0.1", args.port), Health)
    flags = 0x08000000 if sys.platform == "win32" else 0  # CREATE_NO_WINDOW
    child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(900)"], creationflags=flags)
    job = kill_with_me_class()()
    job.add(child)
    info = {
        "pid": os.getpid(),
        "child": child.pid,
        "child_in_job": job.job is not None,
        "prefix": sys.prefix,
        "base_prefix": sys.base_prefix,
        "executable": sys.executable,
        "supervisor": os.environ.get("KAFKA_TTS_SUPERVISOR"),  # "python" when the Rust one has just failed
    }
    tmp = args.info + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(info, f)
    os.replace(tmp, args.info)
    server.serve_forever()


if __name__ == "__main__":
    main()
