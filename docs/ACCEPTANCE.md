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

**Not ready for release.** On Windows with an RTX 5080, Koma now runs the whole flow on real models: setup, find, rebuild, deblur and 2× enlarge on CUDA, compare, accept, export to a folder and to CBZ, and import the export back, with the originals left byte-identical. Two things still stand in the way: rebuilt areas and deblurred text are visibly flawed, and the packaged installs and macOS real output have not been checked. This report replaces the 0.4.0-alpha.1 page, which recorded no checks.[^coverage]

Verified on branch `restoration`: macOS 26 on an Apple M5 Pro (debug and release builds of the UI commit on top of core `f63c17f` and runtime `8749419`), and Windows 11 x64 with an NVIDIA GeForce RTX 5080 (16 GB), a release MSVC build of the branch at `623ed93` with the UI fixes now committed as `c78be87`. Workspace checks were rerun on `623ed93` plus those fixes.

## Passed

| Check | Evidence |
| --- | --- |
| Workspace formatting, Clippy with warnings denied and all tests on `c78be87` (691 tests in 88 binaries, 0 failed) | `cargo fmt --all -- --check`; `cargo clippy --workspace --all-targets --locked -- -D warnings`; `cargo test --workspace --locked` |
| Every new label in five languages with placeholders kept (179 rows, singular run labels included) | `apps/desktop/tests/locale.rs` |
| Every new control mapped: 737 rows, 0 unmatched | `python3 -B scripts/journeys --map-only` |
| Coverage links intact | `python3 -B scripts/coverage.py`: 2745 leads, 564 targets, 79 scenarios |
| Recipe logic: Auto and custom, steps that depend on each other, detection alone, storage estimate, export names (7 tests) | `apps/desktop/tests/restore_plan.rs` |
| Shared lens for the comparison: fit and actual pixels, zoom about the pointer, pan limits, brush in source pixels, split, stale-result tickets (7 tests) | `apps/desktop/tests/restore_lens.rs` |
| Pipeline with real core steps and a stand-in model at the runtime boundary (13 tests): detection alone makes no model call; no accepted mask means zero rebuild calls; pixels outside the mask stay identical; the visible page runs first; identical work runs once; a cancelled run never lands; graphics-memory failures retry three times, then wait for Retry failed; missing or changed originals fail without retry; one accepted version per page survives a restart; revert removes one book's results only; export keeps reading order and original bytes and never replaces an existing export; previews clear while accepted pages stay; work that needs a missing model waits | `apps/desktop/tests/restore_pipeline.rs` |
| Enhancing journey in a sandboxed test app (Keychain denied, seeded home folder), keyboard first, at 1366×768 and 800×600 in dark and light: reader → This page → Enhance…, step switches, Enlarge sizes, run with nothing installed opens setup (real download starts and stops), Downloads lists the batch and stops it, Settings → Enhancement, Library X picks a book, its bar opens the sheet for books, Esc clears | `python3 -B scripts/journeys --only "pages are enhanced"`; 28 captures, a selection in [docs/design/restoration](design/restoration/README.md)[^design] |
| Real output on Windows, live CUDA on the RTX 5080, in a sandboxed profile driven through UI Automation (dark theme, 2049×1152 at 144 dpi): Library → book → reader → Enhance… for the whole book at 2×; the run with nothing installed opens setup, setup becomes ready and the batch runs; the runtime log reports `Device: cuda:0 NVIDIA GeForce RTX 5080`; 3 pages settle in 38–121 s; the comparison opens with the mask on, the label "generated detail is an approximation", fit and actual pixels, split moved, original held; each page accepted; the reader shows the chosen versions; export writes `001.png`–`003.png` at 2400×3320 to a folder and the same three entries to a CBZ; the export imports back as "Pepper and Carrot E01 (enhanced)" and opens; the three originals are byte-identical before and after; no runtime process outlives Koma (824 ms after exit) | `RestoreTest.exe real` on the Windows PC; captures in [docs/design/restoration](design/restoration/README.md)[^design] |
| The enhance button stays in view in a short window and a screen reader's click reaches a scrolled control | Fixed in `c78be87` after the Windows run found the button off-screen (its centre 173 px below the window) so an accessibility click hit nothing; the same run passes with the fix |
| DESIGN.md rules lint | `design_md.py lint DESIGN.md --strict`: 0 errors |
| Detection: mask IoU 0.815, clean pages with an Auto region 0/144, with any region 1/144; deblur SSIM gain in every set | [evaluation](restoration/evaluation.md), run 1[^evaluation] |

## Failed

| Check | What happened | Owner |
| --- | --- | --- |
| Quality of real output on Windows | In page 1 the rebuilt areas still show block edges (panel 2 window, panel 3 hat) and the deblurred speech bubble in panel 2 is garbled although no mosaic covers it. The detector found the mosaics (amber overlay in the comparison), so the flaws come from rebuild and deblur | runtime, core |
| First real setup on macOS (`macos-arm64-mps`) | Failed in the earlier run: torch 2.16 refused the legacy Real-CUGAN `.pth`. Runtime has since moved to converted safetensors; macOS setup has not been rerun for this report | runtime |
| `restore_service::a_crash_during_a_job_restarts_the_runtime_and_retries_once` | Flaky: failed in 2 of 2 full parallel `cargo test -p koma-desktop` runs on runtime `8749419`, passed 3 of 3 alone | runtime |
| Detection region precision 0.886 (226/255), recall 0.628 (226/360), Auto acceptance 70 % (158/226) | Below the 0.95 / 0.90 / 85 % thresholds, recorded before the run | core |
| Deblur above sharpen-only | 5 of 6 sets; synthetic defocus σ = 1.5 is 20.21 dB against 20.26 dB | core |
| Sharp pages left byte-identical under automatic gating | 87.5 % (21/24) against ≥ 95 % | core |

## Blocked

| Check | Blocked by |
| --- | --- |
| Real output on macOS | macOS setup has not been rerun since the converted weights landed |

## Not run

- Windows: MSVC workspace checks, `scripts/windows.ps1`, packaged `Koma-x64.zip` install, light theme, renders at 100/125/200 % scaling and 1366×768 / 800×600 windows; the real-output run used the dark theme at 150 % only.
- 4× enlarging and the MOSS-I2I V2 reference comparison in the app; Real-CUGAN against bicubic and sharpen-only. These belong to runtime's and core's reports.
- Packaged macOS app (`scripts/macos.sh`) and clean-install setup through first output, interrupted-download recovery, corrupted-artifact repair, failed-update rollback, offline reuse, idle unload and exit without orphan processes from the packaged app.
- Cold and warm latency, peak RAM and VRAM, disk growth and reader responsiveness across a full book.
- Pointer-driven mask editing, Cmd/Shift-click picking and drag of the split in the app; reduced motion is on in every journey run, so motion-on was not captured.
- Remembered default and per-book recipes across a relaunch.

## Skipped

- The Windows-only ONNX sharpener (key E) still stays. The new 2× enlarging now gives real output on the RTX 5080; replacing the sharpener is the next ui change and is not in this report.

## Package

No package was built for this report. Package path and SHA-256 are recorded here once the macOS and Windows packages are built from the integrated branch.

[^coverage]: docs/coverage/Restoration.csv, Result column.
[^evaluation]: docs/restoration/evaluation.md, Results, run 1.
[^design]: docs/design/restoration/README.md, native captures.
