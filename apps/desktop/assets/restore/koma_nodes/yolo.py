"""Inputs and outputs of the kitsumed YOLOv11m-seg 2D censor detector as an ONNX graph.

The network itself is ``model_fp16_dynamic.onnx`` from
``kitsumed/yolov11m_seg-2d-censorship-detection`` (commit
``3acab0bd97658a9c63fcb4a577eec815e4b38641``, AGPL-3.0, runtime download only).
This module reproduces Ultralytics YOLOv11-seg inference around the ONNX graph
without requiring ``ultralytics`` or ``opencv-python`` at runtime:

* ``LetterBox`` with ``auto=True``, ``stride=32``, ``padding_value=114``, ``center=True``,
  ``scaleup=True`` (matching Ultralytics' default ``rect=True`` for dynamic ONNX),
  resized with ``torch.nn.functional.interpolate(mode="bilinear", align_corners=False)``.
* Class-wise NMS via ``torchvision.ops.nms`` (``iou=0.5``, ``max_det=1000``,
  ``max_wh=7680``, matching Ultralytics' ``PREDICT_IOU`` / ``PREDICT_MAX_DET`` defaults).
* ``scale_boxes`` and ``process_mask_native`` (chunked bilinear upsampling of prototype
  logits, thresholded at ``> 0.0``, cropped to the float box in page pixels).

Upstream's checkpoint metadata maps ``{0: 'Censor Bar', 1: 'Pixelation'}`` (no blur class
exists in the weights despite the repository tag). Koma maps these to its contract class
names ``("bar", "mosaic")`` so ``MOSAIC_CLASS == "mosaic"`` works across both detectors.
"""

from __future__ import annotations

import ast
import math

import numpy as np
import torch
import torch.nn.functional as F
import torchvision

UPSTREAM_NAMES = {0: "Censor Bar", 1: "Pixelation"}
CLASSES = ("bar", "mosaic")
IMGSZ = 640
STRIDE = 32
PAD_VALUE = 114
IOU_THRESHOLD = 0.5
MAX_DET = 1000
MAX_NMS = 30000
MAX_WH = 7680
PIXEL_BUDGET = 16_000_000


def check_metadata(metadata: dict[str, str]) -> None:
    """Refuses an ONNX export whose class map doesn't match the pinned checkpoint."""
    raw = metadata.get("names")
    if not raw:
        raise ValueError("Koma: YOLO detector metadata is missing 'names'")
    parsed = ast.literal_eval(raw)
    if parsed != UPSTREAM_NAMES:
        raise ValueError(
            f"Koma: YOLO detector names are {parsed!r}, expected {UPSTREAM_NAMES!r}"
        )


def to_rgb(image: np.ndarray) -> np.ndarray:
    """Grey becomes three equal channels and alpha is dropped."""
    if image.ndim == 2:
        image = np.stack([image] * 3, axis=-1)
    elif image.shape[-1] == 2:
        image = np.stack([image[..., 0]] * 3, axis=-1)
    elif image.shape[-1] == 4:
        image = image[..., :3]
    return np.ascontiguousarray(image, dtype=np.uint8)


def letterbox_span(
    shape1: tuple[int, int], shape0: tuple[int, int]
) -> tuple[int, int, int, int]:
    """``(top, left, height, width)`` that ``shape0`` spans once letterboxed into ``shape1``."""
    gain = min(shape1[0] / shape0[0], shape1[1] / shape0[1])
    h = max(round(shape0[0] * gain), 1)
    w = max(round(shape0[1] * gain), 1)
    top = round((shape1[0] - h) / 2 - 0.1)
    left = round((shape1[1] - w) / 2 - 0.1)
    return top, left, h, w


def letterbox(
    image: np.ndarray,
    new_shape: tuple[int, int] = (IMGSZ, IMGSZ),
    stride: int = STRIDE,
    pad_value: int = PAD_VALUE,
    auto: bool = True,
) -> np.ndarray:
    """Ultralytics ``LetterBox`` (``center=True``, ``scaleup=True``) without OpenCV."""
    h, w = image.shape[:2]
    r = min(new_shape[0] / h, new_shape[1] / w)
    new_w = max(round(w * r), 1)
    new_h = max(round(h * r), 1)
    dw = new_shape[1] - new_w
    dh = new_shape[0] - new_h
    if auto:
        dw = dw % stride
        dh = dh % stride
    dw /= 2.0
    dh /= 2.0
    top, bottom = round(dh - 0.1), round(dh + 0.1)
    left, right = round(dw - 0.1), round(dw + 0.1)
    if (w, h) != (new_w, new_h):
        tensor = torch.from_numpy(np.array(image, copy=True)).permute(2, 0, 1).unsqueeze(0).float()
        resized = (
            F.interpolate(tensor, size=(new_h, new_w), mode="bilinear", align_corners=False)[0]
            .permute(1, 2, 0)
            .round()
            .clamp(0, 255)
            .to(torch.uint8)
            .numpy()
        )
    else:
        resized = image
    canvas = np.full(
        (new_h + top + bottom, new_w + left + right, 3), pad_value, dtype=np.uint8
    )
    canvas[top : top + new_h, left : left + new_w] = resized
    return canvas


def prepare(image: np.ndarray) -> tuple[dict[str, np.ndarray], tuple[int, int]]:
    """Graph input dict (``images`` float32 NCHW in ``[0, 1]``) and molded ``(H, W)``."""
    molded = letterbox(to_rgb(image))
    tensor = molded.transpose(2, 0, 1)[None].astype(np.float32) / 255.0
    return {"images": np.ascontiguousarray(tensor)}, (molded.shape[0], molded.shape[1])


def _xywh2xyxy(boxes: torch.Tensor) -> torch.Tensor:
    out = boxes.clone()
    dw = boxes[:, 2] * 0.5
    dh = boxes[:, 3] * 0.5
    out[:, 0] = boxes[:, 0] - dw
    out[:, 1] = boxes[:, 1] - dh
    out[:, 2] = boxes[:, 0] + dw
    out[:, 3] = boxes[:, 1] + dh
    return out


def _scale_boxes(
    molded_shape: tuple[int, int],
    boxes: torch.Tensor,
    page_shape: tuple[int, int],
) -> torch.Tensor:
    if boxes.shape[0] == 0:
        return boxes
    orig_h, orig_w = page_shape[:2]
    molded_h, molded_w = molded_shape[:2]
    gain = min(molded_h / orig_h, molded_w / orig_w)
    new_h = max(round(orig_h * gain), 1)
    new_w = max(round(orig_w * gain), 1)
    gain_y = new_h / orig_h
    gain_x = new_w / orig_w
    pad_x = round((molded_w - new_w) / 2 - 0.1)
    pad_y = round((molded_h - new_h) / 2 - 0.1)
    out = boxes.clone()
    out[:, [0, 2]] = (out[:, [0, 2]] - pad_x) / gain_x
    out[:, [1, 3]] = (out[:, [1, 3]] - pad_y) / gain_y
    out[:, [0, 2]] = out[:, [0, 2]].clamp(0, orig_w)
    out[:, [1, 3]] = out[:, [1, 3]].clamp(0, orig_h)
    return out


def _process_masks_native(
    protos: torch.Tensor,
    mask_coeffs: torch.Tensor,
    boxes: torch.Tensor,
    page_shape: tuple[int, int],
) -> list[tuple[tuple[int, int, int, int], np.ndarray]]:
    """Decode prototype masks at page resolution, cropped tightly to each box."""
    c, mh, mw = protos.shape
    orig_h, orig_w = page_shape[:2]
    if mask_coeffs.shape[0] == 0:
        return []
    top4, left4, ch4, cw4 = letterbox_span((4 * mh, 4 * mw), (orig_h, orig_w))
    f = 4 // math.gcd(4, top4 | left4 | (4 * mh - ch4) | (4 * mw - cw4))
    chunk = max(1, PIXEL_BUDGET // (orig_h * orig_w + f * f * mh * mw))
    flat_protos = protos.float().view(c, -1)
    results: list[tuple[tuple[int, int, int, int], np.ndarray]] = []
    for start in range(0, mask_coeffs.shape[0], chunk):
        stop = min(start + chunk, mask_coeffs.shape[0])
        logits = (mask_coeffs[start:stop] @ flat_protos).view(1, stop - start, mh, mw)
        if f > 1:
            logits = F.interpolate(logits, scale_factor=f, mode="bilinear")
        up_h, up_w = logits.shape[2:]
        top, left, ch, cw = letterbox_span((up_h, up_w), (orig_h, orig_w))
        cropped = logits[..., top : top + ch, left : left + cw]
        if (ch, cw) != (orig_h, orig_w):
            cropped = F.interpolate(cropped, size=(orig_h, orig_w), mode="bilinear")
        binary = (cropped[0] > 0.0).to(torch.bool).numpy()
        for local_i in range(stop - start):
            x1, y1, x2, y2 = (float(v) for v in boxes[start + local_i].tolist())
            # crop_mask keeps integer col r iff x1 <= r < x2 and row c iff y1 <= c < y2.
            cx1 = max(0, math.ceil(x1))
            cy1 = max(0, math.ceil(y1))
            cx2 = min(orig_w, math.ceil(x2))
            cy2 = min(orig_h, math.ceil(y2))
            if cy2 <= cy1 or cx2 <= cx1:
                results.append(((0, 0, 0, 0), np.zeros((0, 0), dtype=bool)))
            else:
                results.append(((cy1, cx1, cy2, cx2), np.ascontiguousarray(binary[local_i, cy1:cy2, cx1:cx2])))
    return results


def regions(
    output0: np.ndarray,
    output1: np.ndarray,
    page_shape: tuple[int, ...],
    molded_shape: tuple[int, int],
    floor: float = 0.05,
    iou: float = IOU_THRESHOLD,
    max_det: int = MAX_DET,
) -> list[dict]:
    """Decode one image's ONNX outputs into KomaDetect regions.

    Each returned dict holds ``class`` (contract name), ``score``, ``box``
    ``(y1, x1, y2, x2)`` in page pixels (end exclusive), and a boolean ``mask``
    of shape ``(y2 - y1, x2 - x1)``.
    """
    nc = len(CLASSES)
    mask_dim = output1.shape[0]
    expected_channels = 4 + nc + mask_dim
    if output0.ndim != 2 or output0.shape[0] != expected_channels:
        raise ValueError(
            f"Koma: expected output0 shape ({expected_channels}, anchors), got {output0.shape}"
        )
    if output1.ndim != 3:
        raise ValueError(
            f"Koma: expected output1 shape (mask_dim, mh, mw), got {output1.shape}"
        )
    pred = torch.from_numpy(np.ascontiguousarray(output0, dtype=np.float32)).transpose(0, 1)
    scores = pred[:, 4 : 4 + nc]
    max_scores, cls_ids = scores.max(dim=1)
    keep = max_scores >= float(floor)
    if not bool(keep.any()):
        return []
    kept = pred[keep]
    confs = max_scores[keep]
    cls_ids = cls_ids[keep]
    if kept.shape[0] > MAX_NMS:
        order = confs.argsort(descending=True)[:MAX_NMS]
        kept = kept[order]
        confs = confs[order]
        cls_ids = cls_ids[order]
    boxes = _xywh2xyxy(kept[:, :4])
    mask_coeffs = kept[:, 4 + nc :]
    offsets = cls_ids.float().unsqueeze(1) * float(MAX_WH)
    nms_keep = torchvision.ops.nms(boxes + offsets, confs, float(iou))[:max_det]
    boxes = boxes[nms_keep]
    confs = confs[nms_keep]
    cls_ids = cls_ids[nms_keep]
    mask_coeffs = mask_coeffs[nms_keep]
    boxes = _scale_boxes(molded_shape, boxes, page_shape[:2])
    protos = torch.from_numpy(np.ascontiguousarray(output1, dtype=np.float32))
    decoded = _process_masks_native(protos, mask_coeffs, boxes, page_shape[:2])
    found = []
    for i, (box, mask) in enumerate(decoded):
        cy1, cx1, cy2, cx2 = box
        if cy2 <= cy1 or cx2 <= cx1:
            continue
        found.append(
            {
                "class": CLASSES[int(cls_ids[i].item())],
                "score": float(confs[i].item()),
                "box": (cy1, cx1, cy2, cx2),
                "mask": mask,
            }
        )
    return found
