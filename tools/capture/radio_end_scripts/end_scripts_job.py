"""Write the capture job that asks Black Mountain's station for lines whose scripts show (#11136).

`python end_scripts_job.py <out folder>` writes `radioblack`. The station broadcasts, and
the job calls these (with its broadcast off it took no call, not the control's either):

- `flagged_end`: a line with an end script that counts `segmentvar` up, flagged Run Immediately;
- `plain_end`: a line with an end script that sets `dishhutattack` to 1, not flagged;
- `begin`, the control: a line whose begin script counts `segmentvar` up.

`python end_scripts_job.py --read <out.jsonl>` prints a finished run.
"""
import json
import sys
from itertools import groupby
from pathlib import Path

STATION, QUEST, OTHER, HOUR = 0x0E6188, 0x0E61A6, 0x0E61A4, 0x38
FLAGGED, PLAIN, BEGIN = 0x1596D6, 0x0E945C, 0x0EA4E6


def script(*body, value="1"):
    return "\n".join(["float fM", "float fV", "ref rQ", "ref rStation", "ref rX", "ref rBox", "Begin Function { }", 'let fM := GetModIndex "FalloutNV.esm"',
                      f"let rQ := BuildRef fM {QUEST}", f"let rStation := BuildRef fM {STATION}", f"let rBox := BuildRef fM {OTHER}",
                      *body, f"SetFunctionValue {value}", "End", ""])


def do(*body):
    return [{"script": script(*body)}]


FIELDS = {
    "segmentvar": ['let fV := GetVariable "segmentvar" rQ'],
    "dishhutattack": ['let fV := GetVariable "dishhutattack" rBox'],
    "pip": ["let rX := GetPipBoyRadio", "if rX == rStation", "let fV := 1", "elseif rX", "let fV := 2", "endif"],
    "menu": ["let fV := MenuMode"],
    "song": ['let fV := GetVariable "lastsongplayed" rQ'],
    "hour": [f"let rX := BuildRef fM {HOUR}", "let fV := GetGlobalValue rX"],
}


def look(label, times):
    out = []
    for n in range(times):
        out.append({"frames": 80})
        out += [{"query": script(*body, value="fV"), "label": f"{label}.{n + 1:02d}", "field": field} for field, body in FIELDS.items()]
    return out


def job():
    def call(topic):
        return do(f"let rX := BuildRef fM {topic}", "rStation.StartRadioConversation rX")

    closed = do("if MenuMode", "CloseActiveMenu 1", "endif") + [{"frames": 60}]
    s = [{"console": "tgm"}, {"console": "tmm 1"}, {"frames": 60}, *do("rStation.Enable", "rStation.SetBroadcastState 1", "StartQuest rQ", 'SetVariable "segmentvar" 0 rQ', 'SetVariable "dishhutattack" 0 rBox'),
         {"frames": 60}, *do("player.MoveTo rStation"), {"frames": 400}, *closed, *closed]
    s += do("PipBoyRadio 1", "PipBoyRadio Tune rStation") + [{"frames": 60}] + closed + look("before", 30)
    s += call(BEGIN) + look("begin", 25) + call(FLAGGED) + look("flagged_end", 25)
    s += call(PLAIN) + look("plain_end", 25) + call(BEGIN) + look("begin_again", 25)
    return {"format": "fnv.capture.steps/1", "name": "radioblack", "title": "Do a station line's end scripts run (#11136)", "start": "any save with a Pip-Boy", "steps": s}


def table(path):
    """Per case and field the readings in order, a repeated value as `value x times`."""
    rows = {}
    for line in Path(path).read_text(encoding="utf8").splitlines():
        d = json.loads(line)
        if d["kind"] == "result":
            v = d.get("value")
            rows.setdefault(d["label"].split(".")[0], {}).setdefault(d["field"], []).append("-" if v is None else f"{v:.4g}")
    for case, fields in rows.items():
        print(case)
        for field, values in fields.items():
            runs = [(v, len(list(g))) for v, g in groupby(values)]
            print(f"  {field}:", ", ".join(v if n == 1 else f"{v} x{n}" for v, n in runs))


if __name__ == "__main__":
    if sys.argv[1] == "--read":
        table(sys.argv[2])
    else:
        j = job()
        (Path(sys.argv[1]) / f"{j['name']}.steps.json").write_text(json.dumps(j, indent=1), encoding="utf8", newline="\n")
