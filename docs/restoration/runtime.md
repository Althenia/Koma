# Restoration runtime

Koma runs decensor, upscale, detect and deblur jobs in a private ComfyUI that it installs, starts and stops by itself. Nobody installs Python, pip, Git or ComfyUI by hand. This page records exactly what Koma installs and why. The signed list Koma reads is [`apps/desktop/assets/restore/manifest.json`](../../apps/desktop/assets/restore/manifest.json) (schema 1, serial 3, set `2026.12.31`, needs Koma 0.4.0-alpha.4 or later). When this page and the manifest disagree, the manifest wins.

## Pinned stack

| Component | Revision | License |
|---|---|---|
| ComfyUI | v0.50.0, [`908b255d`](https://github.com/Comfy-Org/ComfyUI/tree/908b255d84823bcd8449ce149bdd1ef3706a6490) | GPL-3.0 |
| ComfyUI-MOSS-Toolkit | 0.17.2, [`c7d6b94a`](https://github.com/sorryhyun/ComfyUI-MOSS-Toolkit/tree/c7d6b94af2d001641e57aad915754b71a57318d2) | Apache-2.0 |
| ComfyUI-Spectrum-KSampler | 3.0.0, [`0c190425`](https://github.com/sorryhyun/ComfyUI-Spectrum-KSampler/tree/0c190425d5f5adf28999c9d79e95745fb6b92d99) | MIT |
| MOSS-I2I decensor V2 adapter | [`48594019`](https://huggingface.co/sorryhyun/MOSS-I2I-LORAs/tree/48594019073ceb7fcf1cca3ce6a0c84e6eee545e/decensor) | Apache-2.0 |
| MOSS-Image-Base DiT and VAE | [`85975793`](https://huggingface.co/OpenMOSS-Team/MOSS-Image-Base/tree/85975793d8b3d432f1b6e27f352abaa4c2a4c0d3) | Apache-2.0 |
| MOSS-Image INT8 DiT (Comfy-Org) | [`2929efe3`](https://huggingface.co/Comfy-Org/MOSS-Image/tree/2929efe3cdd506c0a430bcfca70a9a8d805cc095) | Apache-2.0 |
| Real-CUGAN up2x/up4x latest conservative | [bilibili/ailab](https://github.com/bilibili/ailab/tree/main/Real-CUGAN), converted (see below) | MIT |
| hent-AI censor detector, model 268 (Mask R-CNN), ONNX export | [`vadik82/censor-mrcnn-onnx@30b3c4f0`](https://huggingface.co/vadik82/censor-mrcnn-onnx/tree/30b3c4f08810e2c4b3b0fc39fc6d522d930b64fa) `detector.onnx`, 254262335 bytes, `78760b67b3ed4c19ba6608d8c08b5f091630b89b1d08f91a56ee839e2a6d4345`; checked against [hent-AI](https://github.com/natethegreate/hent-AI) `weights268.zip` (see Detection) | MIT |
| Restormer motion deblurring weights | [`swz30/Restormer@68dc6ac4`](https://github.com/swz30/Restormer/tree/68dc6ac472db26f16361150cb7a96a1bc87da93f) `motion_deblurring.pth`, converted to `restormer-motion.safetensors` (104558592 bytes, `578118ef9bf1aee9fa50f7e1361648ef9cef0ff42628e085bec480106d9c10b2`), hosted on the `Althenia/Koma` `runtime-models` release | MIT |
| ONNX Runtime 1.32.0 | `onnxruntime-gpu` (CUDA 13 build) on `windows-x64-cuda`, `onnxruntime` elsewhere | MIT |
| CPython 3.12.16 | [python-build-standalone 20261215](https://github.com/astral-sh/python-build-standalone/releases/tag/20261215), `install_only_stripped` | PSF-2.0 |
| PyTorch 2.16.0 and Python packages | pypi.org, download.pytorch.org; see each wheel's METADATA | various |

Sources come from codeload zips of the exact commits, and Koma strips their top folder. Every download carries its size and SHA-256, and Koma refuses a mismatch.

## Profiles

| Profile | Torch | Wheels | Decensor DiT | Decensor floor |
|---|---|---|---|---|
| `macos-arm64-mps` | 2.16.0 (`macosx_14_0_arm64`) | 76 | MOSS-Image-Base bf16 shards (3 files, 10.16 GB) | MPS and 16 GiB memory, macOS 14+ |
| `windows-x64-cuda` | 2.16.0+cu132 (sm_120) | 91 | `moss_image_base_int8_convrot.safetensors` (5.41 GB, `f601c1e1…8e6f`) | CUDA and 8 GiB VRAM |
| `windows-x64-cpu` | 2.16.0+cpu | 77 | none: decensor is refused on CPU | — |

- **Interpreters:**
  - macOS: `cpython-3.12.16+20261215-aarch64-apple-darwin-install_only_stripped.tar.gz`, `608715a9…7255`.
  - Windows: `cpython-3.12.16+20261215-x86_64-pc-windows-msvc-install_only_stripped.tar.gz`, `51ce1061…31da`.
- **Device floors:** the floors in the table above are what Koma checks first. Acceleration counts only after the installed runtime's device matmul matches the CPU result. Device presence alone counts for nothing.
- **Shared by every decensor profile:**
  - Adapter `loras/moss_i2i_decensor_v2.safetensors`: 148721896 bytes, `03079f964e75377a32e4b1f796cbec54c40fbf005b34ed2fde0fcd64d87c20f9`.
  - The MOSS-Image-Base VAE: 249521372 bytes, `c3bdf94d…f17a`.

## Reviewed masks: DiffusionCreamPy

The reader’s **Decensor** action runs local API adaptations of Schwi-AI’s [Bar-CNet++](https://github.com/Schwi-AI/DiffusionCreamPy/blob/main/workflows/DiffusionCreamPy-Bar-CNet%2B%2B.json) and [Mosaic-CNet++](https://github.com/Schwi-AI/DiffusionCreamPy/blob/main/workflows/DiffusionCreamPy-Mosaic-CNet%2B%2B.json) templates (source blobs `4ee8fa4e` and `2bcd3d73`). The repository provides ComfyUI workflows, not a Python package. The API graphs are `cream_bar.json` and `cream_mosaic.json`. They preserve the SDXL checkpoint, prompts, Union conditioning and 10-step Euler/beta sampler. Bar removal uses repaint with a black control mask (CFG 5, denoise 1); mosaic uses a four-level tile hint and masked latent conditioning (CFG 7, denoise 0.5).

Koma supplies the reviewed mask as inverse alpha rather than requiring green paint or a mask editor in ComfyUI. It groups the selected areas by kind, gives bars priority on overlaps, adds 128 pixels of context and composites back at source resolution with a four-pixel feather. Native ComfyUI nodes replace the external node packs; Koma handles cropping, resizing and blending instead of the templates’ shader, color matching and crop/merge nodes. This is not a pixel-identical export of the browser workflows.

These two additional model files are pinned by the application in `restore/manifest.rs` so existing signed runtime sets can add the feature without replacing their manifest. They use the same verified download, import and repair paths. Neither is needed by detection alone or by Auto.

| Model | Bytes | SHA-256 |
| --- | ---: | --- |
| [Animagine XL 4.0 Opt](https://huggingface.co/cagliostrolab/animagine-xl-4.0/tree/2b7c1b397761bf5bd3cc42e5b39ec99314a75a96), OpenRAIL++ | 6938350040 | `6327eca98bfb6538dd7a4edce22484a1bbc57a8cff6b11d075d40da1afb847ac` |
| [ControlNet Union SDXL ProMax](https://huggingface.co/xinsir/controlnet-union-sdxl-1.0/tree/801a4a3fa3d4c936f4feea95b98607bc6726f80c), Apache-2.0 | 2513342408 | `9fae2e50cb431bfcbe05822b59ec2228df545ef27f711dea8949e9f4ed9f7cdc` |

**Decensor book** queues detection and DiffusionCreamPy together. Existing matching masks and edits are frozen when queued. Unscanned pages run detection first. Only confident or explicitly included areas are rebuilt; a page with no selected pixels never runs diffusion. After reconstruction, Koma checks the source-size composite for bars before optional deblurring or enlargement. A bar at or above the review threshold (default 0.85) withholds the preview unless it lies entirely within an explicitly excluded region. The check does not overwrite saved masks. It is not a guarantee of visual quality. Missing pages count as failures. **Use previews** checks the sources and stored previews before a single index update, preserving previously chosen versions. Review and comparison remain available per page.

## Auto: MOSS decensor settings

These values come from the V2 workflow and its model card. They are fixed in the manifest and filled into [`graphs/decensor.json`](../../apps/desktop/assets/restore/graphs/decensor.json):

| Setting | Value |
|---|---|
| Resolution | 1024 |
| Steps | 50 |
| CFG | 3.0 |
| Sampler and scheduler | `er_sde`, `normal` |
| Shift | 5.0 |
| Uncond skip blocks | `22` |
| Spectrum sampler | on |
| `torch.compile` | off |

- **Adapter check:** `KomaDecensorReference` hashes the adapter at load time and refuses any file other than V2 (`03079f96…20f9`).
- **Conditioning:** decensor uses a fixed caption, so Koma ships the conditioning instead of the 9.8 GB text encoder:
  - `decensor_positive.safetensors`, `ccd58d0b…cd10`
  - `decensor_negative.safetensors` (empty prompt), `dc63c1fc…811c`
- **How the conditioning was made:** the upstream int8 text encoder encoded both prompts once, through [`scripts/restore/dev_nodes/koma_dev`](../../scripts/restore/dev_nodes/koma_dev). `KomaConditioning` checks both hashes before use.

## Upscaler weights

The official Real-CUGAN "latest conservative" files are legacy (pre-1.6) PyTorch pickles. Torch 2.6 and later refuse them under `weights_only=True`, and unpickling them can run code. So Koma never loads them on a person's computer.

- **Conversion:** [`scripts/restore/convert_cugan.py`](../../scripts/restore/convert_cugan.py) converts them once at release time:
  1. It refuses any file whose SHA-256 differs from the official release.
  2. It unpickles only those pinned bytes.
  3. It requires a plain dict of string names to tensors.
  4. It writes safetensors with a sorted header, so the same weights always give the same bytes.
- **Shipped files:** the results live inside Koma at `apps/desktop/assets/restore/upscale/`:

  | File | Size | SHA-256 | From (official file and SHA-256) |
  |---|---|---|---|
  | `up2x-latest-conservative.safetensors` | 5144080 | `0fc70efd055471d5933bfb699897c2008e6a74e9c2bd082765f3f0bd45f68e64` | `up2x-latest-conservative.pth`, `6cfe3b23687915d08ba96010f25198d9cfe8a683aa4131f1acf7eaa58ee1de93` |
  | `up4x-latest-conservative.safetensors` | 5633120 | `24100b88f0f539729e527cc87bdaa968175f51b883459e0d740992925ce6113a` | `up4x-latest-conservative.pth`, `a8c8185def699b0883662a02df0ef2e6db3b0275170b6cc0d28089b64b273427` |

- **Source:** the official files come from bilibili's Real-CUGAN Google Drive folder (`1UFgpV14uEAcgYvVw0fJuajzy1k7JIz6H`), and their bytes match the Hugging Face LFS objects.
- **Equivalence:** `convert_cugan.py --check` loads the original and the converted weights through spandrel, as ComfyUI does, and requires identical output. Both gave a max difference of 0.0 on a 128×128 crop of a Pepper&Carrot page.
- **At install and repair:** Koma writes both files into each set and checks them against the manifest. Repair rewrites a damaged copy from Koma itself, without the network.
- **Upscale settings:** tile 512, overlap 32. `KomaUpscale` halves the tile when memory runs out.

## Detection

`Work::Detect { model: hentai-mrcnn-268 }` runs hent-AI's published censor detector, model 268, on a whole page. Koma adds no rules of its own. Every profile installs it with `Feature::Detect`, together with ONNX Runtime 1.32.0 in the base runtime, on the GPU set and the CPU set. Koma ships no detector weights: the ONNX file (254 MB) is downloaded from the pinned Hugging Face revision into `models/koma_detect/hentai-mrcnn-268.onnx`. The node hashes it before it opens a session and refuses any other file.

- **Inputs:** `koma_nodes/mrcnn.py` ports Matterport's inference I/O from hent-AI's `mrcnn` package to NumPy: `resize_image` (square, 800/1024), `mold_image`, `compose_image_meta`, `generate_pyramid_anchors` and `unmold_detections` with `unmold_mask`. The settings are hent-AI's `HentaiConfig`: classes `bar` and `mosaic`, at most 35 detections, class-wise NMS at IoU 0.3, mask threshold 0.5.
- **Floor:** the graph's own `DETECTION_MIN_CONFIDENCE` is a scalar constant (`mrcnn_detection/GreaterEqual/y:0`, 0.75 upstream). `mrcnn.with_floor` sets it to 0.05 in the model bytes in memory before the session opens. ONNX Runtime ignores a replacement passed through the session options once that constant sits on the GPU, and only warns about it. The function refuses a graph whose constant isn't hent-AI's 0.75 in exactly one place, and it changes no other tensor and no node. Koma's thresholds apply after the job.
- **Device:** CUDA through ONNX Runtime's CUDA execution provider, using the CUDA 13 libraries the cu132 torch wheel brings. Everywhere else it runs on the CPU. Sessions are released when the runtime frees memory on idle.
- **Result:** `<output>.json` (model, revision = the file's SHA-256, page size, regions with class, score and bounds) and `<output stem>-<k>.png`, one 0/255 mask the size of each region's bounds. The JSON is written last.

### The ONNX file is model 268

The export is a third party's, so Koma checked it against the author's own weights. Those are `weights268.zip` from the Dropbox link in hent-AI's README (235670247 bytes, `d8063fa2…13e6`), which holds `weights.h5` (255879648 bytes, `69f3860b…bd9b`, Keras 2.2.0). hent-AI's README names `export_onnx.py` as the export script, but its `master` has no such file, so Koma checked the weights and the outputs directly:

- **Weights:** all 233 weight layers of `weights.h5` (62,555,550 parameters) were found in `detector.onnx`, the largest difference being 3.95e-7. Batch norms are folded into the convolutions (ε 1e-3), and the frozen batch norms of the heads are shared constants. Every ONNX weight tensor above 64 values traces back to the h5 file, apart from one integer index range.
- **Graph:** upstream hent-AI ran on TensorFlow 1.15.5 with Keras 2.2.5 and hent-AI's own `mrcnn` code, on 6 Pepper&Carrot pages (CC-BY 4.0, David Revoy). The pages carried 11 synthetic mosaics and bars, and one page had none. The ONNX graph was fed the same molded inputs. Detections match exactly (largest difference 2e-6) and masks match within 2.1e-5, at floor 0.75 and at 0.05.
- **Koma's path:** `mrcnn.py` produces the same anchors and meta as upstream. Its resize matches skimage within 2.3e-10 (a few hundred of 3.1 M pixel values round the other way). On all 12 page runs Koma found the same number of regions as upstream, with the same classes, box IoU at least 0.994, score difference at most 0.00145 and mask IoU at least 0.992.

## Deblur

`Work::Deblur { model: restormer-motion }` runs Restormer's motion deblurring network on a whole page. Every profile installs it with `Feature::Deblur`; Koma ships no deblur weights in the app binary. The converted safetensors file (104.6 MB, `578118ef…10b2`) is downloaded on first use from `Althenia/Koma`'s `runtime-models` GitHub release into `models/koma_deblur/restormer-motion.safetensors`. `KomaDeblur` verifies the SHA-256 before loading and refuses any other file.

- **Conversion and parity:** [`scripts/restore/convert_deblur.py`](../../scripts/restore/convert_deblur.py) verifies the official `motion_deblurring.pth` (`194e38fb…da31`), loads it with `weights_only=True`, checks keys against `koma_nodes/deblur_arch.py` and writes sorted safetensors so people's machines never unpickle weights. `--check` verified a maximum difference of 0.0 between the official `.pth` and converted safetensors, and 0.0 between Restormer's own repository class and `deblur_arch.py`.
- **Precision and memory:** on bfloat16-capable CUDA GPUs, `KomaDeblur` runs under `torch.autocast("cuda", dtype=torch.bfloat16)` and checks estimated working memory (`5200` bytes/pixel in bf16, `10400` in fp32 for Restormer) against 85 % of free VRAM. When a page exceeds the budget, it tiles proactively with overlapping tiles (`720`, `512`, `384`, `256` px; 32 px overlap, averaged in float32) so Windows WDDM does not silently spill into system RAM, stepping down further on OOM. Alpha channels pass through untouched.

## How the runtime runs

- **Launch:**
  - Command: `python -E -s main.py --listen 127.0.0.1 --port <random free port> --front-end-root <empty folder> --disable-auto-launch --offline`.
  - Input, output, temp and user folders all live in the set's `work/`, and models come from `extra_model_paths.yaml`.
  - Hugging Face and Torch caches stay inside the work folder, offline flags are set, and the user site is off.
- **Access:** `koma_nodes` requires a per-launch bearer token (`KOMA_RUNTIME_TOKEN`) on every HTTP and WebSocket request and fails closed without it. It also exits when Koma does (`KOMA_PARENT_PID`).
- **Process tree:** Koma owns it. On macOS that is a process group; on Windows, a kill-on-close job object. Startup reconciliation kills a leftover runtime only if its executable is Koma's own set interpreter.
- **Storage:** everything sits under one per-user Koma folder: `%LOCALAPPDATA%\Koma` on Windows, Koma's data folder on macOS. Inside it:
  - `downloads/` holds resumable `.part` files.
  - `blobs/` holds verified models, hard-linked into sets.
  - `staging/<id>` becomes `sets/<id>` only after the smoke test passes.
  - `state.json` and `runtime.json`.
- **Updates and rollback:** a remote manifest replaces the embedded one only with a valid Ed25519 signature, a higher serial and a met `min_app`. Rollback switches to the previous set. Only the public key ([`manifest-key.pub`](../../apps/desktop/assets/restore/manifest-key.pub)) is in the repository.

## Measured on an RTX 5080

These results come from the user's Windows 11 PC: RTX 5080 16 GB, driver 621.47, Core Ultra 7 265K. `scripts/restore/check` (`restore-check`) drove Koma's own service. The test page was Pepper&Carrot E01P01 (CC-BY 4.0, David Revoy) at 1200×1660, with two synthetic 12 px mosaic blocks.

| Check | Result |
|---|---|
| Clean install, `windows-x64-cuda` | 8.35 GB downloaded, ready in 360 s. Device probe: torch 2.16.0+cu132, capability 12.0, bf16. |
| Interrupted download | Stopped with 874,709,036 bytes of the DiT kept. The resume fetched the remaining 4,937,234,028 bytes, then passed the checksum. |
| Removal | Frees all 16.06 GB. |
| Upscale 2× and 4× | 2400×3320 in 9.9 s; 4800×6640 in 9.2 s, including the runtime start. |
| Decensor | 864×1200, cold 19.75 s (first step 10.7 s), warm 10.52 s. The same seed gives byte-identical output. |
| V2 proof | The runtime log shows adapter `03079f96…20f9` (148721896 bytes) verified before loading, and 168 weights patched. A damaged adapter is refused. |
| Peak VRAM | 14402 of 16303 MiB in use during decensor, with the desktop using 3341 MiB before the run. |
| Idle | Unload after 20 s idle released VRAM from 11234 to 3820 MiB. The stop at 60 s left 3351 MiB. No process outlived the run. |
| Repair | A damaged adapter and a damaged runtime file were repaired in 153.6 s. |
| Update and rollback | A bad signature is refused. A signed serial-2 list installs, activates and runs. Rollback returns to serial 1. |
| Offline | With every address unreachable, the installed set still runs jobs, and the update check reports Offline. |
| 8 GB card, simulated | CUDA allocations capped at 8 GiB, with ComfyUI told to plan for about 8 GB. Decensor finishes in 17.9 s with output byte-identical to the uncapped run. |
| No GPU (`--cpu`) | The `windows-x64-cpu` set installs in 78 s (408 MB). 2× upscale takes 13.55 s. Decensor is refused with `ProcessorOnly`. |
| Serial 3 batch detection (run 3) | `hentai-mrcnn-268`, 348/348 pages in 367.21 s (cold 9.21 s; warm median 1038 ms at 1200×1660, 1023 ms at 720×1000). |
| Serial 3 batch deblur (run 3) | `restormer-motion`, 96/96 pages in 144.40 s with bf16 + VRAM-budget tiling (cold 22.07 s; warm median 1796 ms at 1200×1660, 774 ms at 720×1000), vs 1161 s in fp32 without tiling. |
| Serial 3 batch upscale (run 3) | Real-CUGAN 2×: 24/24 pages in 14.53 s (cold 8.21 s, warm median 265 ms). Real-CUGAN 4×: 24/24 pages in 13.00 s (cold 6.89 s, warm median 265 ms). |

### Koma's path against the upstream workflow

These runs use the same input, seed 20 and settings, on the same RTX 5080. The upstream run is the published V2 workflow, with the live int8 text encoder and Caption Helper and the bf16 vendor DiT, and `compile` off as in Koma. Mean absolute difference from the upstream result, on a 0–255 scale:

| Run | Whole page | Pot region | Cat region |
|---|---|---|---|
| Koma graph, bf16 DiT, shipped conditioning | 0.56 | 0.65 | 0.84 |
| Koma Windows path, int8 DiT | 1.91 | 2.34 | 3.62 |
| For scale: the mosaic input | — | 9.38 | 13.25 |

- **Conditioning:** encoding the decensor prompt on CUDA gives the same shapes, attention masks and pooled output as the shipped files (encoded on Apple CPU). The embeddings differ by at most 0.53 (positive) and 0.66 (negative), against values up to 49.9.
- **DiT precision:** the int8 DiT changes fine detail only; the composition matches upstream.
