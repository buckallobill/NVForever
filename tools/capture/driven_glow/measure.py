"""Compare what an emittance source lights, and the halo around it, in matching pictures.

    python tools/capture/driven_glow/measure.py FOLDER BUILD [BUILD ...]
    python tools/capture/driven_glow/measure.py FOLDER BUILD --recalculate

FOLDER holds `<view>.png` from the original and `<view>-<build>.png` from NVForever, taken
from the same place at the same hour and weather (README.md). The build `main` is needed: the
lamps are the pixels that are bright in the original and dark there. Each line is the mean
colour (display values, 0-255) on the lamps and in rings around them.

--recalculate leaves the game out: it puts the original's lamps into main's picture at the
value the shader gives them, runs the light glow on it as post.rs, post.wesl and Bevy's bloom
do, and prints the same lines, for lamps at white (HOT_MAX) and held under the bright pass
(GLOW_MAP_MAX). It is an estimate: main's picture already has its own glow in it, and the
image space's grade is left out.

Needs Python 3.10, numpy, scipy and Pillow.
"""
import argparse
from pathlib import Path

import numpy as np
from PIL import Image
from scipy.ndimage import binary_dilation

# Tony McMapface's response to grey: engine/nvf-assets/src/tone_input.rs.
TONY_IN = [0.0, 0.005, 0.01, 0.02, 0.04, 0.07, 0.1, 0.15, 0.2, 0.3, 0.4, 0.5, 0.6, 0.8, 1.0, 1.3, 1.7, 2.2, 3.0, 5.0, 8.0, 16.0, 40.0, 100.0]
TONY_OUT = [0.0, 0.0056, 0.0113, 0.0222, 0.0437, 0.0723, 0.0999, 0.1470, 0.1812, 0.2542, 0.3140, 0.3663, 0.4125, 0.4910, 0.5457, 0.6172, 0.6867, 0.7454, 0.8070, 0.8796, 0.9216, 0.9473, 0.9771, 0.9875]
HOT_MAX, GLOW_MAP_MAX = 0.95, 6.75  # nif_material.wesl
GLOW, THRESHOLD, KNEE, STRENGTH = 0.18, 7.0, 0.25, 2.0  # post.rs, at the Strip's night Bright Scale 7

# View: (box x0, y0, x1, y1 as shares of the picture, least brightness in the original, least
# rise over main, only pink light)
VIEWS = {
    "strip_night": ((0.35, 0.61, 0.62, 0.737), 200, 110, True),  # gift shop's neon
    "topsw_night": ((0.24, 0.02, 0.78, 0.80), 190, 90, False),  # the Tops' panes
    "gomw_n_night": ((0.27, 0.17, 0.78, 0.71), 190, 90, False),  # Gomorrah's courtyard panes
    "vlighth": ((0.0, 0.0, 1.0, 1.0), 200, 60, False),  # Hoover Dam ceiling light
}
RINGS = ((3, "1-3"), (8, "4-8"), (16, "9-16"))


def load(path):
    return np.asarray(Image.open(path).convert("RGB")).astype(np.float32)


def lamps(view, original, main):
    (x0, y0, x1, y1), bright, rise, pink = VIEWS[view]
    h, w = original.shape[:2]
    box = np.zeros((h, w), bool)
    box[int(y0 * h):int(y1 * h), int(x0 * w):int(x1 * w)] = True
    top, was = original.max(2), main.max(2)
    mask = box & (top > bright) & (top - was > rise)
    return mask & (original[..., 0] > original[..., 1] + 10) & (original[..., 2] > original[..., 1] + 10) if pink else mask


def line(name, picture, mask):
    scale = max(1, picture.shape[0] // 1080)  # rings in pixels of a 1080-line picture
    out, inner = [f"  {name:22} lamps {show(picture[mask])}"], mask
    for reach, label in RINGS:
        outer = binary_dilation(mask, iterations=reach * scale)
        out.append(f"{label} px {show(picture[outer & ~inner])}")
        inner = outer
    print("  ".join(out))


def show(pixels):
    return "(%3d, %3d, %3d)" % tuple(np.round(pixels.mean(0)).astype(int))


def resize(a, h, w):
    how = Image.BOX if h < a.shape[0] else Image.BILINEAR
    return np.dstack([np.asarray(Image.fromarray(a[..., c]).resize((w, h), how)) for c in range(3)])


def light_glow(x):
    """Bevy's energy-conserving bloom without a low-frequency boost."""
    h, w = x.shape[:2]
    levels, size, a = [], 512, x
    while size >= 4:
        a = resize(a, size, max(1, w * size // h))
        levels.append(a)
        size //= 2
    up = levels[-1]
    for level in levels[-2::-1]:
        up = level * (1 - GLOW) + resize(up, *level.shape[:2]) * GLOW
    return x * (1 - GLOW) + resize(up, h, w) * GLOW


def bright_pass(x):
    """post.wesl `bright_hdr`, `blur_across_fine`, `blur_down_fine` and `composite`."""
    h, w = x.shape[:2]
    c = resize((x * np.minimum(1, 16 / np.maximum(x.max(2, keepdims=True), 1e-4))).astype(np.float32), h // 4, w // 4)
    m = c.max(2, keepdims=True)
    soft = np.clip(m - THRESHOLD + KNEE, 0, 2 * KNEE)
    c = c * np.maximum(np.maximum(soft * soft / (4 * KNEE), m - THRESHOLD), 0) / np.maximum(m, 1e-4)
    weights = [0.1964, 0.1748, 0.1232, 0.0688, 0.0304]
    for axis in (0, 1):
        c = (c * weights[0] + sum(k * (np.roll(c, i, axis) + np.roll(c, -i, axis)) for i, k in enumerate(weights) if i)) / (2 * sum(weights) - weights[0])
    return x + resize(c.astype(np.float32), h, w) * STRENGTH


def recalculate(original, main, mask, most):
    to_scene = lambda shown: np.interp((shown / 255) ** 2.2, TONY_OUT, TONY_IN).astype(np.float32)
    # Main's walls near white are held under the pass, which main's picture shows they are.
    scene = np.minimum(to_scene(main), GLOW_MAP_MAX)
    lit = np.interp(np.minimum((original / 255) ** 2.2, HOT_MAX), TONY_OUT, TONY_IN).astype(np.float32)
    scene[mask] = np.minimum(lit, most)[mask]
    return np.interp(bright_pass(light_glow(scene)), TONY_IN, TONY_OUT) ** (1 / 2.2) * 255


def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument("folder", type=Path)
    args.add_argument("builds", nargs="+")
    args.add_argument("--recalculate", action="store_true")
    a = args.parse_args()
    for view in VIEWS:
        paths = {name: a.folder / f"{view}{suffix}.png" for name, suffix in [("original", ""), ("main", "-main"), *((b, f"-{b}") for b in a.builds if b != "main")]}
        if missing := [p.name for p in paths.values() if not p.exists()]:
            print(f"{view}: skipped, no {', '.join(missing)}")
            continue
        pictures = {name: load(p) for name, p in paths.items()}
        mask = lamps(view, pictures["original"], pictures["main"])
        height, width = mask.shape
        print(f"{view}, {width}x{height}, {mask.sum()} lamp pixels")
        for name, picture in pictures.items():
            line(name, picture, mask)
        if a.recalculate and view in ("strip_night", "topsw_night"):
            for name, most in (("recalculated, white", np.inf), ("recalculated, held", GLOW_MAP_MAX)):
                line(name, recalculate(pictures["original"], pictures["main"], mask, most), mask)


if __name__ == "__main__":
    main()
