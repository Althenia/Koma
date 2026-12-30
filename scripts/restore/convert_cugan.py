"""Converts the official Real-CUGAN weights to safetensors for Koma to ship.

    python -B scripts/restore/convert_cugan.py <folder with the .pth files> [--check image.png]

The bilibili Real-CUGAN "latest conservative" weights are legacy (pre-1.6) PyTorch
pickles, which torch 2.6+ refuses to load with ``weights_only=True``. Unpickling them
can run code, so this runs only on the files whose SHA-256 matches the official ones,
once, at release time. Koma ships the result and never unpickles anything on a
person's computer.

Run it with the reference environment's interpreter (torch, safetensors, spandrel).
``--check`` upscales an image with the original and the converted weights through
spandrel, as ComfyUI does, and requires identical output.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import struct
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / "apps" / "desktop" / "assets" / "restore" / "upscale"

# Official files (bilibili/ailab Real-CUGAN, MIT) and their SHA-256.
OFFICIAL = {
    "up2x-latest-conservative.pth": "6cfe3b23687915d08ba96010f25198d9cfe8a683aa4131f1acf7eaa58ee1de93",
    "up4x-latest-conservative.pth": "a8c8185def699b0883662a02df0ef2e6db3b0275170b6cc0d28089b64b273427",
}


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


DTYPES = {"torch.float32": "F32", "torch.float16": "F16"}


def write_safetensors(path: Path, tensors: dict, metadata: dict) -> None:
    """The safetensors format with its header in sorted order, so the same weights
    always give the same bytes (the library's writer orders the header freely)."""
    header = {"__metadata__": dict(sorted(metadata.items()))}
    blobs = []
    offset = 0
    for name in sorted(tensors):
        tensor = tensors[name].contiguous()
        data = tensor.numpy().tobytes()
        header[name] = {
            "dtype": DTYPES[str(tensor.dtype)],
            "shape": list(tensor.shape),
            "data_offsets": [offset, offset + len(data)],
        }
        blobs.append(data)
        offset += len(data)
    text = json.dumps(header, sort_keys=True, separators=(",", ":")).encode()
    text += b" " * (-len(text) % 8)
    with open(path, "wb") as file:
        file.write(struct.pack("<Q", len(text)))
        file.write(text)
        for data in blobs:
            file.write(data)


def convert(source: Path) -> Path:
    import torch

    expected = OFFICIAL[source.name]
    if sha256(source) != expected:
        raise SystemExit(f"{source.name} is not the official file")
    # Trusted only because the bytes are the pinned official release.
    state = torch.load(source, map_location="cpu", weights_only=False)
    if not isinstance(state, dict) or not all(
        isinstance(k, str) and isinstance(v, torch.Tensor) for k, v in state.items()
    ):
        raise SystemExit(f"{source.name} is not a plain state dict")
    tensors = {k: v.contiguous() for k, v in sorted(state.items())}
    OUT.mkdir(parents=True, exist_ok=True)
    target = OUT / (source.stem + ".safetensors")
    write_safetensors(target, tensors, {"source": source.name, "source_sha256": expected})
    print(f"{target.name} {sha256(target)} {target.stat().st_size} from {source.name} {expected}")
    return target


def check(source: Path, target: Path, image: Path) -> None:
    import numpy as np
    import torch
    from PIL import Image
    from safetensors.torch import load_file
    from spandrel import ModelLoader

    picture = torch.from_numpy(np.asarray(Image.open(image).convert("RGB"), dtype=np.float32) / 255)
    picture = picture.permute(2, 0, 1).unsqueeze(0)
    results = []
    for state in (torch.load(source, map_location="cpu", weights_only=False), load_file(target)):
        model = ModelLoader().load_from_state_dict(state).eval()
        with torch.no_grad():
            results.append(model(picture))
    difference = (results[0] - results[1]).abs().max().item()
    print(f"check {target.name} {tuple(results[1].shape)} max_difference={difference}")
    if difference != 0:
        raise SystemExit("the converted weights don't reproduce the original output")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--check", type=Path)
    args = parser.parse_args()
    for name in OFFICIAL:
        source = args.folder / name
        target = convert(source)
        if args.check:
            check(source, target, args.check)


if __name__ == "__main__":
    sys.exit(main())
