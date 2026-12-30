# Restoration evaluation

This page measures the parts of restoration that run in plain Rust in `koma-restore`: mosaic detection, deblur, and the baselines that model-based upscaling must beat. Model inference for reconstruction and super-resolution belongs to the desktop runtime and is reported with it.

## Protocol (recorded before the held-out run)

The protocol below was committed before any held-out page was processed. Detection was developed on the tuning set only; nothing in the held-out set was looked at while choosing thresholds.

### Data

| Set | Source | Pages | Use |
| --- | --- | --- | --- |
| Tuning | Synthetic seeds 1–54 used by `crates/restore/tests` and development probes | 54 base pages | Development of detection; never reported as results |
| Held-out synthetic | `synth::page` seeds 1000–1047, 720 × 1000, even seeds colour, odd grey | 48 base pages | Detection and deblur results |
| Held-out look-alikes | `synth::page_of` seeds 2000–2023, one per fill (screentone, aligned halftone, line tone, checker, bricks, lettering, gradient, empty panel grid), three each | 24 pages | False positives |
| Held-out real art | 12 Pepper&Carrot pages (CC BY 4.0, David Revoy, [peppercarrot.com](https://www.peppercarrot.com)), 1200 × 1660 JPEG; list and SHA-256 in [`crates/restore/eval/peppercarrot.sha256`](../../crates/restore/eval/peppercarrot.sha256) | 12 base pages | Detection, deblur and baselines on painted art with real lettering and JPEG artefacts |

No explicit content is used anywhere. All mosaics, blur, JPEG and resizing are applied synthetically to these pages.

### Variants and counts

Detection, mosaicked pages (192):

- Synthetic, 48 each: mosaic (1–3 regions, cells from 8, 12, 16, 24, 32, 40 px); mosaic then JPEG at quality 60, 75 or 90; mosaic then resize by 0.6, 0.7 or 0.83 then JPEG 85.
- Pepper&Carrot, 12 each: colour mosaic; grey mosaic; colour mosaic then JPEG 75; colour mosaic then resize 0.75 then JPEG 85. One or two regions, cells 10, 14, 20 or 28 px, placed where the page has the most detail.

Detection, clean pages (144): 48 synthetic clean, 48 synthetic clean after JPEG at quality 10, 20 or 35 (block artefacts), 24 look-alike pages, and 12 Pepper&Carrot pages in colour and 12 in grey.

Deblur (72 blurred, 24 sharp): every Pepper&Carrot page and synthetic seeds 1000–1011, each with defocus σ = 1.5, defocus σ = 2.5 and linear motion of 9 px at 30°; the same 24 pages unblurred for gating.

Upscaling baselines (24 pages × 2 scales): the same 24 pages reduced by 2 and by 4 with area averaging, enlarged back by bicubic and by bicubic followed by sharpening, compared with the original.

Order on mixed defects (12 pages): synthetic seeds 1000–1011 with a mosaic and then defocus σ = 1.2. Detection on the page as given (detect first) against detection after deblur (deblur first).

### Measures

- **Truth.** A synthetic mosaic records every pixelated cell and the cells whose pixels it visibly changed (mean change above 4 levels). A detector must cover changed cells; it may also cover unchanged mosaic cells (cells over plain paper or solid fill, which no detector can tell apart from the page), and these do not count against it.
- **Mask IoU** = |prediction ∩ all mosaic cells| ÷ |prediction ∪ changed cells|.
- **Region precision and recall.** A predicted region matches a true region at IoU ≥ 0.5; each matches at most once.
- **Clean-page false positives.** Clean pages with any region, and with any region Auto would accept.
- **PSNR and SSIM** against the unblurred or full-size original, on colour channels (PSNR) and luminance (SSIM, Gaussian window σ = 1.5).
- **Native crops.** Native-resolution crops of results are inspected for invented lettering, texture loss, seams and ringing.

### Pass thresholds

| Check | Threshold |
| --- | --- |
| Region precision, held-out mosaicked pages | ≥ 0.95 |
| Region recall, held-out mosaicked pages | ≥ 0.90 |
| Mean mask IoU of matched regions | ≥ 0.80 |
| Matched regions accepted by Auto | ≥ 85 % |
| Clean pages with an Auto region | ≤ 1 % |
| Clean pages with any region, including review | ≤ 5 % |
| Deblur PSNR gain over the blurred page | ≥ +1.0 dB mean, and above sharpen-only |
| Deblur SSIM gain over the blurred page | > 0 mean |
| Sharp pages left byte-identical under automatic gating | ≥ 95 % |

A failed threshold is reported as failed; thresholds are not moved after the run.

## Run 2 protocol (recorded before run 2)

Run 1 failed four thresholds, so its held-out pages were then used as tuning data. Detection gained a second cue (flat patches on a lattice, commit `4c05a36`). Deblur gating now skips pages whose sharp edges contradict the fitted blur (commit `30c752c`). Both changes were tuned on run-1 pages only. Run 2 measures them on pages that no part of development has seen.

- **Synthetic pages:** `synth::page` seeds 3000–3047 (even colour, odd grey, 720 × 1000). Deblur and mixed-defect pages use seeds 3000–3011.
- **Look-alike pages:** `synth::page_of` seeds 4000–4023, three per fill.
- **Real art:** 12 Pepper&Carrot pages from episodes not used in run 1. The list and SHA-256 are in [`crates/restore/eval/peppercarrot-run2.sha256`](../../crates/restore/eval/peppercarrot-run2.sha256).
- **Unchanged from run 1:** the variants, counts, measures and pass thresholds.
- **Command:** `cargo run --release -p koma-restore --example evaluate -- <run-2 pages> <out-dir> "" 3000`.
- **Machine:** run 2 runs on a Windows 11 PC (Intel Core Ultra 7 265K, CPU only, Rust 1.101). Timings are therefore not comparable with run 1.

Run 2 is reported in full against the thresholds above, whatever the result.

## Results

### Run 1: pre-registered held-out run

Command, on macOS (Apple M5 Pro) with a release build of commit `f63c17f`:

```sh
cargo run --release -p koma-restore --example evaluate -- <pepper-carrot-dir> <out-dir>
```

The whole run took 4 min 12 s. All counts are from that single run.

#### Verdict against the thresholds

| Check | Threshold | Result | Verdict |
| --- | --- | --- | --- |
| Region precision | ≥ 0.95 | 0.886 (226/255) | **Failed** |
| Region recall | ≥ 0.90 | 0.628 (226/360) | **Failed** |
| Mean mask IoU of matched regions | ≥ 0.80 | 0.815 | Passed |
| Matched regions accepted by Auto | ≥ 85 % | 70 % (158/226) | **Failed** |
| Clean pages with an Auto region | ≤ 1 % | 0 % (0/144) | Passed |
| Clean pages with any region | ≤ 5 % | 0.7 % (1/144) | Passed |
| Deblur PSNR gain over the blurred page | ≥ +1.0 dB mean, above sharpen-only | +1.03 to +2.49 dB in every set; above sharpen-only in 5 of 6 sets (synthetic defocus σ = 1.5: 20.21 dB against 20.26 dB) | **Failed** in 1 of 6 sets |
| Deblur SSIM gain | > 0 mean | +0.036 to +0.117 in every set | Passed |
| Sharp pages byte-identical under gating | ≥ 95 % | 87.5 % (21/24) | **Failed** |

#### Detection on mosaicked pages

| Family | Pages | True regions | Predicted | Matched | FP | FN | Precision | Recall | Mean IoU | Auto | ms/page |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Synthetic mosaic | 48 | 96 | 61 | 57 | 4 | 39 | 0.934 (57/61) | 0.594 (57/96) | 0.805 | 77 % (44/57) | 74 |
| Synthetic mosaic + JPEG | 48 | 96 | 60 | 54 | 6 | 42 | 0.900 (54/60) | 0.562 (54/96) | 0.779 | 67 % (36/54) | 72 |
| Synthetic mosaic + resize + JPEG | 48 | 96 | 54 | 47 | 7 | 49 | 0.870 (47/54) | 0.490 (47/96) | 0.783 | 49 % (23/47) | 39 |
| P&C colour mosaic | 12 | 18 | 20 | 17 | 3 | 1 | 0.850 (17/20) | 0.944 (17/18) | 0.896 | 100 % (17/17) | 65 |
| P&C grey mosaic | 12 | 18 | 20 | 17 | 3 | 1 | 0.850 (17/20) | 0.944 (17/18) | 0.890 | 100 % (17/17) | 63 |
| P&C mosaic + JPEG 75 | 12 | 18 | 21 | 16 | 5 | 2 | 0.762 (16/21) | 0.889 (16/18) | 0.851 | 88 % (14/16) | 63 |
| P&C mosaic + resize 0.75 + JPEG 85 | 12 | 18 | 19 | 18 | 1 | 0 | 0.947 (18/19) | 1.000 (18/18) | 0.859 | 39 % (7/18) | 36 |
| **All** | 192 | 360 | 255 | 226 | 29 | 134 | 0.886 (226/255) | 0.628 (226/360) | 0.815 | 70 % (158/226) | 60 |

Truth regions per page: one to three on synthetic pages, one or two on Pepper&Carrot pages.

#### Detection on clean pages

| Family | Pages | With any region | With an Auto region | ms/page |
| --- | --- | --- | --- | --- |
| Synthetic clean | 48 | 0 | 0 | 92 |
| Synthetic clean + JPEG 10/20/35 | 48 | 1 | 0 | 33 |
| Look-alike pages | 24 | 0 | 0 | 134 |
| P&C clean colour | 12 | 0 | 0 | 57 |
| P&C clean grey | 12 | 0 | 0 | 56 |
| **All** | 144 | 1 | 0 | 73 |

The one region on a clean page (synthetic seed 1028 after JPEG at quality 35) went to review, not Auto.

#### Deblur

| Set | Blur | Pages | Estimate (median) | Blurred PSNR / SSIM | Sharpen-only PSNR / SSIM | Deblurred PSNR / SSIM | Gain over blurred | Pages improved |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Synthetic | Defocus { sigma: 1.5 } | 12 | Defocus { sigma: 1.4018995 } | 18.44 dB / 0.798 | 20.26 dB / 0.861 | 20.21 dB / 0.867 | +1.77 dB / +0.069 | 12/12 |
| Synthetic | Defocus { sigma: 2.5 } | 12 | Defocus { sigma: 2.3646996 } | 16.00 dB / 0.665 | 16.47 dB / 0.691 | 17.03 dB / 0.738 | +1.03 dB / +0.073 | 12/12 |
| Synthetic | Motion { length: 9.0, angle: 30.0 } | 12 | Motion { length: 9.058228, angle: 31.0557 } | 17.16 dB / 0.744 | 17.44 dB / 0.765 | 19.66 dB / 0.862 | +2.49 dB / +0.117 | 12/12 |
| P&C | Defocus { sigma: 1.5 } | 12 | Defocus { sigma: 1.4163313 } | 25.53 dB / 0.852 | 27.03 dB / 0.890 | 27.64 dB / 0.896 | +2.10 dB / +0.044 | 12/12 |
| P&C | Defocus { sigma: 2.5 } | 12 | Defocus { sigma: 2.4878793 } | 23.31 dB / 0.768 | 23.80 dB / 0.786 | 25.31 dB / 0.837 | +2.00 dB / +0.069 | 12/12 |
| P&C | Motion { length: 9.0, angle: 30.0 } | 12 | Motion { length: 8.985144, angle: 29.59647 } | 24.22 dB / 0.814 | 24.26 dB / 0.820 | 26.60 dB / 0.850 | +2.39 dB / +0.036 | 10/12 |

PSNR is over colour channels, SSIM over luminance; "sharpen-only" is an unsharp mask (σ = 1.5, amount 1.0). Mean deblur time was 1.4 s per megapixel on this machine.

#### Upscaling baselines

| Set | Scale | Pages | Bicubic PSNR / SSIM | Bicubic + sharpen PSNR / SSIM |
| --- | --- | --- | --- | --- |
| Synthetic | 2× | 12 | 22.08 dB / 0.910 | 23.14 dB / 0.930 |
| Synthetic | 4× | 12 | 17.12 dB / 0.728 | 17.57 dB / 0.752 |
| P&C | 2× | 12 | 28.83 dB / 0.927 | 29.56 dB / 0.937 |
| P&C | 4× | 12 | 24.22 dB / 0.806 | 24.54 dB / 0.819 |

These are the baselines a super-resolution model must beat: the page reduced by area averaging and enlarged back, against the original. The model itself runs in the desktop runtime and is not measured here.

#### Order on mixed defects

| Order | Pages | True regions | Matched | Predicted | Mean IoU |
| --- | --- | --- | --- | --- | --- |
| Detect first (Koma's order) | 12 | 12 | 4 | 4 | 0.868 |
| Deblur first | 12 | 12 | 7 | 7 | 0.845 |

The mixed pages carry a 16-pixel mosaic and then defocus σ = 1.2; "deblur first" deconvolves with the estimated kernel before detection.

### What run 1 shows

- **Clean pages are safe.** Across 144 clean pages, including heavy JPEG blocking, eight kinds of look-alike texture and real painted pages with lettering, no region reached Auto. Reconstruction is never called on them.
- **Real-art mosaics are found; synthetic ones are missed.** On Pepper&Carrot pages recall was 0.889–1.000 and mean IoU 0.851–0.896. On synthetic pages recall was 0.490–0.594. The overlays inspected (seeds 1000–1003) show why: the held-out generator places each mosaic where the page has the most detail, which on synthetic pages is usually a screentone, line-tone or halftone panel. Averaging such a texture leaves a nearly uniform grey patch with no visible grid. Those cells count as changed, so they are truth, but they carry almost no mosaic signal. Resized synthetic mosaics were missed most often (recall 0.490).
- **Precision.** 29 predicted regions matched no true region at IoU ≥ 0.5. Their causes were not broken down in this run.
- **Auto is cautious on resized pages.** Resized mosaics were matched but went to review more often (Auto 39 % on Pepper&Carrot, 49 % on synthetic).
- **Detection before deblur loses blurred mosaics.** With defocus on top of the mosaic, detecting first found 4 of 12 regions; deblurring first found 7 of 12. Koma's order stays detect → reconstruct → deblur because reconstruction must see the original pixels, so heavily blurred mosaics need the manual mask tools or a review pass.
- **Deblur works on every blur tested** but does not beat a tuned unsharp mask by PSNR on mild synthetic defocus (σ = 1.5), where it was 0.05 dB behind while ahead in SSIM. On 3 of 24 sharp pages automatic gating still changed pixels.

### Native-resolution inspection

Crops of the first Pepper&Carrot page (320 × 320 at native resolution) were inspected for every blur:

- **Motion 9 px at 30°:** lettering is legible again with no invented letters; strokes come out slightly bolder, with a faint trailing ghost on some letters; no ringing bands in the paper areas.
- **Defocus σ = 2.5:** no halos around speech bubbles or lettering; strokes are bolder than the original and fine texture (the coins in the hand) is not recovered.
- **Detection overlays:** masks follow the mosaic cells exactly, including irregular edges. Missed cells are mostly edge cells over painted background that the mosaic barely changed.

Reconstruction output (generated detail) is produced by the runtime and assessed there.
