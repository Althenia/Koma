"""Inputs and outputs of the hent-AI censor detector (model 268) as an ONNX graph.

The network itself is the published model; this module only reproduces what
Matterport's Mask R-CNN does around it at inference time, with hent-AI's settings:
``utils.resize_image`` (mode "square", 800/1024), ``mold_image``, ``compose_image_meta``,
``generate_pyramid_anchors``, ``norm_boxes`` and ``unmold_detections`` with
``unmold_mask``. Those functions are ported here to NumPy from hent-AI's copy of
Matterport's code:

    Mask R-CNN, Copyright (c) 2017 Matterport, Inc., MIT License
    hent-AI, Copyright (c) 2020 Nate, MIT License
    https://github.com/natethegreate/hent-AI (mrcnn/model.py, mrcnn/utils.py)

``skimage.transform.resize(order=1, mode="constant")`` is reproduced by ``resize``.
Plain NumPy only, so the same file runs in the parity check against upstream.
"""

import math

import numpy as np

CLASSES = ("background", "bar", "mosaic")
IMAGE_MIN_DIM = 800
IMAGE_MAX_DIM = 1024
MEAN_PIXEL = np.array([123.7, 116.8, 103.9])
RPN_ANCHOR_SCALES = (32, 64, 128, 256, 512)
RPN_ANCHOR_RATIOS = (0.5, 1, 2)
BACKBONE_STRIDES = (4, 8, 16, 32, 64)
RPN_ANCHOR_STRIDE = 1
MASK_THRESHOLD = 0.5
# The graph's own score floor (DETECTION_MIN_CONFIDENCE, 0.75 in hent-AI's settings),
# a scalar initializer that ``with_floor`` replaces.
SCORE_FLOOR = "mrcnn_detection/GreaterEqual/y:0"
UPSTREAM_FLOOR = 0.75


def _axis_weights(size_in, size_out):
    """Linear interpolation along one axis as skimage does it: output pixel centres map
    to ``(i + 0.5) * size_in / size_out - 0.5`` and samples outside the input read 0."""
    scale = size_in / size_out
    centre = (np.arange(size_out) + 0.5) * scale - 0.5
    low = np.floor(centre).astype(np.int64)
    frac = centre - low
    high = low + 1
    w_low = 1.0 - frac
    w_high = frac
    w_low = np.where((low >= 0) & (low < size_in), w_low, 0.0)
    w_high = np.where((high >= 0) & (high < size_in), w_high, 0.0)
    return np.clip(low, 0, size_in - 1), np.clip(high, 0, size_in - 1), w_low, w_high


def resize(image, height, width):
    """``skimage.transform.resize(image, (height, width), order=1, mode="constant",
    cval=0, clip=True, preserve_range=True, anti_aliasing=False)`` as float64."""
    data = image.astype(np.float64)
    lo_y, hi_y, wl_y, wh_y = _axis_weights(data.shape[0], height)
    lo_x, hi_x, wl_x, wh_x = _axis_weights(data.shape[1], width)
    extra = (1,) * (data.ndim - 2)
    rows = data[lo_y] * wl_y.reshape((-1, 1) + extra) + data[hi_y] * wh_y.reshape((-1, 1) + extra)
    out = rows[:, lo_x] * wl_x.reshape((1, -1) + extra) + rows[:, hi_x] * wh_x.reshape((1, -1) + extra)
    return np.clip(out, data.min(), data.max())


def to_rgb(image):
    """hent-AI's reading: grey becomes three equal channels and alpha is dropped."""
    if image.ndim == 2:
        image = np.stack([image] * 3, axis=-1)
    elif image.shape[-1] == 2:
        image = np.stack([image[..., 0]] * 3, axis=-1)
    elif image.shape[-1] == 4:
        image = image[..., :3]
    return np.ascontiguousarray(image.astype(np.uint8))


def resize_square(image):
    """``utils.resize_image`` in mode "square": returns the padded image, the window
    ``(y1, x1, y2, x2)`` of the page inside it and the scale."""
    h, w = image.shape[:2]
    scale = max(1, IMAGE_MIN_DIM / min(h, w))
    if round(max(h, w) * scale) > IMAGE_MAX_DIM:
        scale = IMAGE_MAX_DIM / max(h, w)
    if scale != 1:
        image = resize(image, round(h * scale), round(w * scale))
    h, w = image.shape[:2]
    top = (IMAGE_MAX_DIM - h) // 2
    left = (IMAGE_MAX_DIM - w) // 2
    padding = [(top, IMAGE_MAX_DIM - h - top), (left, IMAGE_MAX_DIM - w - left), (0, 0)]
    image = np.pad(image, padding, mode="constant", constant_values=0)
    return image.astype(np.uint8), (top, left, h + top, w + left), scale


def norm_boxes(boxes, shape):
    h, w = shape
    scale = np.array([h - 1, w - 1, h - 1, w - 1])
    shift = np.array([0, 0, 1, 1])
    return np.divide((boxes - shift), scale).astype(np.float32)


def denorm_boxes(boxes, shape):
    h, w = shape
    scale = np.array([h - 1, w - 1, h - 1, w - 1])
    shift = np.array([0, 0, 1, 1])
    return np.around(np.multiply(boxes, scale) + shift).astype(np.int32)


def _anchors_at(scales, ratios, shape, feature_stride, anchor_stride):
    scales, ratios = np.meshgrid(np.array(scales), np.array(ratios))
    scales = scales.flatten()
    ratios = ratios.flatten()
    heights = scales / np.sqrt(ratios)
    widths = scales * np.sqrt(ratios)
    shifts_y = np.arange(0, shape[0], anchor_stride) * feature_stride
    shifts_x = np.arange(0, shape[1], anchor_stride) * feature_stride
    shifts_x, shifts_y = np.meshgrid(shifts_x, shifts_y)
    box_widths, box_centers_x = np.meshgrid(widths, shifts_x)
    box_heights, box_centers_y = np.meshgrid(heights, shifts_y)
    box_centers = np.stack([box_centers_y, box_centers_x], axis=2).reshape([-1, 2])
    box_sizes = np.stack([box_heights, box_widths], axis=2).reshape([-1, 2])
    return np.concatenate([box_centers - 0.5 * box_sizes, box_centers + 0.5 * box_sizes], axis=1)


_ANCHORS = {}


def anchors(shape):
    """``MaskRCNN.get_anchors`` for a molded image shape, normalised."""
    key = tuple(shape[:2])
    if key not in _ANCHORS:
        backbone = [
            [math.ceil(shape[0] / stride), math.ceil(shape[1] / stride)] for stride in BACKBONE_STRIDES
        ]
        pyramid = np.concatenate(
            [
                _anchors_at(RPN_ANCHOR_SCALES[i], RPN_ANCHOR_RATIOS, backbone[i], BACKBONE_STRIDES[i], RPN_ANCHOR_STRIDE)
                for i in range(len(RPN_ANCHOR_SCALES))
            ],
            axis=0,
        )
        _ANCHORS[key] = norm_boxes(pyramid, key)
    return _ANCHORS[key]


def prepare(image):
    """The three graph inputs for one RGB uint8 page, plus the window for ``regions``."""
    molded, window, scale = resize_square(image)
    meta = np.array(
        [0] + list(image.shape) + list(molded.shape) + list(window) + [scale] + [0] * len(CLASSES)
    )
    molded = molded.astype(np.float32) - MEAN_PIXEL
    feeds = {
        "input_image:0": molded[None].astype(np.float32),
        "input_image_meta:0": meta[None].astype(np.float32),
        "input_anchors:0": anchors(molded.shape)[None].astype(np.float32),
    }
    return feeds, window, molded.shape


def regions(detections, masks, page_shape, molded_shape, window):
    """``unmold_detections`` without the full-page masks: each region keeps its class,
    score, box ``(y1, x1, y2, x2)`` in page pixels (end exclusive) and a boolean mask
    the size of the box."""
    zero = np.where(detections[:, 4] == 0)[0]
    count = zero[0] if zero.shape[0] > 0 else detections.shape[0]
    boxes = detections[:count, :4]
    class_ids = detections[:count, 4].astype(np.int32)
    scores = detections[:count, 5]
    masks = masks[np.arange(count), :, :, class_ids]
    wy1, wx1, wy2, wx2 = norm_boxes(np.array(window), molded_shape[:2])
    shift = np.array([wy1, wx1, wy1, wx1])
    scale = np.array([wy2 - wy1, wx2 - wx1, wy2 - wy1, wx2 - wx1])
    boxes = denorm_boxes(np.divide(boxes - shift, scale), page_shape[:2])
    found = []
    height, width = page_shape[:2]
    for i in range(count):
        y1, x1, y2, x2 = (int(v) for v in boxes[i])
        if (y2 - y1) * (x2 - x1) <= 0:
            continue
        mask = resize(masks[i], y2 - y1, x2 - x1) >= MASK_THRESHOLD
        # The page keeps only the part of a box that lies on it.
        cy1, cx1, cy2, cx2 = max(y1, 0), max(x1, 0), min(y2, height), min(x2, width)
        if cy2 <= cy1 or cx2 <= cx1:
            continue
        mask = mask[cy1 - y1 : cy2 - y1, cx1 - x1 : cx2 - x1]
        found.append(
            {
                "class": CLASSES[class_ids[i]],
                "score": float(scores[i]),
                "box": (cy1, cx1, cy2, cx2),
                "mask": mask,
            }
        )
    return found


# ---------------------------------------------------------------------------- floor
# ONNX Runtime ignores an initializer supplied with the session options once it places
# the constant on the GPU, so the floor is written into the model bytes instead. Only the
# protobuf wire format is needed: ModelProto.graph (7) -> GraphProto.initializer (5) ->
# TensorProto name (8), data_type (2), float_data (4), raw_data (9).


def _varint(data, at):
    value = shift = 0
    while True:
        byte = data[at]
        at += 1
        value |= (byte & 0x7F) << shift
        if byte < 0x80:
            return value, at
        shift += 7


def _encode_varint(value):
    out = bytearray()
    while True:
        byte = value & 0x7F
        value >>= 7
        if value:
            out.append(byte | 0x80)
        else:
            out.append(byte)
            return bytes(out)


def _fields(data):
    """(field number, wire type, start of the field, start of its value, end)."""
    at = 0
    while at < len(data):
        start = at
        key, at = _varint(data, at)
        number, wire = key >> 3, key & 7
        if wire == 0:
            _, end = _varint(data, at)
            yield number, wire, start, at, end
            at = end
        elif wire == 1:
            yield number, wire, start, at, at + 8
            at += 8
        elif wire == 2:
            length, value = _varint(data, at)
            yield number, wire, start, value, value + length
            at = value + length
        elif wire == 5:
            yield number, wire, start, at, at + 4
            at += 4
        else:
            raise ValueError(f"unsupported protobuf wire type {wire}")


def _length_field(number, payload):
    return _encode_varint(number << 3 | 2) + _encode_varint(len(payload)) + payload


def _scalar(tensor):
    """The float value of a scalar FLOAT TensorProto."""
    raw = floats = None
    for number, _, _, value, end in _fields(tensor):
        if number == 9:
            raw = tensor[value:end]
        elif number == 4:
            floats = tensor[value:end]
    data = raw if raw is not None else floats
    if data is None or len(data) != 4:
        raise ValueError("the score floor is not a single float")
    return float(np.frombuffer(data, dtype="<f4")[0])


def with_floor(model, floor):
    """``model`` (ONNX bytes) with the graph's score floor set to ``floor``. Refuses a
    graph whose floor isn't hent-AI's 0.75 in exactly one place."""
    name = SCORE_FLOOR.encode()
    graph_out, model_out, found = None, bytearray(), 0
    for number, wire, start, value, end in _fields(model):
        if number != 7 or wire != 2:
            model_out += model[start:end]
            continue
        graph = model[value:end]
        graph_out = bytearray()
        for g_number, g_wire, g_start, g_value, g_end in _fields(graph):
            tensor = graph[g_value:g_end]
            is_floor = g_number == 5 and g_wire == 2 and any(
                n == 8 and tensor[v:e] == name for n, _, _, v, e in _fields(tensor)
            )
            if not is_floor:
                graph_out += graph[g_start:g_end]
                continue
            found += 1
            if abs(_scalar(tensor) - UPSTREAM_FLOOR) > 1e-6:
                raise ValueError("the detector's score floor is not hent-AI's 0.75")
            kept = b"".join(tensor[s:e] for n, _, s, _, e in _fields(tensor) if n not in (4, 9))
            replaced = kept + _length_field(9, np.array(floor, dtype="<f4").tobytes())
            graph_out += _length_field(5, replaced)
        model_out += _length_field(7, bytes(graph_out))
    if found != 1:
        raise ValueError(f"the detector has {found} score floors, not 1")
    return bytes(model_out)
