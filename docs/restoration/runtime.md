# Restoration runtime

Koma runs decensor and upscale jobs in a private ComfyUI that it installs, starts and stops by itself. Nobody installs Python, pip, Git or ComfyUI by hand. This page records exactly what Koma installs and why. The signed list Koma reads is [`apps/desktop/assets/restore/manifest.json`](../../apps/desktop/assets/restore/manifest.json) (schema 1, serial 1, set `2026.12.30`, needs Koma 0.4.0-alpha.4 or later). When this page and the manifest disagree, the manifest wins.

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
| CPython 3.12.16 | [python-build-standalone 20261215](https://github.com/astral-sh/python-build-standalone/releases/tag/20261215), `install_only_stripped` | PSF-2.0 |
| PyTorch 2.16.0 and Python packages | pypi.org, download.pytorch.org; see each wheel's METADATA | various |

Sources come from codeload zips of the exact commits, and Koma strips their top folder. Every download carries its size and SHA-256, and Koma refuses a mismatch.

## Profiles

| Profile | Torch | Wheels | Decensor DiT | Decensor floor |
|---|---|---|---|---|
| `macos-arm64-mps` | 2.16.0 (`macosx_14_0_arm64`) | 73 | MOSS-Image-Base bf16 shards (3 files, 10.16 GB) | MPS and 16 GiB memory, macOS 14+ |
| `windows-x64-cuda` | 2.16.0+cu132 (sm_120) | 88 | `moss_image_base_int8_convrot.safetensors` (5.41 GB, `f601c1e1…8e6f`) | CUDA and 8 GiB VRAM |
| `windows-x64-cpu` | 2.16.0+cpu | 74 | none: decensor is refused on CPU | — |

- **Interpreters:**
  - macOS: `cpython-3.12.16+20261215-aarch64-apple-darwin-install_only_stripped.tar.gz`, `608715a9…7255`.
  - Windows: `cpython-3.12.16+20261215-x86_64-pc-windows-msvc-install_only_stripped.tar.gz`, `51ce1061…31da`.
- **Device floors:** the floors in the table above are what Koma checks first. Acceleration counts only after the installed runtime's device matmul matches the CPU result. Device presence alone counts for nothing.
- **Shared by every decensor profile:**
  - Adapter `loras/moss_i2i_decensor_v2.safetensors`: 148721896 bytes, `03079f964e75377a32e4b1f796cbec54c40fbf005b34ed2fde0fcd64d87c20f9`.
  - The MOSS-Image-Base VAE: 249521372 bytes, `c3bdf94d…f17a`.

## Decensor settings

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

### Koma's path against the upstream workflow

These runs use the same input, seed 20 and settings, on the same RTX 5080. The upstream run is the published V2 workflow, with the live int8 text encoder and Caption Helper and the bf16 vendor DiT, and `compile` off as in Koma. Mean absolute difference from the upstream result, on a 0–255 scale:

| Run | Whole page | Pot region | Cat region |
|---|---|---|---|
| Koma graph, bf16 DiT, shipped conditioning | 0.56 | 0.65 | 0.84 |
| Koma Windows path, int8 DiT | 1.91 | 2.34 | 3.62 |
| For scale: the mosaic input | — | 9.38 | 13.25 |

- **Conditioning:** encoding the decensor prompt on CUDA gives the same shapes, attention masks and pooled output as the shipped files (encoded on Apple CPU). The embeddings differ by at most 0.53 (positive) and 0.66 (negative), against values up to 49.9.
- **DiT precision:** the int8 DiT changes fine detail only; the composition matches upstream.
