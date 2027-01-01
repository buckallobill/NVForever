"""Write the capture job that shows the original's reputation titles on screen (#10912).

`python make_job.py <out folder>` writes `reptitles.steps.json` (`fnv.capture.steps/1`). For each
pair of fame level and infamy level (0 to 3) but nothing/nothing it sets one of the two with
`SetReputation`, which opens no box, raises the other with `AddReputationExact`, reads
which of the two sounds plays, photographs the box that opens and answers it with Ok; then the same the other way
round, and last a loss back to nothing. The pictures stay
private: they show the original's interface.
"""
import json
import sys
from pathlib import Path

REP = 0x0F2406  # RepNVPrimm, scale 30
PART = (0.0, 0.2, 0.6, 1.0)  # of the scale: levels 0 to 3 (scripts.md, GetReputationThreshold)


def script(*body, value="1"):
    return "\n".join(["float fM", "float fV", "ref r1", "ref r2", "ref r3", "Begin Function { }", 'let fM := GetModIndex "FalloutNV.esm"',
                      f"let r1 := BuildRef fM {REP}", f"let r2 := BuildRef fM {0x11F404}", f"let r3 := BuildRef fM {0x11F405}", *body, f"SetFunctionValue {value}", "End", ""])


def query(label, field, expression):
    return {"query": script(f"let fV := {expression}", value="fV"), "label": label, "field": field}


ICON = "MessageMenu\\NOGLOW_BRANCH\\MM_MainRect\\MM_MessageIcon\\filename"


def icon(label):
    return {"query": f'Begin Function {{ }}\nSetFunctionValue (GetUIString "{ICON}")\nEnd\n', "text": True, "label": label, "field": "icon"}


def state(label):
    return [query(label, "fame", "GetReputationThreshold r1 1"), query(label, "infamy", "GetReputationThreshold r1 0"),
            query(label, "fame value", "GetReputation r1 1"), query(label, "infamy value", "GetReputation r1 0"),
            query(label, "message box", "MenuMode 1001")]


BUTTON = "MessageMenu\\NOGLOW_BRANCH\\MM_MainRect\\MM_ButtonList\\MM_Button"


def answer(label):
    """Press the box's button, and say how: 1 clicked by its path; Enter, then E where it still stands."""
    steps = [query(label, "clicked", f'ClickMenuButton "{BUTTON}" 1'), {"frames": 30}]
    for key in (28, 18):
        steps += [query(label, f"box before key {key}", "MenuMode 1001"), {"script": script("if MenuMode 1001", f"TapKey {key}", "endif")}, {"frames": 30}]
    return [*steps, query(label, "box after", "MenuMode 1001")]


def raise_to(f, i, axis, scale):
    """Set the other axis (no box opens for SetReputation), then raise `axis` to its level."""
    name = f"f{f}i{i}_{'fame' if axis else 'infamy'}"
    other, level = (i, f) if axis else (f, i)
    steps = [{"script": script("SetReputation r1 1 0", "SetReputation r1 0 0", f"SetReputation r1 {1 - axis} {PART[other] * scale:g}")}, {"frames": 60}]
    steps += [query(name, "box before", "MenuMode 1001"), {"script": script(f"AddReputationExact r1 {axis} {PART[level] * scale:g}")}]
    for n in range(8):  # which of the two sounds plays, UIRepGood or UIRepBad
        steps += [{"frames": 4}, *[query(f"{name}.sound", k, f"IsSoundPlaying r{r}") for r, k in ((2, "good"), (3, "bad"))]]
    steps += [{"frames": 50}]
    return [*steps, *state(name), icon(name), {"script": script("SetCursorPos 1200 650")}, {"frames": 20}, {"screenshot": name}, *answer(name), {"frames": 150}]


def job(scale):
    # the first box of a game opens over the help page on reputation: answer both first
    steps = [{"console": "tgm"}, {"frames": 60}, {"script": script("AddReputationExact r1 1 1")}, {"frames": 60}]
    steps += [{"script": script(f"AddReputationExact r1 1 {PART[1] * scale:g}")}, {"frames": 100}, {"screenshot": "first"}]
    for n in range(3):
        steps += [*answer(f"first{n}"), {"console": "CloseAllMenus"}, {"frames": 60}, {"screenshot": f"first{n}"}]
    steps += [query("first", "box after Ok", "MenuMode 1001"), {"screenshot": "first_answered"}]
    for f in range(4):
        for i in range(4):
            for axis in (1, 0):
                if (f if axis else i):
                    steps += raise_to(f, i, axis, scale)
    # back to nothing and nothing, by a loss
    steps += [{"script": script("SetReputation r1 1 0", "SetReputation r1 0 0")}, {"frames": 60}, {"script": script("AddReputationExact r1 1 6")}, {"frames": 100}, *answer("before the loss"), {"frames": 100}]
    steps += [{"script": script("RemoveReputation r1 1 5")}, {"frames": 100}, *state("f0i0_loss"), icon("f0i0_loss"), {"screenshot": "f0i0_loss"}, *answer("f0i0_loss"), {"frames": 100}]
    return {"format": "fnv.capture.steps/1", "name": "reptitles", "title": "The 16 reputation titles on screen (#10912)",
            "start": "any save", "steps": steps}


if __name__ == "__main__":
    (Path(sys.argv[1]) / "reptitles.steps.json").write_text(json.dumps(job(30), indent=1), encoding="utf8", newline="\n")
