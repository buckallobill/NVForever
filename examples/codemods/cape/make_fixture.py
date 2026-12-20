"""Generate the authored cape NIF and optionally stage its armor in a smoke home."""

import argparse
from pathlib import Path
from struct import pack

MODEL = "nvf_smoke/cape.nif"
PLUGIN = "NVFCapeSmoke.esp"
NONE = 0xFFFFFFFF
IDENTITY = (1, 0, 0, 0, 1, 0, 0, 0, 1)
HANG = (0, -5, -15)
STRINGS = (
    "Cape root", "Bip01 Spine2", "Cape1", "Cape2", "Cape3", "Cape4",
    "Cape mesh", "stiffness", "damping", "gravity", "material", "cloth", "segments",
)


def words(*values):
    return pack(f"<{len(values)}I", *values)


def shorts(*values):
    return pack(f"<{len(values)}H", *values)


def floats(*values):
    return pack(f"<{len(values)}f", *values)


def text(value):
    value = value.encode("ascii")
    return words(len(value)) + value


def av_object(name, position=(0, 0, 0), extras=()):
    return (
        words(name, len(extras), *extras, NONE, 14)  # controller, flags
        + floats(*position, *IDENTITY, 1)
        + words(0, NONE)  # properties, collision
    )


def node(name, children=(), position=(0, 0, 0), extras=()):
    return av_object(name, position, extras) + words(len(children), *children, 0)


def geometry():
    vertices = [
        (x, row * HANG[1], row * HANG[2])
        for row in range(5)
        for x in (-14, 14)
    ]
    return (
        words(0) + shorts(len(vertices)) + bytes((0, 0, 1))  # group, flags, vertices
        + b"".join(floats(*point) for point in vertices)
        + shorts(0) + bytes((1,))                           # data flags, normals
        + floats(*((0, -1, 0) * len(vertices)))
        + floats(0, -10, -30, 40) + bytes((1,))              # bounds, vertex colors
        + floats(*((0.28, 0.07, 0.55, 1.0) * len(vertices)))
        + shorts(0) + words(NONE)                           # consistency, other data
        + shorts(len(vertices) - 2, 1, len(vertices))
        + bytes((1,)) + shorts(*range(len(vertices)))       # one triangle strip
    )


def skin_data():
    def transform(row):
        return floats(*IDENTITY, *(row * v for v in HANG), 1)

    return (
        transform(0) + words(5) + bytes((1,))
        + b"".join(
            transform(-row) + floats(0, 0, 0, 15) + shorts(2)
            + shorts(row * 2) + floats(1) + shorts(row * 2 + 1) + floats(1)
            for row in range(5)
        )
    )


def cape_nif():
    blocks = [
        ("NiNode", node(0, (1, 6), extras=(10, 11, 12, 13, 14))),
        ("NiNode", node(1, (2,))),
        *[("NiNode", node(i, (i + 1,) if i < 5 else (), HANG)) for i in range(2, 6)],
        ("NiTriStrips", av_object(6) + words(7, 8, 0, NONE) + bytes((0,))),
        ("NiTriStripsData", geometry()),
        ("NiSkinInstance", words(9, NONE, 0, 5, 1, 2, 3, 4, 5)),
        ("NiSkinData", skin_data()),
        ("NiFloatExtraData", words(7) + floats(0.75)),
        ("NiFloatExtraData", words(8) + floats(0.125)),
        ("NiFloatExtraData", words(9) + floats(368)),
        ("NiStringExtraData", words(10, 11)),
        ("NiIntegerExtraData", words(12, 4)),
    ]
    types = sorted({kind for kind, _ in blocks})
    return (
        b"Gamebryo File Format, Version 20.2.0.7\n"
        + words(0x14020007) + bytes((1,)) + words(11, len(blocks), 34)
        + bytes((1, 0)) * 3                                  # Bethesda header strings
        + shorts(len(types)) + b"".join(map(text, types))
        + shorts(*(types.index(kind) for kind, _ in blocks))
        + words(*(len(payload) for _, payload in blocks))
        + words(len(STRINGS), max(map(len, STRINGS)))
        + b"".join(map(text, STRINGS)) + words(0)              # groups
        + b"".join(payload for _, payload in blocks)
        + words(1, 0)                                        # one root, block zero
    )


def cape_plugin():
    def sub(signature, payload):
        return signature + shorts(len(payload)) + payload

    def record(signature, form_id, payload):
        return signature + words(len(payload), 0, form_id, 0) + shorts(15, 0) + payload

    header = record(
        b"TES4", 0,
        sub(b"HEDR", floats(1.34) + words(1, 0x801))
        + sub(b"MAST", b"FalloutNV.esm\0") + sub(b"DATA", bytes(8)),
    )
    armor = record(
        b"ARMO", 0x01000800,
        sub(b"EDID", b"NVFSmokeCape\0")
        + sub(b"FULL", b"Synthetic Smoke Cape\0")
        + sub(b"BMDT", words(1 << 7, 0))                    # backpack slot
        + sub(b"MODL", MODEL.encode("ascii") + b"\0")
        + sub(b"MOD3", MODEL.encode("ascii") + b"\0")
        + sub(b"DATA", words(1, 100) + floats(1))
        + sub(b"DNAM", pack("<H2xfI", 0, 0.0, 0)),
    )
    return header + b"GRUP" + words(len(armor) + 24) + b"ARMO" + words(0, 0, 0) + armor


def stage(home):
    """Write only to a dedicated NVForever home, never into game Data."""
    home.mkdir(parents=True)
    mods = home / "mods"
    model = mods / "meshes" / MODEL
    model.parent.mkdir(parents=True)
    model.write_bytes(cape_nif())
    (mods / PLUGIN).write_bytes(cape_plugin())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    dest = parser.add_mutually_exclusive_group(required=True)
    dest.add_argument("--stage-home", type=Path)
    dest.add_argument("--out", type=Path)
    args = parser.parse_args()
    if args.stage_home:
        stage(args.stage_home.resolve())
    else:
        out = args.out.resolve()
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_bytes(cape_nif())
