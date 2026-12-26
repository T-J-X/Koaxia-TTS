"""The public GPT-SoVITS v2 Pro and v2 Pro Plus weights and data files `tools/export_sovits_onnx.py` reads, laid out as an install.

    python tools/fetch_sovits_weights.py [--v2pro-only] <folder>
    python -I tools/export_sovits_onnx.py --gpt-sovits <folder> --out <onnx folder> --int8 --verify

Both variants are fetched by default. For the public v2 Pro export, --v2pro-only skips the 200 MB Plus checkpoint.

For checks and measurements (the `sovits` workflow, a PC without GPT-SoVITS): some 820 MB, every file pinned by its
SHA-256. None of it goes into the repository or a kit, and nothing is downloaded when a voice speaks. The weights are
lj1995/GPT-SoVITS on Hugging Face (MIT; chinese-hubert-base is TencentGameMate's, MIT; the speaker model is
3D-Speaker's, Apache-2.0). The data files are RVC-Boss/GPT-SoVITS's (MIT): the symbol table and three dictionaries. The
table is a Python file, which the export reads as text and never runs.
"""

from __future__ import annotations

import argparse
import hashlib
import sys
import urllib.request
from pathlib import Path

WEIGHTS = "https://huggingface.co/lj1995/GPT-SoVITS/resolve/8f8857563c040d542de108a2c18b0425abd6c9c5/"
DATA = "https://raw.githubusercontent.com/RVC-Boss/GPT-SoVITS/6d51ffceafbf240145619af4c92408a6e54b7924/"
PLUS_CHECKPOINT = "GPT_SoVITS/pretrained_models/v2Pro/s2Gv2ProPlus.pth"
FILES = (
    # where from, where it goes, SHA-256, bytes
    (WEIGHTS + "s1v3.ckpt", "GPT_SoVITS/pretrained_models/s1v3.ckpt",
     "87133414860ea14ff6620c483a3db5ed07b44be42e2c3fcdad65523a729a745a", 155284856),
    (WEIGHTS + "v2Pro/s2Gv2Pro.pth", "GPT_SoVITS/pretrained_models/v2Pro/s2Gv2Pro.pth",
     "0f8ead815234365edf045c6d86370ed6e4f440e8195be77ff0ea72684ad406a5", 162303657),
    (WEIGHTS + "v2Pro/s2Gv2ProPlus.pth", PLUS_CHECKPOINT,
     "d42a22bbbf65fb2bbdd45ad6a66841156977db45c7aabe0a6992ff378d9c7d3b", 200125741),
    (WEIGHTS + "sv/pretrained_eres2netv2w24s4ep4.ckpt", "GPT_SoVITS/pretrained_models/sv/pretrained_eres2netv2w24s4ep4.ckpt",
     "4f5a0bf73c61eb41b174e1bb54e7ee3c83233892be8e0af1f187024e8e581a35", 107528697),
    (WEIGHTS + "chinese-hubert-base/config.json", "GPT_SoVITS/pretrained_models/chinese-hubert-base/config.json",
     "c3e5060a1277e0f078cc6be9da4528a605dba6ece93018981fe2c820e5c7b103", 1449),
    (WEIGHTS + "chinese-hubert-base/preprocessor_config.json",
     "GPT_SoVITS/pretrained_models/chinese-hubert-base/preprocessor_config.json",
     "dcd684124d06722947939d41ea6ae58dbf10968c60a11a29f23ddc602c64a29b", 212),
    (WEIGHTS + "chinese-hubert-base/pytorch_model.bin", "GPT_SoVITS/pretrained_models/chinese-hubert-base/pytorch_model.bin",
     "24164f129c66499d1346e2aa55f183250c223161ec2770c0da3d3b08cf432d3c", 188811417),
    (DATA + "GPT_SoVITS/text/symbols2.py", "GPT_SoVITS/text/symbols2.py",
     "160f85789ae647bdfd1e5b15daa83f81d6d903dea22dcb131a8cd96894e19626", 9796),
    (DATA + "GPT_SoVITS/text/engdict_cache.pickle", "GPT_SoVITS/text/engdict_cache.pickle",
     "9bff9393f4b192d873a11335efc8f124771087b6dc847d34fd240c2846889d2b", 5965909),
    (DATA + "GPT_SoVITS/text/engdict-hot.rep", "GPT_SoVITS/text/engdict-hot.rep",
     "1c80418fe6fe5d537302ae67afd3612478997b35f2cf37cff52f959ed4334a71", 75),
    (DATA + "GPT_SoVITS/text/namedict_cache.pickle", "GPT_SoVITS/text/namedict_cache.pickle",
     "559552094c4a6e995213e3fa586330e078ef8cb3a7a95a3109e945111cd2bfc1", 760663),
)


def sha256(path: Path) -> str:
    with open(path, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def fetch(url: str, dest: Path, digest: str, size: int) -> None:
    """The file at `dest`, right or not there: a download is checked before it takes its name."""
    if dest.is_file() and dest.stat().st_size == size and sha256(dest) == digest:
        print(f"  have  {dest.name}")
        return
    dest.parent.mkdir(parents=True, exist_ok=True)
    part = dest.with_name(dest.name + ".part")
    for attempt in range(1, 4):
        try:
            request = urllib.request.Request(url, headers={"User-Agent": "kafka-tts-tools"})
            with urllib.request.urlopen(request, timeout=60) as r, open(part, "wb") as f:
                while chunk := r.read(1 << 20):
                    f.write(chunk)
            break
        except OSError as e:
            print(f"  try {attempt} of {url}: {e}", file=sys.stderr)
            if attempt == 3:
                raise SystemExit(f"cannot download {url}") from e
    got = sha256(part)
    if got != digest:
        part.unlink()
        raise SystemExit(f"{url}: its SHA-256 is {got}, not the pinned {digest}")
    part.replace(dest)
    print(f"  got   {dest.name}, {size / 1e6:.1f} MB")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0], allow_abbrev=False)
    parser.add_argument("--v2pro-only", action="store_true", help="skip the v2 Pro Plus checkpoint (200 MB)")
    parser.add_argument("folder", type=Path)
    args = parser.parse_args(argv)
    out = args.folder.expanduser()
    for url, dest, digest, size in FILES:
        if args.v2pro_only and dest == PLUS_CHECKPOINT:
            continue
        fetch(url, out / dest, digest, size)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
