"""Who may talk to the two local HTTP servers.

The supervisor (127.0.0.1:41729) and the model worker behind it listen on loopback only, but any
web page open in a browser on the same PC can still send them requests. A page cannot read a reply
without CORS, yet a plain form POST still arrives and runs. So:

* A request whose Host header is not a loopback name is refused. A DNS-rebinding page sends its
  own host name, even when that name resolves to 127.0.0.1.
* A request from a browser (one that carries Origin or Sec-Fetch-* headers) may only read
  /health, which the Setup Guide polls over file://. It then gets only the fields the guide shows:
  never the last chat line, process ids or file paths.
* Every POST must say Content-Type: application/json. A browser cannot send that to another site
  without a CORS preflight, and these servers never grant one.
* Refusals are logged at most once a minute, so a page that keeps trying cannot flood server.log.

The Rust bridge, Koaxia TTS (the app), Kafka Doctor and the supervisor itself send JSON with
a loopback Host and no Origin, so none of them is affected.
"""
from __future__ import annotations

import re
import threading
import time
from typing import Mapping, Optional

LOOPBACK_NAMES = frozenset({"127.0.0.1", "localhost", "::1"})

# What a web page may read from /health: what install/tutorial.html shows, nothing more.
PAGE_HEALTH_FIELDS = (
    "state", "voice", "backend", "error", "speed",
    "lines", "lines_by_voice", "loading_s", "last_load_s",
)

# The one route a browser may use.
PAGE_ROUTES = frozenset({"/health"})

# A file path in an error a page may read: a drive or UNC path runs to the next quote, bracket or line
# end (it can hold spaces, as in C:\Users\First Last\...); a POSIX one to the next space.
_PATHS = re.compile(r"""(?:(?<!\w)[A-Za-z]:|\\\\[^\\\s'"]+)[\\/][^'"\r\n)\]>]*"""
                    r"""|(?<![\w.:/])/[\w.\-]+/[^'"\s)\]>]*""")

LOG_EVERY_S = 60.0
_log_lock = threading.Lock()
_logged_at: Optional[float] = None
_held_back = 0


def is_loopback_host(host: Optional[str]) -> bool:
    """Whether a Host header names this PC. No Host at all (HTTP/1.0) never comes from a browser."""
    if host is None:
        return True
    value = host.strip().lower()
    if value.startswith("["):
        end = value.find("]")
        if end == -1:
            return False
        name, rest = value[1:end], value[end + 1:]
        if rest and not (rest.startswith(":") and rest[1:].isdigit()):
            return False
    else:
        name, sep, port = value.partition(":")
        if sep and not port.isdigit():
            return False
    return name in LOOPBACK_NAMES


def from_browser(headers: Mapping[str, str]) -> bool:
    """Browsers add Origin to every POST and to cross-site fetches, and Sec-Fetch-* to everything
    they send to localhost. Nothing of ours sends either."""
    return any(headers.get(name) is not None
               for name in ("Origin", "Sec-Fetch-Site", "Sec-Fetch-Mode", "Sec-Fetch-Dest"))


def refusal(method: str, route: str, headers: Mapping[str, str]) -> Optional[tuple[int, str]]:
    """(status, reason) when the request must be turned away, else None."""
    if not is_loopback_host(headers.get("Host")):
        return 403, "this server answers only requests addressed to 127.0.0.1"
    if from_browser(headers) and not (method == "GET" and route in PAGE_ROUTES):
        return 403, "web pages may only read /health"
    if method == "POST":
        ctype = (headers.get("Content-Type") or "").split(";", 1)[0].strip().lower()
        if ctype != "application/json":
            return 415, "send the body as Content-Type: application/json"
    return None


def without_paths(text: str) -> str:
    """`text` with every file path replaced, so a page cannot read the Windows user name in it."""
    return _PATHS.sub("<path>", text)


def refusal_to_log(now: Optional[float] = None) -> Optional[int]:
    """None when this refusal goes unlogged (one was logged under LOG_EVERY_S ago); otherwise how
    many went unlogged since the last one that was."""
    global _logged_at, _held_back
    now = time.monotonic() if now is None else now
    with _log_lock:
        if _logged_at is not None and now - _logged_at < LOG_EVERY_S:
            _held_back += 1
            return None
        held, _logged_at, _held_back = _held_back, now, 0
        return held


def health_for_page(health: Mapping[str, object]) -> dict:
    """The /health a web page gets: the guide's fields, with no file paths in the error."""
    page = {key: health[key] for key in PAGE_HEALTH_FIELDS if key in health}
    if isinstance(page.get("error"), str):
        page["error"] = without_paths(page["error"])
    return page
