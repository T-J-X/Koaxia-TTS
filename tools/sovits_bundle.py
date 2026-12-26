"""The starter pack for the owner's PC as one folder: `sovits-say.exe`, two builds of ONNX Runtime, the public voice, the
export with a Python of its own, and the scripts that run it all (`SCRIPTS`; `tools/sovits_pack.ps1` is the start).

    python tools/sovits_bundle.py --model <onnx folder> --exe <sovits-say.exe> --directml <wheel> --cuda <wheel>
                                  --vc-runtime <folder> --python <folder> --public <folder> --made-from <commit>
                                  --out <folder> [--torch-files <url or wheel>]

The `sovits` workflow makes it from the public weights only and uploads it as the artifact `koaxia-starter-pack`.
`--python` is a Python for Windows with the export's packages in it, `--public` what tools/fetch_sovits_weights.py wrote.
`--torch-files` checks, without downloading it, that the kit's PyTorch wheel has every CUDA library the CUDA build of
ONNX Runtime asks for: they are not in the bundle, the player's installed kit has them. The bundle's `files.txt` lists
every file with its size, and the script checks that before it starts.
"""

from __future__ import annotations

import argparse
import io
import shutil
import struct
import sys
import urllib.request
import zipfile
from pathlib import Path

TOOLS = Path(__file__).resolve().parent
LINES = TOOLS.parent / "app" / "sovits" / "tests" / "data" / "lines.txt"
# What speaking needs of an export. Not the graphs that encode a clip.
VOICE = ("sovits-onnx.json", "voice.json", "t2s_int8.onnx", "vits_latent.onnx", "vits_sound.onnx",
         "t2s_start_fp16.onnx", "t2s_step_fp16.onnx", "vits_latent_fp16.onnx", "vits_sound_fp16.onnx")
RUNTIMES = {
    "directml": ("onnxruntime.dll", "DirectML.dll"),
    "cuda": ("onnxruntime.dll", "onnxruntime_providers_shared.dll", "onnxruntime_providers_cuda.dll"),
}
# What makes the player's own voice: the export with its own Python, and what it reads that is public.
SCRIPTS = {"sovits_pack.ps1": "start.ps1", "sovits_speed_test.ps1": "speed-test.ps1", "sovits_pack_common.ps1": "common.ps1",
           "export_sovits_onnx.py": "export/export_sovits_onnx.py", "sovits_arch.py": "export/sovits_arch.py"}
START = '@powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0start.ps1"\r\n@if errorlevel 1 pause\r\n'
PUBLIC = ("GPT_SoVITS/text", "GPT_SoVITS/pretrained_models/chinese-hubert-base", "GPT_SoVITS/pretrained_models/sv")
# Nothing of these is needed to run it: names with a dot in front (an artifact leaves them out by itself), headers, link
# libraries, the packages' own tests, what installs packages or Python itself, windows (Tk), and numba's threads on two
# libraries that are not here.
UNUSED = (".*", "*.lib", "*.pyi", "__pycache__", "include", "tests", "test", "testing_data", "pip", "pip-*", "setuptools*", "Scripts", "Doc",
          "libs", "tbbpool*", "omppool*", "python-3*.exe", "_tkinter*", "tk8*", "tcl8*", "tcl", "idlelib", "ensurepip", "tkinter", "turtledemo")
# Where the player's download is unpacked, a path may be about 90 long already, and Windows stops at 260.
LONGEST_PATH = 165
# Microsoft's C++ runtime, beside the exe, each ONNX Runtime and the pack's Python: a library that is loaded by its path
# finds its own folder first, and not the exe's. Windows may have none, or an older one, which these builds crash with.
VC_RUNTIME = ("msvcp140.dll", "msvcp140_1.dll", "msvcp140_atomic_wait.dll", "vcruntime140.dll", "vcruntime140_1.dll",
              "vcruntime140_threads.dll")
# What every Windows 10 and 11 has. Any other library that something in the pack asks for has to be in the pack.
WINDOWS = {f"{name}.dll" for name in (
    "advapi32 bcrypt bcryptprimitives cabinet cfgmgr32 combase comctl32 comdlg32 crypt32 d3d12 dbghelp dnsapi dwmapi dxgi gdi32 "
    "imagehlp imm32 iphlpapi kernel32 kernelbase msi msvcrt mswsock ncrypt netapi32 ntdll ole32 oleaut32 pdh powrprof propsys psapi "
    "rpcrt4 secur32 setupapi shell32 shlwapi ucrtbase user32 userenv uxtheme version winhttp winmm wintrust ws2_32").split()}
CUDA_PROVIDER = "onnxruntime_providers_cuda.dll"
TORCH_LIB = "torch/lib/"

NOTICE = """What is in this folder, and whose it is

sovits-say.exe            Koaxia TTS's own test program. In it: ort, rustfft, regex, serde, windows-rs (MIT or Apache-2.0)
voice/                    GPT-SoVITS v2 Pro's public weights (RVC-Boss and lj1995, MIT) as ONNX, with CMUdict (BSD-2-Clause)
                          and the data of g2p_en and wordsegment (Apache-2.0 and MIT)
python/                   Python (PSF licence) with PyTorch and torchaudio (BSD-3-Clause), transformers, ONNX, g2p_en and
                          others; each has its licence in its .dist-info folder
export/                   Koaxia TTS's own export of a GPT-SoVITS voice
public/                   GPT-SoVITS's symbol table and dictionaries (RVC-Boss, MIT), chinese-hubert-base (TencentGameMate, MIT)
                          and the speaker model ERes2NetV2 (3D-Speaker, Apache-2.0)
directml/, cuda/          ONNX Runtime (Microsoft, MIT; ThirdPartyNotices.txt beside it). DirectML.dll is under
                          Microsoft's own licence for the DirectML package
msvcp140*.dll, vcruntime140*.dll too   Microsoft Visual C++ runtime, redistributed under its terms
"""


def imports(dll: bytes) -> list[str]:
    """The DLLs a 64-bit DLL or exe names in its import table, in small letters."""
    pe = struct.unpack_from("<I", dll, 0x3C)[0]
    if dll[:2] != b"MZ" or dll[pe:pe + 4] != b"PE\0\0" or struct.unpack_from("<H", dll, pe + 24)[0] != 0x20B:
        raise ValueError("not a 64-bit Windows library")
    sections, optional = struct.unpack_from("<H", dll, pe + 6)[0], struct.unpack_from("<H", dll, pe + 20)[0]
    table = [struct.unpack_from("<4I", dll, pe + 24 + optional + 40 * i + 8) for i in range(sections)]

    def at(rva: int) -> int:
        for size, start, raw_size, raw in table:
            if start <= rva < start + max(size, raw_size):
                return rva - start + raw
        raise ValueError("a broken import table")

    first, names = struct.unpack_from("<I", dll, pe + 24 + 112 + 8)[0], []
    if not first:
        return names
    entry = at(first)
    while (name := struct.unpack_from("<5I", dll, entry)[3]) != 0:
        start = at(name)
        names.append(dll[start:dll.index(b"\0", start)].decode("ascii").lower())
        entry += 20
    return names


class Remote(io.RawIOBase):
    """A file on a web server, read in pieces: enough for `zipfile` to list a wheel of 3 GB without downloading it."""

    def __init__(self, url: str):
        self.url, self.place = url, 0
        with urllib.request.urlopen(urllib.request.Request(url, method="HEAD"), timeout=60) as answer:
            self.size = int(answer.headers["Content-Length"])

    def seekable(self) -> bool:
        return True

    def readable(self) -> bool:
        return True

    def tell(self) -> int:
        return self.place

    def seek(self, offset: int, whence: int = 0) -> int:
        self.place = offset + {0: 0, 1: self.place, 2: self.size}[whence]
        return self.place

    def readinto(self, buffer) -> int:
        end = min(self.place + len(buffer), self.size)
        if end <= self.place:
            return 0
        ask = urllib.request.Request(self.url, headers={"Range": f"bytes={self.place}-{end - 1}"})
        with urllib.request.urlopen(ask, timeout=60) as answer:
            if answer.status != 206:
                raise OSError("the server sends whole files only")
            data = answer.read()
        buffer[:len(data)] = data
        self.place += len(data)
        return len(data)


def torch_has(wheel: str, wanted: list[str]) -> list[str]:
    """Those of `wanted` that the wheel (a path or an address) does not have beside its other libraries."""
    source = io.BufferedReader(Remote(wheel), 1 << 20) if "://" in wheel else wheel
    with zipfile.ZipFile(source) as z:
        there = {n.removeprefix(TORCH_LIB).lower() for n in z.namelist() if n.startswith(TORCH_LIB)}
    return [name for name in wanted if name not in there]


def runtime(wheel: Path, names: tuple[str, ...], out: Path) -> None:
    out.mkdir()
    with zipfile.ZipFile(wheel) as z:
        for name in names:
            (out / name).write_bytes(z.read(f"onnxruntime/capi/{name}"))
        (out / "ThirdPartyNotices.txt").write_bytes(z.read("onnxruntime/ThirdPartyNotices.txt"))


def copy_python(source: Path, out: Path) -> str:
    """The Python of `source` with its packages, without what `UNUSED` names. It finds its own packages only: not those of
    another Python on the PC, whatever the registry and the environment say."""
    # numpy, torch and others import their own `testing`, so only whole folders called test or tests go, and torch's stay.
    unused = shutil.ignore_patterns(*UNUSED)

    def skip(folder: str, names: list[str]) -> set[str]:
        keep = {"test", "tests", "testing_data"} if "torch" in Path(folder).parts else set()
        return unused(folder, names) - keep

    shutil.copytree(source, out, ignore=skip)
    version = "".join(sorted(p.stem for p in source.glob("python3[0-9]*.dll"))[:1])
    if not version:
        raise SystemExit(f"{source} is not a Python for Windows")
    (out / f"{version}._pth").write_text("Lib\nDLLs\nLib\\site-packages\n", encoding="ascii", newline="\n")
    return version


def build(args: argparse.Namespace) -> list[str]:
    """Fills `args.out`; what is wrong comes back as a list, empty when the bundle is good."""
    out: Path = args.out
    if out.exists():
        return [f"{out} is there already"]
    text_files = [p.name for p in sorted(args.model.iterdir()) if p.suffix not in {".onnx", ".json", ".data"}]
    missing = [n for n in VOICE if not (args.model / n).is_file()]
    missing += [n for n in VC_RUNTIME if not (args.vc_runtime / n).is_file()]
    if missing or not text_files:
        return [f"missing: {', '.join(missing) or 'the front end data of the voice'}"]
    (out / "voice").mkdir(parents=True)
    for name in (*VOICE, *text_files):
        shutil.copyfile(args.model / name, out / "voice" / name)
    runtime(args.directml, RUNTIMES["directml"], out / "directml")
    runtime(args.cuda, RUNTIMES["cuda"], out / "cuda")
    print("Python:", copy_python(args.python, out / "python"))
    for folder in PUBLIC:
        shutil.copytree(args.public / folder, out / "public" / folder)
    for folder in (".", *RUNTIMES, "python"):
        for name in VC_RUNTIME:
            shutil.copyfile(args.vc_runtime / name, out / folder / name)
    shutil.copyfile(args.exe, out / "sovits-say.exe")
    (out / "export").mkdir()
    for name, to in SCRIPTS.items():
        shutil.copyfile(TOOLS / name, out / to)
    (out / "start.cmd").write_text(START, encoding="ascii", newline="")
    shutil.copyfile(LINES, out / "lines.txt")
    (out / "made-from.txt").write_text(args.made_from + "\n", encoding="ascii", newline="\n")
    (out / "NOTICE.txt").write_text(NOTICE, encoding="ascii", newline="\n")
    files = sorted(p for p in out.rglob("*") if p.is_file())
    listing = [f"{p.stat().st_size} {p.relative_to(out).as_posix()}" for p in files]
    (out / "files.txt").write_text("\n".join(listing) + "\n", encoding="ascii", newline="\n")

    long = max((p.relative_to(out).as_posix() for p in files), key=len)
    problems = [f"a path of {len(long)}: {long}"] if len(long) > LONGEST_PATH else []
    programs = [p for p in files if p.suffix.lower() in (".dll", ".pyd", ".exe")]
    there = {p.name.lower() for p in programs} | WINDOWS
    for program in programs:
        try:
            asks = imports(program.read_bytes())
        except (ValueError, struct.error) as e:
            problems.append(f"{program.relative_to(out).as_posix()}: {e}")
            continue
        others = [n for n in asks if n not in there and not n.startswith(("api-ms-win-", "ext-ms-"))]
        # The CUDA provider is the one that takes files from elsewhere: the installed kit's PyTorch.
        if program.name == CUDA_PROVIDER:
            if args.torch_files:
                absent = torch_has(args.torch_files, others)
                print(f"CUDA files asked for: {', '.join(others)}; PyTorch lacks: {', '.join(absent) or 'none'}")
                problems += [f"the kit's PyTorch has no {n}" for n in absent]
        elif others:
            problems.append(f"{program.relative_to(out).as_posix()} needs {', '.join(others)}")
    print(f"{len(programs)} programs and libraries, and what each asks for")
    return problems


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for name in ("--model", "--exe", "--directml", "--cuda", "--vc-runtime", "--python", "--public", "--out"):
        p.add_argument(name, type=Path, required=True)
    p.add_argument("--made-from", required=True)
    p.add_argument("--torch-files")
    args = p.parse_args(argv)
    problems = build(args)
    for problem in problems:
        print(f"problem: {problem}", file=sys.stderr)
    if not problems:
        size = sum(f.stat().st_size for f in args.out.rglob("*") if f.is_file())
        print(f"{args.out}: {size / 1e6:.0f} MB")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
