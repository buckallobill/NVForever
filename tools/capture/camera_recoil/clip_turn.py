"""How far an animation clip turns the first-person camera node, read with `fnvtool nif decode`.

Usage: python clip_turn.py FNVTOOL ARCHIVE CLIP [CLIP ...]      from the repository's root, such as
       python tools/capture/camera_recoil/clip_turn.py target/release/fnvtool "<Data>/Fallout - Meshes.bsa" 2hrattack7
       python clip_turn.py FNVTOOL --count ARCHIVE [ARCHIVE ...]
       how many first-person clips turn the camera node by more than 0.05 degrees, by kind of clip

CLIP is the name of a file in meshes\\characters\\_1stperson, without .kf. Prints the extremes of the
rotation of `Camera1st` against the clip's first moment, degrees: about x (the view up and down), y (its
roll) and z (aside). The rotation is a compressed B-spline (NiBSplineCompTransformInterpolator: a clamped
uniform cubic over the clip, sampled at 201 moments) or a list of quaternion keys (NiTransformData, the keys
alone). Standard library only; it prints figures, none of the clip's data.
"""
import json
import math
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

NODE, NONE, SAMPLES = "Camera1st", 0xFFFF, 200
FOLDER = "meshes\\characters\\_1stperson\\"
KINDS = ("attack", "reload", "jam", "equip")  # a clip's kind: the first of these in its name, else "other"


def spline(points, u):
    """A clamped uniform cubic B-spline over `points` at u in 0..1 (de Boor)."""
    n = len(points)
    last = n - 3
    knots = [min(max(j - 3, 0), last) for j in range(n + 4)]
    x = min(u * last, last - 1e-9)
    k = 3 + int(x)
    d = [list(points[j + k - 3]) for j in range(4)]
    for r in range(1, 4):
        for j in range(3, r - 1, -1):
            i = j + k - 3
            width = knots[i + 4 - r] - knots[i]
            a = (x - knots[i]) / width if width else 0.0
            d[j] = [(1 - a) * p + a * q for p, q in zip(d[j - 1], d[j])]
    return d[3]


def rotations(blocks, node=NODE):
    """The node's rotations over the clip, quaternions w x y z; None without a track that turns it."""
    sequence = next(b["fields"] for b in blocks if b["type"] == "NiControllerSequence")
    link = next((c["interpolator"] for c in sequence["controlled_blocks"] if c["node_name"] == node), -1)
    if link < 0:
        return None
    kind, f = blocks[link]["type"], blocks[link]["fields"]
    if kind == "NiTransformInterpolator":
        keys = blocks[f["data"]]["fields"] if f["data"] >= 0 else {"num_rotation_keys": 0}
        if keys["num_rotation_keys"] and "quaternion_keys" not in keys:
            raise ValueError(f"{node}: Euler rotation keys are not read here")
        return [k["value"] for k in keys["quaternion_keys"]] if keys["num_rotation_keys"] else [f["transform"]["rotation"]]
    if kind != "NiBSplineCompTransformInterpolator":
        raise ValueError(f"{node}: {kind} is not read here")
    at = f["rotation_handle"]
    if at >= NONE:
        return [f["transform"]["rotation"]]
    count = blocks[f["basis_data"]]["fields"]["num_control_points"]
    packed = blocks[f["spline_data"]]["fields"]["compact_control_points"][at:at + 4 * count]
    values = [v / 32767 * f["rotation_half_range"] + f["rotation_offset"] for v in packed]
    points = [values[i:i + 4] for i in range(0, len(values), 4)]
    return [spline(points, i / SAMPLES) for i in range(SAMPLES + 1)]


def turn(a, b):
    """The turn from a to b in a's own frame, degrees about x, y and z."""
    a, b = ([v / math.sqrt(sum(x * x for x in q)) for v in q] for q in (a, b))
    w, x, y, z = a[0], -a[1], -a[2], -a[3]
    q = (w * b[0] - x * b[1] - y * b[2] - z * b[3], w * b[1] + x * b[0] + y * b[3] - z * b[2],
         w * b[2] - x * b[3] + y * b[0] + z * b[1], w * b[3] + x * b[2] - y * b[1] + z * b[0])
    sign = -1 if q[0] < 0 else 1
    return [math.degrees(2 * math.asin(max(-1.0, min(1.0, sign * v)))) for v in q[1:]]


def line(name, blocks):
    turned = rotations(blocks)
    if turned is None:
        return f"{name}|no {NODE} track"
    each = [turn(turned[0], q) for q in turned]
    low, high = ([round(f(t[i] for t in each), 2) + 0 for i in range(3)] for f in (min, max))
    return "|".join([name, f"{high[0]:.2f}", f"{-low[0] + 0:.2f}", f"{low[1]:.2f} to {high[1]:.2f}", f"{low[2]:.2f} to {high[2]:.2f}"])


def tool(fnvtool, *args):
    run = subprocess.run([fnvtool, "nif", *args, "--schema", "schemas/nif"], capture_output=True, text=True, encoding="utf-8")
    if run.returncode:
        sys.exit(f"{args}: {run.stderr.strip()}")
    return json.loads(run.stdout)


def largest(blocks):
    """The clip's largest turn about any axis, degrees; None if it is not read here or has no track."""
    try:
        turned = rotations(blocks)
    except ValueError:
        return None
    return None if turned is None else max(abs(v) for q in turned for v in turn(turned[0], q))


def count(fnvtool, archives):
    print("archive|kind|clips|with a track read here|turn the camera node|largest turn|clip")
    for a in archives:
        paths = [f["path"] for f in tool(fnvtool, "anim", a, "--filter", "_1stperson")["files"]]
        with ThreadPoolExecutor(4) as pool:
            turned = list(pool.map(lambda p: largest(tool(fnvtool, "decode", a, "--path", p)["blocks"]), paths))
        rows = {}
        for p, t in zip(paths, turned):
            name = p.split("\\")[-1].lower()
            rows.setdefault(next((k for k in KINDS if k in name), "other"), []).append((t, name))
        for kind in sorted(rows):
            read = [r for r in rows[kind] if r[0] is not None]
            most = max(read, default=(0.0, "-"))
            print(f"{Path(a).name}|{kind}|{len(rows[kind])}|{len(read)}|{sum(t > 0.05 for t, _ in read)}|{most[0]:.2f}|{most[1]}")


def main(fnvtool, archive, clips):
    print("clip|up|down|roll|aside")
    for c in clips:
        print(line(c, tool(fnvtool, "decode", archive, "--path", f"{FOLDER}{c}.kf")["blocks"]))


if __name__ == "__main__":
    if len(sys.argv) < 4:
        sys.exit(__doc__)
    if sys.argv[2] == "--count":
        count(sys.argv[1], sys.argv[3:])
    else:
        main(sys.argv[1], sys.argv[2], sys.argv[3:])
