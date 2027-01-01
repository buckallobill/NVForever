#!/usr/bin/env python3
"""Which topics try their shared lines (DIAL INFC / INFX) in another order under each rule?
Read-only. usage: python shared_order_survey.py FNVTOOL.exe CHECKOUT DATA_FOLDER OUT.json PLUGIN...
Rules, for each quest's shared lines among its own lines of the topic:
  A  sorted by Info Index, then inserted at that index (NVForever main)
  B  inserted at the index in the order the record stores them
  C  the record's stored order, the index not used (after the quest's own lines)"""
import json, struct, subprocess, sys, zlib
from collections import defaultdict
from pathlib import Path

tool, repo, data, out, plugins = sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3]), Path(sys.argv[4]), sys.argv[5:]

def records(buf, start, end):
    """Every DIAL record of the file's top-level DIAL group."""
    at = start
    while at < end:
        sig, size = buf[at:at+4], struct.unpack_from("<I", buf, at+4)[0]
        if sig == b"GRUP":
            kind = struct.unpack_from("<i", buf, at+12)[0]
            if kind != 0 or buf[at+8:at+12] == b"DIAL":
                if kind == 0: yield from records(buf, at+24, at+size)
            at += size
        else:
            if sig == b"DIAL":
                flags, form = struct.unpack_from("<II", buf, at+8)
                body = buf[at+24:at+24+size]
                yield form, zlib.decompress(body[4:]) if flags & 0x40000 else body
            at += 24 + size

def subs(body):
    at, big = 0, None
    while at + 6 <= len(body):
        sig, n = body[at:at+4], struct.unpack_from("<H", body, at+4)[0]
        if sig == b"XXXX":
            big = struct.unpack_from("<I", body, at+6)[0]; at += 6 + n; continue
        n = big if big is not None else n; big = None
        yield sig, body[at+6:at+6+n]
        at += 6 + n

r = subprocess.run([tool, "dialogue", "lines", str(data), *plugins, "--schema", str(repo/"schemas"/"fnv"), "--all"], capture_output=True, check=True)
own, quest_of = defaultdict(list), {}
for l in json.loads(r.stdout)["lines"]:
    f = int(l["form"], 16); quest_of[f] = int(l["quest"]["form"], 16) if l["quest"] else None
    own[int(l["topic"]["form"], 16)].append((l["position"], f))
shared = {}
for pi, name in enumerate(plugins):
    buf = (data/name).read_bytes()
    n = struct.unpack_from("<I", buf, 4)[0]
    masters = [plugins.index(b.rstrip(b"\0").decode()) for s, b in subs(buf[24:24+n]) if s == b"MAST"]
    g = lambda v: ((masters + [pi])[min(v >> 24, len(masters))] << 24) | (v & 0xFFFFFF)
    for form, body in records(buf, 24+n, len(buf)):
        q, c, pairs = None, None, defaultdict(list)
        for s, b in subs(body):
            if s == b"QSTI": q = g(struct.unpack("<I", b)[0])
            elif s == b"INFC": c = g(struct.unpack("<I", b)[0])
            elif s == b"INFX" and c is not None: pairs[q].append((struct.unpack("<i", b)[0], c)); c = None
        shared[g(form)] = pairs           # the last plugin that has the topic wins
found, many = [], 0
for t, qs in shared.items():
    for q, pairs in qs.items():
        pairs = [p for p in pairs if p[1] in quest_of]
        if len(pairs) < 2: continue
        many += 1
        mine = [f for _, f in sorted(own[t]) if quest_of[f] == q]
        def put(ps):
            o = list(mine)
            for i, f in ps:
                if f not in o: o.insert(min(i, len(o)) if i >= 0 else len(o), f)
            return o
        a = put(sorted(pairs, key=lambda p: p[0] if p[0] >= 0 else 1 << 30)); b = put(pairs)
        c = mine + [f for _, f in pairs if f not in mine]
        if a != b or (not mine and a != c):
            h = lambda v: [f"0x{x:08X}" for x in v]
            found.append({"topic": f"0x{t:08X}", "quest": f"0x{q or 0:08X}", "own": len(mine), "stored": [(i, f"0x{f:08X}") for i, f in pairs], "A": h(a), "B": h(b), "C": h(c)})
out.write_text(json.dumps(found, indent=1))
print(len(shared), "topics;", many, "quest lists with two or more shared lines;", len(found), "where the rules differ;",
      sum(x["B"] != x["C"] for x in found), "of them tell B from C;", sum(x["own"] == 0 for x in found), "with no own line")
