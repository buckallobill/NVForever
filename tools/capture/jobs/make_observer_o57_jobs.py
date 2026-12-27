"""Writes the capture jobs of observer batch o57 (2026-12-26, #10106).

    python tools/capture/jobs/make_observer_o57_jobs.py OUT_FOLDER [--wait-job]

Each job is run unattended with tools/capture/capture_run.py (docs/handoff/xnvse-capture.md),
one at a time behind the game locks, on the save nvfairport unless its function below says
otherwise. What they showed is in the spec notes, cited by the job's name.

Traps met here:
- a job file over about 10 MB stops the plugin with "out of memory" (24.5 MB failed, 8.8 MB ran);
- Boone in the save nvfBoone, set on somebody by StartCombat, stands in combat and never fires;
- a weapon's reload and draw rates are fixed when it is equipped: equip it again after a change of
  Agility;
- goods placed and given an owner by script are taken with the Steal prompt but count as no theft;
- an actor killed with SetActorsAI 0 never falls over;
- an hour in the Wait menu makes the game write its autosave while bSaveOnWait is 1, so that
  job is written only with --wait-job: read the save folder's INI first, and leave it when the
  owner's autosave matters;
- the console step `save NAME` writes nothing: con_Save in a script does;
- one function that does not compile makes a whole read void: put doubtful ones apart;
- a control for each line, alone, before two greetings are compared: two of the first four
  pairs of check 248 had a line their actor could never say.
"""

import json
import math
import pathlib
import sys

HERE = pathlib.Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent), str(HERE)]

import capture_steps as cs  # noqa: E402
from make_observer_o56_jobs import CLM, NV as NVM, T, TT, do, fn, fr, num, q  # noqa: E402

CTX = (cs.MASTERS, None)
HOSTILE = "0x0016BA69"      # a Powder Ganger
RUNWAY = "0x0013E74E"       # the marker by the runway of Searchlight Airport
# The runway: the player here, the others along this heading.
SPOT, HEADING = (33182.0, -118183.0, 6065.0), 75.0
ATTACK, READY = 4, 7        # control codes [documented: GECK wiki TapControl]
ROLES = {"A": "*detA"}
JOBS = {}


# --------------------------------------------------------------------------- scripts
def body(lines, forms=()):
    """(declarations, statements): {0}, {1} the forms, {A} {B} {C} the placed actors."""
    n = cs.Names(*CTX)
    ops = [n.operand(f) for f in forms]
    text = "\n".join(lines)
    decls, setup = list(n.decls), list(n.setup)
    names = {}
    for role, key in ROLES.items():
        if "{" + role + "}" in text:
            names[role] = f"refAct{role}"
            decls.append(f"ref refAct{role}")
            setup.append(f'let refAct{role} := player.AuxVarGetRef "{key}"')
    return decls, setup + [x.format(*ops, **names) for x in lines]

def act(*lines, forms=(), decls=()):
    d, b = body(lines, forms)
    return {"script": cs.function(d + list(decls), b, returns_value=False)}

def record(parts, label, field):
    d, b = body([f"let fVal{i} := {p}" for i, p in enumerate(parts)])
    d += [f"float fVal{i}" for i in range(len(parts))]
    joined = ' + " " + '.join(f"($ fVal{i})" for i in range(len(parts)))
    return cs.query(cs.function(d, b + [f"SetFunctionValue ({joined})"]), label, field)

def wait(n):
    return {"frames": n}

def put(who, at, facing):
    o = "player" if who == "player" else "{" + who + "}"
    return act(*[f"{o}.SetPos {axis} {cs.number(v)}" for axis, v in zip("XYZ", at)],
               f"{o}.SetAngle Z {cs.number(facing % 360)}")

def remove(*roles):
    return [act(*[x for r in roles for x in ("{" + r + "}.StopCombat", "{" + r + "}.Disable", "{" + r + "}.MarkForDelete")]),
            wait(30)]

def player_sneaks(on):
    return act(f"TogglePlayerSneaking {int(on)}")

def bare():
    """The player's body armour off, so that its weight and class count for nothing."""
    return act("let refObj := player.GetEquippedObject 2", "if refObj", "  player.UnequipItem refObj 0 1", "endif", decls=["ref refObj"])

def hour(h, weather="NVWastelandClear"):
    return [{"console": f"ForceWeather {weather} 1"}, act(f"SetGameHour {cs.number(h)}"), wait(30)]

def runway(weather="NVWastelandClear", h=12):
    """God mode, the player at the spot, noon, nobody else about."""
    popup = act("if MenuMode 1001", "  con_CloseAllMenus", "endif")
    return ([{"console": "CloseAllMenus"}, wait(60), popup, wait(30), {"console": "tgm"}, act("player.MoveTo {0}", forms=[RUNWAY]), wait(600), {"console": "CloseAllMenus"}, wait(60),
             {"console": "killall"}, wait(60)] + hour(h, weather) +
            [put("player", SPOT, HEADING), player_sneaks(False), bare(), act("player.SetAV Sneak 50", "TogglePipBoyLight 0"), wait(120)])

def c(x):
    return {"console": x}


con = c


def shot(x):
    return {"screenshot": x}


def save(name, title, steps):
    j = cs.job(name, "nvfairport unless the docstring says otherwise. Never saved; unattended.", steps, cs.MASTERS)
    j["title"] = title
    JOBS[name] = j


POP=act("if MenuMode 1001","  con_CloseAllMenus","endif")
SIL,NOR,LOUD=("0x000E5B17","0x00004240","silent"),("0x0007EA24","0x00004240","normal"),("0x00004333","0x0006B53C","loud")
def give(g):
    return [act("player.AddItem {0} 1 1","player.AddItem {1} 200 1","SetWeaponSpread 0 {0}","SetWeaponMinSpread 0 {0}","player.EquipItem {0} 0 1",forms=[g[0],g[1]]),wait(120),act("player.SetWeaponOut 1"),wait(180)]
def ungive(g): return [act("player.UnequipItem {0} 0 1","player.RemoveItem {0} 1 1",forms=[g[0]]),wait(60)]
# where the line starts, its heading, its floor height
class Line:
    def __init__(s,x,y,z,h): s.p=(x,y,z); s.h=h
    def at(s,d,side=0.0):
        a=math.radians(s.h); return (round(s.p[0]+d*math.sin(a)+side*math.cos(a),2),round(s.p[1]+d*math.cos(a)-side*math.sin(a),2),s.p[2])
OUT_L=Line(*SPOT,HEADING)
IN_L=Line(4250,-400,11650,0)
def aim(L,d,side,h,eye):
    """player's angles to the point d ahead, side right, h over the floor"""
    return act(f"player.SetAngle Z {cs.number(round((L.h+math.degrees(math.atan2(side,d)))%360,3))}",f"player.SetAngle X {cs.number(round(-math.degrees(math.atan2(h-eye,math.hypot(d,side))),3))}")
FIRE=act(f"TapControl {ATTACK}")
FIRE_IF=act("if {A}.IsInCombat == 0",f"  TapControl {ATTACK}","endif")
def smp(l):
    return record(["{A}.GetDetectionValue player","{A}.GetDetected player","{A}.GetDetectionLevel player","{A}.GetLineOfSight player","{A}.GetDistance player","{A}.GetHeadingAngle player","{A}.IsInCombat","{A}.IsCombatTarget player","{A}.GetIsAlerted","GetPCDetectionState","{A}.GetAV Health","{A}.GetHitLocation","{A}.GetPos X","{A}.GetPos Y","{A}.IsWeaponOut","player.IsSneaking","{A}.GetCurrentAIProcedure","player.IsInCombat","{A}.IsAttacking"],l,"s")
F9="val det lvl los dist head cbt tgt alert pcs hp hloc x y wout snk proc pcbt atk".split()
def samples(l,n,every=5): return [x for _ in range(n) for x in (smp(l),wait(every-1))]
WALL="0x00161997"
def wall(L,d):
    if d is None: return [act('ref rWal = player.AuxVarGetRef "*wall57"',"if rWal","  rWal.Disable","  rWal.MarkForDelete","endif"),wait(10)]
    x,y,z=L.at(d)
    return [act("let refNew := player.PlaceAtMe {0} 1",'player.AuxVarSetRef "*wall57" refNew',f"refNew.SetPos X {cs.number(x)}",f"refNew.SetPos Y {cs.number(y)}",f"refNew.SetPos Z {cs.number(z-20)}",f"refNew.SetAngle Z {cs.number((L.h+90)%360)}",forms=[WALL],decls=["ref refNew"]),wait(10)]
STAY="0x0012A22B"
def newA(L,d,side,facing,restrained=False,ai=True,clock=True,walled=False):
    """made where it stands (it walks back to where it was made), with a package that keeps it there"""
    f=cs.number(facing%360)
    return ([act("SetGameHour 12")] if clock else [])+[put("player",L.at(0),L.h),player_sneaks(True)]+([] if walled else wall(L,150))+[wait(20),
      act("let refMk := player.PlaceAtMe {0} 1 0 0",'player.AuxVarSetRef "*mk57" refMk',forms=["0x0000003B"],decls=["ref refMk"]),wait(5),
      act('let refMk := player.AuxVarGetRef "*mk57"',*[f"refMk.SetPos {ax} {cs.number(v)}" for ax,v in zip("XYZ",L.at(d,side))],f"refMk.SetAngle Z {f}",decls=["ref refMk"]),wait(20),
      act('let refMk := player.AuxVarGetRef "*mk57"',"let refNew := refMk.PlaceAtMe {0} 1 0 0",'player.AuxVarSetRef "*detA" refNew',"refNew.SetAV Aggression 0","refNew.SetAV Assistance 0","refNew.RemoveFromAllFactions",f"refNew.SetAngle Z {f}",forms=[HOSTILE],decls=["ref refNew","ref refMk"]),wait(30),
      act("{A}.AddScriptPackage {0}",f"{{A}}.SetAngle Z {f}",forms=[STAY]),wait(5),act("{A}.SetLevel 1","{A}.SetAV Perception 5","{A}.SetAV Confidence 4","{A}.SetAV Health 5000",f"{{A}}.SetAngle Z {f}"),wait(900),smp(f"place_{d}_1"),act("{A}.SetAV Aggression 2")]+([] if walled else wall(L,None))+[wait(60),smp(f"place_{d}_2")]
def start_out(): return runway()+[act("player.SetAV Guns 100","player.SetAV Strength 10","player.SetAV Sneak 50")]
def start_in():
    s=[con("CloseAllMenus"),wait(60),POP,wait(30),con("tgm"),con("coc HooverDamIntPowerPlant01"),wait(700),POP,con("CloseAllMenus"),wait(60),con("killall"),wait(60),
       act("player.SetAV Guns 100","player.SetAV Strength 10","player.SetAV Sneak 50","TogglePipBoyLight 0"),bare(),put("player",IN_L.p,0),wait(120)]
    return s
def G(var,key): return f'ref {var} = player.AuxVarGetRef "*{key}"'
def mk(key,base,d,az=0,extra=()):
    return [do("mk",[f"ref rNew = player.PlaceAtMe rB 1 {d} {az}",f'player.AuxVarSetRef "*{key}" rNew'],[TT("rB",base)]),fr(40)]+([do("mkx",list(extra),[G("rA",key)])] if extra else [])
def rm(*keys): return [do("rm",["if rA","  rA.StopCombat","  rA.Disable","  rA.MarkForDelete","endif"],[G("rA",k)]) for k in keys]+[fr(20)]
def rq(l,parts,decls=()):
    b=[f"float fV{i} = {p}" for i,p in enumerate(parts)]
    f=" ".join(["%.6f" if p=="GameHour" else "%.3f" for p in parts])
    return q(l,fn(list(decls)+b+[f'string_var sOut = sv_Construct "{f}" '+" ".join(f"fV{i}" for i in range(len(parts))),"SetFunctionValue sOut"]))
S0=[fr(200),POP,fr(200),POP]
RUN=[c("tgm"),fr(20),do("go",["player.MoveTo rMk"],[TT("rMk",0x13E74E)]),fr(600),POP,c("CloseAllMenus"),fr(60),c("killall"),fr(30),c("tgm"),fr(20),put("player",SPOT,HEADING),fr(60),c("fw 000FFC88"),do("hh",["SetGameHour 12"])]
cur=lambda x,y:do("cur",[f"SetCursorPos {x} {y}"])
def click(x,y,w=40): return [cur(x,y),fr(20),c("TapKey 256"),fr(w)]
EYE=88      # the height of the player's eye the aim counts with, sneaking
def miss(L,tag,g,ds=(1000,2000,3000),reps=3):
    s=[]
    for r in range(reps):
        for d in ds:
            t=f"miss_{tag}_{g[2]}_d{d}_r{r}"
            s+=[put("player",L.at(0),L.h),player_sneaks(True)]+newA(L,d,0,L.h)+[aim(L,d,150 if tag=="out" else -150,5,EYE),wait(20)]+samples(t+"_pre",24)
            for i in range(10): s+=[FIRE_IF]+samples(f"{t}_s{i}",24)
            s+=samples(t+"_after",36,10)+remove("A")
    return s
def hit(L,tag,g,ds=(1000,2000,3000),reps=3,cover=False):
    s=[]
    for r in range(reps):
        for d in ds:
            t=f"hit{'cover' if cover else ''}_{tag}_{g[2]}_d{d}_r{r}"
            s+=[put("player",L.at(0),L.h),player_sneaks(True)]+newA(L,d,0,L.h)+[aim(L,d,0,85,EYE),wait(20)]+samples(t+"_pre",12)
            s+=[FIRE]+samples(t+"_s0",10,4)
            if cover: s+=wall(L,150)+samples(t+"_s1",120,8)+wall(L,None)
            else: s+=samples(t+"_s1",120,8)
            s+=remove("A")
    return s
def cover(L,tag,g,ds=(500,1000,2000),reps=2):
    s=[put("player",L.at(0),L.h)]+wall(L,150)+[wait(60)]
    for r in range(reps):
        for d in ds:
            t=f"cover_{tag}_{g[2]}_d{d}_r{r}"
            s+=[put("player",L.at(0),L.h),player_sneaks(True)]+newA(L,d,0,L.h,walled=True)+[act(f"player.SetAngle Z {cs.number((L.h+180)%360)}","player.SetAngle X 60"),wait(20)]+samples(t+"_pre",18)
            for i in range(10): s+=[FIRE_IF]+samples(f"{t}_s{i}",24)
            s+=samples(t+"_after",36,10)+remove("A")
    return s+wall(L,None)
def farmiss(L,tag,g,ds,reps=2):
    """aimed well over it: the bullet lands far away"""
    s=[]
    for r in range(reps):
        for d in ds:
            t=f"far_{tag}_{g[2]}_d{d}_r{r}"
            s+=newA(L,d,0,L.h)+[act(f"player.SetAngle Z {cs.number((L.h+180)%360)}","player.SetAngle X -30"),wait(20)]+samples(t+"_pre",12)
            for i in range(3): s+=[FIRE_IF]+samples(f"{t}_s{i}",24)
            s+=samples(t+"_after",24,10)+remove("A")
    return s


def gunfire():
    """#9445: how loud a shot is, and what a hit does."""
    for tag,L,st in (("out",OUT_L,start_out),("in",IN_L,start_in)):
        s=st()
        for g in (NOR,LOUD): s+=give(g)+miss(L,tag,g)+ungive(g)
        save(f"p60b_gunfire_at_range_{tag}_9445",f"Shots past an unaware hostile, {tag}doors, two sound levels (#9445)",s)
        s=st()
        for g in (SIL,NOR): s+=give(g)+hit(L,tag,g)+hit(L,tag,g,reps=1,cover=True)+ungive(g)
        save(f"p60c_hit_from_range_{tag}_9445",f"One hit on an unaware hostile, {tag}doors, silent and normal (#9445)",s)
        s=st()
        for g in (NOR,LOUD): s+=give(g)+cover(L,tag,g)+ungive(g)
        save(f"p60d_firing_from_cover_{tag}_9445",f"Shots from behind a wall, {tag}doors, two sound levels (#9445)",s)
    s=start_out()
    for g in (SIL,NOR): s+=give(g)+hit(OUT_L,"out",g,ds=(2000,3000),reps=3)+ungive(g)
    s+=give(LOUD)+farmiss(OUT_L,"out",LOUD,(1000,2000,3000))+ungive(LOUD)
    s+=give(NOR)+farmiss(OUT_L,"out",NOR,(500,1000,1500))+ungive(NOR)
    save("p60e_far_hits_and_wide_shots_9445","Far hits, and shots into the sky with nothing landing near the hostile (#9445)",s)


def agility():
    """#9672: reload, draw and holster times by Agility and perk."""
    def an(l): return rq(l,["GameHour","player.GetAnimAction","player.IsWeaponOut","player.GetCurrentAmmoRounds","player.GetAV Agility","player.GetWeaponHealthPerc"])
    def N(l,n): return [an(l) for _ in range(n)]
    def gun(w,a): return [do("gun",["player.AddItem rW 1 1","player.AddItem rA 300 1","player.EquipItem rW 0 1"],[TT("rW",w),TT("rA",a)]),fr(120),do("out",["player.SetWeaponOut 1"]),fr(200),do("hp",["player.SetWeaponHealthPerc 100"])]
    def rep(l,nr=260,shots=2):
        s=[]
        for _ in range(shots): s+=[FIRE,fr(75)]
        return s+[act(f"TapControl {READY}")]+N(l+".reload",nr)+[do("in",["player.SetWeaponOut 0"])]+N(l+".holster",170)+[do("out",["player.SetWeaponOut 1"])]+N(l+".draw",170)
    def ag(v): return [c(f"player.SetAV Agility {v}"),fr(40)]
    s=S0+RUN+[rq("start",["player.HasPerk rR","player.HasPerk rQ","player.GetAV Agility","player.GetBaseAV Agility"],[TT("rR",0x1377FD),TT("rQ",0x1377FE)])]+gun(0x434F,0x4241)
    s+=[do("np",["player.RemovePerk rR","player.RemovePerk rQ"],[TT("rR",0x1377FD),TT("rQ",0x1377FE)])]
    for r in range(3):
        for v in (1,3,5,8,10): s+=ag(v)+rep(f"pistol.a{v}.r{r}")
    s+=ag(14)+rep("pistol.a14.r0")+ag(8)+[c("player.DamageAV Agility 3"),fr(40)]+rep("pistol.a8less3.r0")+rep("pistol.a8less3.r1")+[c("player.RestoreAV Agility 3")]
    s+=ag(5)+[c("player.ModAV Agility 3"),fr(40)]+rep("pistol.a5plus3.r0")+[c("player.ModAV Agility -3")]
    for pk,n in ((0x1377FD,"rapid"),(0x1377FE,"quick")):
        s+=[do("ap",["player.AddPerk rR"],[TT("rR",pk)]),fr(60)]
        for v in (5,10):
            for r in range(3): s+=ag(v)+rep(f"{n}.a{v}.r{r}")
        s+=[do("rp",["player.RemovePerk rR"],[TT("rR",pk)]),fr(60)]
    save("p61b_agility_times_pistol_9672","Reload, draw and holster times of a pistol by Agility and perk (#9672)",s)
    s=S0+RUN+gun(0x8ED0B,0x8ECF5)
    for r in range(3):
        for v in (1,5,10): s+=ag(v)+rep(f"shotgun.a{v}.r{r}",620,3)
    # an NPC's reloads
    s+=mk("t57",0x16BA69,500,0,["rA.RemoveAllItems","rA.SetRestrained 1","rA.RemoveFromAllFactions","rA.SetAV Aggression 0","rA.SetAV Health 5000"])
    s+=mk("s57",0x16BA69,150,60,["rA.RemoveAllItems","rA.RemoveFromAllFactions","rA.SetAV Aggression 0","rA.SetAV Health 5000"])
    s+=[do("sg",["rA.AddItem rW 1 1","rA.AddItem rM 900 1","rA.EquipItem rW 0 1"],[G("rA","s57"),TT("rW",0x434F),TT("rM",0x4241)]),fr(60)]
    for r in range(2):
        for v in (1,10):
            d=[G("rS","s57"),G("rA","t57")]
            s+=[do("nv",[f"rS.SetAV Agility {v}","rA.RestoreAV Health 5000","rS.StartCombat rA"],d),fr(60)]+[rq(f"npc.a{v}.r{r}",["GameHour","rS.GetAnimAction","rS.IsWeaponOut","rS.GetCurrentAmmoRounds","rS.GetAV Agility","rS.IsInCombat"],d) for _ in range(2700)]
    save("p61c_agility_times_shotgun_npc_9672","Reload times of a round-by-round shotgun, and of an NPC's pistol, by Agility (#9672)",s)


def agility_again():
    """#9672: the pistol equipped again after the change, and drawn by the key."""
    def an(l): return rq(l,["GameHour","player.GetAnimAction","player.IsWeaponOut","player.GetCurrentAmmoRounds","player.GetAV Agility","player.GetWeaponHealthPerc"])
    def N(l,n): return [an(l) for _ in range(n)]
    def gun(w,a): return [do("gun",["player.AddItem rW 1 1","player.AddItem rA 300 1","player.EquipItem rW 0 1"],[TT("rW",w),TT("rA",a)]),fr(120),do("out",["player.SetWeaponOut 1"]),fr(200),do("hp",["player.SetWeaponHealthPerc 100"])]
    def rep(l,nr=260,shots=2):
        s=[]
        for _ in range(shots): s+=[FIRE,fr(75)]
        return s+[act(f"TapControl {READY}")]+N(l+".reload",nr)+[do("in",["player.SetWeaponOut 0"])]+N(l+".holster",170)+[do("out",["player.SetWeaponOut 1"])]+N(l+".draw",170)
    def ag(v): return [c(f"player.SetAV Agility {v}"),fr(40)]
    s=S0+RUN+gun(0x434F,0x4241)
    for r in range(3):
        for v in (1,10): s+=ag(v)+[c("player.UnequipItem 0000434F 0 1"),fr(90),c("player.EquipItem 0000434F 0 1"),fr(200)]+rep(f"pistol.re{v}.r{r}")
    def bykey(l):
        """holster by holding the ready key, draw by tapping it, as a player does"""
        return N(l+".pre",10)+[do("hk",["int iK = GetControl 7","HoldKey iK"])]+N(l+".holster",100)+[do("rk",["int iK = GetControl 7","ReleaseKey iK"])]+N(l+".rest",60)+[act("TapControl 7")]+N(l+".draw",130)+[fr(40)]
    for r in range(3):
        for v in (1,10): s+=ag(v)+bykey(f"pistol.key{v}.r{r}")
    s+=ag(5)+[do("ap",["player.AddPerk rR"],[TT("rR",0x1377FE)]),fr(60)]
    for r in range(3): s+=bykey(f"quick.key5.r{r}")
    s+=[c("player.UnequipItem 0000434F 0 1"),fr(90),c("player.EquipItem 0000434F 0 1"),fr(200)]
    for r in range(2): s+=bykey(f"quick.rekey5.r{r}")
    s+=[do("rp",["player.RemovePerk rR"],[TT("rR",0x1377FE)]),fr(60)]
    save("p61g_agility_times_reequipped_9672","Pistol times by Agility: equipped again after the change, and drawn by the key (#9672)",s)


def agility_at_equip():
    """#9672: the same with the weapon equipped again after each change; the rate is fixed then."""
    def an(l): return rq(l,["GameHour","player.GetAnimAction","player.IsWeaponOut","player.GetCurrentAmmoRounds","player.GetAV Agility","player.GetWeaponHealthPerc"])
    def N(l,n): return [an(l) for _ in range(n)]
    def gun(w,a): return [do("gun",["player.AddItem rW 1 1","player.AddItem rA 300 1","player.EquipItem rW 0 1"],[TT("rW",w),TT("rA",a)]),fr(120),do("out",["player.SetWeaponOut 1"]),fr(200),do("hp",["player.SetWeaponHealthPerc 100"])]
    def rep(l,nr=260,shots=2):
        s=[]
        for _ in range(shots): s+=[FIRE,fr(75)]
        return s+[act(f"TapControl {READY}")]+N(l+".reload",nr)+[do("in",["player.SetWeaponOut 0"])]+N(l+".holster",170)+[do("out",["player.SetWeaponOut 1"])]+N(l+".draw",170)
    def ag(v): return [c(f"player.SetAV Agility {v}"),fr(40)]
    def re_eq(w): return [c(f"player.UnequipItem {w:08X} 0 1"),fr(90),c(f"player.EquipItem {w:08X} 0 1"),fr(120),do("out",["player.SetWeaponOut 1"]),fr(150)]
    P=0x434F
    s=S0+RUN+gun(P,0x4241)
    for r in range(2):
        for v in (3,5,8,14): s+=ag(v)+re_eq(P)+rep(f"pistol.eq{v}.r{r}")
    s+=ag(5)+[c("player.ModAV Agility 3"),fr(40)]+re_eq(P)+rep("pistol.eq5plus3.r0")+[c("player.ModAV Agility -3")]
    s+=ag(8)+[c("player.DamageAV Agility 3"),fr(40)]+re_eq(P)+rep("pistol.eq8less3.r0")+[c("player.RestoreAV Agility 3")]
    for pk,n in ((0x1377FD,"rapid"),(0x1377FE,"quick")):
        s+=[do("ap",["player.AddPerk rR"],[TT("rR",pk)]),fr(60)]
        for r in range(2): s+=ag(5)+re_eq(P)+rep(f"{n}.eq5.r{r}")
        s+=[do("rp",["player.RemovePerk rR"],[TT("rR",pk)]),fr(60)]
    s+=gun(0x8ED0B,0x8ECF5)
    for r in range(2):
        for v in (1,10): s+=ag(v)+re_eq(0x8ED0B)+rep(f"shotgun.eq{v}.r{r}",620,3)
    s+=mk("t57",0x16BA69,500,0,["rA.RemoveAllItems","rA.SetRestrained 1","rA.RemoveFromAllFactions","rA.SetAV Aggression 0","rA.SetAV Health 5000"])
    s+=mk("s57",0x16BA69,150,60,["rA.RemoveAllItems","rA.RemoveFromAllFactions","rA.SetAV Aggression 0","rA.SetAV Health 5000"])
    s+=[do("sg",["rA.AddItem rW 1 1","rA.AddItem rM 900 1","rA.EquipItem rW 0 1"],[G("rA","s57"),TT("rW",P),TT("rM",0x4241)]),fr(60)]
    for v in (1,10):
        d=[G("rS","s57"),G("rA","t57")]
        s+=[do("nu",[f"rS.SetAV Agility {v}","rS.UnequipItem rW 0 1"],[G("rS","s57"),TT("rW",P)]),fr(120),do("ne",["rS.EquipItem rW 0 1"],[G("rS","s57"),TT("rW",P)]),fr(120)]
        s+=[do("nv",["rA.RestoreAV Health 5000","rS.StartCombat rA"],d),fr(60)]+[rq(f"npc.eq{v}.r0",["GameHour","rS.GetAnimAction","rS.IsWeaponOut","rS.GetCurrentAmmoRounds","rS.GetAV Agility","rS.IsInCombat"],d) for _ in range(2700)]
    save("p61k_agility_times_at_equip_9672","Reload, draw and holster times by the Agility at the time the weapon is equipped (#9672)",s)


def resistances():
    """#9672: the resistances Endurance gives (the job's karma and addiction parts were run again as p61f and p61i)."""
    AV=lambda a:[f"player.GetAV {a}",f"player.GetBaseAV {a}",f"player.GetPermanentActorValue {a}"]
    def res(l): return rq(l,AV("Endurance")+AV("PoisonResist")+AV("RadResist"))
    s=S0+RUN+[c("tgm"),do("bare",["ref rO = player.GetEquippedObject 2","if rO","  player.UnequipItem rO 0 1","endif","ref rH = player.GetEquippedObject 1","if rH","  player.UnequipItem rH 0 1","endif"]),fr(60),res("res.start")]
    for v in list(range(1,11))+[12,14]: s+=[c(f"player.SetAV Endurance {v}"),fr(20),res(f"res.e{v}")]
    s+=[c("player.SetAV Endurance 5"),fr(20),res("res.e5"),do("bf",["player.AddItem rM 1 1","player.EquipItem rM 0 1"],[TT("rM",0x15163)]),fr(120),res("res.e5_buffout"),c("player.DispelAllSpells"),fr(60),res("res.e5_after"),c("player.SetAV Endurance 8"),c("player.DamageAV Endurance 3"),fr(20),res("res.e8less3"),c("player.RestoreAV Endurance 3")]
    for k,b in (("n57",0x16BA69),("g57",0x1CF9F),("d57",0x1CF8F)):
        s+=mk(k,b,900)
        for v in (None,1,5,10):
            s+=([do("se",[f"rA.SetAV Endurance {v}"],[G("rA",k)])] if v else [])+[fr(20),rq(f"res.{k}.{v}",["rA.GetAV Endurance","rA.GetBaseAV Endurance","rA.GetAV PoisonResist","rA.GetBaseAV PoisonResist","rA.GetAV RadResist","rA.GetBaseAV RadResist"],[G("rA",k)])]
        s+=rm(k)
    save("p61d_reads_resist_karma_addiction","Resistances by Endurance (#9672)",s)


def infamy():
    """#9672: infamy for thefts and kills."""
    REP=TT("rRep",0x104C22); SET=0x104F07; FAC=TT("rFac",0x104C6E)
    def inf(l,dec=(),extra=()): return rq("inf."+l,["GetReputation rRep 0","GetReputation rRep 1","player.GetAV Karma"]+list(extra),[REP]+list(dec))
    def reset(): return [do("rs",["RemoveReputationExact rRep 0 500","RemoveReputationExact rRep 1 500"],[REP]),fr(5)]
    SX=["rA.SetAV Aggression 0","rA.SetAV Confidence 0","rA.SetAV Health 500","rA.SetAV Perception 10"]
    def wit(d,az,facing="toward"): 
        return mk("w57",SET,d,az,SX)+[do("wf",["rA.SetAngle Z (rA.GetAngle Z + (rA.GetHeadingAngle player))"],[G("rA","w57")]),fr(120)]
    W=G("rW","w57")
    def st(l): return inf(l,[W],["rW.GetDetected player","rW.IsInCombat","rW.GetDead","rW.GetDistance player","player.IsInCombat"])
    def after(l,secs=8): return [x for i in range(secs*4) for x in (st(f"{l}.t{i:02d}"),fr(14))]
    def stand(): return [player_sneaks(False),put("player",SPOT,HEADING),fr(30)]
    # goods owned by the faction on the ground 90 units in front
    def goods(key,item,n,ahead,side,own=True):
        x,y,z=OUT_L.at(ahead,side)
        return [do("gd",[f"ref rNew = player.PlaceAtMe rB {n}",f'player.AuxVarSetRef "*{key}" rNew'],[TT("rB",item)]),fr(10),
          do("gp",[f"rI.SetPos X {num(x)}",f"rI.SetPos Y {num(y)}",f"rI.SetPos Z {num(z+12)}"]+(["rI.SetOwnership rFac"] if own else []),[G("rI",key),FAC]),fr(60)]
    def look(key): return [do("lk",["float fA = player.GetAngle Z + (player.GetHeadingAngle rI)","player.SetAngle Z fA","float fD = player.GetDistance rI","float fP = dATan2 ((player.GetPos Z) + 112 - (rI.GetPos Z)) fD","player.SetAngle X fP"],[G("rI",key)]),fr(30)]
    def take(l,key):
        return look(key)+[q("inf."+l+".cross",fn(["ref rC = GetCrosshairRef",G("rI",key),"ref rO = rI.GetOwnership","float fDi = rI.GetDistance player",'string_var sOut = sv_Construct "%i %i %i %.0f" rC rI rO fDi',"SetFunctionValue sOut"])),
          shot(l),act("TapControl 5"),fr(20),
          rq("inf."+l+".taken",["player.GetItemCount rB"],[f"ref rB = GetFormFromMod \"FalloutNV.esm\" \"{ITEM[key]:06X}\""])]
    ITEM={"g1":0x15169,"g2":0x15169,"hv":0x434F,"mn":0xF}
    def theft(l,keys,seen,n=1):
        s=stand()+reset()+(wit(350,0) if seen else mk("w57",SET,350,0,SX)+[do("far",["rA.SetPos X 40000"],[G("rA","w57")]),fr(60)])
        for i,k in enumerate(keys): s+=goods(k,ITEM[k],n,95,-22+44*i if len(keys)>1 else 0)
        s+=[st(l+".before")]
        for k in keys: s+=take(l+"_"+k,k)
        return s+after(l,6)+rm("w57")+[do("rmg",["if rA","  rA.Disable","endif"],[G("rA",k)]) for k in keys]+[fr(200)]
    s=S0+RUN+[c("tgm")]
    for r in range(2):
        s+=theft(f"theft_seen{r}",["g1"],True)+theft(f"theft_two{r}",["g1","g2"],True)+theft(f"theft_gun{r}",["hv"],True)
    s+=theft("theft_unseen",["g1"],False)+theft("theft_caps10",["mn"],True,10)
    def killcase(l,seen,fight=False,stranger=False):
        V=G("rA","v57")
        s=stand()+reset()+mk("v57",SET,300,20,SX)+(mk("w57",0x16BA69 if stranger else SET,450,340,SX) if seen else mk("w57",SET,350,0,SX)+[do("far",["rA.SetPos X 40000"],[G("rA","w57")])])
        if stranger: s+=[do("sf",["rA.RemoveFromAllFactions"],[G("rA","w57")])]
        if not seen: s+=[do("vb",["rA.SetAngle Z (rA.GetAngle Z + (rA.GetHeadingAngle player) + 180)","player.SetAV Sneak 100"],[V]),player_sneaks(True)]
        else: s+=[do("vf",["rA.SetAngle Z (rA.GetAngle Z + (rA.GetHeadingAngle player))"],[V]),do("wf",["rA.SetAngle Z (rA.GetAngle Z + (rA.GetHeadingAngle player))"],[G("rA","w57")])]
        s+=[fr(150)]
        if fight: s+=[do("fi",["rA.StartCombat player"],[V]),fr(240)]
        s+=[st(l+".before"),rq("inf."+l+".victim",["rA.GetDetected player","rA.IsInCombat","rA.GetAV Karma"],[V])]
        s+=[do("ki",["rA.Kill player"],[V])]
        return s+after(l,8)+rm("v57","w57")+[c("player.SetAV Sneak 50"),fr(200)]
    s+=killcase("kill_seen0",True)+killcase("kill_unseen0",False)+killcase("kill_selfdefence0",True,fight=True)+killcase("kill_stranger0",True,stranger=True)
    s+=killcase("kill_seen1",True)+killcase("kill_unseen1",False)+killcase("kill_selfdefence1",True,fight=True)+killcase("kill_stranger1",True,stranger=True)
    # a hit that does not kill: a real shot, seen
    s+=stand()+reset()+give(NOR)+mk("v57",SET,300,0,SX)+[do("vf",["rA.SetAV Health 5000","rA.SetAngle Z (rA.GetAngle Z + (rA.GetHeadingAngle player))"],[G("rA","v57")])]+wit(450,340)+[do("am",["player.SetAngle Z (player.GetAngle Z + (player.GetHeadingAngle rA))","player.SetAngle X 5"],[G("rA","v57")]),fr(30),rq("inf.hit.health0",["rA.GetAV Health","rA.GetDetected player"],[G("rA","v57")]),st("hit.before"),FIRE]+after("hit",8)+[rq("inf.hit.health1",["rA.GetAV Health"],[G("rA","v57")])]+rm("v57","w57")
    save("p61e_infamy_9672","Infamy for thefts, kills and a hit, seen and unseen (#9672)",s)


def infamy_long():
    """#9672: seen thefts watched for 45 s, self-defence, a stranger, a hit."""
    REP=TT("rRep",0x104C22); SET=0x104F07; FAC=TT("rFac",0x104C6E)
    def inf(l,dec=(),extra=()): return rq("inf."+l,["GetReputation rRep 0","GetReputation rRep 1","player.GetAV Karma"]+list(extra),[REP]+list(dec))
    def reset(): return [do("rs",["RemoveReputationExact rRep 0 500","RemoveReputationExact rRep 1 500"],[REP]),fr(5)]
    SX=["rA.SetAV Aggression 1","rA.SetAV Confidence 3","rA.SetAV Health 500","rA.SetAV Perception 10"]
    def wit(d,az,facing="toward"): 
        return mk("w57",SET,d,az,SX)+[do("wf",["rA.SetAngle Z (rA.GetAngle Z + (rA.GetHeadingAngle player))"],[G("rA","w57")]),fr(120)]
    W=G("rW","w57")
    def st(l): return inf(l,[W],["rW.GetDetected player","rW.IsInCombat","rW.GetDead","rW.GetDistance player","player.IsInCombat"])
    def after(l,secs=8): return [x for i in range(secs*2) for x in (st(f"{l}.t{i:03d}"),fr(29))]
    def stand(): return [player_sneaks(False),put("player",SPOT,HEADING),fr(30)]
    # goods owned by the faction on the ground 90 units in front
    def goods(key,item,n,ahead,side,own=True):
        x,y,z=OUT_L.at(ahead,side)
        return [do("gd",[f"ref rNew = player.PlaceAtMe rB {n}",f'player.AuxVarSetRef "*{key}" rNew'],[TT("rB",item)]),fr(10),
          do("gp",[f"rI.SetPos X {num(x)}",f"rI.SetPos Y {num(y)}",f"rI.SetPos Z {num(z+12)}"]+(["rI.SetOwnership rFac"] if own else []),[G("rI",key),FAC]),fr(60)]
    def look(key): return [do("lk",["float fA = player.GetAngle Z + (player.GetHeadingAngle rI)","player.SetAngle Z fA","float fD = player.GetDistance rI","float fP = dATan2 ((player.GetPos Z) + 112 - (rI.GetPos Z)) fD","player.SetAngle X fP"],[G("rI",key)]),fr(30)]
    def take(l,key):
        return look(key)+[fr(1),
          shot(l),act("TapControl 5"),fr(20),
          rq("inf."+l+".taken",["player.GetItemCount rB"],[f"ref rB = GetFormFromMod \"FalloutNV.esm\" \"{ITEM[key]:06X}\""])]
    ITEM={"g1":0x15169,"g2":0x15169,"hv":0x434F,"mn":0xF}
    def theft(l,keys,seen,n=1):
        s=stand()+reset()+(wit(350,0) if seen else mk("w57",SET,350,0,SX)+[do("far",["rA.SetPos X 40000"],[G("rA","w57")]),fr(60)])
        for i,k in enumerate(keys): s+=goods(k,ITEM[k],n,95,-22+44*i if len(keys)>1 else 0)
        s+=[st(l+".before")]
        for k in keys: s+=take(l+"_"+k,k)
        return s+after(l,45)+rm("w57")+[do("rmg",["if rA","  rA.Disable","endif"],[G("rA",k)]) for k in keys]+[fr(200)]
    def killcase(l,seen,fight=False,stranger=False):
        V=G("rA","v57")
        s=stand()+reset()+mk("v57",SET,300,20,SX)+(mk("w57",0x16BA69 if stranger else SET,450,340,SX) if seen else mk("w57",SET,350,0,SX)+[do("far",["rA.SetPos X 40000"],[G("rA","w57")])])
        if stranger: s+=[do("sf",["rA.RemoveFromAllFactions"],[G("rA","w57")])]
        if not seen: s+=[do("vb",["rA.SetAngle Z (rA.GetAngle Z + (rA.GetHeadingAngle player) + 180)","player.SetAV Sneak 100"],[V]),player_sneaks(True)]
        else: s+=[do("vf",["rA.SetAngle Z (rA.GetAngle Z + (rA.GetHeadingAngle player))"],[V]),do("wf",["rA.SetAngle Z (rA.GetAngle Z + (rA.GetHeadingAngle player))"],[G("rA","w57")])]
        s+=[fr(150)]
        if fight: s+=[do("fi",["rA.StartCombat player"],[V]),fr(240)]
        s+=[st(l+".before"),rq("inf."+l+".victim",["rA.GetDetected player","rA.IsInCombat","rA.GetAV Karma"],[V])]
        s+=[do("ki",["rA.Kill player"],[V])]
        return s+after(l,8)+rm("v57","w57")+[c("player.SetAV Sneak 50"),fr(200)]
    s=S0+RUN+[c("tgm")]
    s+=theft("theft_a",["g1"],True)+theft("theft_gun",["hv"],True)+theft("theft_two",["g1","g2"],True)
    s+=killcase("kill_selfdefence0",True,fight=True)+killcase("kill_stranger0",True,stranger=True)+killcase("kill_seen0",True)
    s+=killcase("kill_selfdefence1",True,fight=True)+killcase("kill_stranger1",True,stranger=True)
    for r in range(2):
        l=f"hit{r}"
        s+=stand()+reset()+(give(NOR) if r==0 else [])+mk("v57",SET,250,0,SX+["rA.SetRestrained 1","rA.SetAV Health 5000"])+wit(450,340)
        s+=[do("am",["player.SetAngle Z (player.GetAngle Z + (player.GetHeadingAngle rA))","player.SetAngle X 7"],[G("rA","v57")]),fr(40),rq("inf."+l+".health0",["rA.GetAV Health","rA.GetDetected player"],[G("rA","v57")]),st(l+".before"),shot(l),FIRE]+after(l,25)+[rq("inf."+l+".health1",["rA.GetAV Health"],[G("rA","v57")])]+rm("v57","w57")+[fr(120)]
    save("p61h_infamy_long_9672","Infamy for seen thefts over 45 s, kills in self-defence and before strangers, and a hit (#9672)",s)


def infamy_store():
    """#9672: real thefts in Chet's store, and the kills and hits p61h did not reach. Written, not run."""
    REP=TT("rRep",0x104C22); SET=0x104F07; FAC=TT("rFac",0x104C6E)
    def inf(l,dec=(),extra=()): return rq("inf."+l,["GetReputation rRep 0","GetReputation rRep 1","player.GetAV Karma"]+list(extra),[REP]+list(dec))
    def reset(): return [do("rs",["RemoveReputationExact rRep 0 500","RemoveReputationExact rRep 1 500"],[REP]),fr(5)]
    SX=["rA.SetAV Aggression 1","rA.SetAV Confidence 3","rA.SetAV Health 500","rA.SetAV Perception 10"]
    def wit(d,az,facing="toward"): 
        return mk("w57",SET,d,az,SX)+[do("wf",["rA.SetAngle Z (rA.GetAngle Z + (rA.GetHeadingAngle player))"],[G("rA","w57")]),fr(120)]
    W=G("rW","w57")
    def st(l): return inf(l,[W],["rW.GetDetected player","rW.IsInCombat","rW.GetDead","rW.GetDistance player","player.IsInCombat"])
    def after(l,secs=8): return [x for i in range(secs*2) for x in (st(f"{l}.t{i:03d}"),fr(29))]
    def stand(): return [player_sneaks(False),put("player",SPOT,HEADING),fr(30)]
    def killcase(l,seen,fight=False,stranger=False):
        V=G("rA","v57")
        s=stand()+reset()+mk("v57",SET,300,20,SX)+(mk("w57",0x16BA69 if stranger else SET,450,340,SX) if seen else mk("w57",SET,350,0,SX)+[do("far",["rA.SetPos X 40000"],[G("rA","w57")])])
        if stranger: s+=[do("sf",["rA.RemoveFromAllFactions"],[G("rA","w57")])]
        if not seen: s+=[do("vb",["rA.SetAngle Z (rA.GetAngle Z + (rA.GetHeadingAngle player) + 180)","player.SetAV Sneak 100"],[V]),player_sneaks(True)]
        else: s+=[do("vf",["rA.SetAngle Z (rA.GetAngle Z + (rA.GetHeadingAngle player))"],[V]),do("wf",["rA.SetAngle Z (rA.GetAngle Z + (rA.GetHeadingAngle player))"],[G("rA","w57")])]
        s+=[fr(150)]
        if fight: s+=[do("fi",["rA.StartCombat player"],[V]),fr(240)]
        s+=[st(l+".before"),rq("inf."+l+".victim",["rA.GetDetected player","rA.IsInCombat","rA.GetAV Karma"],[V])]
        s+=[do("ki",["rA.Kill player"],[V])]
        return s+after(l,8)+rm("v57","w57")+[c("player.SetAV Sneak 50"),fr(200)]
    CH=TT("rW",0x104C79)
    def sh(l): return rq("inf."+l,["GetReputation rRep 0","GetReputation rRep 1","player.GetAV Karma","rW.GetDetected player","rW.IsInCombat","rW.GetCurrentAIProcedure","rW.GetDistance player"],[REP,CH])
    def rob(l,ids,secs):
        s=[sh(l+".before")]+[do("ro",["rI.Activate player"],[TT("rI",i)]) for i in ids]
        return s+[x for i in range(secs*2) for x in (sh(f"{l}.t{i:03d}"),fr(29))]
    # a real theft in Chet's store, he looking on
    s=S0+[c("tgm"),c("coc GSGeneralStore"),fr(700),CLM,fr(60),CLM,fr(60),do("hh",["SetGameHour 12"]),fr(120)]+reset()
    s+=[do("pp",["player.SetPos X -400","player.SetPos Y 540","player.SetPos Z 560"]),fr(60),do("cp",["rA.SetPos X -594","rA.SetPos Y 538","rA.SetAngle Z (rA.GetAngle Z + (rA.GetHeadingAngle player))"],[TT("rA",0x104C79)]),fr(60),do("lo",["player.SetAngle Z (player.GetAngle Z + (player.GetHeadingAngle rA))"],[TT("rA",0x104C79)]),fr(90),shot("store")]
    s+=rob("chet_carton",[0x106D34],8)+rob("chet_pistol",[0x178DB2],8)+rob("chet_two",[0x10A4A6,0x10A4A3],8)+rob("chet_wait",[],30)
    s+=[do("cd",["rA.Disable"],[TT("rA",0x104C79)]),fr(120)]+reset()+[fr(60)]+rob("alone",[0x10A4AA],20)
    s+=RUN+reset()
    s+=killcase("kill_selfdefence0",True,fight=True)+killcase("kill_stranger0",True,stranger=True)
    s+=killcase("kill_selfdefence1",True,fight=True)+killcase("kill_stranger1",True,stranger=True)
    for r in range(2):
        l=f"hit{r}"
        s+=stand()+reset()+(give(NOR) if r==0 else [])+mk("v57",SET,250,0,SX+["rA.SetRestrained 1","rA.SetAV Health 5000"])+wit(450,340)
        s+=[do("am",["player.SetAngle Z (player.GetAngle Z + (player.GetHeadingAngle rA))","player.SetAngle X 7"],[G("rA","v57")]),fr(40),rq("inf."+l+".health0",["rA.GetAV Health","rA.GetDetected player"],[G("rA","v57")]),st(l+".before"),shot(l),FIRE]+after(l,25)+[rq("inf."+l+".health1",["rA.GetAV Health"],[G("rA","v57")])]+rm("v57","w57")+[fr(120)]
    save("p61l_infamy_store_and_kills_9672","Infamy for thefts seen by Chet, kills in self-defence and before strangers, and a hit (#9672)",s)


def karma():
    """#9148: the limits of karma; #9321: radiation sickness dispelled."""
    K=lambda l:rq("karma."+l,["player.GetAV Karma","player.GetBaseAV Karma","player.GetPermanentActorValue Karma"])
    def sc(l,line): return [do("k",[line]),fr(3),K(l+".3"),fr(60),K(l+".60")]
    s=S0+RUN+[c("tgm"),K("start")]
    s+=sc("script_set500","player.SetAV Karma 500")+sc("script_force500","player.ForceAV Karma 500")+sc("script_mod50","player.ModAV Karma 50")+sc("script_damage50","player.DamageAV Karma 50")+sc("script_restore","player.RestoreAV Karma 500")
    s+=sc("set3000","player.SetAV Karma 3000")+sc("set3000_r10","RewardKarma 10")+sc("set3000b","player.SetAV Karma 3000")+sc("set3000_r-10","RewardKarma -10")
    s+=sc("r-5000","RewardKarma -5000")+sc("r990","RewardKarma 990")+sc("low_mod-500","player.ModAV Karma -500")+sc("to900","RewardKarma 5000")+sc("r-100","RewardKarma -100")+sc("900_mod500","player.ModAV Karma 500")
    def kill(l,pre):
        a=[G("rA","k57")]
        s=mk("k57",0x16BA69,300)+[do("k",[pre])]+[fr(400),K(l+"_before"),do("ki",["rA.Kill player"],a)]
        for i in range(16): s+=[fr(14),shot(f"{l}_{i:02d}")]
        return s+[K(l+"_after")]+rm("k57")+[fr(500)]
    s+=kill("warm","RewardKarma -5000")+kill("k_from0","RewardKarma 1000")+kill("k_from1000","RewardKarma 5000")+kill("k_from950","RewardKarma -50")
    # theft at the lower limit, unseen
    s+=[do("k",["RewardKarma -5000"]),do("k",["RewardKarma 2"]),fr(60),K("theft_before"),do("gd",["ref rNew = player.PlaceAtMe rB 1 0 0",'player.AuxVarSetRef "*g57" rNew'],[TT("rB",0x15169)]),fr(10)]
    x,y,z=OUT_L.at(95)
    s+=[put("player",SPOT,HEADING),do("gp",[f"rI.SetPos X {num(x)}",f"rI.SetPos Y {num(y)}",f"rI.SetPos Z {num(z+12)}","rI.SetOwnership rFac"],[G("rI","g57"),TT("rFac",0x104C6E)]),fr(60),do("lk",["player.SetAngle Z (player.GetAngle Z + (player.GetHeadingAngle rI))","player.SetAngle X 48"],[G("rI","g57")]),fr(30),shot("theft"),act("TapControl 5"),fr(60),K("theft_after"),fr(200)]
    s+=[do("k",["RewardKarma 5000"])]
    W=TT("rS",0x33067)
    def ad(l): return rq("add."+l,["player.IsSpellTarget rS","player.GetAV Agility","player.GetAV Charisma","player.GetPermanentActorValue Agility","player.GetBaseAV Agility"],[W])
    def eff(l): return [c("TapKey 59"),fr(150)]+click(464,224,60)+[shot(l),c("TapKey 15"),fr(150),POP]
    s+=[c("player.SetAV Agility 5"),c("player.SetAV Charisma 5"),fr(60),ad("none")]+eff("eff_none")
    for r,how in enumerate(("player.Dispel rS","player.Dispel rS","player.DispelAllSpells","player.RemoveSpell rS")):
        n=how.split(".")[1].split()[0]+str(r)
        s+=[do("as",["player.AddSpell rS"],[W]),fr(5),ad(n+".added0"),fr(240),ad(n+".added4s")]+eff(n+"_eff_added")
        s+=[do("di",[how],[W]),fr(1),ad(n+".after0"),fr(20),ad(n+".after20"),fr(400),ad(n+".after7s")]+eff(n+"_eff_after")
        s+=[do("as",["player.AddSpell rS"],[W]),fr(120),ad(n+".added_again"),do("cl",["player.RemoveSpell rS"],[W]),fr(60),ad(n+".cleaned")]
    R2=TT("rS",0x32DEE)
    def rd(l): return rq("rad."+l,["player.IsSpellTarget rS","player.GetAV Endurance","player.GetPermanentActorValue Endurance","player.GetAV RadiationRads"],[R2])
    for t in ("a","b"):
        s+=[c("player.SetAV Endurance 5"),c("player.SetAV RadiationRads 0"),fr(120),rd(t+"none"),c("player.SetAV RadiationRads 250"),fr(200),rd(t+"at250"),do("di",["player.Dispel rS" if t=="a" else "player.DispelAllSpells"],[R2]),fr(1),rd(t+"after0")]
        for i in range(16): s+=[fr(30),rd(f"{t}after{(i+1)*30}")]
        s+=[c("player.SetAV RadiationRads 260"),fr(120),rd(t+"rads260"),c("player.SetAV RadiationRads 0"),fr(120),rd(t+"rads0"),fr(200)]
    save("p61f_karma_addiction","Karma limits, and a sickness dispelled (#9148, #9321)",s)


def addiction():
    """#9321: a real addiction dispelled. p61i writes the save nvfo57b, p61j loads it (--save nvfo57b)."""
    W=TT("rS",0x33067); J=TT("rJ",0x15164)
    def ad(l): return rq("add."+l,["player.IsSpellTarget rS","player.IsSpellTarget rJ","player.GetAV Agility","player.GetAV Charisma","GetSpellUsageNum rJ","player.GetAV IgnoreCrippledLimbs"],[W,J])
    def eff(l): return [c("TapKey 59"),fr(150)]+click(464,224,60)+[shot(l),c("TapKey 15"),fr(150),POP]
    def addict(l):
        s=[]
        for i in range(9): s+=[do("jt",["player.AddItem rJ 1 1","player.EquipItem rJ 0 1"],[J]),fr(50)]+([shot(f"{l}_box{i}")] if i in (3,6) else [])+[POP,c("CloseAllMenus"),fr(20),ad(f"{l}.jet{i}")]
        # the chem's own effect hides the withdrawal: end it
        return s+[do("dj",["player.Dispel rJ"],[J]),fr(5),ad(l+".jetoff"),fr(240),ad(l+".addicted")]+eff(l+"_eff_addicted")
    s=S0+RUN+[c("tgm"),c("player.SetAV Agility 5"),c("player.SetAV Charisma 5"),fr(60),ad("none")]
    for r,how in enumerate(("player.Dispel rS","player.Dispel rS","player.DispelAllSpells","player.RemoveSpell rS")):
        n=how.split(".")[1].split()[0]+str(r)
        s+=addict(n)+[do("di",[how],[W]),fr(1),ad(n+".after0"),fr(20),ad(n+".after20"),fr(400),ad(n+".after7s")]+eff(n+"_eff_after")
        # a further dose: does the addiction come back at once?
        s+=[do("rs",["player.RemoveSpell rS"],[W]),fr(60),ad(n+".cleaned")]
    K=lambda l:rq("karma."+l,["player.GetAV Karma"])
    s+=addict("sl")+[do("di",["player.Dispel rS"],[W]),fr(300),do("k",["RewardKarma 5000"]),fr(60),ad("sl.dispelled"),K("before_save"),do("sv",["con_Save nvfo57b"]),fr(300)]
    save("p61i_addiction_dispelled_9321","A real Jet addiction dispelled (#9321)",s)
    s=[POP,fr(300),ad("sl.loaded"),K("after_load"),fr(600),ad("sl.loaded10s")]+eff("sl_eff_loaded")
    save("p61j_dispelled_addiction_loaded_9321","The same after a save and load (#9321)",s)


def corpse():
    """#6119: a corpse moved by MoveTo and SetPos."""
    # ---- 6119 a corpse moved
    def gp(l): return rq("pos."+l,["rA.GetPos X","rA.GetPos Y","rA.GetPos Z","player.GetLineOfSight rA","rA.GetDistance player","rA.GetDead"],[G("rA","c57")])
    def corpse(n,base,how):
        A=G("rA","c57"); l=f"{n}_{how[0]}"
        s=[put("player",SPOT,0),act("player.SetAngle X 8"),fr(60)]+mk("c57",base,600)+[fr(60),do("k",["rA.Kill"],[A]),fr(300),gp(l+".lies"),shot(l+".lies"),do("mv",[how[1]],[A]),fr(1),gp(l+".f1"),shot(l+".f1")]
        for w,t in ((8,"f10"),(20,"f30"),(150,"f180"),(180,"f360")): s+=[fr(w),gp(l+"."+t),shot(l+"."+t)]
        return s+rm("c57")+[fr(60)]
    s=S0+RUN+[c("tgm")]
    for n,b in (("gecko",0x10CD73),("person",0x104F07)):
        for how in (("moveto","rA.MoveTo player 0 200 20"),("setpos","float fZ = (rA.GetPos Z) + 200\nrA.SetPos Z fZ")): s+=corpse(n,b,how)
    save("p62a_moveto_corpse_6119","Where a corpse lies after MoveTo and SetPos (#6119)",s)


def corpse_raised():
    """#6119: a corpse in view raised by SetPos."""
    def gp(l): return rq("pos."+l,["rA.GetPos X","rA.GetPos Y","rA.GetPos Z","player.GetLineOfSight rA","rA.GetDistance player","rA.GetDead","rA.GetDisabled"],[G("rA","c57")])
    def corpse(n,base):
        A=G("rA","c57"); l=f"{n}_setpos"; x,y,z=OUT_L.at(330)
        s=[put("player",SPOT,HEADING),act("player.SetAngle X 4"),fr(60)]+mk("c57",base,100)+[do("pl",["rA.SetActorsAI 0",f"rA.SetPos X {num(x)}",f"rA.SetPos Y {num(y)}",f"rA.SetPos Z {num(z)}"],[A]),fr(90),shot(l+".alive"),do("k",["rA.Kill"],[A]),fr(300),gp(l+".lies"),shot(l+".lies"),do("mv",["float fZ = (rA.GetPos Z) + 200","rA.SetPos Z fZ"],[A]),fr(1),gp(l+".f1"),shot(l+".f1")]
        for w,t in ((8,"f10"),(20,"f30"),(60,"f90"),(120,"f210"),(300,"f510")): s+=[fr(w),gp(l+"."+t),shot(l+"."+t)]
        # a push wakes the ragdoll
        s+=[do("pu",["player.PushActorAway rA 1"],[A]),fr(180),gp(l+".pushed"),shot(l+".pushed")]
        return s+rm("c57")+[fr(60)]
    s=S0+RUN+[c("tgm"),fr(600)]
    for n,b in (("gecko",0x10CD73),("person",0x104F07)): s+=corpse(n,b)
    save("p62c_setpos_corpse_6119","A corpse in view raised by SetPos (#6119)",s)


def corpse_raised_again():
    """#6119: the same with a body that fell first (AI off had left it standing). Written, not run."""
    def gp(l): return rq("pos."+l,["rA.GetPos X","rA.GetPos Y","rA.GetPos Z","player.GetLineOfSight rA","rA.GetDistance player","rA.GetDead","rA.GetDisabled"],[G("rA","c57")])
    def corpse(n,base):
        A=G("rA","c57"); l=f"{n}_setpos"; x,y,z=OUT_L.at(330)
        s=[put("player",SPOT,HEADING),act("player.SetAngle X 4"),fr(60)]+mk("c57",base,100)+[do("pl",["rA.SetRestrained 1",f"rA.SetPos X {num(x)}",f"rA.SetPos Y {num(y)}",f"rA.SetPos Z {num(z)}"],[A]),fr(90),shot(l+".alive"),do("k",["rA.SetRestrained 0","rA.Kill"],[A]),fr(300),gp(l+".lies"),shot(l+".lies"),do("mv",["float fZ = (rA.GetPos Z) + 200","rA.SetPos Z fZ"],[A]),fr(1),gp(l+".f1"),shot(l+".f1")]
        for w,t in ((8,"f10"),(20,"f30"),(60,"f90"),(120,"f210"),(300,"f510")): s+=[fr(w),gp(l+"."+t),shot(l+"."+t)]
        # a push wakes the ragdoll
        s+=[do("pu",["player.PushActorAway rA 1"],[A]),fr(180),gp(l+".pushed"),shot(l+".pushed")]
        return s+rm("c57")+[fr(60)]
    s=S0+RUN+[c("tgm"),fr(600)]
    for n,b in (("gecko",0x10CD73),("person",0x104F07)): s+=corpse(n,b)
    save("p62d_setpos_corpse_6119","A corpse in view raised by SetPos (#6119)",s)


def gunman():
    """#9221: what gunmen do with the player at arm's length."""
    # ---- 9221 a gunman and a melee attacker
    def drive(near): return do("dr",["float fA = player.GetAngle Z + (player.GetHeadingAngle rA)","player.SetAngle Z fA","player.SetAngle X 5",f"if (player.GetDistance rA) > {near}","  HoldKey 17","else","  ReleaseKey 17","endif"],[G("rA","f57")])
    def fs(l): return rq("gun."+l,["GameHour","rA.GetDistance player","rA.GetHeadingAngle player","rA.GetPos X","rA.GetPos Y","player.GetPos X","player.GetPos Y","rA.GetCurrentAIProcedure","rA.IsAttacking","rA.IsInCombat","rA.IsMoving","rA.GetCurrentAmmoRounds","rA.GetAV Confidence","player.IsMoving","rA.IsRunning"],[G("rA","f57")])
    def fight(l,base,conf,gun):
        s=[put("player",SPOT,HEADING),fr(60)]+mk("f57",base,900)+[do("fx",(["rA.RemoveAllItems","rA.RemoveFromAllFactions","rA.AddItem rW 1 1","rA.AddItem rM 300 1","rA.EquipItem rW 0 1"] if gun else [])+["rA.SetAV Health 5000","rA.SetAV Aggression 3"]+([f"rA.SetAV Confidence {conf}"] if conf is not None else []),[G("rA","f57"),TT("rW",0x7EA24),TT("rM",0x4240)]),fr(30),do("sc",["rA.StartCombat player"],[G("rA","f57")])]
        s+=[x for _ in range(900) for x in (drive(70),fs(l))]
        return s+[c("ReleaseKey 17"),act("ReleaseKey 17")]+rm("f57")+[fr(120)]
    for K in ("melee","rifle"):
        s=S0+RUN+[c("tgm")]
        for held,wpn,am in ((K,*{"melee":(0x4334,None),"rifle":(0x7EA24,0x4240)}[K]),):
            s+=[do("we",["player.AddItem rW 1 1"]+(["player.AddItem rM 50 1"] if am else [])+["player.EquipItem rW 0 1"],[TT("rW",wpn)]+([TT("rM",am)] if am else [])),fr(100),do("wo",["player.SetWeaponOut 1"]),fr(100)]
            for r in range(2):
                s+=fight(f"{held}.protectron.r{r}",0x167ED5,None,False)+fight(f"{held}.person4.r{r}",0x16BA69,4,True)+fight(f"{held}.person2.r{r}",0x16BA69,2,True)
        save(f"p62b_gunman_against_{K}_9221",f"What a protectron and a rifleman do with a {K} player at arm's length (#9221)",s)


def nerve_dealt():
    """#9672: Boone's damage by the player's Charisma (--save nvfBoone). He never fired: no result."""
    BOO=0x96BCE
    def hs(l,dec): return rq(l,["GameHour","rA.GetAV Health","rA.GetHitLocation","rA.GetHitHealthDamage","rA.GetHitExtendedFlag 1","rA.GetHitExtendedFlag 7","rS.IsInCombat","rS.GetWeaponHealthPerc","rA.GetAV DamageThreshold","rA.GetAV DamageResist","player.GetAV Charisma","rA.GetDistance rS"],dec)
    DUM=["rA.RemoveAllItems","rA.SetRestrained 1","rA.RemoveFromAllFactions","rA.SetAV Aggression 0","rA.SetAV Health 5000","rA.SetAV DamageResist 0","rA.SetAV DamageThreshold 0"]
    def arm(l,sdec,secs=35):
        d=[G("rA","t57"),sdec]
        return [do("rd",["rA.RestoreAV Health 5000","rS.SetWeaponHealthPerc 100","rS.StartCombat rA"],d),fr(30)]+[x for _ in range(secs*15) for x in (hs(l,d),fr(3))]+[do("st",["rS.StopCombat"],d),fr(30)]
    def cha(v): return [c(f"player.SetAV Charisma {v}"),fr(90)]
    RB=TT("rS",BOO)
    s=S0+[c("tgm"),fr(20),do("go",["player.MoveTo rMk"],[TT("rMk",0x13E74E)]),fr(600),POP,c("CloseAllMenus"),fr(60),c("killall"),fr(30),do("bo",["rS.MoveTo player 60 0 0","SetGameHour 12"],[RB]),fr(120),
     rq("team",["rS.GetPlayerTeammate","rS.GetDead","rS.GetAV Guns","rS.GetLevel","GetGameDifficulty","player.GetAV Charisma"],[RB])]
    s+=mk("t57",0x16BA69,450,0,DUM)+[fr(60),shot("setup")]
    for r in range(2):
        for v in (1,5,10): s+=cha(v)+arm(f"deal_c{v}_r{r}",RB)
    s+=cha(14)+arm("deal_c14",RB)+cha(5)+[do("mt",["player.AddItem rM 1 1","player.EquipItem rM 0 1"],[TT("rM",0x146CCB)]),fr(120)]+arm("deal_c5mentats",RB)+[c("player.DispelAllSpells"),fr(60)]
    save("p61a1_companion_damage_dealt_9672","Boone's damage dealt by the player's Charisma (#9672)",s)


def nerve_taken():
    """#9672: the damage he takes (--save nvfBoone). No result, as above."""
    BOO=0x96BCE; RB=TT("rS",BOO); STAY=TT("rPk",0x12A22B)
    RUNB=[c("tgm"),fr(20),do("go",["player.MoveTo rMk"],[TT("rMk",0x13E74E)]),fr(600),POP,c("CloseAllMenus"),fr(60),c("killall"),fr(30),do("hh",["SetGameHour 12"]),put("player",SPOT,HEADING),fr(60),do("bo",["rS.MoveTo player 60 0 0"],[RB]),fr(120),
     rq("team",["rS.GetPlayerTeammate","rS.GetDead","rS.GetAV Guns","GetReputation rNc 0","GetReputation rNc 1","GetReputation rGs 0"],[RB,TT("rNc",0xF43DE),TT("rGs",0x104C22)])]
    def by(key,base,at,face,extra=()):
        x,y,z=at
        return [do("mkb",["ref rNew = player.PlaceAtMe rB 1 0 0",f'player.AuxVarSetRef "*{key}" rNew',f"rNew.SetPos X {num(x)}",f"rNew.SetPos Y {num(y)}",f"rNew.SetPos Z {num(z)}",f"rNew.SetAngle Z {face}"],[TT("rB",base)]),fr(40),do("mkx",["rA.AddScriptPackage rPk","rA.SetAV Health 3000"]+list(extra),[G("rA",key),STAY]),fr(60),do("mkf",[f"rA.SetPos X {num(x)}",f"rA.SetPos Y {num(y)}",f"rA.SetAngle Z {face}"],[G("rA",key)])]
    VE=G("rV","v57"); EN=G("rE","e57")
    def hs(l,dec): return rq(l,["GameHour","rA.GetAV Health","rA.GetHitLocation","rA.GetHitHealthDamage","rA.GetHitExtendedFlag 1","rA.GetHitExtendedFlag 7","rS.IsInCombat","rS.GetWeaponHealthPerc","rA.GetAV DamageThreshold","rA.GetAV DamageResist","player.GetAV Charisma","rA.GetDistance rS","rS.IsAttacking"],dec)
    def cha(v): return [c(f"player.SetAV Charisma {v}"),fr(90)]
    def away(): return [put("player",OUT_L.at(-200,-500),HEADING),fr(30)]
    def at(var,dec,d,face,extra=()):
        x,y,z=OUT_L.at(d)
        return [do("at",[f"{var}.SetPos X {num(x)}",f"{var}.SetPos Y {num(y)}",f"{var}.SetPos Z {num(z)}",f"{var}.SetAngle Z {face:g}"]+list(extra),[dec]),fr(20)]
    VT,SH=G("rA","v57"),G("rS","s57")
    def arm(l,tgt,sho,secs,setup=()):
        d=[tgt,sho]
        return [do("rd",["rA.RestoreAV Health 20000","rS.SetWeaponHealthPerc 100"]+list(setup)+["rS.StartCombat rA"],d),fr(30)]+[x for _ in range(secs*10) for x in (hs(l,d),fr(5))]+[do("st",["rS.StopCombat"],d),fr(30)]
    # the target: a hostile without a weapon that stays where it stands
    s=S0+RUNB+away()+[do("bx",["rS.SetRestrained 1","rS.SetAV Health 3000"],[RB])]+at("rS",RB,0,HEADING)
    s+=by("v57",0x16BA69,OUT_L.at(400),HEADING+180,["rA.RemoveAllItems","rA.RemoveFromAllFactions","rA.SetRestrained 1","rA.SetAV Health 20000","rA.SetAV Aggression 3","rA.SetAV DamageResist 0","rA.SetAV DamageThreshold 0"])+[do("hs",["rA.StartCombat player"],[VT]),fr(60),shot("setup")]
    for r in range(2):
        for v in (1,5,10): s+=cha(v)+arm(f"deal_c{v}_r{r}",VT,RB,28)
    s+=cha(14)+arm("deal_c14",VT,RB,28)
    # somebody who is no companion, beside him
    s+=at("rS",RB,-300,HEADING)+by("s57",0x16BA69,OUT_L.at(0),HEADING,["rA.RemoveAllItems","rA.RemoveFromAllFactions","rA.SetRestrained 1","rA.SetAV Aggression 1","rA.SetAV Guns 100"])+[do("sg",["rA.AddItem rW 1 1","rA.AddItem rM 900 1","rA.EquipItem rW 0 1"],[G("rA","s57"),TT("rW",0x434F),TT("rM",0x4241)]),fr(90)]
    for v in (1,10): s+=cha(v)+arm(f"other_c{v}",VT,SH,20)
    s+=rm("v57")
    # the same shooter at Boone, his own armour, then none and a DR of 40
    s+=[do("ai",["rA.SetActorsAI 0","rA.SetAV Health 20000"],[TT("rA",BOO)])]+at("rS",RB,350,HEADING+180)+[shot("taken")]
    for r in range(2):
        for v in (1,5,10): s+=cha(v)+arm(f"taken_dt_c{v}_r{r}",TT("rA",BOO),SH,15)
    s+=[do("na",["ref rO = rA.GetEquippedObject 2","if rO","  rA.UnequipItem rO 0 1","endif","rA.SetAV DamageResist 40"],[TT("rA",BOO)]),fr(90)]
    for r in range(2):
        for v in (1,5,10): s+=cha(v)+arm(f"taken_dr_c{v}_r{r}",TT("rA",BOO),SH,15)
    save("p61a2_companion_damage_taken_9672","Boone's damage dealt and taken by the player's Charisma (#9672)",s)


def companion():
    """#6310 and #9672: Boone and a bystander, and his damage by the player's Charisma (--save nvfBoone). Boone never fired: no result."""
    BOO=0x96BCE; RB=TT("rS",BOO); STAY=TT("rPk",0x12A22B)
    RUNB=[c("tgm"),fr(20),do("go",["player.MoveTo rMk"],[TT("rMk",0x13E74E)]),fr(600),POP,c("CloseAllMenus"),fr(60),c("killall"),fr(30),do("hh",["SetGameHour 12"]),put("player",SPOT,HEADING),fr(60),do("bo",["rS.MoveTo player 60 0 0"],[RB]),fr(120),
     rq("team",["rS.GetPlayerTeammate","rS.GetDead","rS.GetAV Guns","GetReputation rNc 0","GetReputation rNc 1","GetReputation rGs 0"],[RB,TT("rNc",0xF43DE),TT("rGs",0x104C22)])]
    def by(key,base,at,face,extra=()):
        x,y,z=at
        return [do("mkb",["ref rNew = player.PlaceAtMe rB 1 0 0",f'player.AuxVarSetRef "*{key}" rNew',f"rNew.SetPos X {num(x)}",f"rNew.SetPos Y {num(y)}",f"rNew.SetPos Z {num(z)}",f"rNew.SetAngle Z {face}"],[TT("rB",base)]),fr(40),do("mkx",["rA.AddScriptPackage rPk","rA.SetAV Health 3000"]+list(extra),[G("rA",key),STAY]),fr(60),do("mkf",[f"rA.SetPos X {num(x)}",f"rA.SetPos Y {num(y)}",f"rA.SetAngle Z {face}"],[G("rA",key)])]
    VE=G("rV","v57"); EN=G("rE","e57")
    def bs(l,enemy=True):
        p=["GameHour","rV.GetAV Health","rV.IsInCombat","fTB","fTP","fZ","fZ","rS.IsInCombat","rS.IsAttacking","rS.GetCurrentAmmoRounds","rS.GetPos X","rS.GetPos Y","rV.GetPos X","rV.GetPos Y","fTV","rS.GetAV Health","rV.GetIsAlerted"]
        d=["float fZ = 0","ref rT = rV.GetCombatTarget","float fTB = 0","float fTP = 0","float fTV = 0","if rT == rS","  fTB = 1","endif","if rT == player","  fTP = 1","endif","ref rU = rS.GetCombatTarget","if rU == rV","  fTV = 1","endif"]
        if enemy: p+=["rE.GetAV Health","rE.IsInCombat"]
        return rq(l,p,[VE,RB]+([EN] if enemy else [])+d)
    def risky(l): return [rq("fn1."+l,["rV.GetFriendHit rS"],[VE,RB]),rq("fn2."+l,["rV.IsCombatTarget rS"],[VE,RB]),rq("fn3."+l,["rV.GetFriendHit"],[VE,RB])]
    def boone(hold): 
        x,y,z=OUT_L.at(0)
        return [do("bp",["rS.StopCombat",f"rS.SetPos X {num(x)}",f"rS.SetPos Y {num(y)}",f"rS.SetPos Z {num(z)}",f"rS.SetAngle Z {HEADING:g}","rS.SetAV Health 3000"]+(["rS.AddScriptPackage rPk"] if hold else ["rS.RemoveScriptPackage"]),[RB,STAY])]
    def aside_pl(): 
        x,y,z=OUT_L.at(-150,-250); return [put("player",(x,y,z),HEADING),fr(30)]
    def line(l,vic,hold,secs=30):
        s=aside_pl()+boone(hold)+by("v57",vic,OUT_L.at(350),HEADING+180-360*(HEADING+180>=360))+by("e57",0x16BA69,OUT_L.at(800),HEADING+180,["rA.SetRestrained 1","rA.RemoveAllItems","rA.SetAV Health 20000","rA.SetAV Aggression 0"])+boone(hold)+[fr(60),bs(l+".before")]+risky(l+".before")+[fr(1),do("sc",["rS.StartCombat rE"],[RB,EN])]
        return s+[x for _ in range(secs*10) for x in (bs(l),fr(5))]+risky(l+".after")+boone(0)+rm("v57","e57")+[fr(200)]
    def forced(l,vic,n=8):
        """Boone made to shoot a calm bystander, one shot each 1.5 s"""
        s=aside_pl()+boone(1)+by("v57",vic,OUT_L.at(250),HEADING+180,[])+[fr(120),bs(l+".before",False)]
        for i in range(n):
            s+=[do("bf",["if rV.IsInCombat == 0","  rS.SetAngle Z (rS.GetAngle Z + (rS.GetHeadingAngle rV))","  ref rGun = rS.GetEquippedObject 5","  rS.FireWeapon rGun","endif"],[RB,VE])]+[x for _ in range(15) for x in (bs(f"{l}.s{i}",False),fr(5))]
        return s+[x for _ in range(40) for x in (bs(l+".after",False),fr(5))]+risky(l+".after")+boone(0)+rm("v57")+[fr(200)]
    s=S0+RUNB
    TROOP=0x17A2D3; SETT=0x104F07
    for r in range(3): s+=line(f"line.free.trooper.r{r}",TROOP,0)
    for r in range(2): s+=line(f"line.held.trooper.r{r}",TROOP,1)+line(f"line.held.settler.r{r}",SETT,1)
    for r in range(2): s+=forced(f"forced.settler.r{r}",SETT)+forced(f"forced.trooper.r{r}",TROOP)

    # nerve (#9672): shots made by script at a target without armour, then at Boone, by the player's Charisma
    def cha(v): return [c(f"player.SetAV Charisma {v}"),fr(90)]
    def hv(l,dec): return rq(l,["rA.GetAV Health","rA.GetHitLocation","rA.GetHitExtendedFlag 1","rA.GetAV DamageThreshold","rA.GetAV DamageResist","player.GetAV Charisma","rS.GetWeaponHealthPerc","rA.GetDistance rS"],dec)
    def shots(l,tgt,sho,n=8):
        d=[tgt,sho]; s=[do("rd",["rA.RestoreAV Health 20000","rS.SetWeaponHealthPerc 100"],d),fr(10),hv(l,d)]
        for i in range(n): s+=[do("sf",["rS.SetAngle Z (rS.GetAngle Z + (rS.GetHeadingAngle rA))","rA.RestoreAV Health 20000"],d),fr(4),hv(l,d),do("ff",["ref rGun = rS.GetEquippedObject 5","rS.FireWeapon rGun"],d)]+[x for _ in range(12) for x in (hv(l,d),fr(4))]
        return s
    s+=aside_pl()+boone(1)+by("v57",0x16BA69,OUT_L.at(250),HEADING+180,["rA.RemoveAllItems","rA.RemoveFromAllFactions","rA.SetRestrained 1","rA.SetAV Health 20000","rA.SetAV Aggression 0","rA.SetAV DamageResist 0","rA.SetAV DamageThreshold 0"])+[shot("nerve")]
    for r in range(2):
        for v in (1,5,10): s+=cha(v)+shots(f"deal_c{v}_r{r}",VE.replace("rV","rA"),RB)
    s+=[do("sg",["rA.SetRestrained 0","rA.AddItem rW 1 1","rA.AddItem rM 900 1","rA.EquipItem rW 0 1"],[G("rA","v57"),TT("rW",0x434F),TT("rM",0x4241)]),fr(120),do("bh",["rS.SetAV Health 20000"],[RB])]
    for r in range(2):
        for v in (1,5,10): s+=cha(v)+shots(f"taken_c{v}_r{r}",TT("rA",BOO),G("rS","v57"))
    save("p63a_companion_stray_hits_6310","Boone shooting with a bystander in the line of fire (#6310)",s)


def greetings():
    """Observer check 248: which quest's greeting is said at equal priority."""
    NEU=0x104F07
    def F2(v,plug,fid): return T(v,"%06X"%fid,plug)
    NVM="FalloutNV.esm"
    def st(l,quests):
        dec=[G("rA","g57")]+[F2(f"rQ{i}",p,q_) for i,(p,q_) in enumerate(quests)]
        return rq("st."+l,["MenuMode 1009","rA.GetDead","rA.GetDistance player","rA.IsInCombat"]+[x for i in range(len(quests)) for x in (f"GetQuestRunning rQ{i}",f"GetStage rQ{i}")],dec)
    def trial(l,base,fac,quests,times=1,plug=NVM,shots=((25,"a"),(50,"b"),(80,"c"),(120,"d")),setup=()):
        A=G("rA","g57")
        s=[do("mk",["ref rNew = player.PlaceAtMe rB 1 90 0",'player.AuxVarSetRef "*g57" rNew'],[F2("rB",plug,base)]),fr(40),
           do("fa",["rA.RemoveFromAllFactions","rA.SetAV Aggression 0","rA.SetAV Assistance 0","rA.StopCombat"],[A])]
        if fac: s+=[do("f1",["rA.AddToFaction rF 0"],[A,F2("rF",NVM,fac)])]
        s+=[do("lk",["float fH = (player.GetAngle Z) + 180","if fH >= 360","  fH = fH - 360","endif","rA.SetAngle Z fH"],[A]),fr(90)]+list(setup)+[st(l+".pre",quests)]
        for t in range(times):
            k=f"{l}.t{t}"
            s+=[do("sc1",["rA.StartConversation player GREETING"],[A]),fr(25),
                do("sc2",["if (MenuMode 1009) == 0","  rA.StartConversation player rT","endif"],[A,F2("rT",NVM,0xC8)]),fr(20),st(k+".on",quests)]
            for w,n in shots: s+=[fr(w),shot(f"{k}.{n}")]
            s+=[st(k+".end",quests),CLM,fr(60),CLM,fr(200)]
        return s+rm("g57")+[fr(40)]
    VV,VE=(NVM,0xE8D24),(NVM,0x163428)
    QF={"VDialogueBrotherhoodOfSteelFaction":0x1535ff,"VDialogueLucky38Penthouse":0x11a9f1,"VDialogueNovac":0x8d750,"VES34Vault":0x159fa0,"VFreeform188":0xe5f34,"VHDAssassinationDialog":0x13a243,"VHDLegionBattle":0x137ab9,"VMS03":0xe282d,"VNelson":0x129445,"vDialoguePrimm":0x15a388,"vSafehouse":0x159b12}
    def edq(e): return (NVM,QF[e])
    LB,PR,F188,NE,BOS=[edq(x) for x in("VHDLegionBattle","vDialoguePrimm","VFreeform188","VNelson","VDialogueBrotherhoodOfSteelFaction")]
    PAIRS=[("v1",0x16340D,0x1630F7,[VE,VV]),("v2",0x14DDF4,0x1630F7,[LB,VV]),("v3",0x0E604C,0x13ABDA,[F188,PR]),("v4",0x1300ED,0x0E5439,[NE,BOS])]
    def runq(qs): return [do("sq",[f"if (GetQuestRunning rQ{i}) == 0" if j==0 else (f"  StartQuest rQ{i}" if j==1 else "endif") for i in range(len(qs)) for j in range(3)],[F2(f"rQ{i}",p,q_) for i,(p,q_) in enumerate(qs)]),fr(30)]
    def pairs(reps):
        s=[]
        for n,b,f,qs_ in PAIRS:
            s+=runq(qs_)
            s+=trial(n+".id",b,None,qs_)+trial(n+".fac",NEU,f,qs_)+trial(n+".both",b,f,qs_,times=reps)
        return s
    HQ=[(NVM,0x154234),(NVM,0x116B58)]
    HSET=[do("hs1",["set VStoryEventChipTurnedIn to 1","set VStoryEventSecuritronsUpgraded to 1","set VStoryEventKimballAssassination to 1","set VStoryEventSecuritronsFort to 1"]),
          do("hs2",["set VDialogueMrHouse.EldoradoQuest to 3","set VDialogueMrHouse.DamQuest to 2"]),fr(5),
          q("house.vars",fn(["float f1 = VDialogueMrHouse.EldoradoQuest","float f2 = VDialogueMrHouse.DamQuest","float f3 = VStoryEventKimballAssassination",'string_var sOut = sv_Construct "%.0f %.0f %.0f" f1 f2 f3',"SetFunctionValue sOut"]))]
    def house(): return HSET+[do("sq",["StartQuest rQ"],[F2("rQ",NVM,0x154234)]),fr(60)]+trial("house",0x125BB5,None,HQ,times=3)
    F3="Fallout3.esm"
    def zimmer(): 
        qs_=[(F3,0x14E9B),(F3,0x63BF3)]
        return trial("zimmer",0x156B9,None,qs_,times=4,plug=F3)
    save("p65a_greeting_order_248","Which quest's greeting is said at equal priority, retail masters (check 248)",S0+RUN+[c("tgm"),fr(600)]+pairs(3)+house())
    save("p65b_greeting_order_ttw_248","The same in the TTW profile, with Zimmer (check 248)",[fr(200),POP,fr(200),POP,c("tgm"),fr(60)]+zimmer()+pairs(2)+house())
    NOV,PENT,V3H,SAFE,ES34,ASS=[edq(x) for x in("VDialogueNovac","VDialogueLucky38Penthouse","VMS03","vSafehouse","VES34Vault","VHDAssassinationDialog")]
    def restart(qq): return [do("rs",["StopQuest rQ"],[F2("rQ",*qq)]),fr(10),do("rs",["StartQuest rQ"],[F2("rQ",*qq)]),fr(60)]
    SH=((40,"a"),(50,"b"),(60,"c"),(70,"d"))
    s=S0+RUN+[c("tgm"),fr(600)]
    s+=runq([VE,VV,LB])
    # the quest the list puts second started last
    s+=restart(VE)
    for r in range(2): s+=trial(f"v1late.both{r}",0x16340D,0x1630F7,[VE,VV],shots=SH)
    s+=restart(VV)
    for r in range(2): s+=trial(f"v2late.both{r}",0x14DDF4,0x1630F7,[LB,VV],shots=SH)
    for n,b,f,q2 in (("v5",0x11FB60,0x160274,[PENT,NOV]),("v6",0x15A029,0x1438BB,[SAFE,V3H]),("v7",0x116A50,0x15EC29,[PENT,ES34]),("v8",0x116A50,0x14E9FA,[PENT,ASS])):
        s+=runq(q2)+trial(n+".id",b,None,q2,shots=SH)+trial(n+".fac",NEU,f,q2,shots=SH)+trial(n+".both0",b,f,q2,shots=SH)+trial(n+".both1",b,f,q2,shots=SH)
    save("p65c_greeting_order_more_248","More pairs of equal priority, and the other quest started last (check 248)",s)


def support():
    """#9337: resting items whose support is disabled."""
    IT={"board":0x105C96,"book":0x105C47,"pen1":0x105C3F,"pen2":0x105C40}
    def rd(l,names,extra=()):
        dec=[TT(f"r{i}",IT[n]) for i,n in enumerate(names)]+[G(f"r{len(names)+j}",k) for j,k in enumerate(extra)]
        n=len(names)+len(extra)
        return rq("it."+l,[x for i in range(n) for x in (f"r{i}.GetPos Z",f"r{i}.GetPos X")]+["MenuMode"],dec)
    def watch(l,names,extra=()):
        s=[]; 
        for w,t in ((1,1),(4,5),(10,15),(15,30),(30,60),(60,120),(180,300),(300,600)): s+=[fr(w),rd(f"{l}.f{t:03d}",names,extra)]
        return s
    def look(x,y,z,az,ax): return [do("lk",[f"player.SetPos X {num(x)}",f"player.SetPos Y {num(y)}",f"player.SetPos Z {num(z)}",f"player.SetAngle Z {az}",f"player.SetAngle X {ax}"]),fr(60)]
    s=S0+[c("tgm"),c("coc GSDocMitchellHouse"),fr(700),CLM,fr(60),CLM,fr(60)]
    # 1 the chessboard on its table since the cell was made, the table disabled
    s+=look(2147,1020,7365,0,28)+[rd("board.pre",["board"]),shot("board.pre"),do("d",["rT.Disable"],[TT("rT",0x103E35)])]+watch("board",["board"])+[shot("board.end")]
    # 2 book and pencils on the end table
    s+=look(1060,1871,7365,90,30)+[rd("end.pre",["book","pen1","pen2"]),shot("end.pre"),do("d",["rT.Disable"],[TT("rT",0x103E54)])]+watch("end",["book","pen1","pen2"])+[shot("end.end")]
    # 3 a hat dropped on the coffee table by script, at rest for 15 s, then the table disabled
    s+=look(1060,1996,7365,270,30)+[do("mk",["ref rNew = player.PlaceAtMe rB 1 0 0",'player.AuxVarSetRef "*it66" rNew'],[G("rOld","none"),"ref rH = GetFormFromMod \"FalloutNV.esm\" \"105C6F\"","ref rB = rH.GetBaseObject"]),fr(20),
       do("mv",["rA.SetPos X 954","rA.SetPos Y 1996","rA.SetPos Z 7415"],[G("rA","it66")]),fr(900),rd("hat.pre",[],["it66"]),shot("hat.pre"),do("d",["rT.Disable"],[TT("rT",0x103E53)])]+watch("hat",[],["it66"])+[shot("hat.end")]
    save("p66a_support_disabled_9337","Do resting loose items fall when what they lie on is disabled? (#9337)",s)


def wait_menu():
    """#3471: an hour in the Wait menu. It makes the game write its autosave: only with --wait-job."""
    R=TT("rS",0x32DEE)
    def h(l): return rq("w."+l,["GameHour","GameDaysPassed","player.GetAV Health","player.GetPermanentActorValue Health","player.GetAV RadiationRads","player.IsSpellTarget rS","player.HasPerk rP","GetActiveMenuMode","player.GetAV Endurance"],[R,TT("rP",0x1656FD)])
    def wait1(l):
        s=[h(l+".before"),c("TapKey 20"),fr(60),h(l+".menu"),shot(l+".menu"),do("cl",['ClickMenuButton "SleepWaitMenu#4"']),fr(10),h(l+".clicked"),shot(l+".clicked")]
        for i in range(60): s+=[h(f"{l}.t{i:02d}"),fr(8)]
        return s+[do("esc",["if GetActiveMenuMode","  con_CloseAllMenus","endif"]),fr(60),h(l+".end")]
    BTN="SWM_OkButton"
    s=S0+RUN+[c("player.ModAV Health 1000"),c("player.SetAV RadiationRads 250"),fr(120),c("player.DamageAV Health 900"),fr(60)]
    s+=wait1("noperk")+[do("ap",["player.AddPerk rP"],[TT("rP",0x1656FD)]),fr(120)]+wait1("perk1")+wait1("perk2")+[c("player.SetAV RadiationRads 450"),fr(120),c("player.DamageAV Health 300"),fr(60)]+wait1("stage450")+wait1("stage450b")
    save("p64a_rad_child_wait_3471","Rad Child over an hour in the Wait menu (#3471)",s)


FAMILIES = (gunfire, agility, agility_again, agility_at_equip, resistances, infamy, infamy_long, infamy_store, karma, addiction, corpse, corpse_raised, corpse_raised_again, gunman, nerve_dealt, nerve_taken, companion, greetings, support)


def main():
    args = [a for a in sys.argv[1:] if a != "--wait-job"]
    if len(args) != 1:
        sys.exit(__doc__)
    for family in FAMILIES + ((wait_menu,) if "--wait-job" in sys.argv else ()):
        family()
    out = pathlib.Path(args[0])
    out.mkdir(parents=True, exist_ok=True)
    for name, job in JOBS.items():
        (out / f"{name}.steps.json").write_text(json.dumps(job), encoding="utf-8")
        print(name, len(job["steps"]), "steps", round(sum(s.get("frames", 1) for s in job["steps"]) / 3600, 1), "min")


if __name__ == "__main__":
    main()
