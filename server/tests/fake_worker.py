"""A stand-in model worker for the supervisor tests, started by either supervisor (Python or Rust) as its worker:
it takes the worker's command line (--worker, --port, --parent-pid and whatever else) and acts as
KAFKA_TTS_FAKE_WORKER says:

  exit:<code>      exits at once with that code ("pass" is exit:0)
  stalled:<s>      ready; a line gets its 200 at once and its audio only after <s> seconds
  reset            ready; a line's connection is reset as soon as it arrives (a worker killed a moment ago)
  one-line         ready; says one short line, then exits
  record:<file>    ready; says each line, and adds its request body (JSON) to <file>, one per line
"""

from __future__ import annotations

import json
import os
import socket
import struct
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

MODE = os.environ.get("KAFKA_TTS_FAKE_WORKER", "pass")


def port_from(argv: list[str]) -> int:
    for i, arg in enumerate(argv):
        if arg == "--port" and i + 1 < len(argv):
            return int(argv[i + 1])
        if arg.startswith("--port="):
            return int(arg.split("=", 1)[1])
    raise SystemExit("no --port")


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def do_GET(self):
        body = json.dumps({"state": "ready", "error": None, "backend": "fake"}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)
        self.close_connection = True

    def do_POST(self):
        if MODE == "reset":
            # SO_LINGER 0: the close is a reset, before anything is read or answered
            self.connection.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("HH" if sys.platform == "win32" else "ii", 1, 0))
            self.connection.close()
            self.close_connection = True
            return
        body = self.rfile.read(int(self.headers.get("Content-Length", "0")))
        if MODE.startswith("record:"):
            with open(MODE.split(":", 1)[1], "a", encoding="utf-8") as f:
                f.write(body.decode("utf-8") + "\n")
        self.send_response(200)
        self.send_header("Content-Type", "application/x-kafka-pcm")
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.flush()
        if MODE.startswith("stalled:"):
            time.sleep(float(MODE.split(":", 1)[1]))
        try:
            self.wfile.write(struct.pack("<I", 4800) + b"\0" * 4800 + struct.pack("<I", 0))
            self.wfile.flush()
        except OSError:
            pass
        self.close_connection = True
        if MODE == "one-line":
            threading.Timer(0.3, lambda: os._exit(0)).start()


def watch_the_supervisor(argv: list[str]) -> None:
    """Ends this process when the supervisor that started it is gone (the real worker does the same)."""
    sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    from kafkatts.supervisor import watch_parent

    for i, arg in enumerate(argv):
        if arg == "--parent-pid" and i + 1 < len(argv):
            watch_parent(int(argv[i + 1]), lambda: os._exit(4), interval=0.5)


def main() -> int:
    if MODE == "pass":
        return 0
    if MODE.startswith("exit:"):
        return int(MODE.split(":", 1)[1])
    watch_the_supervisor(sys.argv[1:])
    server = ThreadingHTTPServer(("127.0.0.1", port_from(sys.argv[1:])), Handler)
    server.daemon_threads = True
    server.serve_forever(poll_interval=0.05)
    return 0


if __name__ == "__main__":
    sys.exit(main())
