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

## Results

Not yet run.
