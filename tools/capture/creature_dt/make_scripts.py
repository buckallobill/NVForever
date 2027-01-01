"""Write the in-game scripts that measure creatures' hits on the player at different armor (issue 10889).

Jobs: full, six creatures, DR, difficulty and criticals; extra, criticals, difficulty, DR and the pace by both clocks; short, what JIP LN's
defaults could change; guns, a 10mm Pistol and a Laser Rifle; worn, real armor; wear, its condition;
wear2 and wear3, the test of the wear rule; trial, one minute.
Usage: python make_scripts.py OUTDIR [full|extra|short|guns|worn|wear|wear2|wear3|trial] [moveto]
       It writes the whole job. run_original.py plays some jobs in parts, each in a new start of the game (parts()).
       moveto: for NVForever only, MoveTo the marker comes first. There the marker always exists, and MoveToCell and a script's cow don't move the player.
The same scripts run in the original (xNVSE + JIP LN NVSE) and in NVForever. Only documented script functions; nothing
reads or patches a game binary. One creature at a time on the Searchlight Airport runway (WastelandNV 37000, -117160), the place of upstream's
creature_blows campaign (#9454); the player stands still with 50000 Health, PoisonResist 100 and nothing else worn.
Log, fields split by "|":
  RUN|time|name|xNVSE|JIP
  GO|time|case|try|interior|x|y|z|at the spot   where the player is before each way of getting there
  WAY|time|case|try|way                  the way tried next, FAR ones until outdoors near the airport, then NEAR ones
  DID|time|case|step                     steps reached
  ITEM|case|form|name|playable           what is still carried after RemoveAllItems
  CHECK|time|case|ok|interior|x|y|item kinds carried|weapon, body worn (0/1), head (1 head slot, 2 hair slot)|
        Health|DT|DR|PoisonResist|difficulty|creature there and alive|its distance
  FAIL|time|case                         the check failed: the case is skipped (the trial quits)
  JIP|state of three JIP LN patches (GetOptionalPatch), 1 on   missing in NVForever versions without that function
  CASE|time|case|name|creature damage measured at DT 0, DR 0 (0 for guns)|difficulty|armor worn|start condition %|player DT|DR|level
  BLOW|time|case|DT step|distance|player x|y|game clock, s|TimeScale|main loops so far        the creature's GetAnimAction enters 2 or 3 (an attack starts)
  HIT|time|case|DT step|player DT|DR|Health lost   (a loss under 2 is logged but not counted as a hit)
  MORE|critical|JIP's damage of the hit|body armor health|head armor health     belongs to the HIT above it
  STEP|time|case|DT step|DT set|hits so far
  AGAIN|time|case|distance|in combat|dead     no blow for 4 s: StartCombat once more
  QUIET|time|case                        no blow for 15 s: the case ends
  END|time|case|hits
Time is GetSessionTime, seconds; run at normal speed.
"""
import json
import sys
from pathlib import Path

NV, HH = "FalloutNV.esm", "HonestHearts.esm"
SWEEP = [0, 10, 20, 40, 80, 200]
HITS, CAP = 4, 22        # hits at each DT, and seconds at most
BODY, HEAD = "15EF66", "15EF67"  # Combat Armor and Helmet, Reinforced Mark 2
# The damage is the Health lost at DT 0 and DR 0 on Normal, without a critical, measured in the original: counts/original-full-3.txt has a
# "DT 0" line for each of the six creatures. The jobs only log it, for the readers; it changes nothing in the game.
# name, plugin, form, damage measured at DT 0, DR 0, difficulty (2 Normal, 3 Hard), DT steps, hits per step, seconds per step, worn, condition %
CASES = [("Giant Radscorpion", NV, "14F401", 60, 2, SWEEP, HITS, CAP, 0, 100),
         ("Deathclaw", NV, "14F42C", 125, 2, SWEEP, HITS, CAP, 0, 100),
         ("Cazador", NV, "14F3FE", 50, 2, SWEEP, HITS, CAP, 0, 100),
         ("Gecko", NV, "14F3FD", 30, 2, SWEEP, HITS, CAP, 0, 100),
         ("Green Gecko", HH, "D663", 75, 2, SWEEP, HITS, CAP, 0, 100),
         ("Giant Radscorpion Hard", NV, "14F401", 60, 3, [0, 20, 55, 200], 3, CAP, 0, 100),
         ("Giant Radscorpion DR 30", NV, "14F401", 60, 2, [0, 20, 200], 3, CAP, 0, 100),
         ("Giant Radscorpion Very Hard", NV, "14F401", 60, 4, [0, 20], 3, CAP, 0, 100),
         ("Giant Radscorpion Hard DR 30", NV, "14F401", 60, 3, [0, 20, 200], 3, CAP, 0, 100),
         ("Giant Radscorpion critical", NV, "14F401", 60, 2, [100, 200], 6, 30, 0, 100),
         ("Spore Carrier", NV, "E60F7", 50, 2, SWEEP, HITS, CAP, 0, 100)]
# The spore carrier slept on in the two runs of the original where it stood 214 and 223 units away, and struck in those where it stood
# 51 to 60 away. So it is placed close and moved there too, and the check wants it nearer than CLOSE_MAX (our choice).
CLOSE, CLOSE_MAX = {"Spore Carrier": 100}, 190
# The first step's DT is never set: a case starts at DT 0 (its STEP lines begin with the second). So this one ran at DT 0 and 200.
CRIT = "Giant Radscorpion critical"   # its CritChance is set to 100, to see criticals against the 20% minimum
DR = {"Giant Radscorpion DR 30": 30, "Giant Radscorpion Hard DR 30": 30}             # case: the player's DamageResist (0 in the others), to tell the order of DT and DR
NAME = "creaturedt"
X, Y, Z = 37000, -117160, 6096   # where MoveTo the runway marker 13DA13 with upstream's offsets 851 228 40 leads
# The marker is a temporary reference: it exists only once its cell is loaded, so MoveTo comes after a FAR way.
FAR = [("MoveToCell", f"Player.MoveToCell rWorld {X} {Y} {Z}"), ("console cow", 'Console "cow WastelandNV 9 -29"'), ("CenterOnWorld", "CenterOnWorld WastelandNV 9 -29")]
NEAR = [("MoveTo marker", "Player.MoveTo rSpot 851 228 40"), ("SetPosEx", f"Player.SetPosEx {X} {Y} {Z}")]
TRIAL = [("Giant Radscorpion", NV, "14F401", 60, 2, [0, 20], 3, 20, 0, 100)]
# extra: the pace by the game clock and by real time, and the spore carrier. short: what JIP LN's defaults could change.
NAMED = {c[0]: c for c in CASES}
EXTRA = [NAMED["Giant Radscorpion critical"], NAMED["Giant Radscorpion DR 30"], NAMED["Giant Radscorpion Hard DR 30"], ("Giant Radscorpion", NV, "14F401", 60, 2, [0], 12, 40, 0, 100),
         NAMED["Giant Radscorpion Hard"], NAMED["Giant Radscorpion Very Hard"],
         ("Gecko", NV, "14F3FD", 30, 2, [0], 12, 40, 0, 100), NAMED["Spore Carrier"]]
SHORT = [NAMED["Giant Radscorpion DR 30"], ("Giant Radscorpion", NV, "14F401", 60, 2, [20, 80], 4, 20, 0, 100)]


# guns: an NCR trooper with one gun shoots the player, DT and DR alone and together. The damage before armor is read off the DT 0, DR 0
# row, so the damage is given as 0 here. The hit's location is logged, since a head hit counts more.
TROOPER = "9A24F"  # NCRTrooperCM
GUNS = [(f"gun {n} DR {d}", NV, TROOPER, 0, 2, [0, 5], 8, 25, 0, 100) for n in ("10mm", "laser") for d in (0, 30)]
ARMED = {"gun 10mm": ("434F", "4241"), "gun laser": ("4336", "4485")}  # Weap10mmPistol with Ammo10mm, WeapLaserRifle with AmmoMicroFusionCell
DR |= {c[0]: 30 for c in GUNS if c[0].endswith("DR 30")}

# worn: real armor, a job of its own, because in the original any SetAV DamageThreshold before it cancels the armor's DT. The player's DT and DR are left alone.
# The last case repeats that SetAV on purpose, to see whether it is the cause.
WORN = [("Giant Radscorpion worn", NV, "14F401", 60, 2, [0], 10, 35, 1, 100), ("Deathclaw worn", NV, "14F42C", 125, 2, [0], 8, 30, 1, 100),
        ("Giant Radscorpion worn 60%", NV, "14F401", 60, 2, [0], 4, 20, 1, 60), ("Giant Radscorpion worn 30%", NV, "14F401", 60, 2, [0], 4, 20, 1, 30),
        ("Giant Radscorpion worn, DT set to 0", NV, "14F401", 60, 2, [0], 3, 20, 1, 100)]


def g(k):
    return f'Player.AuxVarGetFlt "*lk_{k}"'


def s(k, v):
    return f'Player.AuxVarSetFlt "*lk_{k}" {v}'


def call(name, pad=" "):
    return [f'{pad}let rFn := CompileScript "{name}.gek"', f"{pad}if rFn", f"{pad}  Call rFn", f"{pad}endif"]


def s_wt(v):
    return "  " + s("wt", v)


def udf(*lines):
    return "\n".join(["begin Function {}", *[" " + x for x in lines], "end", ""])


def log(line="sOut"):
    return f'WriteStringToFile "{NAME}.log" 1 "%z%r" {line}'


def pick(var, values, pad=""):
    """if/elseif chain on b setting an aux number per case."""
    out = []
    for i, v in enumerate(values):
        out += [f"{pad}{'if' if i == 0 else 'elseif'} b == {i}", f"{pad}  {s(var, v)}"]
    return out + [f"{pad}endif"]


def did(step):
    return [f'let sOut := sv_Construct "DID|%.3f|%g|{step}" t b', log()]

# wear: which rule gives a worn piece's DT below half condition, and how much condition a hit costs. The DT of later steps is changed with ModAV,
# because SetAV DamageThreshold cancels the armor's own DT. The worn-out cases come first, before anything has touched the player's DT.
WEAR = [("Giant Radscorpion worn 10%", NV, "14F401", 60, 2, [0], 2, 20, 1, 10), ("Giant Radscorpion worn 20%", NV, "14F401", 60, 2, [0], 2, 20, 1, 20),
        ("Giant Radscorpion worn 40%", NV, "14F401", 60, 2, [0], 2, 20, 1, 40),
        ("Giant Radscorpion wear by DT", NV, "14F401", 60, 2, [0, 15, 22, 24, 30, 40, 25], 2, 20, 1, 100),
        ("Giant Radscorpion wear by DT, DR 40", NV, "14F401", 60, 2, [25, 5, 15, 40], 2, 20, 1, 100)]
# wear2: the fresh test of the wear rule found in run "wear" (its predictions were fixed first; analyze_wear.py computes them). New damage values, DT and DR; every DT, the first too, is set with ModAV.
WEAR2 = [("gun 10mm wear", NV, TROOPER, 0, 2, [5, 10, 18], 5, 25, 1, 100), ("gun 10mm wear DR 40", NV, TROOPER, 0, 2, [5, 10], 5, 25, 1, 100),
         ("Deathclaw wear", NV, "14F42C", 125, 2, [35, 60, 90, 110], 2, 20, 1, 100), ("Deathclaw wear DR 20", NV, "14F42C", 125, 2, [10, 45], 2, 20, 1, 100),
         ("Deathclaw wear DR 70", NV, "14F42C", 125, 2, [5, 10], 2, 20, 1, 100), ("Giant Radscorpion wear at the minimum", NV, "14F401", 60, 2, [50, 60, 200], 2, 20, 1, 100),
         (CRIT, NV, "14F401", 60, 2, [30, 40, 70], 2, 20, 1, 100), ("Giant Radscorpion wear Hard", NV, "14F401", 60, 3, [15, 30], 2, 20, 1, 100), ("Gecko wear", NV, "14F3FD", 30, 2, [7, 16], 2, 20, 1, 100)]
# wear3: the cases of wear2 that a fault in lk_put left out, and gun criticals at the two points where upstream has them (#6157).
WEAR3 = [("Deathclaw wear", NV, "14F42C", 125, 2, [35], 2, 20, 1, 100), *WEAR2[3:],
         ("gun 10mm wear critical", NV, TROOPER, 0, 2, [18], 5, 25, 1, 100), ("gun 10mm wear critical DR 40", NV, TROOPER, 0, 2, [5], 5, 25, 1, 100)]
CRITS = [CRIT, "gun 10mm wear critical", "gun 10mm wear critical DR 40"]
WEAR2_DR = {"gun 10mm wear critical DR 40": 40, "gun 10mm wear DR 40": 40, "Deathclaw wear DR 20": 20, "Deathclaw wear DR 70": 70}
DR |= WEAR2_DR

JOBS = dict(full=CASES, trial=TRIAL, extra=EXTRA, short=SHORT, guns=GUNS, worn=WORN, wear=WEAR, wear2=WEAR2, wear3=WEAR3)


def parts(kind):
    """The job's cases, cut after every one with an armed trooper: the original often crashed once it was cleared away and the next case began (README.md)."""
    out = [[]]
    for c in JOBS[kind]:
        out[-1].append(c)
        if c[0].startswith("gun "):
            out.append([])
    return [p for p in out if p]


def main(outdir, kind="full", first="", cases=None):
    far = [("MoveTo marker, far", NEAR[0][1]), *FAR] if first == "moveto" else FAR
    cases = cases or JOBS[kind]
    play = "mm == 0 || mm == 1023 || mm == 1002 || mm == 1028"
    loop = ["ref rFn = Player", 'string_var sOut = ""', *[f"int {k} = {g(k)}" for k in ("st", "ph", "b", "s")],
            f"float t0 = {g('t0')}", f"float wt = {g('wt')}", "float t = GetSessionTime", "float d = t - t0", "int mm = GetActiveMenuMode", s("st", "(st + 1)"),
            "if ph > 1", "  return", "endif",
            "if ph == 0", "  if mm == 1013", "    if (st % 600) == 45", "      CenterOnCell GSDocMitchellHouse", "    endif",
            f"  elseif {play}", f"    {s('ph', 1)}", f"    {s('t0', '(t + 4.5)')}", f"    {s('wt', 3)}", "    SetInChargen 0", "    EnablePlayerControls 1 1 1 1 1 1 1",
            '    SetNumericINISetting "fAutoVanityModeDelay:Camera" 100000',
            f'    let sOut := sv_Construct "RUN|%.3f|{NAME} {kind}|%g|%g" t (GetNVSEVersionFull) (GetPluginVersion "JIP LN NVSE")', "    " + log(), *call("lk_jip", "    "),
            "  elseif (st % 30) == 0", "    CloseActiveMenu", '    ClickMenuButton "MessageMenu#1" 1', "  endif", "  return", "endif",
            "int inplay = 0", f"if {play}", "  let inplay := 1", "endif",
            "if inplay == 0", "  if s == 1 || s == 4 || s == 5", f"    {s('t0', 't')}", "  endif", "  if (st % 10) == 0", '    let sOut := sv_Construct "MSG|%.3f|%g|%g" t b mm', "    " + log(), "    CloseActiveMenu",
            '    ClickMenuButton "MessageMenu#1" 1', "  endif", "  return", "endif",
            "if s == 0", "  if d < 0", "    return", "  endif",
            f"  if b >= {len(cases)}", '    let sOut := sv_Construct "DONE|%.3f|%g" t b', "    " + log(), f"    {s('ph', 2)}", "    SetGameDifficulty 2", "    con_QuitGame", "    return", "  endif",
            f"  {s('t0', '(t - 10)')}", f"  {s('s', 1)}", f"  {s('go', 0)}", f"  {s('at', 0)}",
            "elseif s == 1 && d > wt", f"  {s('t0', 't')}", *call("lk_go", "  "), f"  int at = {g('at')}", f"  int go = {g('go')}",
            "  if at", f"    {s('s', 4)}", f"    {s('ok', 0)}", *call("lk_case", "    "),
            "  elseif go > 7", '    let sOut := sv_Construct "FAIL|%.3f|%g|place" t b', "    " + log(), f"    {s('ph', 2)}", "    con_QuitGame", "  endif",
            "elseif s == 4 && d > 0.5", f"  {s('t0', 't')}", f"  {s('s', 5)}", *call("lk_put", "  "),
            "elseif s == 5 && d > 1.2", *call("lk_check", "  "), *call("lk_items", "  "), f"  int ok = {g('ok')}", f"  {s('t0', 't')}",
            "  if ok", f"    {s('s', 2)}", *call("lk_start", "    "),
            "  else", '    let sOut := sv_Construct "FAIL|%.3f|%g" t b', "    " + log(), f"    {s('s', 3)}", *([] if kind != "trial" else [f"    {s('ph', 2)}", "    con_QuitGame"]), "  endif",
            "elseif s == 2", *call("lk_frame", "  "),
            "elseif s == 3 && d > 0.3", *call("lk_clear", "  "), f"  {s('b', '(b + 1)')}", f"  {s('t0', '(t + 0.3)')}", f"  {s('s', 0)}",
            "endif", "sv_Destruct sOut"]
    # In a script of its own: a version of NVForever without GetOptionalPatch then only lacks the JIP line.
    jip = ['int a = GetOptionalPatch "bIgnoreDTDRFix"', 'int c = GetOptionalPatch "bProjImpactDmgFix"', 'int e = GetOptionalPatch "bLocalizedDTDR"',
           'string_var sOut = sv_Construct "JIP|bIgnoreDTDRFix %g|bProjImpactDmgFix %g|bLocalizedDTDR %g" a c e', log(), "sv_Destruct sOut"]
    forms = []
    for i, c in enumerate(cases):
        forms += [f"{'if' if i == 0 else 'elseif'} b == {i}", f'  let rBase := GetFormFromMod "{c[1]}" "{c[2]}"']
    setdt = ["Player.SetAV DamageThreshold 0", f"float dres = {g('dres')}", "Player.SetAV DamageResist dres"]
    if kind in ("wear", "wear2", "wear3"):
        setdt = []
    if kind == "worn":
        setdt = [f"if b == {len(cases) - 1}", "  Player.SetAV DamageThreshold 0", "endif"]
    case = [f"int b = {g('b')}", *pick("dif", [c[4] for c in cases]), *pick("worn", [c[8] for c in cases]), *pick("cnd", [c[9] for c in cases]),
            *pick("dist", [CLOSE.get(c[0], 300) for c in cases]), *pick("need", [c[6] for c in cases]), *pick("cap", [c[7] for c in cases]), *pick("nstep", [len(c[5]) for c in cases]), *pick("rec", [c[3] for c in cases]), *pick("dres", [DR.get(c[0], 0) for c in cases]),
            "float t = GetSessionTime", 'string_var sOut = ""', *did("arrived"), "KillAllActors", *did("killed"), "Player.RemoveAllItems", *did("emptied"),
            f"int dif = {g('dif')}", "SetGameDifficulty dif", "Player.SetAV Health 50000", "Player.RestoreAV Health 50000", *[f"Player.RestoreAV {x}Condition 100" for x in ("Perception", "Endurance", "LeftAttack", "RightAttack", "LeftMobility", "RightMobility")], *setdt, "Player.SetAV PoisonResist 100",
            f"int w = {g('worn')}", f"float cnd = {g('cnd')}",
            f'ref rBody = GetFormFromMod "FalloutNV.esm" "{BODY}"', f'ref rHead = GetFormFromMod "FalloutNV.esm" "{HEAD}"',
            "if w", "  Player.AddItemHealthPercent rBody 1 (cnd / 100)", "  Player.AddItemHealthPercent rHead 1 (cnd / 100)", "  Player.EquipItem rBody 0 1", "  Player.EquipItem rHead 0 1", "endif", *(["if b == 4", "  Player.ModAV DamageResist 40", "endif"] if kind == "wear" else [f"float dres = {g('dres')}", "float had = Player.GetAV DamageResist", "float d = dres - had", "Player.ModAV DamageResist d"] if kind in ("wear2", "wear3") else []), *did("set"), "sv_Destruct sOut"]
    # The way is the last line of its script: a command that fails ends the script it is in.
    def ways(names, var, first):
        out = []
        for i, (name, line) in enumerate(names):
            out += [f"  {'if' if i == 0 else 'elseif'} {var} == {i}", f'    let sOut := sv_Construct "WAY|%.3f|%g|%g|{name}" t b go', "    " + log(), *call(f"lk_way{first + i}", "    ")]
        return out + ["  endif"]
    go = ["ref rFn = Player", f"int b = {g('b')}", f"int go = {g('go')}", "float t = GetSessionTime", "int inside = Player.IsInInterior", "float px = Player.GetPos X", "float py = Player.GetPos Y", "float pz = Player.GetPos Z",
          "int near = 0", f"if inside == 0 && px > {X - 9000} && px < {X + 9000} && py > {Y - 9000} && py < {Y + 9000}", "  let near := 1", "endif",
          "int spot = 0", f"if near && px > {X - 150} && px < {X + 150} && py > {Y - 150} && py < {Y + 150}", "  let spot := 1", "endif",
          'string_var sOut = sv_Construct "GO|%.3f|%g|%g|%g|%.1f|%.1f|%.1f|%g" t b go inside px py pz spot', log(), s("at", "spot"), s("go", "(go + 1)"), "int w = 0",
          "if spot", "  sv_Destruct sOut", "  return", "endif", f"int nf = {g('nf')}", f"int nn = {g('nn')}",
          "if near", s_wt(1), *ways(NEAR, "nn", len(far)), f"  let w := (nn + 1) % {len(NEAR)}", f"  {s('nn', 'w')}", "else", s_wt(3), *ways(far, "nf", 0), f"  let w := (nf + 1) % {len(far)}", f"  {s('nf', 'w')}", "endif", "sv_Destruct sOut"]
    way = {f"lk_way{i}": [*([] if "rWorld" not in line else ['ref rWorld = GetFormFromMod "FalloutNV.esm" "DA726"']), *([] if "rSpot" not in line else ['ref rSpot = GetFormFromMod "FalloutNV.esm" "13DA13"']), line]
           for i, (_, line) in enumerate(far + NEAR)}
    items = [f"int b = {g('b')}", "int n = Player.GetNumItems", "int i = 0", "int pl = 0", "ref rItem = Player", 'string_var sOut = ""',
             "while i < n && i < 8", "  let rItem := Player.GetInventoryObject i", "  let pl := IsPlayable rItem", '  let sOut := sv_Construct "ITEM|%g|%i|%n|%g" b rItem rItem pl', "  " + log(), "  let i := i + 1", "loop", "sv_Destruct sOut"]
    arm = []
    for i, c in enumerate(cases):
        gear = next((v for k, v in ARMED.items() if c[0].startswith(k + " ")), None)
        if gear:
            arm += [f"if b == {i}", f'  let rGun := GetFormFromMod "{NV}" "{gear[0]}"', f'  let rAmm := GetFormFromMod "{NV}" "{gear[1]}"', "endif"]
    # A creature case beside gun cases gets no gun: AddItem with the Player as the item ended this script (wear2).
    if arm:
        give = ["rC.RemoveAllItems", "rC.SetAV Confidence 4", "rC.AddItem rAmm 500 1", "rC.AddItem rGun 1 1", "rC.EquipItem rGun 0 1"]
        if len(arm) < 4 * len(cases):
            give = ["int armed = 0", *[x for i, c in enumerate(cases) if c[0].startswith("gun ") for x in (f"if b == {i}", "  let armed := 1", "endif")], "if armed", *["  " + x for x in give], "endif"]
        arm = ["ref rGun = Player", "ref rAmm = Player", *arm, *give]
    put = [f"int b = {g('b')}", "ref rBase = Player", *forms, "endif", "float t = GetSessionTime", 'string_var sOut = ""',
            f"int away = {g('dist')}", "ref rC = Player.PlaceAtMe rBase 1 away 0", "rC.SetAV Aggression 3", *[x for i, c in enumerate(cases) if c[0] in CRITS for x in (f"if b == {i}", "  rC.SetAV CritChance 100", "endif")], *arm, 'Player.AuxVarSetRef "*lk_c" rC', s("k", 0), s("n", 0), s("kn", 0), s("was", 0), *did("placed"), "sv_Destruct sOut",
            *[x for i, c in enumerate(cases) if c[0] in CLOSE for x in (f"if b == {i}", f"  rC.MoveTo Player 0 {CLOSE[c[0]]} 0", "endif")]]
    check = [f"int b = {g('b')}", f"int w = {g('worn')}", f"int dif = {g('dif')}", f"float dres = {g('dres')}", "float t = GetSessionTime",
             "int inside = Player.IsInInterior", "float px = Player.GetPos X", "float py = Player.GetPos Y", "int kinds = Player.GetNumItems",
             *[x for n, slot in (("Arm", 5), ("Bod", 2), ("Hat", 0), ("Hair", 1)) for x in (f"ref r{n} = Player.GetEquippedObject {slot}", f"int i{n} = 0", f"if r{n}", f"  let i{n} := 1", "endif")],
             "float hp = Player.GetAV Health", "float dt = Player.GetAV DamageThreshold", "float dr = Player.GetAV DamageResist", "float pr = Player.GetAV PoisonResist", "int dnow = GetGameDifficulty",
             'ref rC = Player.AuxVarGetRef "*lk_c"', "int there = 0", "float far = -1", "if rC", "  let far := rC.GetDistance Player", "  if rC.GetDead == 0", "    let there := 1", "  endif", "endif",
             "int good = 1", f"if inside || px < {X - 250} || px > {X + 250} || py < {Y - 250} || py > {Y + 250}", "  let good := 0", "endif", "if iHair", "  let iHat := iHat + 2", "endif", "if iArm || iBod != w || hp < 20000", "  let good := 0", "endif",
             "if dnow != dif || dr < dres || pr < 80 || there == 0 || far > 1500", "  let good := 0", "endif", "if w == 0 && (dt > 0 || dr > dres)", "  let good := 0", "endif",
             *[x for i, c in enumerate(cases) if c[0] in CLOSE for x in (f"if b == {i} && far > {CLOSE_MAX}", "  let good := 0", "endif")],
             s("ok", "good"), 'string_var sOut = sv_Construct "CHECK|%.3f|%g|%g|%g|%.1f|%.1f|%g" t b good inside px py kinds', 'string_var sMore = sv_Construct "|%g|%g|%g|%g|%g|%g|%g|%g|%g|%.1f" iArm iBod iHat hp dt dr pr dnow there far',
             "let sOut := sOut + sMore", log(), "sv_Destruct sOut sMore"]
    names = []
    for i, c in enumerate(cases):
        names += [f"{'if' if i == 0 else 'elseif'} b == {i}", f'  let sN := "{c[0]}"']
    start = [*(["ref rFn = Player", *call("lk_step")] if kind in ("wear2", "wear3") else []), f"int b = {g('b')}", 'string_var sN = ""', *names, "endif", "float t = GetSessionTime", 'ref rC = Player.AuxVarGetRef "*lk_c"', "rC.StartCombat Player",
             f"int rec = {g('rec')}", f"int w = {g('worn')}", f"int cnd = {g('cnd')}", "int dif = GetGameDifficulty", "float dt = Player.GetAV DamageThreshold", "float dr = Player.GetAV DamageResist", "int lv = Player.GetLevel",
             'string_var sOut = sv_Construct "CASE|%.3f|%g|%z|%g|%g|%g|%g|%g|%g|%g" t b sN rec dif w cnd dt dr lv', log(), "sv_Destruct sOut sN",
             "float hp = Player.GetAV Health", s("hp", "hp"), s("tk", "t"), s("lb", "t"), s("la", "t")]
    chain = []
    for i, c in enumerate(cases):
        chain.append(f"{'if' if i == 0 else 'elseif'} b == {i}")
        for j, v in enumerate(c[5]):
            chain += [f"  {'if' if j == 0 else 'elseif'} k == {j}", f"    let v := {v}"]
        chain.append("  endif")
    step = [f"int b = {g('b')}", f"int k = {g('k')}", "float v = 0", *chain, "endif", *(["float had = Player.GetAV DamageThreshold", "float d = v - had", "Player.ModAV DamageThreshold d"] if kind in ("wear", "wear2", "wear3") else ["Player.SetAV DamageThreshold v"]), "float t = GetSessionTime", f"int n = {g('n')}",
            'string_var sOut = sv_Construct "STEP|%.3f|%g|%g|%g|%g" t b k v n', log(), "sv_Destruct sOut"]
    frame = ["ref rFn = Player", *[f"int {k} = {g(k)}" for k in ("b", "k", "n", "kn", "was", "need", "cap", "nstep")], f"float hp = {g('hp')}", f"float tStep = {g('tk')}", "float t = GetSessionTime",
             'ref rC = Player.AuxVarGetRef "*lk_c"', "int act = rC.GetAnimAction", "int now = 0", "if act == 2 || act == 3", "  let now := 1", "endif", 'string_var sOut = ""',
             "if now && was == 0", "  float dist = rC.GetDistance Player", "  float px = Player.GetPos X", "  float py = Player.GetPos Y", "  float tsc = TimeScale", "  float gs = GetCurrentTime * 3600 / tsc", f"  int loops = {g('st')}", '  let sOut := sv_Construct "BLOW|%.3f|%g|%g|%.1f|%.0f|%.0f|%.3f|%g|%g" t b k dist px py gs tsc loops', "  " + log(), f"  {s('lb', 't')}", f"  {s('la', 't')}", "endif", s("was", "now"),
             "float h = Player.GetAV Health",
             "if h < (hp - 0.001)", "  float lost = hp - h", "  float dt = Player.GetAV DamageThreshold", "  float dr = Player.GetAV DamageResist",              '  let sOut := sv_Construct "HIT|%.3f|%g|%g|%g|%g|%.3f" t b k dt dr lost', "  " + log(), "  if lost >= 2", "    let n := n + 1", "    let kn := kn + 1", "  endif", f"  {s('n', 'n')}", f"  {s('kn', 'kn')}", *([f"  {s('lb', 't')}", f"  {s('la', 't')}"] if kind == "guns" else []), *call("lk_more", "  "), "endif", s("hp", "h"),
             f"float lb = {g('lb')}", f"float la = {g('la')}",
             "if (t - la) > 4", "  float gap = rC.GetDistance Player", "  int fights = rC.IsInCombat", "  int gone = rC.GetDead", '  let sOut := sv_Construct "AGAIN|%.3f|%g|%.1f|%g|%g" t b gap fights gone', "  " + log(), f"  {s('la', 't')}", "  rC.StartCombat Player", "endif",
             "if (t - lb) > 15", '  let sOut := sv_Construct "QUIET|%.3f|%g" t b', "  " + log(), "  let kn := need", "  let k := nstep", "endif",
             "if kn >= need || (t - tStep) > cap", f"  {s('kn', 0)}", f"  {s('tk', 't')}", "  if (k + 1) >= nstep",
             '    let sOut := sv_Construct "END|%.3f|%g|%g" t b n', "    " + log(), f"    {s('t0', 't')}", f"    {s('s', 3)}", "  else", f"    {s('k', '(k + 1)')}", *call("lk_step", "    "), "  endif", "endif", "sv_Destruct sOut"]
    more = ["int cr = Player.GetHitExtendedFlag 1", "float jd = Player.GetHitHealthDamage", "float ab = Player.GetEquippedCurrentHealth 2", "float ah = Player.GetEquippedCurrentHealth 1",
            'string_var sOut = sv_Construct "MORE|%g|%.3f|%.3f|%.3f" cr jd ab ah', log(), "sv_Destruct sOut"]
    if kind in ("guns", "wear2", "wear3"):
        more = ["int part = Player.GetHitLocation", *more]
        more[-3] = 'string_var sOut = sv_Construct "MORE|%g|%.3f|%.3f|%.3f|%g" cr jd ab ah part'
    clear = ['ref rC = Player.AuxVarGetRef "*lk_c"', "if rC.IsInCombat", "  rC.StopCombat", "endif", "rC.Disable", "rC.MarkForDelete", "Player.StopCombat", "Player.RemoveAllItems"]
    begin = "\n".join([s(k, 0) for k in ("st", "ph", "b", "s", "t0", "k", "n", "kn", "was", "hp", "tk", "ok", "go", "at", "nf", "nn")] + ['SetGameMainLoopCallback (CompileScript "lk_loop.gek") 1 1 3', ""])
    files = {f"user_defined_functions/{k}.gek": udf(*v) for k, v in dict(lk_loop=loop, lk_jip=jip, lk_go=go, lk_case=case, lk_put=put, lk_check=check, lk_more=more, lk_items=items, **way, lk_start=start, lk_step=step, lk_frame=frame, lk_clear=clear).items()}
    # casino_luck's name on purpose: xNVSE starts every such file, and in a copy used for both this one takes the other's place.
    files["Plugins/Scripts/gr_casino_luck.txt"] = begin
    for rel, text in files.items():
        p = Path(outdir) / "Data/NVSE" / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(text.replace("\n", "\r\n").encode("ascii"))
    (Path(outdir) / "run.json").write_text(json.dumps({"log": NAME + ".log", "max_seconds": dict(trial=150, short=240, guns=300, worn=300, wear=300, wear2=420, wear3=420, extra=480, full=1000)[kind], "fps_clamp": 0}))


if __name__ == "__main__":
    main(*sys.argv[1:4])
