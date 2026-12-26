"""Builds assets/ground/<layer>_light.jpg from CC0 texture sets.

Red holds ambient occlusion and green holds roughness; the game packs them
beside each layer's normal map. Usage:

    python make_ground_light_maps.py <folder with the downloaded sets>

The folder holds the unzipped ambientCG 1K-JPG sets as acg_<Name>/ and the
Poly Haven 1k "arm" maps as ph_<name>_arm.jpg (see assets/planets/CREDITS.md).
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image

SETS = {
    "grass": ("acg", "Grass004"),
    "rock": ("acg", "Rock030"),
    "sand": ("acg", "Ground054"),
    "snow": ("acg", "Snow006"),
    "ice": ("acg", "Ice002"),
    "forest_floor": ("ph", "forest_floor"),
    "regolith": ("ph", "moon_01"),
    "red_soil": ("ph", "cracked_red_ground"),
    "basalt": ("ph", "dark_rock_02"),
}


def gray(path):
    return np.asarray(Image.open(path).convert("L").resize((1024, 1024), Image.LANCZOS))


def main(src):
    out = Path(__file__).resolve().parent.parent / "assets" / "ground"
    for layer, (kind, name) in SETS.items():
        if kind == "acg":
            folder = src / f"acg_{name}"
            rough = gray(folder / f"{name}_1K-JPG_Roughness.jpg")
            ao_file = folder / f"{name}_1K-JPG_AmbientOcclusion.jpg"
            if ao_file.exists():
                ao = gray(ao_file)
            else:
                # No occlusion map in the set: hollows of the height map are shaded.
                h = gray(folder / f"{name}_1K-JPG_Displacement.jpg").astype(np.float32)
                ao = np.clip(255 - (h.mean() - h) * 1.5, 120, 255).astype(np.uint8)
        else:
            arm = np.asarray(Image.open(src / f"ph_{name}_arm.jpg").convert("RGB").resize((1024, 1024), Image.LANCZOS))
            ao, rough = arm[..., 0], arm[..., 1]
        light = np.dstack([ao, rough, np.zeros_like(ao)])
        Image.fromarray(light).save(out / f"{layer}_light.jpg", quality=90)
        print(layer, "occlusion %.2f roughness %.2f" % (ao.mean() / 255, rough.mean() / 255))


if __name__ == "__main__":
    main(Path(sys.argv[1]))
