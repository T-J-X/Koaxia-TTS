"""A stand-in for Hugging Face (search, model details and files) on 127.0.0.1, for the supervisor tests: either
supervisor is pointed at it (models.HF_ENDPOINT for the Python one, KAFKA_TTS_TEST_HF_ENDPOINT for the Rust one).

`app(path)` answers each request: (status, body) where body is bytes, or a list of byte chunks written one after
the other (a chunk may be a callable, run between chunks, to hold the answer back). `urls` lists what was asked.
"""

from __future__ import annotations

import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import Callable


class FakeHF:
    def __init__(self, app: Callable[[str], tuple]):
        self.app = app
        self.urls: list[str] = []
        outer = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *args):
                pass

            def do_GET(self):
                outer.urls.append(outer.endpoint + self.path)
                status, body = outer.app(self.path)
                chunks = [body] if isinstance(body, bytes) else list(body)
                length = sum(len(c) for c in chunks if isinstance(c, bytes))
                self.send_response(status)
                self.send_header("Content-Type", "application/json" if self.path.startswith("/api/") else "application/octet-stream")
                self.send_header("Content-Length", str(length))
                self.send_header("Connection", "close")
                self.end_headers()
                try:
                    for c in chunks:
                        if callable(c):
                            c()
                        else:
                            self.wfile.write(c)
                            self.wfile.flush()
                except OSError:
                    pass
                self.close_connection = True

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.daemon_threads = True
        self.endpoint = f"http://127.0.0.1:{self.server.server_address[1]}"
        threading.Thread(target=self.server.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True).start()

    def close(self) -> None:
        """Hugging Face unreachable from now on."""
        self.server.shutdown()
        self.server.server_close()
