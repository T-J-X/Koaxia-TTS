"""How the server's processes are started and when they must not start.

Koaxia TTS is one app (Voice Studio, install/helper-ui.ps1, with its tray icon). Quit in the app stops the
server and leaves a marker, app-quit.flag, next to the logs: until the app is opened again (it removes the marker
and starts the server), a server started any other way (the voice's start-server.cmd when WoW speaks, the
scheduled task) sees the marker and exits at once. install/common.ps1 (Set-AppQuitFlag) and start-server.cmd
use the same name.

A venv's Scripts\\pythonw.exe on Windows is a small launcher that starts the base interpreter and waits for it:
every Python process started through it shows twice in Task Manager. The worker is started on the base
interpreter directly, with __PYVENV_LAUNCHER__ naming the venv's executable, which is how CPython's own
multiprocessing does it on Windows (Lib/multiprocessing/popen_spawn_win32.py): the base interpreter then runs
as that venv (its sys.prefix and site-packages).
"""

from __future__ import annotations

import ntpath
import os
import sys
from pathlib import Path
from typing import Callable, Optional

QUIT_FLAG_NAME = "app-quit.flag"


def quit_flag_path(state_dir: Path) -> Path:
    return Path(state_dir) / QUIT_FLAG_NAME


def app_quit_requested(state_dir: Path) -> bool:
    """True after Quit in the app, until the app is opened again."""
    try:
        return quit_flag_path(state_dir).is_file()
    except OSError:
        return False


def die_on_crash() -> None:
    """A native crash (a CUDA or driver DLL, onnxruntime) ends the process at once, so that whoever waits for it sees
    it end and starts a fresh one: Windows Error Reporting would otherwise keep it alive behind a "Python has stopped
    working" box that a fullscreen game hides, a server still holding its port. Where it crashed goes to stderr,
    which is the process's console file."""
    if sys.platform == "win32":
        try:
            import ctypes
            sem_failcriticalerrors, sem_nogpfaulterrorbox = 0x0001, 0x0002
            ctypes.windll.kernel32.SetErrorMode(sem_failcriticalerrors | sem_nogpfaulterrorbox)
        except Exception:  # noqa: BLE001
            pass
    try:
        import faulthandler
        faulthandler.enable(file=sys.stderr)
    except Exception:  # noqa: BLE001 - a stream without a file descriptor
        pass


def _same_path(a: str, b: str) -> bool:
    return ntpath.normcase(ntpath.normpath(a)) == ntpath.normcase(ntpath.normpath(b))


def direct_python(command: list[str], *, platform: Optional[str] = None, executable: Optional[str] = None,
                  base_executable: Optional[str] = None, environ: Optional[dict] = None,
                  exists: Callable[[str], bool] = os.path.isfile) -> tuple[list[str], Optional[dict]]:
    """`command` (whose first item is this interpreter) and the environment to start it with, so that on Windows
    a venv's launcher is skipped. Elsewhere, or outside a venv, or when the base interpreter cannot be found, the
    command is returned unchanged with env None (inherit)."""
    platform = sys.platform if platform is None else platform
    executable = sys.executable if executable is None else executable
    base_executable = getattr(sys, "_base_executable", "") if base_executable is None else base_executable
    if platform != "win32" or not command or not executable or not base_executable:
        return list(command), None
    if not _same_path(command[0], executable) or _same_path(base_executable, executable):
        return list(command), None
    # The same kind of interpreter as this one (pythonw.exe: no console window), from the base installation
    candidates = [ntpath.join(ntpath.dirname(base_executable), ntpath.basename(executable)), base_executable]
    base = next((c for c in candidates if exists(c)), None)
    if base is None:
        return list(command), None
    env = dict(os.environ if environ is None else environ)
    env["__PYVENV_LAUNCHER__"] = executable
    return [base] + list(command[1:]), env
