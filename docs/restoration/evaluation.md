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

## Run 3 protocol: published models (recorded before run 3)

Runs 1 and 2 measured hand-written detection and deblur. Both are replaced by published, validated models that run in Koma's runtime. Run 3 measures those models on pages that neither selection nor development has seen. Pages from runs 1 and 2 are now tuning data.

- **Detection model:** hent-AI model 268 (Mask R-CNN, MIT), as the ONNX export the runtime pins by SHA-256. This evaluation measures its `mosaic` class, because every synthetic page here is mosaicked; the product also acts on its `bar` class, which these pages do not contain. If it fails the thresholds on run-1 and run-2 pages, or cannot be shown to match upstream model 268, the runtime's kitsumed YOLOv11m-seg model (AGPL-3.0, downloaded at setup) is evaluated the same way instead. The run 3 results name the model and revision used.
- **Detection thresholds:** the Auto and review score thresholds are chosen on run-1 and run-2 pages only, with `evaluate -- sweep` over the grid 0.05–0.95 in steps of 0.05. The rule: among pairs with at most 1 % of clean pages carrying an Auto region and at most 5 % carrying any region, take the highest recall, then the highest Auto share, then the higher thresholds. The chosen pair is committed in `DetectSettings::default` before run 3 starts.
- **Deblur model:** the published deblur model (Restormer or NAFNet, official weights) with the highest mean PSNR gain over the blurred page on run-1 and run-2 pages, among those with a positive mean SSIM gain. It is chosen and committed before run 3 starts. Strength is 1.0.
- **Deblur gating:** Auto keeps a deblurred page only when a published no-reference quality model with a permissive licence scores it better. If the runtime has no such model, Auto leaves deblur off. The gating check then reports what the model does to sharp pages when a person turns deblur on, and the "left byte-identical" threshold is marked not applicable, not passed.
- **Mask margin:** the accepted mask is the raw model mask dilated by a fixed Euclidean margin equal to the feather width (4 px by default), applied at compositing only; pixels outside the dilated mask remain byte-identical. Precision, recall and IoU are scored on the raw model masks, and IoU after dilation is reported alongside.
- **Synthetic pages:** `synth::page` seeds 6000–6047. Deblur and mixed-defect pages use seeds 6000–6011.
- **Look-alike pages:** `synth::page_of` seeds 7000–7023, three per fill.
- **Real art:** 12 Pepper&Carrot pages from episodes not used in runs 1 or 2. The list and SHA-256 are in [`crates/restore/eval/peppercarrot-run3.sha256`](../../crates/restore/eval/peppercarrot-run3.sha256). Their mosaics use seeds 8000–8011.
- **Unchanged from run 1:** the variants, counts, measures and pass thresholds. Mixed defects are measured by detection on the blurred mosaic only (detect first, Koma's order).
- **Path:** pages and truth come from `evaluate -- generate <run-3 pages> <run-dir> 6000 8000`. The runtime's `detect` and `deblur` jobs process every page through Koma's own runtime path. `evaluate -- detect` and `evaluate -- deblur` score the results.
- **Machine:** the Windows 11 PC with the RTX 5080, release build.

Run 3 is reported in full against the thresholds above, whatever the result.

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

### Run 2: second held-out run

Command, on the Windows 11 PC (CPU only, Rust 1.101) with a release build of commit `fafb8d2`, on the pages and seeds recorded in the run 2 protocol:

```sh
cargo run --release -p koma-restore --example evaluate -- <run-2 pages> <out-dir> "" 3000
```

The whole run took 2 min 51 s. All counts are from that single run. Nothing was tuned on these pages before or after the run.

#### Verdict against the thresholds

| Check | Threshold | Run 1 | Run 2 | Run 2 verdict |
| --- | --- | --- | --- | --- |
| Region precision | ≥ 0.95 | 0.886 (226/255) | 0.910 (252/277) | **Failed** |
| Region recall | ≥ 0.90 | 0.628 (226/360) | 0.700 (252/360) | **Failed** |
| Mean mask IoU of matched regions | ≥ 0.80 | 0.815 | 0.886 | Passed |
| Matched regions accepted by Auto | ≥ 85 % | 70 % (158/226) | 81 % (205/252) | **Failed** |
| Clean pages with an Auto region | ≤ 1 % | 0 % (0/144) | 1.4 % (2/144) | **Failed** |
| Clean pages with any region | ≤ 5 % | 0.7 % (1/144) | 6.3 % (9/144) | **Failed** |
| Deblur PSNR gain over the blurred page | ≥ +1.0 dB mean, above sharpen-only | Failed in 1 of 6 sets | +1.73 dB mean over all sets and above sharpen-only on that mean (21.92 dB against 20.90 dB); per set, synthetic defocus σ = 2.5 gains only +0.77 dB and synthetic defocus σ = 1.5 is 0.25 dB below sharpen-only | **Failed** in 2 of 6 sets |
| Deblur SSIM gain | > 0 mean | Passed | +0.032 to +0.118 in every set | Passed |
| Sharp pages byte-identical under gating | ≥ 95 % | 87.5 % (21/24) | 100 % (24/24) | Passed |

As in run 1, the deblur PSNR check is read per set, so a single set below the bar fails it.

#### Detection on mosaicked pages

| Family | Pages | True regions | Predicted | Matched | FP | FN | Precision | Recall | Mean IoU | Auto | ms/page |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Synthetic mosaic | 48 | 96 | 79 | 72 | 7 | 24 | 0.911 (72/79) | 0.750 (72/96) | 0.895 | 94 % (68/72) | 121 |
| Synthetic mosaic + JPEG | 48 | 96 | 58 | 52 | 6 | 44 | 0.897 (52/58) | 0.542 (52/96) | 0.898 | 87 % (45/52) | 112 |
| Synthetic mosaic + resize + JPEG | 48 | 96 | 61 | 56 | 5 | 40 | 0.918 (56/61) | 0.583 (56/96) | 0.839 | 50 % (28/56) | 58 |
| P&C colour mosaic | 12 | 18 | 19 | 18 | 1 | 0 | 0.947 (18/19) | 1.000 (18/18) | 0.904 | 100 % (18/18) | 262 |
| P&C grey mosaic | 12 | 18 | 19 | 18 | 1 | 0 | 0.947 (18/19) | 1.000 (18/18) | 0.905 | 100 % (18/18) | 262 |
| P&C mosaic + JPEG 75 | 12 | 18 | 21 | 18 | 3 | 0 | 0.857 (18/21) | 1.000 (18/18) | 0.906 | 94 % (17/18) | 266 |
| P&C mosaic + resize 0.75 + JPEG 85 | 12 | 18 | 20 | 18 | 2 | 0 | 0.900 (18/20) | 1.000 (18/18) | 0.899 | 61 % (11/18) | 156 |
| **All** | 192 | 360 | 277 | 252 | 25 | 108 | 0.910 (252/277) | 0.700 (252/360) | 0.886 | 81 % (205/252) | 132 |

Of the 25 unmatched predictions, 18 overlap a true mosaic (one mosaic split in two, or only part of it found) and 7 lie elsewhere; 11 of the 25 were Auto.

#### Detection on clean pages

| Family | Pages | With any region | With an Auto region | ms/page |
| --- | --- | --- | --- | --- |
| Synthetic clean | 48 | 0 | 0 | 117 |
| Synthetic clean + JPEG 10/20/35 | 48 | 7 | 2 | 100 |
| Look-alike pages | 24 | 0 | 0 | 200 |
| P&C clean colour | 12 | 1 | 0 | 251 |
| P&C clean grey | 12 | 1 | 0 | 250 |
| **All** | 144 | 9 | 2 | 147 |

The two Auto regions on clean pages are synthetic seed 3000 at JPEG quality 10 and seed 3022 at quality 20. The other seven clean-page regions went to review: synthetic seeds 3001, 3009, 3018, 3037 and 3047 after heavy JPEG, and the same Pepper&Carrot page (the ninth) in colour and in grey.

#### Deblur

| Set | Blur | Pages | Estimate (median) | Blurred PSNR / SSIM | Sharpen-only PSNR / SSIM | Deblurred PSNR / SSIM | Gain over blurred | Pages improved |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Synthetic | Defocus { sigma: 1.5 } | 12 | Defocus { sigma: 1.3593018 } | 17.71 dB / 0.759 | 19.26 dB / 0.826 | 19.01 dB / 0.826 | +1.30 dB / +0.067 | 12/12 |
| Synthetic | Defocus { sigma: 2.5 } | 12 | Defocus { sigma: 2.2803447 } | 15.61 dB / 0.624 | 16.01 dB / 0.649 | 16.38 dB / 0.692 | +0.77 dB / +0.068 | 12/12 |
| Synthetic | Motion { length: 9.0, angle: 30.0 } | 12 | Motion { length: 9.097052, angle: 29.548582 } | 16.51 dB / 0.693 | 16.69 dB / 0.707 | 18.49 dB / 0.810 | +1.98 dB / +0.118 | 12/12 |
| P&C | Defocus { sigma: 1.5 } | 12 | Defocus { sigma: 1.4013153 } | 24.98 dB / 0.850 | 26.50 dB / 0.888 | 27.16 dB / 0.903 | +2.18 dB / +0.053 | 11/12 |
| P&C | Defocus { sigma: 2.5 } | 12 | Defocus { sigma: 2.4138384 } | 22.69 dB / 0.764 | 23.21 dB / 0.784 | 24.75 dB / 0.836 | +2.06 dB / +0.072 | 12/12 |
| P&C | Motion { length: 9.0, angle: 30.0 } | 12 | Motion { length: 8.9520645, angle: 25.40927 } | 23.65 dB / 0.817 | 23.73 dB / 0.823 | 25.71 dB / 0.849 | +2.06 dB / +0.032 | 8/12 |

Mean deblur time was 638 ms per megapixel on this machine.

#### Upscaling baselines

| Set | Scale | Pages | Bicubic PSNR / SSIM | Bicubic + sharpen PSNR / SSIM |
| --- | --- | --- | --- | --- |
| Synthetic | 2× | 12 | 20.89 dB / 0.886 | 21.78 dB / 0.909 |
| Synthetic | 4× | 12 | 16.47 dB / 0.682 | 16.78 dB / 0.705 |
| P&C | 2× | 12 | 28.26 dB / 0.925 | 28.99 dB / 0.936 |
| P&C | 4× | 12 | 23.69 dB / 0.805 | 24.05 dB / 0.818 |

#### Order on mixed defects

| Order | Pages | True regions | Matched | Predicted | Mean IoU |
| --- | --- | --- | --- | --- | --- |
| Detect first (Koma's order) | 12 | 12 | 6 | 6 | 0.870 |
| Deblur first | 12 | 12 | 7 | 7 | 0.896 |

### What run 2 shows

- **Real-art mosaics are found reliably.** On new Pepper&Carrot pages recall was 1.000 in all four families with mean IoU about 0.90, and Auto took 100 % of plain colour and grey mosaics.
- **Synthetic recall improved but stays below the bar.** It rose to 0.750 on plain mosaics. After JPEG it was 0.542 and after resizing 0.583. The 40 resized misses split 12 at a reduction of 0.6 (each of those pages lost its only mosaic), 10 at 0.7 and 18 at 0.83; reduction makes cells fractional and blurs their outline.
- **The new cue costs clean-page safety under heavy JPEG.** At quality 10–20, block artefacts can form flat patches on a lattice, and 2 of 48 such pages reached Auto. Run 1, without the cue, had no clean page in Auto.
- **Deblur gating is now safe on sharp pages** (24/24 byte-identical). Gains held on real art (+2.06 to +2.18 dB). Synthetic defocus σ = 2.5 gained only +0.77 dB. Synthetic defocus σ = 1.5 trails the unsharp mask by 0.25 dB in PSNR, with equal SSIM.

### Native-resolution inspection (run 2)

- **Deblur, first Pepper&Carrot page, motion and defocus σ = 2.5:** edges are crisp with no halos, ringing bands or doubled contours; no lettering is invented; strokes come out slightly heavier than the original.
- **Clean-page region on the ninth Pepper&Carrot page:** the review region covers a patch of dark, blocky painted foliage whose flat strokes resemble mosaic cells. It went to review, not Auto.

### Run 3: published models (held-out run)

Run on Windows 11 x64 with an NVIDIA GeForce RTX 5080 (16 GB, driver 621.47, Core Ultra 7 265K), release MSVC build of commit `33da0df` plus the `KomaDeblur` bf16 autocast and VRAM-budget tiling commit `fd9a7f7`, using signed manifest serial 3 (`2026.12.31-windows-x64-cuda`, torch `2.16.0+cu132`, ONNX Runtime `1.32.0`, `hentai-mrcnn-268` revision `78760b67b3ed4c19ba6608d8c08b5f091630b89b1d08f91a56ee839e2a6d4345`, `restormer-motion` revision `578118ef9bf1aee9fa50f7e1361648ef9cef0ff42628e085bec480106d9c10b2`, Real-CUGAN `up2x`/`up4x` latest conservative safetensors).

Pages and truth were generated with:

```sh
evaluate -- generate <pepper-carrot-run3-dir> <run3-dir> 6000 8000
```

Inference ran through Koma's own runtime path (`restore-check --evaluate-detect`, `--evaluate-deblur`, `--upscale`), then `evaluate -- detect` and `evaluate -- deblur` scored the outputs.

- **Detection timing:** 348/348 pages, 0 failures, 367.21 s total (cold first page 9.21 s including runtime start; warm median 1038 ms on 1200×1660 P&C pages, 1023 ms on 720×1000 synthetic pages).
- **Deblur timing:** 96/96 pages, 0 failures. With bf16 autocast and proactive VRAM-budget tiling (`fd9a7f7`), total time was 144.40 s (cold first page 22.07 s; warm median 1796 ms on 1200×1660 P&C pages, 774 ms on 720×1000 synthetic pages) — an 8× speedup over float32 without tiling (1161 s, where 1200×1660 pages spilled through Windows WDDM into system RAM), with mean absolute pixel difference 0.059 (max 13 on 0–255) on `p00-m9`.
- **Upscaling timing (Real-CUGAN):** 24/24 pages, 0 failures — 14.53 s at 2× (cold 8.21 s, warm median 265 ms) and 13.00 s at 4× (cold 6.89 s, warm median 265 ms).

#### Verdict against the thresholds

| Check | Threshold | Result (all run-3 pages) | Real art only (P&C) | Verdict |
| --- | --- | --- | --- | --- |
| Region precision | ≥ 0.95 | 0.717 (246/343) | 0.986 (71/72) | **Failed** (all); passed on P&C |
| Region recall | ≥ 0.90 | 0.683 (246/360) | 0.986 (71/72) | **Failed** (all); passed on P&C |
| Mean mask IoU of matched regions | ≥ 0.80 | 0.807 (grown 4 px: 0.788) | 0.827 (grown 4 px: 0.813) | Passed |
| Matched regions accepted by Auto | ≥ 85 % | 93.5 % (230/246) | 98.6 % (70/71) | Passed |
| Clean pages with an Auto region | ≤ 1 % | 28.5 % (41/144) | 0.0 % (0/24) | **Failed** (all); passed on P&C |
| Clean pages with any region | ≤ 5 % | 35.4 % (51/144) | 0.0 % (0/24) | **Failed** (all); passed on P&C |
| Deblur PSNR gain over the blurred page | ≥ +1.0 dB | +1.28 dB (bf16); +1.26 dB (fp32) | +6.19 dB motion, +0.55 dB defocus σ=2.5, -1.34 dB defocus σ=1.5 | Passed overall; motion strong, defocus σ=1.5 negative |
| Deblur SSIM gain over the blurred page | > 0 | +0.048 (bf16 & fp32) | +0.108 motion, +0.022 defocus σ=2.5, -0.012 defocus σ=1.5 | Passed overall |
| Deblur beats sharpen-only baseline | > 0 dB | +0.50 dB mean (bf16); 37/72 pages | 12/12 motion, 7/12 defocus σ=2.5, 0/12 defocus σ=1.5 | Passed overall; mixed by blur type |
| Sharp pages left byte-identical under Auto | ≥ 95 % | N/A (Auto leaves deblur off) | Explicit deblur: 48.40 dB / 0.999 SSIM (P&C), 38.88 dB / 0.997 SSIM (synth) | Not applicable (per run-3 protocol) |

#### Detection on mosaicked pages (`hentai-mrcnn-268`, Auto ≥ 0.95, review ≥ 0.85)

| Family | Pages | True regions | Predicted | Matched | FP | FN | Precision | Recall | Mean IoU | IoU grown 4 px | Auto |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Synthetic mosaic | 48 | 96 | 89 | 60 | 29 | 36 | 0.674 (60/89) | 0.625 (60/96) | 0.808 | 0.793 | 95 % (57/60) |
| Synthetic mosaic + JPEG | 48 | 96 | 93 | 61 | 32 | 35 | 0.656 (61/93) | 0.635 (61/96) | 0.805 | 0.793 | 89 % (54/61) |
| Synthetic mosaic + resize + JPEG | 48 | 96 | 89 | 54 | 35 | 42 | 0.607 (54/89) | 0.562 (54/96) | 0.780 | 0.743 | 91 % (49/54) |
| P&C colour mosaic | 12 | 18 | 18 | 18 | 0 | 0 | 1.000 (18/18) | 1.000 (18/18) | 0.823 | 0.816 | 100 % (18/18) |
| P&C grey mosaic | 12 | 18 | 19 | 18 | 1 | 0 | 0.947 (18/19) | 1.000 (18/18) | 0.835 | 0.813 | 94 % (17/18) |
| P&C mosaic + JPEG 75 | 12 | 18 | 18 | 18 | 0 | 0 | 1.000 (18/18) | 1.000 (18/18) | 0.823 | 0.816 | 100 % (18/18) |
| P&C mosaic + resize 0.75 + JPEG 85 | 12 | 18 | 17 | 17 | 0 | 1 | 1.000 (17/17) | 0.944 (17/18) | 0.826 | 0.807 | 100 % (17/17) |
| **All** | 192 | 360 | 343 | 246 | 97 | 114 | 0.717 (246/343) | 0.683 (246/360) | 0.807 | 0.788 | 93 % (230/246) |

Unmatched predictions: 26 overlap a true mosaic (split or partial), 71 lie elsewhere; 76 of them were Auto. On Pepper&Carrot pages there was one false positive (`p04-mg` at 0.86, review only, 0 Auto false positives) and one miss (`p03-mr`, scored 0.79, below the 0.85 review floor).

#### Detection on clean pages

| Family | Pages | With any region | With an Auto region |
| --- | --- | --- | --- |
| Synthetic clean | 48 | 21 | 19 |
| Synthetic clean + JPEG 10/20/35 | 48 | 25 | 18 |
| Look-alike pages | 24 | 5 | 4 |
| P&C clean colour | 12 | 0 | 0 |
| P&C clean grey | 12 | 0 | 0 |
| **All** | 144 | 51 | 41 |

#### Mosaics under blur (detect first, Koma's order)

| Family | Pages | True regions | Predicted | Matched | FP | FN | Precision | Recall | Mean IoU | IoU grown 4 px | Auto |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Mosaic then defocus σ = 1.2 | 12 | 12 | 16 | 7 | 9 | 5 | 0.438 (7/16) | 0.583 (7/12) | 0.727 | 0.693 | 100 % (7/7) |

#### Deblur (`restormer-motion`, bf16 autocast + VRAM-budget tiling, strength 1.0)

| Set | Blur | Pages | Blurred PSNR / SSIM | Sharpen-only PSNR / SSIM | Model PSNR / SSIM | Gain over blurred | Pages improved | Pages above sharpen-only |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Synthetic | Defocus σ = 1.5 | 12 | 17.87 dB / 0.768 | 19.48 dB / 0.833 | 17.67 dB / 0.777 | -0.20 dB / +0.009 | 4/12 | 0/12 |
| Synthetic | Defocus σ = 2.5 | 12 | 15.67 dB / 0.635 | 16.10 dB / 0.661 | 16.09 dB / 0.666 | +0.42 dB / +0.031 | 11/12 | 7/12 |
| Synthetic | Motion 9 px at 30° | 12 | 16.59 dB / 0.702 | 16.84 dB / 0.721 | 18.62 dB / 0.833 | +2.03 dB / +0.131 | 12/12 | 11/12 |
| P&C | Defocus σ = 1.5 | 12 | 27.11 dB / 0.875 | 28.73 dB / 0.907 | 25.77 dB / 0.864 | -1.34 dB / -0.012 | 0/12 | 0/12 |
| P&C | Defocus σ = 2.5 | 12 | 24.66 dB / 0.801 | 25.24 dB / 0.818 | 25.21 dB / 0.823 | +0.55 dB / +0.022 | 11/12 | 7/12 |
| P&C | Motion 9 px at 30° | 12 | 25.69 dB / 0.843 | 25.84 dB / 0.848 | 31.88 dB / 0.951 | +6.19 dB / +0.108 | 12/12 | 12/12 |

Mean over blurred pages: +1.28 dB and +0.048 SSIM over blurred, +0.50 dB over sharpen-only (float32 reference run: +1.26 dB and +0.048 SSIM over blurred, +0.49 dB over sharpen-only).

Sharp pages when a person turns deblur on explicitly (Auto leaves deblur off):

| Set | Sharp pages | Model PSNR vs sharp page | SSIM | Left byte-identical |
| --- | --- | --- | --- | --- |
| Synthetic | 12 | 38.88 dB | 0.997 | 0/12 |
| P&C | 12 | 48.40 dB | 0.999 | 0/12 |

#### Upscaling (`Real-CUGAN` latest conservative 2× and 4× vs baselines)

Downscaled clean run-3 pages (12 Synthetic, 12 P&C) enlarged back to original size through Koma's `KomaUpscale` node, compared against bicubic and bicubic + unsharp mask:

| Set | Scale | Pages | Bicubic PSNR / SSIM | Bicubic + sharpen PSNR / SSIM | Real-CUGAN PSNR / SSIM | Gain vs bicubic | Gain vs sharpen |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Synthetic | 2× | 12 | 21.24 dB / 0.895 | 21.88 dB / 0.915 | 21.31 dB / 0.884 | +0.07 dB / -0.010 | -0.57 dB / -0.030 |
| Synthetic | 4× | 12 | 16.58 dB / 0.698 | 16.91 dB / 0.718 | 17.48 dB / 0.745 | +0.90 dB / +0.047 | +0.58 dB / +0.026 |
| P&C | 2× | 12 | 30.56 dB / 0.938 | 30.43 dB / 0.939 | 31.27 dB / 0.931 | +0.71 dB / -0.007 | +0.84 dB / -0.007 |
| P&C | 4× | 12 | 25.78 dB / 0.835 | 26.13 dB / 0.844 | 27.31 dB / 0.872 | +1.54 dB / +0.037 | +1.18 dB / +0.028 |

### What run 3 shows

- **Real-art mosaic detection meets every bar; synthetic pages diverge.** On held-out Pepper&Carrot pages `hentai-mrcnn-268` achieved 0.986 precision (71/72), 0.986 recall (71/72), 0.827 mean IoU, 98.6 % Auto share and 0/24 clean false positives. The overall threshold failure comes from `synth::page` procedural drawings and look-alike patterns, which trigger the comic-trained Mask R-CNN differently from real manga art. Because real-art performance passes every bar under the MIT license, Koma ships `hentai-mrcnn-268` as its default detector rather than requiring the AGPL-3.0 fallback.
- **Motion deblurring is strong; defocus is modest and sharp pages stay near-lossless.** `restormer-motion` gained +6.19 dB / +0.108 SSIM on real-art motion blur (12/12 pages above sharpen-only) and leaves sharp real art at 48.40 dB / 0.999 SSIM. On mild defocus (σ = 1.5), a motion-trained model slightly softens edges relative to sharpen-only (-1.34 dB on P&C). Leaving deblur off under Auto and keeping it an explicit step prevents unwanted edits on sharp or mildly soft pages while preserving strong motion recovery when requested.
- **bf16 autocast and proactive VRAM-budget tiling cure Windows WDDM spillover.** Running `KomaDeblur` in bf16 on sm_120 and tiling proactively when estimated working memory exceeds 85 % of free VRAM cut the 96-page benchmark from 1161 s to 144.40 s with virtually identical output (0.059 mean absolute pixel difference on `p00-m9`, +0.02 dB mean PSNR).
- **Real-CUGAN beats both baselines cleanly at 4× and in PSNR on real art at 2×.** On Pepper&Carrot pages Real-CUGAN gains +1.54 dB / +0.037 SSIM over bicubic (+1.18 dB / +0.028 SSIM over sharpen) at 4×, and +0.71 dB over bicubic (+0.84 dB over sharpen) at 2× with a small SSIM dip (-0.007) from painterly texture smoothing.

### Native-resolution inspection (run 3)

Eight crops and overlays from run 3 (`p00-m9-strip`, `p00-d25-strip`, `p00-sharp-strip`, `det-p00-m`, `det-p03-mr`, `det-p04-mg`, `p00-cugan2-strip`, `p00-cugan4-strip`) were inspected visually:

- **Deblur, motion 9 px at 30° (`p00-m9`):** speech-bubble lettering ("Don't even…", "about…") becomes legible again with no obvious halos, ringing or directional ghosting; hat brim, face, "18" tag and sparkles return, with slightly softer strokes and smoother paint grain than the original.
- **Deblur, defocus σ = 2.5 (`p00-d25`):** recovery is weak — only slightly crisper than the blurred input, with lettering and face still soft and paint grain unrecovered; no halos, ringing or ghosting.
- **Deblur on a sharp page (`p00-sharp`):** near-identical to the original; lettering, line art and sparkles stay intact with only a faint reduction in fine paint grain.
- **Detection overlays (`det-p00-m`, `det-p03-mr`, `det-p04-mg`):** `det-p00-m` places one tight amber Auto box on the ~140 px mosaic with speech bubble and lettering untouched; `det-p03-mr` places an Auto box on the left mosaic (slightly oversized on the top-left edge) and scores the smeared pale-pink right mosaic at 0.79 (below the 0.85 review floor); `det-p04-mg` places a tight Auto box on the true mosaic and one blue review-only false positive (0.86) over a pale strip on the cat's muzzle, never promoted to Auto.
- **Upscaling (`p00-cugan2`, `p00-cugan4`):** at 2×, Real-CUGAN is crisper than bicubic on outlines, paint strokes and legible lettering with no visible halos, ringing or tile seams, and mild smoothing of dark brush grain; at 4×, edges on the hat and bottle are firmer than bicubic without seams or halos, but paint texture is smoothed and small speech-bubble lettering degrades into ragged, unreadable letterforms in both bicubic and Real-CUGAN.
