"""Builds, signs and checks Koma's restoration runtime manifest.

    uv run --no-project --with packaging --with cryptography python -B scripts/restore/manifest.py build
    uv run --no-project --with cryptography python -B scripts/restore/manifest.py sign
    uv run --no-project --with cryptography python -B scripts/restore/manifest.py verify

``build`` resolves the Python packages for each profile with ``uv pip compile`` (PEP 751
locks), picks the one wheel per package that fits the profile's platform, hashes the
pinned source archives and small model configuration files, takes the large model files'
SHA-256 from the Hugging Face LFS metadata of the pinned revisions, and writes
apps/desktop/assets/restore/manifest.json.

``sign`` signs that file with the release key (default ~/.koma-release/
runtime-manifest-ed25519.pem, never in the repository) and writes manifest.json.sig and
the public key manifest-key.pub beside it. Publish an update by raising SERIAL, building,
signing and uploading manifest.json and manifest.json.sig as koma-runtime-manifest.json
and koma-runtime-manifest.json.sig to the ``runtime-manifest`` release.
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import json
import os
import subprocess
import sys
import tempfile
import tomllib
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ASSETS = ROOT / "apps" / "desktop" / "assets" / "restore"
MANIFEST = ASSETS / "manifest.json"
KEY = Path.home() / ".koma-release" / "runtime-manifest-ed25519.pem"

SERIAL = 1
SET = "2026.12.30"
MIN_APP = "0.4.0-alpha.4"

PYTHON = {
    "release": "20261215",
    "version": "3.12.16",
}

COMFYUI = ("Comfy-Org/ComfyUI", "908b255d84823bcd8449ce149bdd1ef3706a6490", "v0.50.0", "GPL-3.0")
TOOLKIT = ("sorryhyun/ComfyUI-MOSS-Toolkit", "c7d6b94af2d001641e57aad915754b71a57318d2", "0.17.2", "Apache-2.0")
SPECTRUM = ("sorryhyun/ComfyUI-Spectrum-KSampler", "0c190425d5f5adf28999c9d79e95745fb6b92d99", "3.0.0", "MIT")

LORAS = ("sorryhyun/MOSS-I2I-LORAs", "48594019073ceb7fcf1cca3ce6a0c84e6eee545e")
BASE = ("OpenMOSS-Team/MOSS-Image-Base", "85975793d8b3d432f1b6e27f352abaa4c2a4c0d3")
COMFY_MOSS = ("Comfy-Org/MOSS-Image", "2929efe3cdd506c0a430bcfca70a9a8d805cc095")

ADAPTER = "moss_i2i_decensor_v2.safetensors"
ADAPTER_SHA256 = "03079f964e75377a32e4b1f796cbec54c40fbf005b34ed2fde0fcd64d87c20f9"

# Real-CUGAN "latest" weights from bilibili's own Google Drive folder (MIT). The same
# SHA-256 values are the LFS object IDs of every Hugging Face mirror of these files.
CUGAN = {
    "up2x-latest-conservative.pth": ("1CaQ15NiDQlFoOYGe4OJTsHbdxa8zQvME", 5147249,
                                     "6cfe3b23687915d08ba96010f25198d9cfe8a683aa4131f1acf7eaa58ee1de93"),
    "up4x-latest-conservative.pth": ("1bkSBMPia1Wkf2mqK7ygWIdDndymHyYSk", 5636403,
                                     "a8c8185def699b0883662a02df0ef2e6db3b0275170b6cc0d28089b64b273427"),
}

SETTINGS = {
    "resolution": 1024,
    "steps": 50,
    "cfg": 3.0,
    "sampler": "er_sde",
    "scheduler": "normal",
    "shift": 5.0,
    "uncond_skip": "22",
    "spectrum": True,
}

PROFILES = [
    {
        "id": "macos-arm64-mps",
        "os": "macos",
        "arch": "aarch64",
        "accel": "mps",
        "min_os": "14.0",
        "python_platform": "aarch64-apple-darwin",
        "deployment": "14.0",
        "torch_backend": None,
        "python_asset": "aarch64-apple-darwin",
        "dit": "vendor",
        "compile": False,
        "min_memory": 16 << 30,
    },
    {
        "id": "windows-x64-cuda",
        "os": "windows",
        "arch": "x86_64",
        "accel": "cuda",
        "min_driver": "580.0",
        "python_platform": "x86_64-pc-windows-msvc",
        "torch_backend": "cu132",
        "python_asset": "x86_64-pc-windows-msvc",
        "dit": "int8",
        "compile": False,
        "min_memory": 8 << 30,
    },
    {
        "id": "windows-x64-cpu",
        "os": "windows",
        "arch": "x86_64",
        "accel": "cpu",
        "python_platform": "x86_64-pc-windows-msvc",
        "torch_backend": "cpu",
        "python_asset": "x86_64-pc-windows-msvc",
        "dit": None,
    },
]


def get(url: str) -> bytes:
    request = urllib.request.Request(url, headers={"User-Agent": "koma-manifest"})
    with urllib.request.urlopen(request, timeout=300) as response:
        return response.read()


def get_json(url: str):
    return json.loads(get(url))


def content_length(url: str) -> int:
    """Size from the server for lock entries that omit it (download.pytorch.org)."""
    request = urllib.request.Request(url, method="HEAD", headers={"User-Agent": "koma-manifest"})
    with urllib.request.urlopen(request, timeout=120) as response:
        size = int(response.headers["Content-Length"])
    if size <= 0:
        raise SystemExit(f"no size for {url}")
    return size


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def artifact(name: str, url: str, digest: str, size: int) -> dict:
    return {"name": name, "url": url, "sha256": digest, "size": size}


def hashed(name: str, url: str) -> dict:
    data = get(url)
    return artifact(name, url, sha256(data), len(data))


def hf_files(repo: str, rev: str) -> dict:
    entries = get_json(f"https://huggingface.co/api/models/{repo}/tree/{rev}?recursive=true")
    return {e["path"]: e for e in entries if e["type"] == "file"}


def hf_artifact(repo: str, rev: str, path: str, files: dict, name: str | None = None) -> dict:
    url = f"https://huggingface.co/{repo}/resolve/{rev}/{path}"
    entry = files[path]
    name = name or f"{repo.split('/')[-1]}--{path.replace('/', '--')}"
    if entry.get("lfs"):
        return artifact(name, url, entry["lfs"]["oid"], entry["lfs"]["size"])
    return hashed(name, url)


def source(repo_rev: tuple, dest: str) -> dict:
    repo, rev, _, _ = repo_rev
    name = repo.split("/")[-1]
    url = f"https://codeload.github.com/{repo}/zip/{rev}"
    return {"artifact": hashed(f"{name}-{rev[:12]}.zip", url), "dest": dest, "strip": f"{name}-{rev}"}


def python_artifact(target: str) -> dict:
    release = get_json(f"https://api.github.com/repos/astral-sh/python-build-standalone/releases/tags/{PYTHON['release']}")
    name = f"cpython-{PYTHON['version']}+{PYTHON['release']}-{target}-install_only_stripped.tar.gz"
    asset = next(a for a in release["assets"] if a["name"] == name)
    digest = asset["digest"].removeprefix("sha256:")
    return artifact(name, asset["browser_download_url"], digest, asset["size"])


def lock(profile: dict, work: Path) -> list[dict]:
    from packaging.tags import compatible_tags, cpython_tags, mac_platforms
    from packaging.utils import parse_wheel_filename

    out = work / f"pylock.{profile['id'].replace('-', '_')}.toml"
    command = [
        "uv", "pip", "compile", str(Path(__file__).with_name("requirements.in")),
        "--python-version", "3.12", "--python-platform", profile["python_platform"],
        "--format", "pylock.toml", "-o", str(out), "-q",
    ]
    if profile["torch_backend"]:
        command += ["--torch-backend", profile["torch_backend"]]
    env = dict(os.environ)
    if profile.get("deployment"):
        env["MACOSX_DEPLOYMENT_TARGET"] = profile["deployment"]
    subprocess.run(command, check=True, env=env)
    data = tomllib.loads(out.read_text())
    if profile["os"] == "macos":
        platforms = list(mac_platforms((14, 0), "arm64"))
    else:
        platforms = ["win_amd64"]
    ranked = list(cpython_tags((3, 12), abis=["cp312", "abi3", "none"], platforms=platforms))
    ranked += list(compatible_tags((3, 12), "cp312", platforms))
    rank = {tag: i for i, tag in enumerate(ranked)}
    wheels = []
    for package in data["packages"]:
        best = None
        for wheel in package.get("wheels", []):
            filename = wheel["url"].rsplit("/", 1)[-1].split("#")[0]
            filename = urllib.request.unquote(filename)
            _, _, _, tags = parse_wheel_filename(filename)
            score = min((rank[t] for t in tags if t in rank), default=None)
            if score is not None and (best is None or score < best[0]):
                best = (score, filename, wheel)
        if best is None:
            raise SystemExit(f"{package['name']} has no wheel for {profile['id']}")
        _, filename, wheel = best
        size = wheel.get("size") or content_length(wheel["url"])
        wheels.append(artifact(filename, wheel["url"], wheel["hashes"]["sha256"], size))
    return sorted(wheels, key=lambda w: w["name"].lower())


def build(args) -> None:
    work = Path(tempfile.mkdtemp(prefix="koma-manifest-"))
    loras = hf_files(*LORAS)
    base = hf_files(*BASE)
    comfy = hf_files(*COMFY_MOSS)
    adapter = hf_artifact(*LORAS, f"decensor/{ADAPTER}", loras, ADAPTER)
    if adapter["sha256"] != ADAPTER_SHA256:
        raise SystemExit("the decensor V2 adapter changed upstream")
    vae = [
        (hf_artifact(*BASE, "vae/config.json", base), "moss_image/MOSS-Image-Base/vae/config.json"),
        (hf_artifact(*BASE, "vae/diffusion_pytorch_model.safetensors", base),
         "moss_image/MOSS-Image-Base/vae/diffusion_pytorch_model.safetensors"),
    ]
    vendor_dit = [
        (hf_artifact(*BASE, path, base), f"moss_image/MOSS-Image-Base/{path}")
        for path in sorted(base)
        if path.startswith("transformer/") and (path.endswith(".safetensors") or path.endswith(".json"))
    ]
    int8 = "diffusion_models/moss_image_base_int8_convrot.safetensors"
    int8_dit = [(hf_artifact(*COMFY_MOSS, int8, comfy), int8)]
    cugan = [
        (artifact(name, f"https://drive.usercontent.google.com/download?id={file_id}&export=download", digest, size),
         f"upscale_models/{name}")
        for name, (file_id, size, digest) in CUGAN.items()
    ]
    conditioning = {
        name: sha256((ASSETS / "conditioning" / name).read_bytes())
        for name in ("decensor_positive.safetensors", "decensor_negative.safetensors")
    }
    sources = [
        source(COMFYUI, "comfy"),
        source(TOOLKIT, "comfy/custom_nodes/comfyui-moss-toolkit"),
        source(SPECTRUM, "comfy/custom_nodes/ComfyUI-Spectrum-KSampler"),
    ]
    profiles = []
    for spec in PROFILES:
        models = [{"feature": "upscale", "artifact": a, "dest": d} for a, d in cugan]
        decensor = None
        if spec["dit"]:
            dit = vendor_dit if spec["dit"] == "vendor" else int8_dit
            for a, d in [*dit, *vae, (adapter, f"loras/{ADAPTER}")]:
                models.append({"feature": "decensor", "artifact": a, "dest": d})
            decensor = {
                "dit": "MOSS-Image-Base" if spec["dit"] == "vendor" else int8.split("/", 1)[1],
                "vae": "MOSS-Image-Base",
                "weight_dtype": "default",
                "adapter": ADAPTER,
                "adapter_sha256": ADAPTER_SHA256,
                "positive": "decensor_positive.safetensors",
                "positive_sha256": conditioning["decensor_positive.safetensors"],
                "negative": "decensor_negative.safetensors",
                "negative_sha256": conditioning["decensor_negative.safetensors"],
                **SETTINGS,
                "compile": spec["compile"],
                "min_memory": spec["min_memory"],
            }
        profile = {
            "id": spec["id"],
            "os": spec["os"],
            "arch": spec["arch"],
            "accel": spec["accel"],
            "python": python_artifact(spec["python_asset"]),
            "wheels": lock(spec, work),
            "sources": sources,
            "models": models,
            "decensor": decensor,
            "upscale": {"x2": "up2x-latest-conservative.pth", "x4": "up4x-latest-conservative.pth",
                        "tile": 512, "overlap": 32},
        }
        for key in ("min_os", "min_driver"):
            if key in spec:
                profile[key] = spec[key]
        profiles.append(profile)
    manifest = {
        "schema": 1,
        "serial": SERIAL,
        "set": SET,
        "min_app": MIN_APP,
        "profiles": profiles,
        "notices": [
            {"component": "ComfyUI v0.50.0", "license": "GPL-3.0", "origin": f"https://github.com/{COMFYUI[0]}/tree/{COMFYUI[1]}"},
            {"component": "ComfyUI-MOSS-Toolkit 0.17.2", "license": "Apache-2.0", "origin": f"https://github.com/{TOOLKIT[0]}/tree/{TOOLKIT[1]}"},
            {"component": "ComfyUI-Spectrum-KSampler 3.0.0", "license": "MIT", "origin": f"https://github.com/{SPECTRUM[0]}/tree/{SPECTRUM[1]}"},
            {"component": "MOSS-I2I decensor V2 adapter", "license": "Apache-2.0", "origin": f"https://huggingface.co/{LORAS[0]}/tree/{LORAS[1]}/decensor"},
            {"component": "MOSS-Image-Base DiT and VAE", "license": "Apache-2.0", "origin": f"https://huggingface.co/{BASE[0]}/tree/{BASE[1]}"},
            {"component": "MOSS-Image INT8 DiT (Comfy-Org)", "license": "Apache-2.0", "origin": f"https://huggingface.co/{COMFY_MOSS[0]}/tree/{COMFY_MOSS[1]}"},
            {"component": "Real-CUGAN weights", "license": "MIT", "origin": "https://github.com/bilibili/ailab/tree/main/Real-CUGAN"},
            {"component": "CPython (python-build-standalone)", "license": "PSF-2.0", "origin": f"https://github.com/astral-sh/python-build-standalone/releases/tag/{PYTHON['release']}"},
            {"component": "PyTorch and Python packages", "license": "see each wheel's METADATA", "origin": "https://pypi.org, https://download.pytorch.org"},
        ],
    }
    MANIFEST.write_text(json.dumps(manifest, indent=1, ensure_ascii=False) + "\n")
    print(f"wrote {MANIFEST.relative_to(ROOT)}: {sum(len(p['wheels']) for p in profiles)} wheels")


def load_key(path: Path):
    from cryptography.hazmat.primitives import serialization

    return serialization.load_pem_private_key(path.read_bytes(), password=None)


def sign(args) -> None:
    from cryptography.hazmat.primitives import serialization

    key = load_key(Path(args.key))
    data = MANIFEST.read_bytes()
    signature = key.sign(data)
    (ASSETS / "manifest.json.sig").write_text(base64.b64encode(signature).decode() + "\n")
    public = key.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw)
    (ASSETS / "manifest-key.pub").write_text(base64.b64encode(public).decode() + "\n")
    print("signed", MANIFEST.relative_to(ROOT))


def verify(args) -> None:
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey

    public = Ed25519PublicKey.from_public_bytes(base64.b64decode((ASSETS / "manifest-key.pub").read_text()))
    public.verify(base64.b64decode((ASSETS / "manifest.json.sig").read_text()), MANIFEST.read_bytes())
    print("signature valid")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("build")
    signing = sub.add_parser("sign")
    signing.add_argument("--key", default=str(KEY))
    sub.add_parser("verify")
    args = parser.parse_args()
    {"build": build, "sign": sign, "verify": verify}[args.command](args)


if __name__ == "__main__":
    sys.exit(main())
