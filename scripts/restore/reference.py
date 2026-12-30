"""Reference runs for Koma's restoration runtime.

``upstream`` queues the published decensor workflow (sorryhyun/MOSS-I2I-LORAs,
decensor/moss-i2i-decensor.json, converted to ComfyUI's API format node for node; only
the lossy WebP saver is replaced by a PNG saver) on a stock ComfyUI with the MOSS Toolkit,
the Spectrum pack and the int8 Qwen3.5 text encoder. With ``--save-conditioning`` it also
writes the encoded prompt and negative in Koma's conditioning format (needs the
scripts/restore/dev_nodes pack).

``koma`` queues Koma's shipped graph (apps/desktop/assets/restore/graphs/decensor.json)
on a runtime that has Koma's node pack, with the conditioning files instead of the text
encoder.

``compare`` reports pixel differences between two PNG files.

Each run prints one JSON line: prompt id, wall time, output path and size.
Standard library only, so any Python 3 runs it.
"""

from __future__ import annotations

import argparse
import json
import shutil
import sys
import time
import urllib.request
import uuid
from pathlib import Path

GRAPHS = Path(__file__).resolve().parents[2] / "apps" / "desktop" / "assets" / "restore" / "graphs"
ADAPTER = "moss_i2i_decensor_v2.safetensors"
ADAPTER_SHA256 = "03079f964e75377a32e4b1f796cbec54c40fbf005b34ed2fde0fcd64d87c20f9"
SETTINGS = {
    "seed": 20,
    "steps": 50,
    "cfg": 3.0,
    "sampler": "er_sde",
    "scheduler": "normal",
    "shift": 5.0,
    "uncond_skip": "22",
    "spectrum": True,
    "compile": True,
    "resolution": 1024,
}


def call(base: str, path: str, token: str | None, body: dict | None = None) -> dict:
    request = urllib.request.Request(base + path, method="POST" if body is not None else "GET")
    if token:
        request.add_header("Authorization", f"Bearer {token}")
    data = None
    if body is not None:
        request.add_header("Content-Type", "application/json")
        data = json.dumps(body).encode()
    with urllib.request.urlopen(request, data=data, timeout=60) as response:
        return json.loads(response.read() or b"{}")


def queue(base: str, token: str | None, prompt: dict, timeout: float) -> tuple[str, dict, float]:
    started = time.monotonic()
    answer = call(base, "/prompt", token, {"prompt": prompt, "client_id": str(uuid.uuid4())})
    if answer.get("node_errors"):
        raise SystemExit(json.dumps(answer["node_errors"]))
    prompt_id = answer["prompt_id"]
    while time.monotonic() - started < timeout:
        history = call(base, f"/history/{prompt_id}", token)
        if prompt_id in history:
            entry = history[prompt_id]
            status = entry.get("status", {})
            if status.get("status_str") == "error":
                raise SystemExit(json.dumps(status.get("messages", [])[-1:]))
            return prompt_id, entry, time.monotonic() - started
        time.sleep(1.0)
    raise SystemExit(f"timed out after {timeout} s")


def upstream_prompt(image: str, output: str, save_conditioning: bool, s: dict) -> dict:
    prompt = {
        "17": {"class_type": "MOSSImageLoader", "inputs": {
            "dit": "MOSS-Image-Base", "weight_dtype": "default",
            "text_encoder": "int8/qwen35_9b_int8_convrot.safetensors", "vae": "MOSS-Image-Base",
            "text_device": "default", "int8_matmul": True}},
        "23": {"class_type": "LoadImage", "inputs": {"image": image}},
        "3": {"class_type": "MOSSi2iReference", "inputs": {
            "model": ["17", 0], "vae": ["17", 2], "image": ["23", 0], "lora_name": ADAPTER,
            "strength": 1.0, "resolution": s["resolution"], "task": "auto", "ref_cache": "gpu"}},
        "22": {"class_type": "MOSSCaptionHelper", "inputs": {
            "caption": "", "task": "decensor", "latent": ["3", 1], "clip": ["17", 1], "put_endthink": False}},
        "4": {"class_type": "CLIPTextEncode", "inputs": {"text": "", "clip": ["17", 1]}},
        "5": {"class_type": "MossSpectrumKSampler", "inputs": {
            "model": ["3", 0], "seed": s["seed"], "steps": s["steps"], "cfg": s["cfg"],
            "sampler_name": s["sampler"], "scheduler": s["scheduler"], "positive": ["22", 1],
            "negative": ["4", 0], "latent_image": ["3", 1], "denoise": 1.0, "shift": s["shift"],
            "uncond_skip_layers": s["uncond_skip"], "spectrum": s["spectrum"], "flex_window": 0.5,
            "compile": s["compile"]}},
        "15": {"class_type": "VAEDecode", "inputs": {"samples": ["5", 0], "vae": ["17", 2]}},
        "6": {"class_type": "SaveImage", "inputs": {"images": ["15", 0], "filename_prefix": output}},
    }
    if save_conditioning:
        prompt["90"] = {"class_type": "KomaDevSaveConditioning", "inputs": {
            "conditioning": ["22", 1], "name": "decensor_positive.safetensors"}}
        prompt["91"] = {"class_type": "KomaDevSaveConditioning", "inputs": {
            "conditioning": ["4", 0], "name": "decensor_negative.safetensors"}}
    return prompt


def fill(template: dict, values: dict) -> dict:
    used = set()

    def walk(node):
        if isinstance(node, dict):
            return {k: walk(v) for k, v in node.items()}
        if isinstance(node, list):
            return [walk(v) for v in node]
        if isinstance(node, str) and node.startswith("$"):
            key = node[1:]
            if key not in values:
                raise SystemExit(f"no value for ${key}")
            used.add(key)
            return values[key]
        return node

    filled = walk(template)
    unused = set(values) - used
    if unused:
        raise SystemExit(f"unused values: {sorted(unused)}")
    return filled


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    for name in ("upstream", "koma"):
        run = sub.add_parser(name)
        run.add_argument("--url", default="http://127.0.0.1:8188")
        run.add_argument("--token")
        run.add_argument("--input-dir", type=Path, required=True)
        run.add_argument("--output-dir", type=Path, required=True)
        run.add_argument("--image", type=Path, required=True)
        run.add_argument("--save-to", type=Path, required=True)
        run.add_argument("--seed", type=int, default=SETTINGS["seed"])
        run.add_argument("--no-compile", action="store_true")
        run.add_argument("--timeout", type=float, default=7200)
        if name == "upstream":
            run.add_argument("--save-conditioning", action="store_true")
        else:
            run.add_argument("--positive-sha256", required=True)
            run.add_argument("--negative-sha256", required=True)
            run.add_argument("--dit", default="MOSS-Image-Base")
            run.add_argument("--weight-dtype", default="default")
    compare = sub.add_parser("compare")
    compare.add_argument("a", type=Path)
    compare.add_argument("b", type=Path)
    args = parser.parse_args()

    if args.command == "compare":
        from PIL import Image, ImageChops

        a, b = Image.open(args.a).convert("RGB"), Image.open(args.b).convert("RGB")
        if a.size != b.size:
            print(json.dumps({"same_size": False, "a": a.size, "b": b.size}))
            return
        diff = ImageChops.difference(a, b)
        histogram = diff.convert("L").histogram()
        changed = sum(histogram[1:])
        print(json.dumps({"same_size": True, "size": a.size, "max_abs": max(diff.getextrema()[i][1] for i in range(3)),
                          "changed_pixels": changed, "pixels": a.size[0] * a.size[1]}))
        return

    settings = dict(SETTINGS, seed=args.seed, compile=not args.no_compile)
    name = f"koma-ref-{uuid.uuid4().hex[:8]}.png"
    shutil.copyfile(args.image, args.input_dir / name)
    try:
        if args.command == "upstream":
            prefix = name[:-4]
            prompt = upstream_prompt(name, prefix, args.save_conditioning, settings)
        else:
            template = json.loads((GRAPHS / "decensor.json").read_text())
            prompt = fill(template, {
                "dit": args.dit, "vae": "MOSS-Image-Base", "weight_dtype": args.weight_dtype,
                "image": name, "adapter": ADAPTER, "adapter_sha256": ADAPTER_SHA256,
                "resolution": settings["resolution"], "positive": "decensor_positive.safetensors",
                "positive_sha256": args.positive_sha256, "negative": "decensor_negative.safetensors",
                "negative_sha256": args.negative_sha256, "seed": settings["seed"], "steps": settings["steps"],
                "cfg": settings["cfg"], "sampler": settings["sampler"], "scheduler": settings["scheduler"],
                "shift": settings["shift"], "uncond_skip": settings["uncond_skip"],
                "spectrum": settings["spectrum"], "compile": settings["compile"], "output": name,
            })
        prompt_id, entry, seconds = queue(args.url, args.token, prompt, args.timeout)
        if args.command == "upstream":
            images = [i for out in entry["outputs"].values() for i in out.get("images", [])]
            produced = args.output_dir / images[0].get("subfolder", "") / images[0]["filename"]
        else:
            produced = args.output_dir / name
        args.save_to.parent.mkdir(parents=True, exist_ok=True)
        shutil.move(produced, args.save_to)
        print(json.dumps({"prompt_id": prompt_id, "seconds": round(seconds, 1), "output": str(args.save_to),
                          "bytes": args.save_to.stat().st_size, "settings": settings}))
    finally:
        (args.input_dir / name).unlink(missing_ok=True)


if __name__ == "__main__":
    sys.exit(main())
