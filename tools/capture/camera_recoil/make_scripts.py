"""Write the in-game scripts that measure the view while guns fire, in the original or in NVForever.

Usage: python make_scripts.py OUTDIR PLAN        the plans: recoil2, recoil3b, scopes, blows (README.md)

A plan that fires with player.FireWeapon runs while the game window is behind others. One that presses the
fire and aim controls like a player (HoldControl) needs the game in front and does nothing otherwise.
Only documented script functions; nothing reads or patches a game binary. Log, fields split by "|":
  RUN|time|plan|xNVSE|JIP LN|JohnnyGuitar versions
  CASE|frame|time|case|weapon|view 1 or 3|aimed|ammo carried|first person read back|equipped weapon|weapon out
  T|frame|time|case|phase|shots|pitch|heading|screen x|screen y|on screen|weapon out|animation action
  P|frame|first person|camera x|y|z|player x|y|z
  SHOT|frame|time|case|shots so far          the game's own fire event
  CALL|frame|time|case|calls so far          a player.FireWeapon call
  END|frame|time|case|shots|ammo carried
  MSG|frame|time|case|menu                   a message box in the way, closed
Phases: 4 before firing, 5 firing (trigger pressed and let go every 0.12 s, or as `blows` says), 6 and 61 rest, 7 and 71 the
check that the readings work: the script itself turns the view 1 degree up. Pitch and heading are the
player's GetAngle X and Z. Screen x, y (0 to 1) are where a point 200 units north of the camera's own
place of that moment is drawn, so they change only when the camera turns (JohnnyGuitar's WorldToScreen).
In recoil2, the first run, the point was fixed before firing, so the camera's own moves show in it too,
and there are no P lines.
"""
import json
import sys
from pathlib import Path

# name, FalloutNV.esm form, first or third person, aimed, shots. From recoil3b on a gun stops one shot
# before its magazine is empty: a reload's animation turns the camera too (seen in recoil2).
GUNS = [("10mm Pistol", "434F", 1, 0, 8), (".357 Magnum Revolver", "8F216", 1, 0, 5), ("Service Rifle", "E9C3B", 1, 0, 8),
        ("Hunting Shotgun", "8ED0B", 1, 0, 4), ("Anti-Materiel Rifle", "8F21C", 1, 0, 7), ("10mm Submachine Gun", "4321", 1, 0, 8),
        ("Minigun", "433F", 1, 0, 8), ("Laser Pistol", "4335", 1, 0, 8),
        ("10mm Pistol", "434F", 1, 1, 8), ("Service Rifle", "E9C3B", 1, 1, 8), ("Hunting Shotgun", "8ED0B", 1, 1, 4),
        ("10mm Pistol", "434F", 3, 0, 8), ("Service Rifle", "E9C3B", 3, 0, 8)]
SCOPES = [("Sniper Rifle", "4353", 1, 0, 4), ("Sniper Rifle", "4353", 1, 1, 4), ("Anti-Materiel Rifle", "8F21C", 1, 1, 5),
          ("Hunting Revolver", "8F214", 1, 0, 4), ("Hunting Revolver", "8F214", 1, 1, 4)]
# Blows: the last number is how long the control is held each time; held longer it is a power attack.
BLOWS = [(name, form, 1, 0, 99, press) for press in (0.12, 1.2) for name, form in
         (("Brass Knuckles", "4324"), ("Combat Knife", "4326"), ("Baseball Bat", "421C"), ("Super Sledge", "4352"))]
FIRE_SECONDS = 8
AUTOMATIC = (5, 6)  # cases fired every 0.2 s by player.FireWeapon, the others every 0.8 s
PLANS = {"recoil2": {"mode": "call", "cases": GUNS, "first": True},
         "recoil3b": {"mode": "trigger", "cases": GUNS},
         "scopes": {"mode": "trigger", "cases": SCOPES},
         "blows": {"mode": "trigger", "cases": BLOWS, "melee": True}}

GET = 'Player.AuxVarGetFlt "*lk_{}"'
SET = 'Player.AuxVarSetFlt "*lk_{}" {}'


def g(k):
    return GET.format(k)


def s(k, v):
    return SET.format(k, v)


def call(name, pad=" "):
    return [f'{pad}let rFn := CompileScript "{name}.gek"', f"{pad}if rFn", f"{pad}  Call rFn", f"{pad}endif"]


def udf(*lines, args="", decl=()):
    return "\n".join([*decl, f"begin Function {{{args}}}", *[" " + x for x in lines], "end", ""])


def log(line):
    return f'WriteStringToFile "@LOG@" 1 "%z%r" {line}'


def scripts(name):
    """The plan's files: path under Data/NVSE -> text. `first`: as the first run had them (module comment)."""
    plan = PLANS[name]
    mode, guns, first = plan["mode"], plan["cases"], plan.get("first", False)
    melee = plan.get("melee", False)
    cases = [i for i, c in enumerate(guns) if mode == "trigger" or not c[3]]
    after = dict(zip(cases, cases[1:] + [len(guns)]))
    start = "\n".join([s(k, 0) for k in ("st", "ph", "b", "s", "n", "c", "t0", "tb", "dn", "tx", "ty", "tz", "aim")] +
                      ['SetGameMainLoopCallback (CompileScript "lk_loop.gek") 1 1 3', ""])
    if mode == "call":
        every = " || ".join(f"b == {i}" for i in AUTOMATIC)
        fire = "\n".join([f"   elseif ({every}) && (t - tb) >= (c * 0.2)", *call("lk_call", "     "),
                          f"   elseif (t - tb) >= (c * 0.8)", *call("lk_call", "     ")])
    else:
        fire = "\n".join(["   elseif (k % 2) == 0 && down == 0", *call("lk_down", "     "),
                          "   elseif (k % 2) == 1 && down", *call("lk_up", "     ")])
    play = "mm == 0 || mm == 1023 || mm == 1002 || mm == 1028"
    loop = f'''begin Function {{}}
 string_var sOut = ""
 ref rFn = Player
 int st = {g("st")}
 int ph = {g("ph")}
 int b = {g("b")}
 int s = {g("s")}
 float t0 = {g("t0")}
 float t = GetSessionTime
 float d = t - t0
 int mm = GetActiveMenuMode
 int aim = {g("aim")}
 {s("st", "(st + 1)")}
 if ph > 1
   return
 endif
 if ph == 0
   if mm == 1013
     if (st % 600) == 45
       CenterOnCell GSDocMitchellHouse
     endif
   elseif {play}
     SetInChargen 0
     EnablePlayerControls 1 1 1 1 1 1 1
{"" if first else '     SetNumericINISetting "fAutoVanityModeDelay:Camera" 100000' + chr(10)}     {s("ph", 1)}
     {s("t0", "(t + 3)")}
     let sOut := sv_Construct "RUN|%.3f|@NAME@|%g|%g|%g" t (GetNVSEVersionFull) (GetPluginVersion "JIP LN NVSE") (GetPluginVersion "JohnnyGuitarNVSE")
     {log("sOut")}
{chr(10).join(call("lk_hook", "     "))}
   elseif (st % 30) == 0
     CloseActiveMenu
     ClickMenuButton "MessageMenu#1" 1
   endif
   return
 endif
 int inplay = 0
 if {play}
   let inplay := 1
 endif
 if inplay == 0
   if (st % 10) == 0
     let sOut := sv_Construct "MSG|%g|%.3f|%g|%g" st t b mm
     {log("sOut")}
     CloseActiveMenu
     ClickMenuButton "MessageMenu#1" 1
   endif
{chr(10).join(call("lk_up", "   "))}
   {s("s", 0)}
   {s("t0", "(t + 1)")}
   return
 endif
 if s == 0
   if d < 0
     return
   endif
   if b >= {len(guns)}
     let sOut := sv_Construct "END|%g|%.3f|%g|plan done" st t b
     {log("sOut")}
     {s("ph", 2)}
     con_QuitGame
     return
   endif
{chr(10).join(call("lk_case", "   "))}
   {s("t0", "t")}
   {s("s", 1)}
 elseif s == 1 && d > 1
{chr(10).join(call("lk_ready", "   "))}
   {s("s", 2)}
 elseif s == 2 && d > 3.5
   if aim
{chr(10).join(call("lk_aim", "     "))}
   endif
   {s("s", 3)}
 elseif s == 3 && d > 5
{chr(10).join(call("lk_target", "   "))}
   {s("n", 0)}
   {s("c", 0)}
   {s("s", 4)}
{chr(10).join(call("lk_head", "   "))}
 elseif s == 4 && d > 6
   {s("tb", "t")}
   {s("s", 5)}
 elseif s == 5
   float tb = {g("tb")}
{"   float fPress = " + g("press") + chr(10) if melee else ""}   int k = Floor ((t - tb) / {"fPress" if melee else "0.12"})
   int n = {g("n")}
   int down = {g("dn")}
   int c = {g("c")}
   if {"c" if mode == "call" else "n"} >= {8 if first else g("max")} || (t - tb) > {FIRE_SECONDS}
{chr(10).join(call("lk_up", "     "))}
     {s("s", 6)}
     {s("t0", "t")}
{fire}
   endif
 elseif s == 6 && d > 1.2
   {s("s", 61)}
 elseif s == 61 && d > 1.5
{chr(10).join(call("lk_turn", "   "))}
   {s("s", 7)}
 elseif s == 7 && d > 1.9
   {s("s", 71)}
 elseif s == 71 && d > 2.2
{chr(10).join(call("lk_end", "   "))}
{chr(10).join(call("lk_next", "   "))}
   {s("t0", "(t + 0.5)")}
   {s("s", 0)}
   return
 endif
 let s := {g("s")}
 if s >= 4
{chr(10).join(call("lk_log", "   "))}
 endif
 sv_Destruct sOut
end
'''
    files = {"lk_loop": loop}
    files["lk_hook"] = udf('SetOnFireWeaponEventHandler (CompileScript "lk_fire.gek") 1 Player', 'ref rDoc = GetFormFromMod "FalloutNV.esm" "104C0F"', "if rDoc", "  rDoc.Disable", "endif")
    files["lk_fire"] = udf(f"int n = {g('n')}", s("n", "(n + 1)"), f"int st = {g('st')}", f"int b = {g('b')}", "float t = GetSessionTime",
                           'string_var sOut = sv_Construct "SHOT|%g|%.4f|%g|%g" st t b (n + 1)', log("sOut"), "sv_Destruct sOut", args="rWeap", decl=("ref rWeap",))
    rows = []
    for i, (_, form, view, aim, shots, *press) in enumerate(guns):
        rows += [f"{'if' if i == 0 else 'elseif'} b == {i}", f'  let rW := GetFormFromMod "FalloutNV.esm" "{form}"', f"  {s('view', view)}", f"  {s('aim', aim)}"]
        if not first:
            rows.append(f"  {s('max', shots)}")
        if press:
            rows.append(f"  {s('press', press[0])}")
    files["lk_case"] = udf(f"int b = {g('b')}", "ref rW = Player", "ref rA = Player", *rows, "endif", 'Player.AuxVarSetRef "*lk_w" rW',
                           "Player.SetAV Guns 100", "Player.SetAV EnergyWeapons 100", "Player.SetAV Strength 10", "Player.SetAV Luck 1", "Player.AddItem rW 1 1",
                           *(["let rA := rW"] if melee else ["let rA := GetWeaponAmmo rW", "if (GetType rA) == 85", "  let rA := ListGetNthForm rA 0", "endif"]),
                           'Player.AuxVarSetRef "*lk_a" rA', *([] if melee else ["Player.AddItem rA 300 1"]), "Player.EquipItem rW 0 1",
                           f"int v = {g('view')}", "if v == 1", "  ToggleFirstPerson 1", "else", "  ToggleFirstPerson 0", "endif")
    files["lk_ready"] = udf("Player.SetAngle X 0", "Player.SetAngle Z 0", "Player.SetWeaponOut 1", 'ref rW = Player.AuxVarGetRef "*lk_w"', "Player.SetWeaponHealthPerc 100")
    files["lk_next"] = udf(f"int b = {g('b')}", *[x for i, k in enumerate(cases) for x in (f"{'if' if i == 0 else 'elseif'} b == {k}", f"  {s('b', after[k])}")], "endif")
    files["lk_call"] = udf('ref rW = Player.AuxVarGetRef "*lk_w"', f"int c = {g('c')}", s("c", "(c + 1)"), f"int st = {g('st')}", f"int b = {g('b')}", "float t = GetSessionTime",
                           "Player.FireWeapon rW", 'string_var sOut = sv_Construct "CALL|%g|%.4f|%g|%g" st t b (c + 1)', log("sOut"), "sv_Destruct sOut")
    files["lk_aim"] = udf("HoldControl 6")
    files["lk_down"] = udf("HoldControl 4", s("dn", 1))
    files["lk_up"] = udf("ReleaseControl 4", s("dn", 0))
    files["lk_target"] = udf("float cx = 0", "float cy = 0", "float cz = 0", "GetCameraTranslation cx cy cz 0", *([] if first else [s("cy", "cy")]), s("tx", "cx"), s("ty", "(cy + 200)"), s("tz", "cz"))
    files["lk_head"] = udf(f"int st = {g('st')}", f"int b = {g('b')}", f"int v = {g('view')}", f"int a = {g('aim')}", "float t = GetSessionTime", 'ref rW = Player.AuxVarGetRef "*lk_w"',
                           'ref rA = Player.AuxVarGetRef "*lk_a"', "int nA = Player.GetItemCount rA", "int p1 = IsPC1stPerson", "string_var sGunName = GetName rW", "ref rHeld = Player.GetEquippedObject 5", "string_var sHeldName = GetName rHeld", "int iOut = Player.IsWeaponOut",
                           'string_var sOut = sv_Construct "CASE|%g|%.4f|%g|%z|%g|%g|%g|%g|%z|%g" st t b sGunName v a nA p1 sHeldName iOut', log("sOut"), "sv_Destruct sOut sGunName sHeldName")
    files["lk_turn"] = udf("float x = Player.GetAngle X", "float y = x - 1", "Player.SetAngle X y")
    files["lk_end"] = udf(f"int st = {g('st')}", f"int b = {g('b')}", f"int n = {g('n')}", "float t = GetSessionTime", 'ref rA = Player.AuxVarGetRef "*lk_a"', "int nA = Player.GetItemCount rA",
                          'string_var sOut = sv_Construct "END|%g|%.4f|%g|%g|%g" st t b n nA', log("sOut"), "sv_Destruct sOut",
                          f"int a = {g('aim')}", "if a", "  ReleaseControl 6", "endif", "Player.SetAngle X 0")
    files["lk_screen"] = udf("float sx = -1", "float sy = -1", "float sz = -1", f"float tx = {g('tx')}", f"float ty = {g('ty')}", f"float tz = {g('tz')}", "int w = WorldToScreen (sx) (sy) (sz) tx ty tz 2",
                             s("sx", "sx"), s("sy", "sy"), s("on", "w"))
    place = [] if first else [
        f"float cmx = {g('tx')}", f"float cmy = {g('cy')}", f"float cmz = {g('tz')}",
        "float plx = Player.GetPos X", "float ply = Player.GetPos Y", "float plz = Player.GetPos Z", "int iFirst = IsPC1stPerson"]
    write_place = [] if first else ['let sOut := sv_Construct "P|%g|%g|%.3f|%.3f|%.3f|%.3f|%.3f|%.3f" vst iFirst cmx cmy cmz plx ply plz', log("sOut")]
    files["lk_log"] = udf("ref rFn = Player", s("sx", -1), s("sy", -1), s("on", -1), *([] if first else call("lk_target", "")), *call("lk_screen", ""),
                          *[f"{'float' if k in ('sx', 'sy') else 'int'} v{k} = {g(k)}" for k in ("st", "b", "s", "n", "sx", "sy", "on")], *place,
                          "float x = Player.GetAngle X", "float z = Player.GetAngle Z", "int iOut = Player.IsWeaponOut", "int iAct = Player.GetAnimAction", "float t = GetSessionTime",
                          'string_var sOut = sv_Construct "T|%g|%.4f|%g|%g|%g|%.5f|%.5f|%.5f|%.5f|%g|%g|%g" vst t vb vs vn x z vsx vsy von iOut iAct', log("sOut"), *write_place, "sv_Destruct sOut")
    files = {"Plugins/Scripts/gr_casino_luck.txt": start, **{f"user_defined_functions/{k}.gek": v for k, v in files.items()}}
    return {k: v.replace("@LOG@", name + ".log").replace("@NAME@", name) for k, v in files.items()}


def main(outdir, name):
    for rel, text in scripts(name).items():
        p = Path(outdir) / "Data/NVSE" / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(text.replace("\n", "\r\n").encode("ascii"))
    # For our own runner: the log to fetch and when to give up.
    (Path(outdir) / "run.json").write_text(json.dumps({"log": name + ".log", "max_seconds": 420, "fps_clamp": 0}))


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[2] not in PLANS:
        sys.exit(__doc__)
    main(*sys.argv[1:])
