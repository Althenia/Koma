"""Koma's private ComfyUI node pack.

Koma installs this folder into its own ComfyUI copy and starts that copy with
``KOMA_RUNTIME_TOKEN`` and ``KOMA_PARENT_PID`` set. The pack

* refuses every HTTP and WebSocket request without ``Authorization: Bearer <token>``,
* stops the runtime as soon as the Koma process that started it is gone,
* records sampler progress for ``GET /koma/progress``,
* loads the MOSS-Image DiT and VAE without the 9B text encoder and reads the fixed
  decensor conditioning from a file whose SHA-256 is checked,
* hashes the decensor adapter it is about to load and refuses any other file,
* reads and writes pages only by bare file name inside ComfyUI's input and output
  folders, keeping grayscale, color and alpha, and
* upscales with a chosen tile size that halves on out-of-memory errors, and
* finds censored regions with the hent-AI detector (an ONNX graph run by ONNX Runtime
  on the CUDA device when there is one), writing one JSON file and a mask per region.
"""

from __future__ import annotations

import contextlib
import hashlib
import json
import logging
import os
import sys
import threading
import time

import comfy.model_patcher
import comfy.utils
import folder_paths
import node_helpers
import numpy as np
import torch
from comfy import model_management
from PIL import Image, ImageOps

from .conditioning_file import load_conditioning

logger = logging.getLogger("koma")

TOKEN = os.environ.get("KOMA_RUNTIME_TOKEN", "")
PARENT = os.environ.get("KOMA_PARENT_PID", "")
CONDITIONING = "koma_conditioning"
DETECT = "koma_detect"
DEBLUR = "koma_deblur"
PROGRESS: dict = {"prompt_id": None, "node": None, "value": 0, "max": 0, "at": 0.0}


def _guard():
    """Every request needs Koma's per-launch token; nothing else on this machine may
    queue work, read files or change settings through the loopback port."""
    from aiohttp import web
    from server import PromptServer

    server = PromptServer.instance
    expected = f"Bearer {TOKEN}"

    @web.middleware
    async def koma_token(request, handler):
        if not TOKEN or request.headers.get("Authorization", "") != expected:
            return web.Response(status=403, text="Koma runtime")
        return await handler(request)

    server.app.middlewares.insert(0, koma_token)

    async def progress(_request):
        return web.json_response(PROGRESS)

    server.app.router.add_get("/koma/progress", progress)

    send = server.send_sync

    def recording(event, data, sid=None):
        if event == "progress" and isinstance(data, dict):
            PROGRESS.update(
                prompt_id=data.get("prompt_id"),
                node=data.get("node"),
                value=int(data.get("value", 0)),
                max=int(data.get("max", 0)),
                at=time.time(),
            )
        elif event == "executing" and isinstance(data, dict) and data.get("node") is None:
            PROGRESS.update(node=None, at=time.time())
        return send(event, data, sid)

    server.send_sync = recording


def _stop_group():
    """Ends helper processes too. Koma starts the runtime as the leader of its own
    process group on macOS, so only that group is signalled; on Windows Koma's
    kill-on-close job object ends the whole tree instead."""
    if os.name == "posix" and os.getpgrp() == os.getpid():
        import signal

        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        os.killpg(os.getpgrp(), signal.SIGTERM)


def _watch_parent():
    """Ends the runtime when Koma is gone, also after a crash that skipped Koma's own
    shutdown. The start time guards against a reused process ID."""
    if not PARENT.isdigit():
        return
    import psutil

    pid = int(PARENT)
    try:
        born = psutil.Process(pid).create_time()
    except psutil.Error:
        os._exit(3)

    def alive():
        try:
            return psutil.Process(pid).create_time() == born
        except psutil.Error:
            return False

    def watch():
        while alive():
            time.sleep(1.0)
        logger.info("Koma: the app that started this runtime has exited; stopping")
        _stop_group()
        os._exit(0)

    threading.Thread(target=watch, name="koma-parent", daemon=True).start()


def _plain_name(name: str, suffixes: tuple[str, ...]) -> str:
    if (
        not name
        or name != os.path.basename(name)
        or name in (".", "..")
        or "/" in name
        or "\\" in name
        or ":" in name
        or not name.lower().endswith(suffixes)
    ):
        raise ValueError(f"Koma: {name!r} is not a plain file name")
    return name


def sha256_file(path: str) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as file:
        for block in iter(lambda: file.read(4 * 1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def _toolkit():
    """The MOSS Toolkit's loader module, found through its registered node class."""
    import nodes

    loader = nodes.NODE_CLASS_MAPPINGS.get("MOSSImageLoader")
    reference = nodes.NODE_CLASS_MAPPINGS.get("MOSSi2iReference")
    if loader is None or reference is None:
        raise RuntimeError("Koma: the MOSS Toolkit nodes are missing from this runtime")
    return sys.modules[loader.__module__], reference


class KomaMossLoader:
    """MOSS-Image DiT and VAE through the Toolkit's own loaders, without the text
    encoder: Koma's decensor prompt and empty negative are precomputed."""

    @classmethod
    def INPUT_TYPES(cls):
        return {
            "required": {
                "dit": ("STRING", {"default": "MOSS-Image-Base"}),
                "vae": ("STRING", {"default": "MOSS-Image-Base"}),
                "weight_dtype": (["default", "bf16", "fp32", "fp8_e4m3fn", "fp8_e4m3fn_fast"],),
                "fa2_fp16": ("BOOLEAN", {"default": True}),
            }
        }

    RETURN_TYPES = ("MODEL", "VAE")
    FUNCTION = "load"
    CATEGORY = "Koma"

    def load(self, dit, vae, weight_dtype, fa2_fp16):
        loader, _ = _toolkit()
        model = loader.load_dit(dit, weight_dtype)
        if fa2_fp16:
            loader.fa2_fp16_(model)
        roots = loader._roots("vae")
        if vae in roots:
            state = loader.read_weights(os.path.join(roots[vae], "vae"), "diffusion_pytorch_model")
            return (model, loader.load_vae(state))
        state, metadata = comfy.utils.load_torch_file(
            folder_paths.get_full_path_or_raise("vae", vae), return_metadata=True
        )
        return (model, loader.load_vae(state, metadata))


class KomaConditioning:
    """A precomputed conditioning file, used only if its SHA-256 matches."""

    @classmethod
    def INPUT_TYPES(cls):
        return {"required": {"name": ("STRING", {"default": ""}), "sha256": ("STRING", {"default": ""})}}

    RETURN_TYPES = ("CONDITIONING",)
    FUNCTION = "load"
    CATEGORY = "Koma"

    def load(self, name, sha256):
        path = folder_paths.get_full_path_or_raise(CONDITIONING, _plain_name(name, (".safetensors",)))
        actual = sha256_file(path)
        if actual != sha256.lower():
            raise RuntimeError(f"Koma: {name} has SHA-256 {actual}, expected {sha256}; refusing it")
        logger.info("Koma: conditioning %s sha256=%s verified", name, actual)
        return (load_conditioning(path),)


class KomaDecensorReference:
    """MOSS i2i Reference after proving that the adapter file it opens is the pinned one."""

    @classmethod
    def INPUT_TYPES(cls):
        return {
            "required": {
                "model": ("MODEL",),
                "vae": ("VAE",),
                "image": ("IMAGE",),
                "lora_name": ("STRING", {"default": "moss_i2i_decensor_v2.safetensors"}),
                "sha256": ("STRING", {"default": ""}),
                "resolution": ("INT", {"default": 1024, "min": 256, "max": 2048}),
                "ref_cache": (["gpu", "cpu", "off"],),
            }
        }

    RETURN_TYPES = ("MODEL", "LATENT")
    FUNCTION = "patch"
    CATEGORY = "Koma"

    def patch(self, model, vae, image, lora_name, sha256, resolution, ref_cache):
        name = _plain_name(lora_name, (".safetensors",))
        path = folder_paths.get_full_path_or_raise("loras", name)
        actual = sha256_file(path)
        if actual != sha256.lower():
            raise RuntimeError(
                f"Koma: adapter {name} has SHA-256 {actual}, expected {sha256}; refusing it"
            )
        logger.info(
            "Koma: adapter %s sha256=%s size=%d verified before loading",
            name,
            actual,
            os.path.getsize(path),
        )
        _, reference = _toolkit()
        node = reference()
        return getattr(node, reference.FUNCTION)(
            model, vae, image, name, 1.0, resolution, task="auto", ref_cache=ref_cache
        )


class KomaLoadImage:
    """A page from ComfyUI's input folder by bare name; ``mode`` reports whether it was
    grayscale, color or had alpha so the result can be written back the same way."""

    @classmethod
    def INPUT_TYPES(cls):
        return {"required": {"name": ("STRING", {"default": ""})}}

    RETURN_TYPES = ("IMAGE", "STRING")
    RETURN_NAMES = ("image", "mode")
    FUNCTION = "load"
    CATEGORY = "Koma"

    @classmethod
    def IS_CHANGED(cls, name):
        return sha256_file(os.path.join(folder_paths.get_input_directory(), _plain_name(name, (".png",))))

    def load(self, name):
        path = os.path.join(folder_paths.get_input_directory(), _plain_name(name, (".png",)))
        with Image.open(path) as opened:
            picture = node_helpers.pillow(ImageOps.exif_transpose, opened)
            picture.load()
        has_alpha = picture.mode in ("RGBA", "LA", "PA") or (
            picture.mode == "P" and "transparency" in picture.info
        )
        gray = picture.mode in ("L", "LA", "I", "I;16", "F", "1")
        mode = ("LA" if has_alpha else "L") if gray else ("RGBA" if has_alpha else "RGB")
        picture = picture.convert("RGBA" if has_alpha else "RGB")
        array = np.asarray(picture).astype(np.float32) / 255.0
        return (torch.from_numpy(array)[None,], mode)


class KomaSaveImage:
    """Writes the first image as an 8-bit PNG under a bare name in the output folder."""

    @classmethod
    def INPUT_TYPES(cls):
        return {
            "required": {
                "images": ("IMAGE",),
                "name": ("STRING", {"default": ""}),
                "mode": ("STRING", {"default": "RGB"}),
            }
        }

    RETURN_TYPES = ()
    FUNCTION = "save"
    OUTPUT_NODE = True
    CATEGORY = "Koma"

    def save(self, images, name, mode):
        name = _plain_name(name, (".png",))
        array = np.clip(images[0].detach().cpu().float().numpy() * 255.0 + 0.5, 0, 255).astype(np.uint8)
        picture = Image.fromarray(array, "RGBA" if array.shape[-1] == 4 else "RGB")
        if mode in ("L", "LA", "RGB", "RGBA"):
            if mode.startswith("L"):
                picture = picture.convert("LA" if mode == "LA" and picture.mode == "RGBA" else "L")
            elif mode == "RGB":
                picture = picture.convert("RGB")
        folder = folder_paths.get_output_directory()
        final = os.path.join(folder, name)
        partial = final + ".part"
        picture.save(partial, format="PNG", compress_level=4)
        os.replace(partial, final)
        return {"ui": {"koma": [{"name": name, "width": picture.width, "height": picture.height, "mode": picture.mode}]}}


class KomaUpscale:
    """Model upscaling in overlapping, feathered tiles. Starts at ``tile`` pixels and
    halves the tile on out-of-memory errors down to 128; alpha follows bilinearly."""

    @classmethod
    def INPUT_TYPES(cls):
        return {
            "required": {
                "upscale_model": ("UPSCALE_MODEL",),
                "image": ("IMAGE",),
                "tile": ("INT", {"default": 512, "min": 128, "max": 2048, "step": 64}),
                "overlap": ("INT", {"default": 32, "min": 8, "max": 256}),
            }
        }

    RETURN_TYPES = ("IMAGE",)
    FUNCTION = "upscale"
    CATEGORY = "Koma"

    def upscale(self, upscale_model, image, tile, overlap):
        device = upscale_model.patcher.load_device
        alpha = None
        if image.shape[-1] == 4:
            alpha, image = image[..., 3:4], image[..., :3]
        scale = max(upscale_model.scale, 1.0)
        needed = (tile * tile * 3) * image.element_size() * scale * 384.0 + image.nelement() * image.element_size()
        model_management.load_models_gpu([upscale_model.patcher], memory_required=needed, force_full_load=True)
        pixels = image.movedim(-1, -3).to(device)
        while True:
            try:
                steps = pixels.shape[0] * comfy.utils.get_tiled_scale_steps(
                    pixels.shape[3], pixels.shape[2], tile_x=tile, tile_y=tile, overlap=overlap
                )
                bar = comfy.utils.ProgressBar(steps)
                result = comfy.utils.tiled_scale(
                    pixels,
                    lambda a: upscale_model(a.float()),
                    tile_x=tile,
                    tile_y=tile,
                    overlap=overlap,
                    upscale_amount=upscale_model.scale,
                    pbar=bar,
                    output_device="cpu",
                )
                break
            except Exception as error:
                model_management.raise_non_oom(error)
                model_management.soft_empty_cache()
                tile //= 2
                if tile < 128:
                    raise
                logger.warning("Koma: out of memory, upscaling again with %d px tiles", tile)
        result = torch.clamp(result.movedim(-3, -1), 0.0, 1.0)
        if alpha is not None:
            alpha = comfy.utils.common_upscale(
                alpha.movedim(-1, -3).to(result), result.shape[2], result.shape[1], "bilinear", "disabled"
            )
            result = torch.cat((result, alpha.movedim(-3, -1)), dim=-1)
        return (result,)


class KomaDetect:
    """Censored regions on one page from a pinned detector. Every region the model finds
    at or above ``floor`` is written: class, score, box in page pixels and a grey mask
    the size of the box (inside at 255). Nothing is filtered by Koma's own rules."""

    @classmethod
    def INPUT_TYPES(cls):
        return {
            "required": {
                "name": ("STRING", {"default": ""}),
                "model": ("STRING", {"default": ""}),
                "model_id": ("STRING", {"default": ""}),
                "sha256": ("STRING", {"default": ""}),
                "floor": ("FLOAT", {"default": 0.05, "min": 0.0, "max": 1.0, "step": 0.01}),
                "output": ("STRING", {"default": ""}),
            }
        }

    RETURN_TYPES = ()
    FUNCTION = "detect"
    OUTPUT_NODE = True
    CATEGORY = "Koma"

    @classmethod
    def IS_CHANGED(cls, name, **_):
        return sha256_file(os.path.join(folder_paths.get_input_directory(), _plain_name(name, (".png",))))

    def detect(self, name, model, model_id, sha256, floor, output):
        page_path = os.path.join(folder_paths.get_input_directory(), _plain_name(name, (".png",)))
        output = _plain_name(output, (".json",))
        session = _detector(_plain_name(model, (".onnx",)), model_id, sha256, floor)
        with Image.open(page_path) as opened:
            picture = node_helpers.pillow(ImageOps.exif_transpose, opened)
            picture.load()
        page = np.asarray(picture.convert("RGB"))
        bar = comfy.utils.ProgressBar(1)
        if model_id == "hentai-mrcnn-268":
            from . import mrcnn

            feeds, window, molded = mrcnn.prepare(mrcnn.to_rgb(page))
            detections, masks = session.run(None, feeds)
            bar.update(1)
            found = mrcnn.regions(detections[0], masks[0], page.shape, molded, window)
        elif model_id == "yolo11m-seg-2d":
            from . import yolo

            feeds, molded = yolo.prepare(yolo.to_rgb(page))
            output0, output1 = session.run(None, feeds)
            bar.update(1)
            found = yolo.regions(output0[0], output1[0], page.shape, molded, floor=floor)
        else:
            raise ValueError(f"Koma: unknown detector {model_id!r}")
        folder = folder_paths.get_output_directory()
        stem = output[: -len(".json")]
        regions, written = [], []
        try:
            for k, region in enumerate(found):
                y1, x1, y2, x2 = region["box"]
                mask_name = f"{stem}-{k}.png"
                partial = os.path.join(folder, mask_name + ".part")
                Image.fromarray(region["mask"].astype(np.uint8) * 255, "L").save(partial, format="PNG")
                written.append((partial, os.path.join(folder, mask_name)))
                regions.append(
                    {
                        "class": region["class"],
                        "score": round(region["score"], 6),
                        "bounds": {"x": x1, "y": y1, "width": x2 - x1, "height": y2 - y1},
                        "mask": mask_name,
                    }
                )
            result = {
                "model": model_id,
                "revision": sha256.lower(),
                "width": picture.width,
                "height": picture.height,
                "regions": regions,
            }
            partial = os.path.join(folder, output + ".part")
            with open(partial, "w", encoding="utf-8") as file:
                json.dump(result, file)
            written.append((partial, os.path.join(folder, output)))
            for partial, final in written:
                os.replace(partial, final)
        finally:
            for partial, _ in written:
                if os.path.exists(partial):
                    os.remove(partial)
        logger.info("Koma: %s found %d regions on %s", model_id, len(regions), name)
        return {"ui": {"koma": [{"name": output, "regions": len(regions)}]}}


class KomaDeblur:
    """A pinned deblur model's full output for one page, at the page's size. Uses
    bfloat16 autocast on bfloat16-capable CUDA GPUs and runs the whole page when
    estimated working memory fits in free VRAM; otherwise tiles proactively with
    overlapping tiles averaged in float32 (Restormer's own tiling) so Windows WDDM
    does not silently spill into system RAM, stepping down on OOM. Alpha passes
    through untouched; grey pages arrive as three equal channels and are saved as luma."""

    @classmethod
    def INPUT_TYPES(cls):
        return {
            "required": {
                "image": ("IMAGE",),
                "model": ("STRING", {"default": ""}),
                "model_id": ("STRING", {"default": ""}),
                "arch": ("STRING", {"default": ""}),
                "sha256": ("STRING", {"default": ""}),
            }
        }

    RETURN_TYPES = ("IMAGE",)
    FUNCTION = "deblur"
    CATEGORY = "Koma"

    # Tile sizes (multiples of 8) and their overlap, from Restormer's demo.
    TILES = (720, 512, 384, 256)
    OVERLAP = 32

    def deblur(self, image, model, model_id, arch, sha256):
        from . import deblur_arch

        if arch not in deblur_arch.ARCHITECTURES:
            raise ValueError(f"Koma: unknown deblur network {arch!r}")
        patcher = _deblurrer(_plain_name(model, (".safetensors",)), model_id, arch, sha256)
        alpha = None
        if image.shape[-1] == 4:
            alpha, image = image[..., 3:4], image[..., :3]
        height, width = image.shape[1], image.shape[2]
        device = patcher.load_device
        bf16 = device.type == "cuda" and model_management.should_use_bf16(device)
        per_pixel = _DEBLUR_WORKING_BYTES[arch] // 2 if bf16 else _DEBLUR_WORKING_BYTES[arch]
        needed = height * width * per_pixel + image.nelement() * 4
        model_management.load_models_gpu([patcher], memory_required=needed, force_full_load=True)
        network = patcher.model
        pixels = image.movedim(-1, -3).to(device, torch.float32)
        multiple = deblur_arch.MULTIPLE[arch]
        if multiple > 1:
            pad = (0, (-width) % multiple, 0, (-height) % multiple)
            pixels = torch.nn.functional.pad(pixels, pad, "reflect")
        ph, pw = pixels.shape[2], pixels.shape[3]
        bar = comfy.utils.ProgressBar(1)
        remaining = list(self.TILES)
        tile = None
        if device.type == "cuda":
            budget = int(model_management.get_free_memory(device) * 0.85)
            whole = ph * pw * per_pixel
            if whole > budget:
                tile = next(
                    (t for t in remaining if min(t, ph) * min(t, pw) * per_pixel <= budget),
                    remaining[-1],
                )
                remaining = [t for t in remaining if t < tile]
                logger.info(
                    "Koma: deblurring %dx%d in %d px tiles (%s, est %.0f MiB > %.0f MiB VRAM budget)",
                    width,
                    height,
                    tile,
                    "bf16" if bf16 else "fp32",
                    whole / (1024 * 1024),
                    budget / (1024 * 1024),
                )
        tiles = iter(remaining)
        autocast = torch.autocast("cuda", dtype=torch.bfloat16) if bf16 else contextlib.nullcontext()
        with torch.no_grad(), autocast:
            while True:
                try:
                    if tile is None:
                        restored = network(pixels)
                    else:
                        restored = self._tiled(network, pixels, tile)
                    break
                except Exception as error:
                    model_management.raise_non_oom(error)
                    model_management.soft_empty_cache()
                    tile = next(tiles, None)
                    if tile is None:
                        raise
                    logger.warning("Koma: out of memory, deblurring again in %d px tiles", tile)
        bar.update(1)
        restored = torch.clamp(restored.float(), 0.0, 1.0)[..., :height, :width]
        result = restored.movedim(-3, -1).to("cpu", torch.float32)
        if alpha is not None:
            result = torch.cat((result, alpha.to(result)), dim=-1)
        return (result,)

    def _tiled(self, network, pixels, tile):
        _, _, h, w = pixels.shape
        tile = min(tile, h, w)
        if tile <= self.OVERLAP:
            return network(pixels)
        stride = tile - self.OVERLAP
        rows = list(range(0, h - tile, stride)) + [h - tile]
        columns = list(range(0, w - tile, stride)) + [w - tile]
        total = torch.zeros_like(pixels, dtype=torch.float32)
        count = torch.zeros_like(pixels, dtype=torch.float32)
        for y in rows:
            for x in columns:
                total[..., y : y + tile, x : x + tile].add_(
                    network(pixels[..., y : y + tile, x : x + tile]).float()
                )
                count[..., y : y + tile, x : x + tile].add_(1.0)
        return total.div_(count)


_DEBLURRERS: dict = {}
# Measured peak float32 activation bytes per pixel; bfloat16 uses half.
_DEBLUR_WORKING_BYTES = {"restormer": 10400, "nafnet-local": 2560}


def _deblurrer(model: str, model_id: str, arch: str, sha256: str):
    """The model as a ComfyUI patcher, so Koma's memory release unloads it like any
    other model. The bytes are hashed, their header must name ``model_id`` and ``arch``,
    and the network is built from exactly those bytes."""
    from safetensors.torch import load as load_safetensors

    from . import deblur_arch

    path = folder_paths.get_full_path_or_raise(DEBLUR, model)
    key = (path, sha256.lower(), arch)
    if key in _DEBLURRERS:
        return _DEBLURRERS[key]
    with open(path, "rb") as file:
        data = file.read()
    actual = hashlib.sha256(data).hexdigest()
    if actual != sha256.lower():
        raise RuntimeError(f"Koma: {model} has SHA-256 {actual}, expected {sha256}; refusing it")
    length = int.from_bytes(data[:8], "little")
    header = json.loads(data[8 : 8 + length]).get("__metadata__", {})
    if header.get("koma_model") != model_id or header.get("architecture") != arch:
        raise RuntimeError(f"Koma: {model} is not {model_id} for {arch}; refusing it")
    network = deblur_arch.ARCHITECTURES[arch]()
    network.load_state_dict(load_safetensors(data), strict=True)
    network.eval()
    patcher = comfy.model_patcher.CoreModelPatcher(
        network,
        load_device=model_management.get_torch_device(),
        offload_device=model_management.unet_offload_device(),
    )
    logger.info("Koma: deblur model %s sha256=%s verified, %s from %s", model_id, actual, arch, header.get("source"))
    _DEBLURRERS[key] = patcher
    return patcher


_DETECTORS: dict = {}

def _detector(model: str, model_id: str, sha256: str, floor: float):
    """An ONNX Runtime session for ``model``; one per model, id and floor, dropped when
    the runtime frees memory. The bytes the session is built from are hashed again."""
    import onnxruntime as ort

    path = folder_paths.get_full_path_or_raise(DETECT, model)
    key = (path, model_id, sha256.lower(), float(floor))
    if key in _DETECTORS:
        return _DETECTORS[key][0]
    providers = ["CPUExecutionProvider"]
    device = model_management.get_torch_device()
    if device.type == "cuda" and "CUDAExecutionProvider" in ort.get_available_providers():
        # torch already loaded the CUDA libraries; point ONNX Runtime at the same ones.
        ort.preload_dlls(directory=os.path.join(os.path.dirname(torch.__file__), "lib"))
        providers.insert(
            0,
            ("CUDAExecutionProvider", {"device_id": device.index or 0, "arena_extend_strategy": "kSameAsRequested"}),
        )
    with open(path, "rb") as file:
        model_bytes = file.read()
    actual = hashlib.sha256(model_bytes).hexdigest()
    if actual != sha256.lower():
        raise RuntimeError(f"Koma: {model} has SHA-256 {actual}, expected {sha256}; refusing it")
    if model_id == "hentai-mrcnn-268":
        from . import mrcnn

        session = ort.InferenceSession(mrcnn.with_floor(model_bytes, floor), providers=providers)
    elif model_id == "yolo11m-seg-2d":
        from . import yolo

        session = ort.InferenceSession(model_bytes, providers=providers)
        yolo.check_metadata(dict(session.get_modelmeta().custom_metadata_map))
    else:
        raise ValueError(f"Koma: unknown detector {model_id!r}")
    logger.info("Koma: detector %s (%s) sha256=%s verified, providers %s, floor %.2f", model, model_id, sha256, session.get_providers(), floor)
    _DETECTORS[key] = (session,)
    return session


def _free_detectors():
    """Detector sessions and deblur models go when ComfyUI unloads its models (Koma's
    idle unload)."""
    unload = model_management.unload_all_models

    def unloading(*args, **kwargs):
        if _DETECTORS:
            _DETECTORS.clear()
            logger.info("Koma: detector sessions released")
        result = unload(*args, **kwargs)
        if _DEBLURRERS:
            _DEBLURRERS.clear()
            logger.info("Koma: deblur models released")
        return result

    model_management.unload_all_models = unloading


folder_paths.folder_names_and_paths.setdefault(CONDITIONING, ([], {".safetensors"}))
folder_paths.folder_names_and_paths.setdefault(DETECT, ([], {".onnx"}))
folder_paths.folder_names_and_paths.setdefault(DEBLUR, ([], {".safetensors"}))

if not TOKEN:
    logger.error("Koma: KOMA_RUNTIME_TOKEN is missing; every request will be refused")
_guard()
_watch_parent()
_free_detectors()

NODE_CLASS_MAPPINGS = {
    "KomaMossLoader": KomaMossLoader,
    "KomaConditioning": KomaConditioning,
    "KomaDecensorReference": KomaDecensorReference,
    "KomaLoadImage": KomaLoadImage,
    "KomaSaveImage": KomaSaveImage,
    "KomaUpscale": KomaUpscale,
    "KomaDetect": KomaDetect,
    "KomaDeblur": KomaDeblur,
}
NODE_DISPLAY_NAME_MAPPINGS = {name: name for name in NODE_CLASS_MAPPINGS}
