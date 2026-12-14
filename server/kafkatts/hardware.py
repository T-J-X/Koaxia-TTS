"""Local PC hardware detection (GPU, VRAM, CPU, RAM, disk) without importing PyTorch.

Runs inside the lightweight Supervisor process as well as standalone diagnostics, so it MUST NOT
import `torch` (which pulls in CUDA DLLs and increases startup time/VRAM overhead).
"""

from __future__ import annotations

import json
import os
import platform
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Any, Optional


def default_models_dir() -> Path:
    base = os.environ.get("LOCALAPPDATA") or os.path.expanduser("~/.local/state")
    return Path(base) / "KafkaTTS" / "models"


def _subprocess_flags() -> int:
    return 0x08000000 if sys.platform == "win32" else 0  # CREATE_NO_WINDOW


def _parse_mib_to_gb(raw: str) -> float:
    text = (raw or "").strip()
    if not text or "n/a" in text.lower():
        return 0.0
    try:
        return round(max(0.0, float(text)) / 1024.0, 2)
    except ValueError:
        return 0.0


def _detect_gpu_nvidia_smi() -> Optional[dict[str, Any]]:
    try:
        proc = subprocess.run(
            [
                "nvidia-smi",
                "--query-gpu=name,memory.total,memory.free,driver_version",
                "--format=csv,noheader,nounits",
            ],
            capture_output=True,
            text=True,
            timeout=5,
            creationflags=_subprocess_flags(),
        )
    except (OSError, subprocess.SubprocessError):
        return None
    if proc.returncode != 0 or not proc.stdout.strip():
        return None

    gpus: list[dict[str, Any]] = []
    for line in proc.stdout.splitlines():
        line = line.strip()
        if not line:
            continue
        parts = [p.strip() for p in line.split(",")]
        if len(parts) < 4:
            continue
        name, mem_total, mem_free, driver = parts[0], parts[1], parts[2], parts[3]
        gpus.append({
            "name": name or "NVIDIA GPU",
            "vram_total_gb": _parse_mib_to_gb(mem_total),
            "vram_free_gb": _parse_mib_to_gb(mem_free),
            "cuda_available": True,
            "driver": driver,
        })
    if not gpus:
        return None
    primary = max(gpus, key=lambda g: g["vram_total_gb"])
    primary["count"] = len(gpus)
    return primary


def _detect_gpu_wmi() -> Optional[dict[str, Any]]:
    if sys.platform != "win32":
        return None
    cmd = (
        "Get-CimInstance Win32_VideoController | "
        "Select-Object Name,AdapterRAM,DriverVersion | ConvertTo-Json -Compress"
    )
    try:
        proc = subprocess.run(
            ["powershell", "-NoProfile", "-NonInteractive", "-Command", cmd],
            capture_output=True,
            text=True,
            timeout=5,
            creationflags=_subprocess_flags(),
        )
    except (OSError, subprocess.SubprocessError):
        return None
    if proc.returncode != 0 or not proc.stdout.strip():
        return None
    try:
        raw = json.loads(proc.stdout)
    except ValueError:
        return None
    items = raw if isinstance(raw, list) else ([raw] if isinstance(raw, dict) else [])
    gpus: list[dict[str, Any]] = []
    for item in items:
        if not isinstance(item, dict):
            continue
        name = str(item.get("Name") or "").strip()
        if not name:
            continue
        try:
            ram_bytes = int(item.get("AdapterRAM") or 0)
        except (TypeError, ValueError):
            ram_bytes = 0
        gpus.append({
            "name": name,
            "vram_total_gb": round(max(0, ram_bytes) / (1024 ** 3), 2),
            "vram_free_gb": 0.0,
            "cuda_available": False,
            "driver": str(item.get("DriverVersion") or "").strip(),
        })
    if not gpus:
        return None
    # Prefer non-Microsoft Basic Display Adapter if a real GPU exists
    real = [g for g in gpus if "basic display" not in g["name"].lower() and "virtual" not in g["name"].lower()]
    pool = real or gpus
    primary = max(pool, key=lambda g: g["vram_total_gb"])
    primary["count"] = len(gpus)
    return primary


def detect_gpu() -> dict[str, Any]:
    gpu = _detect_gpu_nvidia_smi()
    if gpu is not None:
        return gpu
    gpu = _detect_gpu_wmi()
    if gpu is not None:
        return gpu
    return {
        "name": "None / Unknown",
        "vram_total_gb": 0.0,
        "vram_free_gb": 0.0,
        "cuda_available": False,
        "driver": "",
        "count": 0,
    }


def _cpu_name_from_proc_cpuinfo(path: str = "/proc/cpuinfo") -> str:
    try:
        with open(path, "r", encoding="utf-8", errors="replace") as fh:
            for line in fh:
                key, sep, value = line.partition(":")
                if sep and key.strip().lower() in ("model name", "hardware", "processor") and value.strip():
                    if key.strip().lower() == "processor" and value.strip().isdigit():
                        continue  # "processor : 0" is an index, not a name
                    return value.strip()
    except OSError:
        pass
    return ""


def detect_cpu() -> dict[str, Any]:
    # Never call platform.processor(): on Linux and macOS it spawns `uname -p` (a child process on
    # every /hardware request, and it returns only the architecture anyway). The registry on Windows
    # and /proc/cpuinfo elsewhere give the marketing name without starting a process.
    name = ""
    if sys.platform == "win32":
        try:
            import winreg

            with winreg.OpenKey(
                winreg.HKEY_LOCAL_MACHINE,
                r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
            ) as key:
                val, _ = winreg.QueryValueEx(key, "ProcessorNameString")
                name = " ".join(str(val).split())
        except (ImportError, OSError):
            name = ""
    else:
        name = " ".join(_cpu_name_from_proc_cpuinfo().split())
    if not name:
        name = " ".join((platform.machine() or "Unknown CPU").split())

    logical = os.cpu_count() or 1
    physical = None
    try:
        import psutil

        physical = psutil.cpu_count(logical=False)
        logical = psutil.cpu_count(logical=True) or logical
    except Exception:  # noqa: BLE001
        physical = None
    return {
        "name": name,
        "physical_cores": int(physical or logical),
        "logical_threads": int(logical),
    }


def _ram_via_ctypes() -> Optional[dict[str, float]]:
    if sys.platform != "win32":
        return None
    try:
        import ctypes

        class MemoryStatusEx(ctypes.Structure):
            _fields_ = [
                ("dwLength", ctypes.c_ulong),
                ("dwMemoryLoad", ctypes.c_ulong),
                ("ullTotalPhys", ctypes.c_ulonglong),
                ("ullAvailPhys", ctypes.c_ulonglong),
                ("ullTotalPageFile", ctypes.c_ulonglong),
                ("ullAvailPageFile", ctypes.c_ulonglong),
                ("ullTotalVirtual", ctypes.c_ulonglong),
                ("ullAvailVirtual", ctypes.c_ulonglong),
                ("ullAvailExtendedVirtual", ctypes.c_ulonglong),
            ]

        stat = MemoryStatusEx()
        stat.dwLength = ctypes.sizeof(MemoryStatusEx)
        if not ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(stat)):
            return None
        return {
            "total_gb": round(stat.ullTotalPhys / (1024 ** 3), 2),
            "available_gb": round(stat.ullAvailPhys / (1024 ** 3), 2),
        }
    except Exception:  # noqa: BLE001
        return None


def detect_ram() -> dict[str, float]:
    try:
        import psutil

        vm = psutil.virtual_memory()
        return {
            "total_gb": round(vm.total / (1024 ** 3), 2),
            "available_gb": round(vm.available / (1024 ** 3), 2),
        }
    except Exception:  # noqa: BLE001
        pass
    via_win32 = _ram_via_ctypes()
    if via_win32 is not None:
        return via_win32
    via_proc = _ram_via_proc_meminfo()
    if via_proc is not None:
        return via_proc
    return {"total_gb": 0.0, "available_gb": 0.0}


def _ram_via_proc_meminfo(path: str = "/proc/meminfo") -> Optional[dict[str, float]]:
    # Linux without psutil (test machines, containers): the kernel's own numbers, in kB
    try:
        fields = {}
        with open(path, encoding="ascii", errors="replace") as fh:
            for line in fh:
                name, _, rest = line.partition(":")
                parts = rest.split()
                if parts and parts[0].isdigit():
                    fields[name.strip()] = int(parts[0]) * 1024
        total = fields.get("MemTotal")
        if not total:
            return None
        available = fields.get("MemAvailable", fields.get("MemFree", 0))
        return {"total_gb": round(total / (1024 ** 3), 2), "available_gb": round(available / (1024 ** 3), 2)}
    except OSError:
        return None


def detect_disk_free_gb(models_dir: Optional[Path] = None) -> float:
    probe = Path(models_dir) if models_dir is not None else default_models_dir()
    try:
        probe = probe.resolve()
    except OSError:
        pass
    while not probe.exists() and probe.parent != probe:
        probe = probe.parent
    try:
        usage = shutil.disk_usage(probe)
        return round(usage.free / (1024 ** 3), 2)
    except OSError:
        return 0.0


def detect_hardware(models_dir: Optional[Path] = None) -> dict[str, Any]:
    return {
        "gpu": detect_gpu(),
        "cpu": detect_cpu(),
        "ram": detect_ram(),
        "disk_free_gb": detect_disk_free_gb(models_dir),
    }


__all__ = [
    "default_models_dir",
    "detect_cpu",
    "detect_disk_free_gb",
    "detect_gpu",
    "detect_hardware",
    "detect_ram",
]
