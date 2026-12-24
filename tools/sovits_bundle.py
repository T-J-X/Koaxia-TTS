"""The speed test for the owner's PC as one folder: `sovits-say.exe`, two builds of ONNX Runtime, the public voice and
the script that runs it all (`tools/sovits_speed_test.ps1`).

    python tools/sovits_bundle.py --model <onnx folder> --exe <sovits-say.exe> --directml <wheel> --cuda <wheel>
                                  --vc-runtime <folder> --made-from <commit> --out <folder> [--torch-files <url or wheel>]

The `sovits` workflow makes it from the public weights only and uploads it as the artifact `koaxia-speed-test`.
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
VOICE = ("sovits-onnx.json", "voice.json", "t2s.onnx", "t2s_int8.onnx", "vits.onnx")
RUNTIMES = {
    "directml": ("onnxruntime.dll", "DirectML.dll"),
    "cuda": ("onnxruntime.dll", "onnxruntime_providers_shared.dll", "onnxruntime_providers_cuda.dll"),
}
# Microsoft's C++ runtime, beside each ONNX Runtime: a library that is loaded by its path finds its own folder first, and
# not the exe's. Windows may have an older one, which these builds crash with; the exe itself needs none.
VC_RUNTIME = ("msvcp140.dll", "msvcp140_1.dll", "vcruntime140.dll", "vcruntime140_1.dll")
# A DLL of these belongs to Windows or is in the bundle; any other has to come from PyTorch.
KNOWN = {"kernel32.dll", "advapi32.dll", "dbghelp.dll", "setupapi.dll", "dxgi.dll", "onnxruntime_providers_shared.dll", *VC_RUNTIME}
TORCH_LIB = "torch/lib/"

NOTICE = """What is in this folder, and whose it is

sovits-say.exe            Koaxia TTS's own test program. In it: ort, rustfft, regex, serde, windows-rs (MIT or Apache-2.0)
voice/                    GPT-SoVITS v2 Pro's public weights (RVC-Boss and lj1995, MIT) as ONNX, with CMUdict (BSD-2-Clause)
                          and the data of g2p_en and wordsegment (Apache-2.0 and MIT)
directml/, cuda/          ONNX Runtime (Microsoft, MIT; ThirdPartyNotices.txt beside it). DirectML.dll is under
                          Microsoft's own licence for the DirectML package
msvcp140*.dll, vcruntime140*.dll in both   Microsoft Visual C++ runtime, redistributed under its terms
"""


def imports(dll: bytes) -> list[str]:
    """The DLLs a 64-bit DLL names in its import table, in small letters."""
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

    entry, names = at(struct.unpack_from("<I", dll, pe + 24 + 112 + 8)[0]), []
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
    for folder in RUNTIMES:
        for name in VC_RUNTIME:
            shutil.copyfile(args.vc_runtime / name, out / folder / name)
    shutil.copyfile(args.exe, out / "sovits-say.exe")
    shutil.copyfile(TOOLS / "sovits_speed_test.ps1", out / "speed-test.ps1")
    shutil.copyfile(LINES, out / "lines.txt")
    (out / "made-from.txt").write_text(args.made_from + "\n", encoding="ascii", newline="\n")
    (out / "NOTICE.txt").write_text(NOTICE, encoding="ascii", newline="\n")
    files = sorted(p for p in out.rglob("*") if p.is_file())
    listing = [f"{p.stat().st_size} {p.relative_to(out).as_posix()}" for p in files]
    (out / "files.txt").write_text("\n".join(listing) + "\n", encoding="ascii", newline="\n")

    problems = []
    for folder, names in RUNTIMES.items():
        for dll in (out / folder / name for name in names):
            others = [n for n in imports(dll.read_bytes()) if n not in KNOWN and not n.startswith("api-ms-win-")]
            # DirectML.dll names what Windows has; the CUDA provider is the one that needs files from elsewhere.
            if dll.name == "onnxruntime_providers_cuda.dll":
                if args.torch_files:
                    absent = torch_has(args.torch_files, others)
                    print(f"CUDA files asked for: {', '.join(others)}; PyTorch lacks: {', '.join(absent) or 'none'}")
                    problems += [f"the kit's PyTorch has no {n}" for n in absent]
            elif dll.name == "onnxruntime.dll" and others:
                problems.append(f"{folder}/{dll.name} needs {', '.join(others)}")
    return problems


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for name in ("--model", "--exe", "--directml", "--cuda", "--vc-runtime", "--out"):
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
