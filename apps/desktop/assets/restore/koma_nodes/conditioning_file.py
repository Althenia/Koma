"""The file format of Koma's precomputed conditioning: one tensor per entry plus its
tensor extras, with the remaining values as JSON in the safetensors metadata."""

import json

import torch


def load_conditioning(path: str):
    from safetensors import safe_open

    with safe_open(path, framework="pt") as file:
        layout = json.loads(file.metadata()["koma_conditioning"])
        result = []
        for index, entry in enumerate(layout):
            extras = dict(entry.get("values", {}))
            for key in entry.get("tensors", []):
                extras[key] = file.get_tensor(f"{index}.{key}")
            result.append([file.get_tensor(f"{index}"), extras])
    return result


def save_conditioning(conditioning, path: str):
    from safetensors.torch import save_file

    tensors, layout = {}, []
    for index, (cond, extras) in enumerate(conditioning):
        tensors[f"{index}"] = cond.detach().to("cpu").contiguous()
        entry = {"tensors": [], "values": {}}
        for key, value in extras.items():
            if isinstance(value, torch.Tensor):
                tensors[f"{index}.{key}"] = value.detach().to("cpu").contiguous()
                entry["tensors"].append(key)
            else:
                json.dumps(value)
                entry["values"][key] = value
        layout.append(entry)
    save_file(tensors, path, metadata={"koma_conditioning": json.dumps(layout)})
