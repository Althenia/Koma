---
type: Analysis
title: Koma 0.4.0-alpha.5 acceptance, local image restoration
description: Acceptance report for the 0.4.0-alpha.5 pre-release covering local image restoration and provider tabs, with passed, failed, skipped, blocked and unrun checks kept apart.
status: active
verified: []
sources:
  - {id: coverage, resource: 'repo:///docs/coverage/Restoration.csv', title: Restoration requirements, code and checks}
  - {id: evaluation, resource: 'repo:///docs/restoration/evaluation.md', title: Detection, deblur and upscale evaluation}
  - {id: runtime, resource: 'repo:///docs/restoration/runtime.md', title: Runtime stack, pins and RTX 5080 measurements}
  - {id: design, resource: 'repo:///docs/design/restoration/README.md', title: Stitch references and native captures}
  - {id: map, resource: 'repo:///docs/design/feature-map.csv', title: Controls and their routes}
---

# Koma 0.4.0-alpha.5 acceptance: local image restoration

**Pre-release verified for Windows x64 and packaged for macOS arm64.** Both platform packages were built and tested from commit `0a8ddfc53cb1` on branch `restoration` (which includes browser-style provider tabs integrated linearly from `provider-tabs` plus the full local image restoration pipeline using published models under signed manifest serial 3). Zero code, asset, or packaged-documentation files changed between `0a8ddfc53cb1` and the `v0.4.0-alpha.5` tag commit; the trailing commit records this acceptance report, updated coverage statuses, and refreshed Windows native captures.[^coverage]

Verification ran on:

- **Windows 11 x64:** NVIDIA GeForce RTX 5080 (16 GB, driver 621.47), Intel Core Ultra 7 265K, MSVC toolchain (`1.101.0`), release packages from `scripts/windows.ps1` and `scripts/package_test.ps1`.
- **macOS 26 (Apple silicon):** Apple M5 Pro, Cargo `1.101.0`, release packages from `scripts/macos.sh` with ad-hoc `codesign --verify`.

## Passed

| Check | Evidence |
| --- | --- |
| Windows x64 workspace formatting, Clippy (`-D warnings`), locked test suite, and packaging on `0a8ddfc53cb1` (652 passed, 0 failed across 87 binaries) | `scripts/windows.ps1` (exit 0); `scripts/package_test.ps1` (exit 0); extracted `Koma-x64.zip` reports `Koma 0.4.0-alpha.5 (0a8ddfc53cb1) x86_64-pc-windows-msvc` with `login/SignIn.exe` and `docs/` intact |
| macOS arm64 workspace formatting, Clippy (`-D warnings`), locked test suite, ad-hoc signing, and packaging on `0a8ddfc53cb1` (706 passed, 0 failed across 87 binaries) | `scripts/macos.sh` (exit 0); `codesign --verify` valid on disk and satisfies Designated Requirement for `Koma.app` and `KomaSignIn`; extracted `Koma-macos-arm64.zip` and mounted `Koma-0.4.0-alpha.5-arm64.dmg` both report `Koma 0.4.0-alpha.5 (0a8ddfc53cb1) aarch64-apple-darwin` |
| Restoration integration suites (103 tests across 5 files) | `restore_runtime.rs` (44), `restore_service.rs` (29), `restore_pipeline.rs` (15), `restore_plan.rs` (8), `restore_lens.rs` (7): manifest signature/serial/path checks, resumable/corrupt fetch, rollback, hard-linked blobs, process-tree ownership, idle unload, repair, model import, detect/deblur/upscale/decensor graphs, zero-call guard without accepted mask, outside-mask byte identity, stale-result rejection, export, revert |
| Localization, settings, control map, coverage, and design rules | `apps/desktop/tests/locale.rs` (8 tests, 5 locales); `apps/desktop/tests/settings.rs` (4 tests); `python3 -B scripts/journeys --map-only` (748 rows, 0 unmatched)[^map]; `python3 -B scripts/coverage.py` (2745 leads, 564 targets, 79 scenarios); `design_md.py lint DESIGN.md --strict` (0 errors, 0 warnings) |
| Packaged Windows GUI end-to-end flow on RTX 5080 with published models (`RestoreTest.exe real` driving packaged `Koma.exe` from `Koma-x64.zip`, 2049×1152 at 144 dpi) | Clean runtime setup ready in 149 s (live CUDA `NVIDIA GeForce RTX 5080`, `torch 2.16.0+cu132`, manifest serial 3); `Find → Rebuild → Enlarge 2×` on 3 Pepper&Carrot pages settled in 49 s (`Done · 3 of 3 pages · Find → Rebuild → Enlarge 2×`); compare with mask on/off, fit/actual pixels, split moved, original toggle, `"Enhanced · generated detail is an approximation"` label visible; accepted pages 1–3; exported `001.png`–`003.png` (2400×3320) to folder and CBZ; reimported as `"Pepper and Carrot E01 (enhanced)"`; 3 originals byte-identical; no orphan runtime process (821 ms after exit); refreshed captures in [docs/design/restoration](design/restoration/README.md)[^design] |
| Packaged Windows GUI on-demand deblur download & run (`RestoreTest.exe deblur`, RTX 5080) | Downloaded `restormer-motion.safetensors` (`578118ef…10b2`) live from `Althenia/Koma` `runtime-models` release (ready in 11 s); `Find → Deblur` on 3 pages settled in 16 s (`Done · 3 of 3 pages · Find → Deblur`); no orphan runtime process (814 ms after exit) |
| Packaged Windows GUI journeys, CPU-only blocker, UI Automation invoke, and mouse click (`RestoreTest.exe journey`, `cpu`, `invoke`, `mouse`) | `journey` passed dark and light at 1366×768 (`2049×1152`) and 800×600 (`1200×900`) with `restore-run` and `restore-close` fully inside client bounds; `cpu` hides Rebuild (`"Not available on this computer"`, amber blocker `"Rebuilding mosaics would take hours on the processor, so it is off here."`, button `"Find mosaics on 1 page"`); `invoke` (setup card 0 ms, working 25 ms) and `mouse` (setup card 462 ms, working 490 ms, progress advancing 0 KB → 23 MB in 1.5 s) both close the sheet and start setup |
| Isolated real user Library verification on RTX 5080 (`0a8ddfc53cb1`, read-only copies of 3 real 1024×1024 pages, scratch deleted afterward) | `detect` 3/3 in 12.05 s (0 raw / 0 Auto / 0 review false positives, shutdown 136 ms); `deblur` 3/3 in 10.76 s (1024×1024 RGB, shutdown 111 ms); `upscale 2×` 3/3 in 8.94 s (2048×2048 RGB, shutdown 107 ms); `upscale 4×` 3/3 in 11.74 s (4096×4096 RGB, shutdown 98 ms); `offline 2×` 1/1 in 12.41 s with network blocked (shutdown 95 ms); source archive SHA-256 and copied inputs byte-identical before and after |
| Runtime lifecycle and MOSS V2 upstream parity on RTX 5080 (`restore-check`) | Clean install (8.35 GB, 360 s), interrupted download resume (874.7 MB kept + 4.937 GB resumed, checksum passed), full removal (16.06 GB freed), repair of damaged adapter and runtime file (153.6 s), signed update/rollback (serial 1 → 2 → 1, bad signature refused), offline reuse, idle VRAM unload (11,234 → 3,820 MiB) and stop (3,351 MiB) with zero orphans, simulated 8 GB card (byte-identical), `--cpu` fallback (`ProcessorOnly`), MOSS V2 hash proof (`03079f96…20f9`) and upstream parity (whole-page MAD 0.56 bf16 / 1.91 int8)[^runtime] |
| Held-out model evaluation on real art (Run 3, RTX 5080, published models) | `hentai-mrcnn-268` on Pepper&Carrot: 0.986 precision (71/72), 0.986 recall (71/72), 0.827 mean IoU, 98.6 % Auto share, 0/24 clean false positives; `restormer-motion` (bf16 + VRAM-budget tiling, 96/96 pages in 144.40 s, 8× faster than fp32): +6.19 dB / +0.108 SSIM on real-art motion blur (12/12 above sharpen-only) and 48.40 dB / 0.999 SSIM on sharp art (Auto leaves deblur off); Real-CUGAN beats bicubic and sharpen-only at 4× (+1.54 / +1.18 dB on P&C) and in PSNR at 2× (+0.71 / +0.84 dB on P&C)[^evaluation] |
| macOS enhancing journey in sandboxed test app | `python3 -B scripts/journeys --only "pages are enhanced"` at 1366×768 and 800×600 in dark and light (28 captures, selection in [docs/design/restoration](design/restoration/README.md))[^design] |

## Failed / Open quality notes

| Check | What happened | Disposition |
| --- | --- | --- |
| Aggregate synthetic detection thresholds (Run 3) | On the combined held-out suite, `hentai-mrcnn-268` failed the aggregate synthetic bars (0.717 precision [246/343], 0.683 recall [246/360], clean Auto 21.5 % [31/144]) because procedural `synth::page` drawings and synthetic look-alike fills trigger the comic-trained Mask R-CNN differently from painted comic art, while real-art Pepper&Carrot pages passed every threshold (0.986 precision, 0.986 recall, 0.827 IoU, 0/24 clean FP)[^evaluation] | Accepted for `0.4.0-alpha.5` under MIT license rather than shipping the AGPL-3.0 fallback |
| Deblur PSNR on mild defocus (`σ = 1.5`) | `restormer-motion` is trained for motion blur; on mild defocus (`σ = 1.5`) it trails sharpen-only by -1.34 dB on P&C while gaining +6.19 dB on motion blur[^evaluation] | Mitigated by keeping deblur off under Auto and offering it as an explicit opt-in step |
| Visual inspection notes from `0a8ddfc53cb1` Windows captures | (1) In the 3-panel synthetic Pepper&Carrot crops, MOSS-I2I V2 leaves partial 12 px grid periodicity and hard mask edges inside reconstructed boxes (verified identical to the upstream MOSS-I2I V2 bf16 + live text encoder workflow on the same RTX 5080 crop; speech-bubble lettering outside masks stays untouched). (2) During first-use setup, `"To download"` reports remaining bytes across all requested features while the progress line reports stage-1 base runtime bytes (`of 2.9 GB`) before the device probe and displays the raw wheel filename. (3) In the Windows `journey` run, `light-sheet-1366x768.png` rendered dark over the reader while `light-settings-enhancement-1366x768.png` rendered light | Tracked for post-alpha.5 polish; no functional, safety, or data-integrity defect |

## Blocked

None.

## Skipped

- Removing or replacing the Windows-only ONNX sharpener (key `E`) stays held until an explicit user decision on whether existing behavior should be retired.

## Not run

- Live first-use runtime setup and MPS inference inside the packaged macOS app (`macos-arm64-mps`); macOS verification covers workspace tests (706/706), ad-hoc signing, DMG/ZIP packaging, and launched version checks.
- Windows scaling captures at 100 %, 125 %, and 200 % and dedicated `1920×1080` renders (Windows GUI checks ran at 150 % / 144 dpi in 1366×768 and 800×600 viewports).
- Pointer-driven mask brush painting, Cmd/Shift-click library multi-select, mouse-drag split handle, motion-on (non-reduced-motion) transitions, and persisted recipe recall across relaunch in the live GUI (covered by unit/geometry tests and keyboard journeys).
- Standalone `scripts/desktop_test.ps1` across the 8 non-restoration navigation views on `0a8ddfc53cb1` (baseline recorded in `docs/verification/display.csv`; restoration and provider tabs verified by `RestoreTest.exe` and workspace tests).

## Packages

Built and verified from commit `0a8ddfc53cb1` (`Koma 0.4.0-alpha.5`), published on GitHub Releases as `v0.4.0-alpha.5`:

| File | Platform | Bytes | SHA-256 |
| --- | --- | ---: | --- |
| `Koma-0.4.0-alpha.5-arm64.dmg` | macOS arm64 | 41,528,023 | `1a3c419056ce4f042863063169002b023661a85b65249406a00eb7665fd802d1` |
| `Koma-0.4.0-alpha.5-macos-sbom.cdx.json` | macOS arm64 SBOM | 94,422 | `e6b513bc7763c43df0eee677dddbef0f76315cd125f5e3752862c93f379def5d` |
| `Koma-0.4.0-alpha.5-sbom.cdx.json` | Windows x64 SBOM | 186,050 | `274a9d4dcb7adcde6a211b09b9175900d8447690274bef10075fb9887a8b8564` |
| `Koma-macos-arm64.zip` | macOS arm64 | 39,167,325 | `d730a77ead6a175da78009bd44daef94db03c99d305eb2316477be6a477ea95c` |
| `Koma-Setup-0.4.0-alpha.5-x64.exe` | Windows x64 installer | 33,140,213 | `2053eaf2b86e6159d4e64f20a0b3ad01756925c66ffa2e288d2bdc1e88310393` |
| `Koma-x64.zip` | Windows x64 portable | 40,903,012 | `c130aaff51ced64d317740d19a4c6f692a57fc7703f4b9b70e8f8f3b50aaaa01` |

[^coverage]: docs/coverage/Restoration.csv, Result column.
[^evaluation]: docs/restoration/evaluation.md, Run 3: published models.
[^runtime]: docs/restoration/runtime.md, Measured on an RTX 5080.
[^design]: docs/design/restoration/README.md, native captures.
[^map]: docs/design/feature-map.csv, 748 rows, 0 unmatched.
