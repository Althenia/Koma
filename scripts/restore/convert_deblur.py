"""Converts the official Restormer and NAFNet deblur weights to safetensors for Koma.

    python -B scripts/restore/convert_deblur.py <folder with the .pth files> <out folder>
        [--check page.png --sources <folder with the unpacked official repositories>]

Each file is used only if its SHA-256 matches the official release, and it is read with
``torch.load(weights_only=True)``, which builds tensors and plain containers and runs no
code. The safetensors header is written in sorted order, so the same weights always give
the same bytes. Koma installs the result; people's computers never read a pickle.

``--check`` runs the page through four networks on the CPU in float32 and requires
identical output (maximum difference 0.0) from each pair:

- the official ``.pth`` and the converted file, both in Koma's copy of the network
  (``koma_nodes/deblur_arch.py``): the conversion kept every weight;
- the official repository's own network class and Koma's copy, with the same weights:
  the copied code computes what the authors' code computes.

Run it with the runtime's interpreter (torch, einops, safetensors, numpy, Pillow).
"""

from __future__ import annotations

import argparse
import hashlib
import importlib.util
import sys
import types
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
NODES = ROOT / "apps" / "desktop" / "assets" / "restore" / "koma_nodes"
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(NODES))

from convert_cugan import write_safetensors

RESTORMER = "68dc6ac472db26f16361150cb7a96a1bc87da93f"
NAFNET = "2b4af71ebe098a92a75910c233a3965a3e93ede4"

# id: (official file, SHA-256, size, architecture, where it is published)
OFFICIAL = {
    "restormer-motion": (
        "motion_deblurring.pth",
        "194e38fb5b607c9dc5a5b3e08e65b2e79ee2bf0ef5048e0612f6b2ff2f79da31",
        104_700_429,
        "restormer",
        "https://github.com/swz30/Restormer/releases/download/v1.0/motion_deblurring.pth",
    ),
    "restormer-defocus": (
        "single_image_defocus_deblurring.pth",
        "7dce451f33f8f5e0faf7c4e3996e5dcc1bd425ecd1ada99b0f9750e490fd4c9e",
        104_700_429,
        "restormer",
        "https://github.com/swz30/Restormer/releases/download/v1.0/single_image_defocus_deblurring.pth",
    ),
    "nafnet-gopro": (
        "NAFNet-GoPro-width64.pth",
        "329d3ab4077b8d6b7ff61de376e483714667960bf85be027bf4335cda701196f",
        271_778_961,
        "nafnet-local",
        "https://drive.google.com/file/d/1S0PVRbyTakYY9a82kujgZLbMihfNBLfC (NAFNet README, GoPro width64)",
    ),
    "nafnet-reds": (
        "NAFNet-REDS-width64.pth",
        "175fe8b3cdf3abedfbc87769779c3d9f491e05bb2e73ea9d627883f90a4b2df3",
        271_756_689,
        "nafnet-local",
        "https://drive.google.com/file/d/14D4V4raNYIOhETfcuuLI3bGLB-OYIv6X (NAFNet README, REDS width64)",
    ),
}

LICENSES = {
    "restormer": f"MIT, Copyright (c) 2022 Syed Waqas Zamir and contributors; https://github.com/swz30/Restormer/blob/{RESTORMER}/LICENSE.md",
    "nafnet-local": f"MIT, Copyright (c) 2022 megvii-model (with BasicSR parts, Apache-2.0); https://github.com/megvii-research/NAFNet/blob/{NAFNET}/LICENSE",
}


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as file:
        for block in iter(lambda: file.read(4 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def official_state(model_id: str, folder: Path) -> dict:
    import torch

    name, expected, size, _, _ = OFFICIAL[model_id]
    source = folder / name
    if source.stat().st_size != size or sha256(source) != expected:
        raise SystemExit(f"{name} is not the official file")
    loaded = torch.load(source, map_location="cpu", weights_only=True)
    state = loaded.get("params", loaded) if isinstance(loaded, dict) else None
    if not isinstance(state, dict) or not all(
        isinstance(k, str) and isinstance(v, torch.Tensor) for k, v in state.items()
    ):
        raise SystemExit(f"{name} is not a plain state dict")
    return {k: v.contiguous() for k, v in sorted(state.items())}


def koma_network(arch: str, state: dict):
    import deblur_arch

    network = deblur_arch.ARCHITECTURES[arch]()
    network.load_state_dict(state, strict=True)
    return network.eval()


def convert(model_id: str, folder: Path, out: Path) -> Path:
    name, expected, _, arch, origin = OFFICIAL[model_id]
    state = official_state(model_id, folder)
    koma_network(arch, state)  # every key present and shaped as the network expects
    out.mkdir(parents=True, exist_ok=True)
    target = out / f"{model_id}.safetensors"
    write_safetensors(
        target,
        state,
        {
            "koma_model": model_id,
            "architecture": arch,
            "source": name,
            "source_sha256": expected,
            "source_url": origin,
            "license": LICENSES[arch],
        },
    )
    print(f"{target.name} {sha256(target)} {target.stat().st_size} from {name} {expected}")
    return target


def _module(name: str, path: Path | None = None, package: bool = False):
    if path is None:
        module = types.ModuleType(name)
        if package:
            module.__path__ = []
        sys.modules[name] = module
        return module
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


def upstream_network(arch: str, sources: Path, state: dict):
    """The official repository's own class, imported from its files alone (its
    ``basicsr`` package needs OpenCV and more just to be imported)."""
    if arch == "restormer":
        folder = sources / f"Restormer-{RESTORMER}" / "basicsr" / "models" / "archs"
        module = _module("upstream_restormer_arch", folder / "restormer_arch.py")
        network = module.Restormer(
            inp_channels=3, out_channels=3, dim=48, num_blocks=[4, 6, 6, 8], num_refinement_blocks=4,
            heads=[1, 2, 4, 8], ffn_expansion_factor=2.66, bias=False, LayerNorm_type="WithBias",
            dual_pixel_task=False,
        )
    else:
        folder = sources / f"NAFNet-{NAFNET}" / "basicsr" / "models" / "archs"
        for package in ("basicsr", "basicsr.models", "basicsr.models.archs"):
            _module(package, package=True)
        utils = _module("basicsr.utils")
        utils.get_root_logger = lambda *a, **k: None
        _module("basicsr.models.archs.arch_util", folder / "arch_util.py")
        _module("basicsr.models.archs.local_arch", folder / "local_arch.py")
        module = _module("basicsr.models.archs.NAFNet_arch", folder / "NAFNet_arch.py")
        network = module.NAFNetLocal(
            img_channel=3, width=64, middle_blk_num=1, enc_blk_nums=[1, 1, 1, 28], dec_blk_nums=[1, 1, 1, 1]
        )
    network.load_state_dict(state, strict=True)
    return network.eval()


def page_tensor(image: Path, arch: str):
    import deblur_arch
    import numpy as np
    import torch
    import torch.nn.functional as F
    from PIL import Image

    picture = np.asarray(Image.open(image).convert("RGB"), dtype=np.float32) / 255.0
    tensor = torch.from_numpy(picture).permute(2, 0, 1).unsqueeze(0)
    multiple = deblur_arch.MULTIPLE[arch]
    if multiple > 1:
        _, _, h, w = tensor.shape
        tensor = F.pad(tensor, (0, (-w) % multiple, 0, (-h) % multiple), "reflect")
    return tensor


def check(model_id: str, folder: Path, target: Path, image: Path, sources: Path) -> None:
    import torch
    from safetensors.torch import load_file

    arch = OFFICIAL[model_id][3]
    state = official_state(model_id, folder)
    pixels = page_tensor(image, arch)
    with torch.no_grad():
        upstream = upstream_network(arch, sources, state)(pixels)
        koma_official = koma_network(arch, state)(pixels)
        koma_converted = koma_network(arch, load_file(target))(pixels)
    weights = (koma_official - koma_converted).abs().max().item()
    code = (upstream - koma_official).abs().max().item()
    print(f"check {model_id} {tuple(pixels.shape)} weights_difference={weights} code_difference={code}")
    if weights != 0 or code != 0:
        raise SystemExit(f"{model_id}: the converted weights or Koma's network differ from the official ones")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("weights", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--check", type=Path)
    parser.add_argument("--sources", type=Path)
    parser.add_argument("--only", choices=sorted(OFFICIAL), action="append")
    args = parser.parse_args()
    if args.check and not args.sources:
        parser.error("--check needs --sources")
    for model_id in args.only or OFFICIAL:
        target = convert(model_id, args.weights, args.out)
        if args.check:
            check(model_id, args.weights, target, args.check, args.sources)


if __name__ == "__main__":
    sys.exit(main())
