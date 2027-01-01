"""Write the capture job that listens to the Honest Hearts message station (#11136).

`python sequence_job.py <out folder>` writes `radiosequence`. Each of the station's lines is
the one said while the quest's `iradiosequence` has its number, and the only thing that counts
the number up is a line's end script. So the number shows whether end scripts run.

`python sequence_job.py --read <out.jsonl>` prints a finished run.
"""
import json
import sys
from itertools import groupby
from pathlib import Path

QUEST, STATION, HOUR, HELLO, LINES = 0x00E74B, 0x00E74A, 0x38, 0x000126, 0x00A109


def script(*body, value="1"):
    return "\n".join(["float fM", "float fH", "float fV", "ref rQ", "ref rStation", "ref rX", "ref rL", "ref rBox", "ref rFn", "Begin Function { }", 'let fM := GetModIndex "FalloutNV.esm"',
                      'let fH := GetModIndex "HonestHearts.esm"', f"let rQ := BuildRef fH {QUEST}", f"let rStation := BuildRef fH {STATION}",
                      f"let rBox := BuildRef fM {0x14B05D}", f"let rFn := BuildRef fM {0x14B05B}",
                      *body, f"SetFunctionValue {value}", "End", ""])


def do(*body):
    return [{"script": script(*body)}]


FIELDS = {
    "sequence": ['let fV := GetVariable "iradiosequence" rQ'],
    "pip": ["let rX := GetPipBoyRadio", "if rX == rStation", "let fV := 1", "elseif rX", "let fV := 2", "endif"],
    "playing": ["let fV := IsRadioPlaying"],
    "running": ["let fV := GetQuestRunning rQ"],
    "line": ["let rX := GetPlayingRadioTrack", "if rX == 0", "let fV := -1", "else", "let fV := 99", *[c for n in range(6) for c in (f"let rL := BuildRef fH {LINES + n}", "if rX == rL", f"let fV := {n}", "endif")], "endif"],
    "hour": [f"let rX := BuildRef fM {HOUR}", "let fV := GetGlobalValue rX"],
}


def look(label, times):
    out = []
    for n in range(times):
        out.append({"frames": 80})
        out += [{"query": script(*body, value="fV"), "label": f"{label}.{n + 1:02d}", "field": field} for field, body in FIELDS.items()]
        # the file and the words on the air, by the ITR plugin; of the words `--read` prints the length
        out.append({"query": "GetPlayingRadioText", "text": True, "label": f"{label}.{n + 1:02d}", "field": "words"})
        out.append({"query": "GetPlayingRadioTrackFileName", "text": True, "label": f"{label}.{n + 1:02d}", "field": "file"})
    return out


def tune(station):
    """The Pip-Boy off, then on at the station alone, so nothing another one played is left."""
    return do("PipBoyRadio 0") + [{"frames": 60}] + do(f"PipBoyRadio 1 {station}") + [{"frames": 30}] + do(f"PipBoyRadio Tune {station}")


def job():
    call = do(f"let rX := BuildRef fM {HELLO}", "rStation.StartRadioConversation rX")
    s = [{"console": "tgm"}, {"frames": 60}, *do("rStation.Enable", "StartQuest rQ", 'SetVariable "iradiosequence" 0 rQ', "ForceRadioStationUpdate", "ResetPipBoyManager"), {"frames": 60}]
    s += tune("rStation") + look("by_itself", 45)
    s += call + look("called", 25)
    # what the number chooses: the third line
    s += do('SetVariable "iradiosequence" 2 rQ') + call + look("third_by_hand", 15)
    # the control: a station that is known to speak when it is called (radio.md §5)
    s += do("rBox.Enable", "StartQuest rFn", 'SetVariable "idisableauto" 1 rFn', 'SetVariable "bgreetingplayed" 1 rFn', "ForceRadioStationUpdate")
    s += tune("rBox") + do(f"let rX := BuildRef fM {HELLO}", "rBox.StartRadioConversation rX") + look("control", 15)
    return {"format": "fnv.capture.steps/1", "name": "radiosequence", "title": "A station whose lines go on by their end scripts (#11136)",
            "start": "any save outdoors with a Pip-Boy", "steps": s}


def table(path):
    """Per case and field the readings in order, a repeated value as `value x times`."""
    rows = {}
    for line in Path(path).read_text(encoding="utf8").splitlines():
        d = json.loads(line)
        if d["kind"] == "result":
            v = d.get("value")
            v = len(v) if d["field"] == "words" and v is not None else v
            rows.setdefault(d["label"].split(".")[0], {}).setdefault(d["field"], []).append("-" if v is None else v.replace("\\", "/").rsplit("/", 1)[-1] if isinstance(v, str) else f"{v:.4g}")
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
