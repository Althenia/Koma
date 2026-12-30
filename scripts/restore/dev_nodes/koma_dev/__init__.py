"""Development-only ComfyUI node: saves a CONDITIONING in the file format Koma's
``KomaConditioning`` node reads. Used once per pinned text encoder to produce the
decensor prompt and empty-negative files (scripts/restore/conditioning.py). Never
shipped to users."""

import importlib.util
import os

import folder_paths

_FORMAT = os.path.join(
    os.path.dirname(os.path.abspath(__file__)),
    *[".."] * 4,
    "apps", "desktop", "assets", "restore", "koma_nodes", "conditioning_file.py",
)


def _format():
    spec = importlib.util.spec_from_file_location("koma_conditioning_file", os.environ.get("KOMA_CONDITIONING_FORMAT", _FORMAT))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class KomaDevSaveConditioning:
    @classmethod
    def INPUT_TYPES(cls):
        return {"required": {"conditioning": ("CONDITIONING",), "name": ("STRING", {"default": "cond.safetensors"})}}

    RETURN_TYPES = ()
    FUNCTION = "save"
    OUTPUT_NODE = True
    CATEGORY = "Koma/dev"

    def save(self, conditioning, name):
        name = os.path.basename(name)
        _format().save_conditioning(conditioning, os.path.join(folder_paths.get_output_directory(), name))
        return {"ui": {"koma": [{"name": name}]}}


NODE_CLASS_MAPPINGS = {"KomaDevSaveConditioning": KomaDevSaveConditioning}
