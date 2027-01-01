"""Write the capture job that presses the companion wheel's buttons in the original (#11078).

`python make_job.py <out folder>` writes `cwheel.steps.json` (`fnv.capture.steps/1`). For each
companion it does what the hire does to the state the wheel's lines ask for (the teammate flag,
the quest's hired variable, the default following and a combat style), brings it to the player,
opens the wheel by activating it, and clicks each switching button several times. After each
click it reads the companion's own script variables, the button's icon (`user11`) and the words
in the bar. The same folder gets `creopen.steps.json`: one companion's wheel, closed after each
click and opened again, with the package it runs in between.

`python make_job.py --read <out.jsonl>` prints a finished run as a table.

Results: printed/cwheel.txt and printed/creopen.txt; docs/spec-notes/companion-wheel.md §4.
"""
import json
import sys
from pathlib import Path

VNPC = 0x0B16D0
# name: (reference, the quest's hired variable)
PEOPLE = {
    "veronica": (0x0E32A9, "bVeronicaHired"),
    "arcade": (0x10D8EB, "ArcadeHired"),
    "cass": (0x135F19, "bCassHired"),
}
# button: (id in companion_wheel_menu.xml, tile, presses)
BUTTONS = {
    "aggressive": (0, "CWM_Button_Aggressive_Passive", 6),
    "near_far": (5, "CWM_Button_Near_Far", 4),
    "ranged_melee": (7, "CWM_Button_Ranged_Melee", 4),
    "stay_follow": (2, "CWM_Button_Stay_Follow", 4),
}
VARIABLES = ["FollowerSwitchAggressive", "IsFollowingLong", "IsFollowingDefault", "CombatStyleRanged", "CombatStyleMelee", "Waiting"]
MENU = 1075
RECT = "CompanionWheelMenu\\NOGLOW_BRANCH\\CWM_MainRect"


def script(body, *forms, value="1"):
    """A function script: `forms` are local FormIDs of FalloutNV.esm, `r1`, `r2` ... in `body`."""
    names = [f"r{i + 1}" for i in range(len(forms))]
    lines = ["float fM", "float fV", *[f"ref {n}" for n in names], "Begin Function { }", 'let fM := GetModIndex "FalloutNV.esm"']
    lines += [f"let {n} := BuildRef fM {f}" for n, f in zip(names, forms)]
    return "\n".join([*lines, *body, f"SetFunctionValue {value}", "End", ""])


def query(label, field, expression, *forms):
    return {"query": script([f"let fV := {expression}"], *forms, value="fV"), "label": label, "field": field}


def read(label, ref, button):
    tile = BUTTONS[button][1]
    return [
        query(label, "menu", f"MenuMode {MENU}"),
        *[query(label, v, f'r1.GetVariable "{v}"', ref) for v in VARIABLES],
        query(label, "icon", f'GetUIFloat "{RECT}\\{tile}\\user11"'),
        {"query": f'Begin Function {{ }}\nSetFunctionValue (GetUIString "{RECT}\\CWM_ButtonPreviewText\\string")\nEnd\n', "text": True, "label": label, "field": "words"},
    ]


def hire(ref, hired):
    return [
        {"script": script(["r1.Enable", "r1.MoveTo player 0 110 0"], ref)}, {"frames": 200},
        {"script": script(["r1.SetPlayerTeammate 1", f'SetVariable "{hired}" 1 r2'], ref, VNPC)},
        {"script": script([f'r1.SetVariable "{v}" {int(v in ("IsFollowingDefault", "CombatStyleRanged"))}' for v in VARIABLES], ref)},
        {"frames": 100},
    ]


def job():
    steps = [{"console": "tgm"}, {"console": "set timescale to 1"}, {"frames": 60}]
    for who, (ref, hired) in PEOPLE.items():
        steps += [
            *hire(ref, hired),
            query(who, "teammate", "r1.GetPlayerTeammate", ref),
            query(who, "hired", f'GetVariable "{hired}" r1', VNPC),
        ]
        for button, (ident, _, presses) in BUTTONS.items():
            steps += [{"script": script(["r1.Activate player 1"], ref)}, {"frames": 60}]
            steps += read(f"{who}.{button}.open", ref, button)
            for n in range(1, presses + 1):
                steps += [{"script": script([f'ClickMenuButton "CompanionWheelMenu#{ident}" 1'])}, {"frames": 200}]
                steps += read(f"{who}.{button}.{n}", ref, button)
            steps += [{"console": "CloseAllMenus"}, {"frames": 200}] + read(f"{who}.{button}.closed", ref, button)
        steps += [{"script": script(["r1.SetPlayerTeammate 0", "r1.Disable"], ref)}, {"frames": 30}]
    return {"format": "fnv.capture.steps/1", "name": "cwheel", "title": "The companion wheel's buttons and the variables (#11078)",
            "start": "a save outdoors with nobody hired", "steps": steps}


def reopen(who="arcade"):
    ref, hired = PEOPLE[who]
    steps = [{"console": "tgm"}, {"frames": 60}, *hire(ref, hired)]
    for button in ("near_far", "aggressive"):
        for n in (1, 2):
            steps += [{"script": script(["r1.Activate player 1"], ref)}, {"frames": 60}] + read(f"{button}.open{n}", ref, button)
            steps += [{"script": script([f'ClickMenuButton "CompanionWheelMenu#{BUTTONS[button][0]}" 1'])}, {"frames": 120}]
            steps += read(f"{button}.press{n}", ref, button) + [{"console": "CloseAllMenus"}, {"frames": 300}]
            text = ["float fM", "ref r1", "ref rP", "Begin Function { }", 'let fM := GetModIndex "FalloutNV.esm"', f"let r1 := BuildRef fM {ref}",
                    "let rP := r1.GetCurrentPackage", "SetFunctionValue (GetFormIDString rP)", "End", ""]
            steps += [{"query": "\n".join(text), "text": True, "label": f"{button}.after{n}", "field": "package"}]
    steps += [{"script": script(["r1.SetPlayerTeammate 0", "r1.Disable"], ref)}]
    return {"format": "fnv.capture.steps/1", "name": "creopen", "title": "The companion wheel closed and opened again (#11078)",
            "start": "a save outdoors with nobody hired", "steps": steps}


def table(path):
    rows = {}
    for line in Path(path).read_text(encoding="utf8").splitlines():
        d = json.loads(line)
        if d["kind"] == "result":
            rows.setdefault(d["label"], {})[d["field"]] = d.get("value", d.get("error"))
    short = ["aggr", "long", "dflt", "rang", "mele", "wait"]
    print(f"{'companion.button.press':30} menu {' '.join(short)} icon words")
    for label, r in rows.items():
        if "package" in r:
            print(f"{label:30} package {r['package']}")
            continue
        if "menu" not in r:
            print(f"{label:30} teammate {r['teammate']}, hired variable {r['hired']}")
            continue
        n = [f"{r[v]:4g}" if isinstance(r[v], float) else str(r[v]) for v in VARIABLES]
        print((f"{label:30} {r['menu']:4g} {' '.join(n)} {r['icon']:4g} {r['words']}").rstrip())


if __name__ == "__main__":
    if sys.argv[1] == "--read":
        table(sys.argv[2])
    else:
        for j in (job(), reopen()):
            (Path(sys.argv[1]) / f"{j['name']}.steps.json").write_text(json.dumps(j, indent=1), encoding="utf8", newline="\n")
