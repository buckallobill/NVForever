"""Write the capture jobs that ask radio stations for conversations, heard and unheard (#10955).

`python make_job.py <out folder>` writes five `fnv.capture.steps/1` jobs: `radiotalk` and
`radioends` on the NCR Emergency Radio (one line a call), `radionear` and `radiotuned` on
Hanlon's station (eight lines, each said once), `radioleft` on it with the player leaving in the middle. What each reads: README.md beside this file.

`python make_job.py --read <out.jsonl>` prints a finished run.
"""
import json
import sys
from itertools import groupby
from pathlib import Path

QUEST, STATION, HELLO, RECEIVER, OTHER = 0x14B05B, 0x14B05D, 0x000126, 0x14B3ED, 0x16B74C
FORMS = {"rQ": QUEST, "rStation": STATION, "rT": HELLO, "rB": RECEIVER, "rO": OTHER}
READ = ["ftimer", "bgreetingplayed", "igolf", "iracket", "imonorail", "iforlorn", "ifiends", "ilastgeneral01", "ilastgeneral02", "ilastgeneral03"]


def script(*body, value="1"):
    return "\n".join(["float fM", "float fV", "ref rX", *[f"ref {n}" for n in FORMS], "Begin Function { }", 'let fM := GetModIndex "FalloutNV.esm"',
                      *[f"let {n} := BuildRef fM {f}" for n, f in FORMS.items()], *body, f"SetFunctionValue {value}", "End", ""])


def do(*body):
    return [{"script": script(*body)}]


def var(name, value):
    return f'SetVariable "{name}" {value} rQ'


def watch(label, seconds, on_air=False):
    out = []
    for n in range(seconds):
        out += [{"frames": 40}]
        for v in READ:
            out.append({"query": script(f'let fV := GetVariable "{v}" rQ', value="fV"), "label": f"{label}.{n + 1:02d}", "field": v})
        for name in ("rStation", "rO"):
            out.append({"query": script("let rX := GetPipBoyRadio", f"if rX == {name}", "let fV := 1", "endif", value="fV"), "label": f"{label}.{n + 1:02d}", "field": f"pip {name}"})
        if on_air:  # a radio says a line or song now (the Pip-Boy or one of the world)
            out.append({"query": script("let fV := IsRadioPlaying", value="fV"), "label": f"{label}.{n + 1:02d}", "field": "playing"})
    return out


CALL = [var("ftimer", 0), "rStation.StartRadioConversation rT"]
OFF, ON = "PipBoyRadio 0", "PipBoyRadio 1\nPipBoyRadio Tune rStation"


def job():
    s = [{"console": "tgm"}, {"frames": 60}]
    s += do(OFF, "rStation.Enable", "StartQuest rQ", var("idisableauto", 1), var("bgreetingplayed", 1)) + [{"frames": 60}] + watch("start", 2)
    # 1. nobody listens: three calls for a line whose begin and end both show
    s += do(var("igolf", 1))
    for n in (1, 2, 3):
        s += do(*CALL) + watch(f"unheard{n}", 12)
    # 2. tuned after those calls, no new one; then a call
    s += do(ON) + watch("tuned_after", 14) + do(*CALL) + watch("tuned", 14)
    # 3. a radio of the world playing the station, the Pip-Boy off
    s += do(OFF, "let rX := player.PlaceAtMe rB 1 150 0", 'AuxVarSetRef "*rx" rX 0 player') + [{"frames": 200}]
    s += do(var("iracket", 1)) + do(*CALL) + watch("world_radio1", 14) + do(*CALL) + watch("world_radio2", 16)
    # 4. the same radio far off, then gone
    s += do('let rX := AuxVarGetRef "*rx" 0 player', "rX.MoveTo player 6000 0 0") + [{"frames": 120}]
    s += do(var("imonorail", 1)) + do(*CALL) + watch("world_radio_far", 14)
    s += do('let rX := AuxVarGetRef "*rx" 0 player', "rX.Disable", "rX.MarkForDelete") + [{"frames": 120}]
    # 5. the Pip-Boy on another station
    s += do("PipBoyRadio 1", "PipBoyRadio Tune rO") + [{"frames": 120}] + do(var("imonorail", 1)) + do(*CALL) + watch("other_station", 14)
    # 6. off 3 s into a line, and on again
    s += do(ON) + [{"frames": 120}] + do(var("iforlorn", 1)) + do(*CALL) + watch("cut_off", 3) + do(OFF) + watch("cut_off_after", 12) + do(ON) + watch("cut_on_again", 12)
    # 7. the station disabled 3 s into a line, and enabled again
    s += do(var("ifiends", 1)) + do(*CALL) + watch("disabled", 3) + do("rStation.Disable") + watch("disabled_after", 12) + do("rStation.Enable") + watch("enabled_again", 8)
    # 8. the quest's own calls, every ten seconds: unheard, then heard
    s += do(OFF, var("idisableauto", 0), var("ftimer", 0)) + watch("quest_unheard", 36) + do(ON) + watch("quest_heard", 36)
    s += do(OFF)
    return {"format": "fnv.capture.steps/1", "name": "radiotalk", "title": "A radio station's scripted conversations, heard and unheard (#10955)",
            "start": "any save outdoors with a Pip-Boy", "steps": s}


def setting(line):
    """What makes one line with an end script the station's next: (console lines, variable)."""
    golf, nelson = {"golf0": 0, "golf1": 1, "golf2": 2}, {"nelson": 0, "nelson0": 0, "nelson1": 1, "nelson2": 2, "nelson3": 3}
    if line in golf:
        return [{"console": f"set VStoryEventCampGolf to {golf[line]}"}, *do(var("igolf", 1))]
    return [{"console": f"set VStoryEventNelson to {nelson[line]}"}, {"console": "set VStoryEventReconNelson to 0"}, *do(var("igolf", 2), var("iforlorn", 1))]


def job_ends():
    """Which lines are said to their end: each of these lines sets the timer to 0 when it ends."""
    s = [{"console": "tgm"}, {"frames": 60}, *do(OFF, "rStation.Enable", "StartQuest rQ", var("idisableauto", 1), var("bgreetingplayed", 1)), {"frames": 60}]

    def case(label, line, seconds=14, then=None, after=0):
        return [*setting(line), {"frames": 20}, *do(*CALL), *watch(label, then or seconds, True)] + ([] if then is None else after)

    s += do(ON) + [{"frames": 60}] + case("heard1", "golf0") + case("heard2", "golf1")
    s += do(OFF) + [{"frames": 60}] + case("tuned_3s_in", "golf2", then=3, after=[*do(ON), *watch("tuned_3s_in_after", 14, True)])
    s += do(OFF) + [{"frames": 60}] + case("unheard", "nelson")
    # beside a radio of the world that plays the station (its own script switches it on)
    s += [{"console": "coc HooverDamIntPowerPlant04"}, {"frames": 400}, *do(f"let rX := BuildRef fM {0x14B3F0}", "player.MoveTo rX"), {"frames": 200}]
    s += case("world_radio1", "nelson0") + [{"screenshot": "world_radio"}] + case("world_radio2", "nelson1")
    s += case("world_radio_disabled", "nelson2", then=3, after=[*do("rStation.Disable"), *watch("world_radio_disabled_after", 12, True), *do("rStation.Enable")])
    s += [{"console": "coc Goodsprings"}, {"frames": 300}] + case("world_radio_left", "nelson3")
    return {"format": "fnv.capture.steps/1", "name": "radioends", "title": "Which of a radio station's lines are said to their end (#10955)",
            "start": "any save with a Pip-Boy", "steps": s}


HANLON, SPEAKER, COUNTS, SPOKEN, ACTOR = 0x15867C, 0x15867F, 0x1084AC, 0x14F3B1, 0x106D79


def hanlon():
    """Hanlon's last words: eight lines, each said once, played by speakers that stand in the
    world. The begin script of the last one sets `nHanlonOutcome` to 1 (field `last_line`); the
    end script of each line before it counts `iHanlonRadioCounter` up from 5 (`ended`)."""
    forms = [f"let rX := BuildRef fM {HANLON}", f"let rO := BuildRef fM {SPEAKER}", f"let rQ := BuildRef fM {COUNTS}",
             f"let rB := BuildRef fM {SPOKEN}", f"let rT := BuildRef fM {HELLO}"]

    def go(*body):
        return do(*forms, *body)

    def look(label, seconds):
        out = []
        for n in range(0, seconds, 2):
            out += [{"frames": 80}]
            for field, body in (("last_line", ['let fV := GetVariable "nHanlonOutcome" rB']), ("ended", ['let fV := GetVariable "iHanlonRadioCounter" rQ']),
                                ("playing", ["let fV := IsRadioPlaying"]),
                                ("hour", [f"let rB := BuildRef fM {0x38}", "let fV := GetGlobalValue rB"]),
                                ("pip", ["let rB := GetPipBoyRadio", "if rB == rX", "let fV := 1", "elseif rB", "let fV := 2", "endif"])):
                out.append({"query": script(*forms, *body, value="fV"), "label": f"{label}.{n + 2:02d}", "field": field})
        return out

    start = [{"console": "tgm"}, {"frames": 60},
             *go(OFF, "StartQuest rQ", 'SetVariable "iHanlonRadioCounter" 5 rQ', 'SetVariable "nHanlonOutcome" 0 rB'), {"frames": 60}]
    # the speaker is loaded with its cell only
    to_speaker = [{"console": "coc 2CCampGolfResort"}, {"frames": 400}, *go("player.MoveTo rO"), {"frames": 200}]
    # the actor first, as the trigger outside his room does it
    call = go(f"let rB := BuildRef fM {ACTOR}", "rX.SetTalkingActivatorActor rB") + go("rX.StartRadioConversation rT")
    return start, go, look, to_speaker, call


def job_near():
    """In the station's own cell with Hanlon there: its only speaker gone, then back."""
    start, go, look, to_speaker, call = hanlon()
    s = start + to_speaker + go("rO.Disable") + [{"frames": 120}] + call + look("near_unheard", 400)
    s += go("rO.Enable") + [{"frames": 200}] + look("speaker_back", 10) + call + look("near_heard", 400)
    return {"format": "fnv.capture.steps/1", "name": "radionear", "title": "A radio conversation beside its station, unheard and heard (#10955)",
            "start": "any save", "steps": s}


def job_tuned():
    """Only the Pip-Boy tuned, far from the station: with the actor who speaks named, and not."""
    start, go, look, _, call = hanlon()
    s = start + go("PipBoyRadio 1 rX") + [{"frames": 120}] + go("rX.StartRadioConversation rT") + look("tuned", 110) + call + look("tuned_actor", 50)
    return {"format": "fnv.capture.steps/1", "name": "radiotuned", "title": "A radio conversation of several lines on the Pip-Boy (#10955)",
            "start": "any save outdoors far from Camp Golf", "steps": s}


def job_left():
    """Heard beside the speaker for the first lines, then the player leaves for Goodsprings."""
    start, _, look, to_speaker, call = hanlon()
    s = start + to_speaker + call + look("heard", 24) + [{"console": "coc Goodsprings"}, {"frames": 300}] + look("left", 280)
    return {"format": "fnv.capture.steps/1", "name": "radioleft", "title": "A radio conversation left in the middle (#10955)",
            "start": "any save", "steps": s}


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
        for j in (job(), job_ends(), job_near(), job_tuned(), job_left()):
            (Path(sys.argv[1]) / f"{j['name']}.steps.json").write_text(json.dumps(j, indent=1), encoding="utf8", newline="\n")
