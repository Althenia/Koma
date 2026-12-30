---
type: Analysis
title: Koma 0.4.0-alpha.5 acceptance, local image restoration
description: One report for the restoration delivery, with passed, failed, skipped, blocked and unrun checks kept apart.
status: draft
verified: []
sources:
  - {id: coverage, resource: 'repo:///docs/coverage/Restoration.csv', title: Restoration requirements, code and checks}
  - {id: evaluation, resource: 'repo:///docs/restoration/evaluation.md', title: Detection and deblur evaluation}
  - {id: design, resource: 'repo:///docs/design/restoration/README.md', title: Stitch references and native captures}
  - {id: map, resource: 'repo:///docs/design/feature-map.csv', title: Controls and their routes}
---

# Koma 0.4.0-alpha.5 acceptance: local image restoration

**Not ready for release.** On macOS the interface, the per-page pipeline and the plain-Rust steps work. But the first real setup fails its own smoke test, so no page has yet been rebuilt or enlarged by a model in the packaged flow. Windows, CUDA on the RTX 5080 and the packaged installs have not been checked. This report replaces the 0.4.0-alpha.1 page, which recorded no checks.[^coverage]

Verified on branch `restoration`, macOS 26 on an Apple M5 Pro, debug and release builds of the UI commit on top of core `f63c17f` and runtime `8749419`.

## Passed

| Check | Evidence |
| --- | --- |
| Desktop formatting, Clippy with warnings denied, all `koma-desktop` tests on the committed tree | `cargo fmt --all -- --check`; `cargo clippy -p koma-desktop --all-targets --locked -- -D warnings`; `cargo test -p koma-desktop --locked` |
| Every new label in five languages with placeholders kept (177 rows) | `apps/desktop/tests/locale.rs` |
| Every new control mapped: 737 rows, 0 unmatched | `python3 -B scripts/journeys --map-only` |
| Coverage links intact | `python3 -B scripts/coverage.py`: 2745 leads, 564 targets, 79 scenarios |
| Recipe logic: Auto and custom, steps that depend on each other, detection alone, storage estimate, export names (7 tests) | `apps/desktop/tests/restore_plan.rs` |
| Shared lens for the comparison: fit and actual pixels, zoom about the pointer, pan limits, brush in source pixels, split, stale-result tickets (7 tests) | `apps/desktop/tests/restore_lens.rs` |
| Pipeline with real core steps and a stand-in model at the runtime boundary (13 tests): detection alone makes no model call; no accepted mask means zero rebuild calls; pixels outside the mask stay identical; the visible page runs first; identical work runs once; a cancelled run never lands; graphics-memory failures retry three times, then wait for Retry failed; missing or changed originals fail without retry; one accepted version per page survives a restart; revert removes one book's results only; export keeps reading order and original bytes and never replaces an existing export; previews clear while accepted pages stay; work that needs a missing model waits | `apps/desktop/tests/restore_pipeline.rs` |
| Enhancing journey in a sandboxed test app (Keychain denied, seeded home folder), keyboard first, at 1366×768 and 800×600 in dark and light: reader → This page → Enhance…, step switches, Enlarge sizes, run with nothing installed opens setup (real download starts and stops), Downloads lists the batch and stops it, Settings → Enhancement, Library X picks a book, its bar opens the sheet for books, Esc clears | `python3 -B scripts/journeys --only "pages are enhanced"`; 28 captures, a selection in [docs/design/restoration](design/restoration/README.md)[^design] |
| DESIGN.md rules lint | `design_md.py lint DESIGN.md --strict`: 0 errors |
| Detection: mask IoU 0.815, clean pages with an Auto region 0/144, with any region 1/144; deblur SSIM gain in every set | [evaluation](restoration/evaluation.md), run 1[^evaluation] |

## Failed

| Check | What happened | Owner |
| --- | --- | --- |
| First real setup on macOS (`macos-arm64-mps`) | The runtime downloads (281 MB arrive; the plan says 10.8 GB) and installs, then `Setup::Failed(SmokeFailed)`: torch 2.16 refuses to load `up4x-latest-conservative.pth` with `weights_only=True` because it is not a zip-format checkpoint | runtime |
| `restore_service::a_crash_during_a_job_restarts_the_runtime_and_retries_once` | Flaky: failed in 2 of 2 full parallel `cargo test -p koma-desktop` runs on runtime `8749419`, passed 3 of 3 alone | runtime |
| Detection region precision 0.886 (226/255), recall 0.628 (226/360), Auto acceptance 70 % (158/226) | Below the 0.95 / 0.90 / 85 % thresholds, recorded before the run | core |
| Deblur above sharpen-only | 5 of 6 sets; synthetic defocus σ = 1.5 is 20.21 dB against 20.26 dB | core |
| Sharp pages left byte-identical under automatic gating | 87.5 % (21/24) against ≥ 95 % | core |

## Blocked

| Check | Blocked by |
| --- | --- |
| Real output in the reader, comparison view with a result, accept, export to CBZ and reimport | The macOS smoke-test failure above; no runtime has produced a result |
| MOSS-I2I V2 reference run, proof of loaded V2 weights, generated-region review | Same; and the reconstruction weights have not downloaded on this Mac |
| Real-CUGAN 2× and 4× against bicubic and sharpen-only | Same |
| Live CUDA on the RTX 5080 | Not run. GPU work on the Windows PC goes through the runtime owner, and nothing has run there yet |

## Not run

- Windows: MSVC workspace checks, `scripts/windows.ps1`, packaged `Koma-x64.zip` install, renders at 100/125/150/200 % scaling, the enhancing journey.
- Packaged macOS app (`scripts/macos.sh`) and clean-install setup through first output, interrupted-download recovery, corrupted-artifact repair, failed-update rollback, offline reuse, idle unload and exit without orphan processes from the packaged app.
- Cold and warm latency, peak RAM and VRAM, disk growth and reader responsiveness across a full book.
- Pointer-driven mask editing, Cmd/Shift-click picking and drag of the split in the app; reduced motion is on in every journey run, so motion-on was not captured.
- Remembered default and per-book recipes across a relaunch.

## Skipped

- The Windows-only ONNX sharpener (key E) stays. It is to be replaced by the new 2×/4× enlarging only after the new path gives real output on the RTX 5080.

## Package

No package was built for this report. Package path and SHA-256 are recorded here once the macOS and Windows packages are built from the integrated branch.

[^coverage]: docs/coverage/Restoration.csv, Result column.
[^evaluation]: docs/restoration/evaluation.md, Results, run 1.
[^design]: docs/design/restoration/README.md, native captures.
