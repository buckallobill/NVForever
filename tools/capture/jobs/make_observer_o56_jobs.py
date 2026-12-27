#!/usr/bin/env python3
"""Writes the jobs of observer batch o56 (2026-12-25): the water and sky pictures of
observer checks 1787, 2915 and 2916, the StartCombat trials of #9952 (its rule is in
docs/design/combat-ai.md section 10.3) and the Orris runs of #8343. The pictures and
readings stay private.

  python tools/capture/jobs/make_observer_o56_jobs.py OUT_FOLDER

They go to a folder of your choice, not into the repository: the sampled ones are up to
1.7 MB each. All run unattended from the save `nvfairport` and never save; the
`p56e_`/`p56f_` ones need Tale of Two Wastelands and a save that starts outdoors. No game
data is stored here: only script text, FormIDs, editor IDs and positions.

Two things that end a run: a TimeScale of 0, and a big change of the hour while TimeScale
is 1 (the jobs go to 30 for it, then back to 1) [observed]. A game limited to 2 GB of
memory crashes at the TTW places other than the Capital, or takes no pictures there
[observed; the memory as the cause: hypothesis].
"""
import json
import math
import pathlib
import sys

OUT = pathlib.Path(".")
NV = "FalloutNV.esm"
MASTERS = (NV, "DeadMoney.esm", "HonestHearts.esm", "OldWorldBlues.esm", "LonesomeRoad.esm",
           "GunRunnersArsenal.esm", "ClassicPack.esm", "MercenaryPack.esm", "TribalPack.esm",
           "CaravanPack.esm")


def fn(body):
    return "\n".join(["Begin Function {}"] + ["  " + l for l in body] + ["end"])


def q(label, text):
    return {"query": text, "label": label, "field": label}


def c(line):
    return {"console": line}


def fr(n):
    return {"frames": n}


def shot(label):
    return {"screenshot": label}


def do(label, lines, decls=()):
    return q(label, fn(list(decls) + lines + ["SetFunctionValue 1"]))


def T(var, formid, plugin=NV):
    return f'ref {var} = GetFormFromMod "{plugin}" "{formid}"'


def TT(var, formid):
    return T(var, "%06X" % formid)


def num(v):
    return f"{v}" if v >= 0 else f"(0 - {-v})"


def ppos(p, az):
    return do("ppos", [f"player.SetPos X {num(p[0])}", f"player.SetPos Y {num(p[1])}",
                       f"player.SetPos Z {num(p[2])}", f"player.SetAngle Z {az}", "player.SetAngle X 0"])


CLM = {"script": "Begin Function { }\nif GetActiveMenuMode\n  con_CloseAllMenus\nendif\nSetFunctionValue 1\nEnd\n"}


def job(name, title, start, steps):
    (OUT / f"{name}.steps.json").write_text(json.dumps(
        {"format": "fnv.capture.steps/1", "name": name, "title": title, "start": start, "steps": steps}, indent=1))
    print(name, len(steps), "steps")


def water_and_sky():
    """Checks 1787, 2915 (Goodsprings) and 2916."""
    con=c
    base=[{"query":f'float fV\nBegin Function {{ }}\nlet fV := GetModIndex "{m}"\nSetFunctionValue fV\nEnd\n',"label":"__modindex__","field":m} for m in MASTERS]
    base+=[con("CloseAllMenus"),fr(60),{"script":"Begin Function { }\nif MenuMode 1001\n  con_CloseAllMenus\nendif\nSetFunctionValue 1\nEnd\n"},fr(30),con("tgm")]
    def sc(b,decl=''): return {"script":decl+"Begin Function { }\n"+b+"\nSetFunctionValue 1\nEnd\n"}
    def qf(expr,label,field,decl=''): return {"query":"float fV\n"+decl+"Begin Function { }\n"+expr+"\nSetFunctionValue fV\nEnd\n","label":label,"field":field}
    def start(cow,x,y,z,hour=12,w="000FFC88"):
        return base+[con("cow "+cow),fr(600),con("CloseAllMenus"),fr(60),sc("DisablePlayerControls 0 0 0 1 0 0 0"),con("tcl"),sc(f"SetGameHour {hour}"),fr(60),con("set TimeScale to 1"),con("fw "+w),pl(x,y,z,0,0),fr(600),con("CloseAllMenus"),fr(20),con("tm"),fr(30)]
    def pl(x,y,z,h,p): return sc(f"player.SetPos X {x:.1f}\nplayer.SetPos Y {y:.1f}\nplayer.SetPos Z {z:.1f}\nplayer.SetAngle Z {h:.2f}\nplayer.SetAngle X {p:.2f}")
    def where(l): return [qf("let fV := player.GetPos "+a,l,"p"+a) for a in "XYZ"]+[qf("let fV := player.GetAngle "+a,l,"a"+a) for a in "ZX"]+[qf("let fV := GameHour",l,"hour")]
    def onref(fid,cmd): return sc(f'let fM1 := GetModIndex "FalloutNV.esm"\nlet rF1 := BuildRef fM1 {fid}\nrF1.{cmd}','float fM1\nref rF1\n')
    def shoot(l,settle=180): return [fr(settle)]+where(l)+[{"screenshot":l}]
    def dump(name,title,steps):
        job(name,title,"nvfairport: the player goes there by console. Never saved; unattended.",steps+[con("tm"),con("tcl"),con("set TimeScale to 30")])
    EYE=120
    def hour(h): return [con("set TimeScale to 30"),fr(20),sc(f"SetGameHour {h}"),fr(400),con("set TimeScale to 1")]
    def pair(l,water,view): return [pl(*view)]+shoot(l+"_on")+[fr(45),{"screenshot":l+"_on2"},onref(water,"Disable 0"),*shoot(l+"_off",90),onref(water,"Enable 0"),fr(90)]
    # 1787: trough 0x000E38C7, pipes above it 0x000CDBAF/B0/B3; long axis heading 32.66
    T=0xE38C7; PIPES=(0xCDBAF,0xCDBB0,0xCDBB3); C=(-63739.6,-17650.9); WZ=6735.6; H=32.66
    ax=(math.sin(math.radians(H)),math.cos(math.radians(H)))
    def geo(fid,l): return [qf(f'let fM1 := GetModIndex "FalloutNV.esm"\nlet rF1 := BuildRef fM1 {fid}\nlet fV := rF1.GetPos {a}',l,a,'float fM1\nref rF1\n') for a in "XYZ"]
    down=(C[0],C[1],WZ+100-EYE,H,89)
    s=start("WastelandNV -16 -5",C[0]-200,C[1]-300,6800)+geo(T,"trough_water")+geo(0xCDBAE,"trough_floor_slab")
    s+=pair("tr_gs12",T,(-63940,-17950,6800,0,15))+pair("tr_downL_pipe12",T,(-63754.8,-17641.2,6675.6,H,89))
    A0=list(s); s+=[onref(p,"Disable 0") for p in PIPES]
    A1=len(s)
    s+=pair("tr_down12",T,down)+pair("tr_side12",T,(C[0]-ax[0]*55,C[1]-ax[1]*55,WZ+95-EYE,H,60))
    A2=len(s)
    s+=hour(8)+pair("tr_down08",T,down)+hour(18)+pair("tr_down18",T,down)+hour(23)+pair("tr_down23",T,down)
    PL='ref rPl = GetFormFromMod "FalloutNV.esm" "14"\n'
    def plate(obj):
        """a pale plate dropped on the drained trough's floor, then the pair with it"""
        get='ref rPlate = AuxVarGetRef "*_o56pl" 0 rPl\n'
        f=lambda b:{"script":"Begin Function {}\n"+PL+b+"\nSetFunctionValue 1\nend"}
        return [onref(T,"Disable 0"),fr(300),
         f(f'ref rB = GetFormFromMod "FalloutNV.esm" "{obj:X}"\nref rNew = player.PlaceAtMe rB 1 0 0\nAuxVarSetRef "*_o56pl" rNew 0 rPl'),fr(60),
         f(get+f"rPlate.SetPos X (0 - {-C[0]})\nrPlate.SetPos Y (0 - {-C[1]})\nrPlate.SetPos Z {WZ-10}"),fr(300)]+[{"query":"Begin Function {}\n"+PL+get+f"float fV = rPlate.GetPos {a}\nSetFunctionValue fV\nend","label":"object","field":a} for a in "XYZ"]+[onref(T,"Enable 0"),fr(60)]+pair("tr_object12",T,down)
    obj=0x5B63D  # a white plate (MISC)
    if obj:
        s+=hour(12)+plate(obj)
    s+=[onref(p,"Enable 0") for p in PIPES]
    dump("p56a_trough_1787","Goodsprings Source trough, water on and off",s)
    head=start("WastelandNV -16 -5",C[0]-200,C[1]-300,6800)
    dump("p56a2_trough_light_1787","The trough by hour, and a white plate on its floor, water on and off",head+s[len(A0):A1]+s[A2:])
    U=0x165AD0
    s=start("TheStripWorldNew 0 -1",1176,-700,1080)+geo(U,"fountain_water")
    for d in (90,130): s+=pair(f"ul_down{d}_12",U,(1176,-222-d,1060+100-EYE,0,89))
    s+=pair("ul_view12",U,(1176,-700,1080,0,0))
    dump("p56b_fountain_1787","Ultra-Luxe fountain, water on and off",s)
    # 2915, Goodsprings cemetery hill
    GP=(-62720,13440,10296); V=(("n0",0,0),("s0",180,0),("n45",0,-45),("n80",0,-80))
    s=start("WastelandNV -16 3",*GP,hour=5)
    for h in (5,7,9,12,16,19,23):
        s+=hour(h)
        for l,hd,p in V: s+=[pl(*GP,hd,p)]+shoot(f"sky{h:02d}_{l}",240)
    s+=hour(12)
    for l,hd,p in (("ground",0,75),("sun",180,-70)):
        s+=[pl(*GP,hd,p),fr(600),{"screenshot":f"exp_{l}_look"},pl(*GP,0,-45)]
        for i in range(20): s+=[{"screenshot":f"exp_{l}_{i:02d}"},fr(25)]
    dump("p56c_sky_goodsprings_2915","The sky at the Goodsprings cemetery hill, seven hours, four views, and after bright and dark views",s)
    # 2916, Lake Mead (28,16), surface 2600
    LX,LY,LZ=28*4096+2048,16*4096+2048,2600
    s=start("WastelandNV 28 16",LX,LY,LZ+100)
    for e in (8,4,0,-4,-8,-12): s+=[pl(LX,LY,LZ-EYE+e,0,0)]+shoot(f"mead_eye{'p' if e>=0 else 'm'}{abs(e)}",90)
    M0=start("WastelandNV 28 16",LX,LY,LZ+100)
    for d in (20,60,180,400):
        for l,hd,p in (("n0",0,0),("n45",0,-45),("n85",0,-85),("sun45",180,-45)): s+=[pl(LX,LY,LZ-EYE-d,hd,p)]+shoot(f"mead_d{d}_{l}",240)
    M1=len(s)
    s+=[con("fw 000FFC88"),pl(LX,LY,LZ-EYE-60,0,-85),*hour(23)]+shoot("mead_d60_n85_h23")+hour(12)+["CLOUD",fr(600)]+shoot("mead_d60_n85_cloudy")+[pl(LX,LY,LZ+100,0,-85)]+shoot("mead_above_n85_cloudy")
    s=[con("ForceWeather NVBlackMountainWeather 1") if x=="CLOUD" else x for x in s]
    dump("p56d_under_lake_mead_2916","The sky from under Lake Mead, by depth",s)

    dump("p56d2_under_lake_mead_2916","The sky from under Lake Mead at 23:00 and in cloudy weather",M0+s[M1:])
    # 1787, the band beside the walls: the straight-down view from one, two and three times the height
    s=start("WastelandNV -16 -5",C[0]-200,C[1]-300,6800)+[onref(p,"Disable 0") for p in PIPES]
    for k in (1,2,3): s+=pair(f"tr_height{k}_12",T,(C[0],C[1],WZ+100*k-EYE,H,89))
    if obj: s+=plate(obj)
    s+=[onref(p,"Enable 0") for p in PIPES]
    dump("p56a3_trough_height_1787","The trough straight down from 100, 200 and 300 units above the water, water on and off",s)
    if obj: dump("p56a4_trough_plate_1787","A pale plate on the trough's floor, water on and off",start("WastelandNV -16 -5",C[0]-200,C[1]-300,6800)+[onref(p,"Disable 0") for p in PIPES]+plate(obj)+[onref(p,"Enable 0") for p in PIPES])


def ttw_sky():
    """Check 2915 under Tale of Two Wastelands."""
    WX=q("wx",fn(["ref rWth = GetCurrentWeather","float fPc = GetCurrentWeatherPercent",'string_var sOut = sv_Construct "%i %.2f" rWth fPc',"SetFunctionValue sOut"]))
    def pl(p,h,a): return do("pl",[f"player.SetPos X {num(p[0])}",f"player.SetPos Y {num(p[1])}",f"player.SetPos Z {num(p[2])}",f"player.SetAngle Z {h}",f"player.SetAngle X {num(a)}"])
    PLACES={"cap":("Wasteland",0,-4,(3712,-16384,13584),"WastelandClear"),"pl":("DLC4Pointlookout",-2,-1,(-8000,-1024,-1300),"DLC04PointLookoutBoardwalkWthr"),
     "anch":("DLC02AnchorageBattle",0,3,(512,12288,12752),"DLC02AnchWthrClear01"),"pitt":("DLC01Haven",2,0,(9700,2300,12290),None)}
    def hour(h): return [c("set TimeScale to 30"),fr(20),do("hr",[f"SetGameHour {h}"]),fr(400),c("set TimeScale to 1")]
    REF={"cap":("Fallout3.esm","0791FD"),"pl":("PointLookout.esm","00D07A"),"anch":("Anchorage.esm","002EF9"),"pitt":("ThePitt.esm","00514F")}
    def go(k,p=None):
        w,x,y,pp,wt=PLACES[k]; p=p or pp
        s=[c("pcb"),fr(60),do("mv",["player.MoveTo rGoal"],[T("rGoal",REF[k][1],REF[k][0])]),fr(400)]+[CLM,fr(60)]*8+[c("CloseAllMenus"),fr(30),do("fp",["DisablePlayerControls 0 0 0 1 0 0 0"]),c("tcl"),pl(p,0,0),c("pcb"),fr(120)]
        return s+([c(f"ForceWeather {wt} 1")] if wt else [])+hour(12)+[CLM,WX]
    P0=[fr(120),CLM,c("CloseAllMenus"),fr(60),c("tgm")]
    V=(("n0",0,0),("s0",180,0),("n45",0,-45),("n80",0,-80))
    def shots(tag,p,views=V,wait=240):
        s=[]
        for l,h,a in views: s+=[pl(p,h,a),fr(wait),CLM,fr(5),shot(f"{tag}_{l}")]
        return s
    TM=[c("tm"),fr(20)]
    alts={"cap":[None,(-8192,-20480,12968)],"pl":[None,(-2048,-4096,-1472)],"anch":[None,(4224,16256,12464)],"pitt":[None,(9324,2520,13105)]}
    for k in PLACES:
        s=P0+go(k)+TM
        for n,p in enumerate(alts[k]): s+=shots(f"scout_{k}{n}",p or PLACES[k][3],V[:3],150)
        s+=TM
        job("p56e_ttw_sky_scout_2915" if k=="cap" else f"p56e_ttw_sky_scout_{k}_2915",f"Sky places under TTW, a first look: {k} (#2915)","none",s)
    def main(k,p,extra=False):
        s=P0+go(k)+TM
        for h in (5,7,9,12,16,19,23): s+=hour(h)+[WX]+shots(f"{k}{h:02d}",p)
        s+=hour(12)
        if extra:
            for l,hd,a in (("ground",0,75),("sun",180,-70)):
                s+=[pl(p,hd,a),fr(600),shot(f"exp_{k}_{l}_look"),pl(p,0,-45)]
                for i in range(20): s+=[shot(f"exp_{k}_{l}_{i:02d}"),fr(25)]
        s+=TM
        job(f"p56f_ttw_sky_{k}_2915",f"The sky by the hour under TTW: {k} (#2915)","none",s)
    for k in PLACES: main(k,(alts[k][1] if k=="cap" else PLACES[k][3]),k=="pl")


def startcombat():
    """#9952: a ranger on his feet at Camp Golf under each kind of package, then the settler
    of the Prospector Saloon, seated in every case but a."""
    X=0x10B323; Z=7812
    D0=[TT("rAct",X)]
    def s1(lab,pk):
        return q(lab+".X",fn([TT("rAct",X),TT("rPkg",pk),"float fHr = GameHour","float fCb = rAct.IsInCombat","ref rTg = rAct.GetCombatTarget","float fDe = rAct.GetDetected player","ref rPk = rAct.GetCurrentPackage","float fPr = rAct.GetCurrentAIProcedure","float fSi = rAct.GetSitting","float fWo = rAct.IsWeaponOut","float fIs = rAct.GetIsCurrentPackage rPkg","float fDi = rAct.GetDistance player","float fAz = rAct.GetHeadingAngle player","float fLs = rAct.GetLineOfSight player","float fPt = rAct.GetCurrentAIPackage",
          'string_var sOut = sv_Construct "%.6f %.0f %i %.0f %i %.0f %.0f %.0f %.0f %.0f %.0f %.0f %.0f" fHr fCb rTg fDe rPk fPr fSi fWo fIs fDi fAz fLs fPt',"SetFunctionValue sOut"]))
    def S(lab,pk,n): return [s1(lab,pk) for _ in range(n)]
    def rpos(x,y,az): return do("rpos",[f"rAct.SetPos X {x}",f"rAct.SetPos Y {y}",f"rAct.SetPos Z {Z}",f"rAct.SetAngle Z {az}"],D0)
    FACE=do("face",["player.SetPos X fXx","player.SetPos Y fYy",f"player.SetPos Z {Z}","player.SetAngle Z fAa","player.SetAngle X 0"],D0+["float fAz = rAct.GetAngle Z","float fXx = (rAct.GetPos X) + 270 * (dSin fAz)","float fYy = (rAct.GetPos Y) + 270 * (dCos fAz)","float fAa = fAz + 180"])
    SITS={"until":fn(D0+["SetFunctionValue ((rAct.GetSitting) == 3)"]),"max_frames":1500}
    def J(case,name):
        s=[fr(200),CLM,fr(200),CLM,c("tgm"),fr(30),c("coc 2CCampGolfResort"),fr(500),CLM,fr(30),do("cl",["player.UnequipItem rWep 0 1"],["ref rWep = player.GetEquippedObject 5"])]
        for i in (0x10B322,0x10B326,0x10B903): s+=[do("dis",["rOth.Disable"],[TT("rOth",i)])]
        s+=[do("en",["rAct.Enable","rAct.SetAV Aggression 0"],D0),ppos((1100,1600,Z),90),fr(30)]
        pk={"a":0x1740D0,"b":0x10B394,"c":0x10B394,"d":0x171CEF,"d2":0x171CEF,"e":0x154361,"q2":0x10747C}[case]
        add=[do("ADD",["rAct.AddScriptPackage rPkg"],D0+[TT("rPkg",pk)])]
        wait={"a":[fr(240)],"e":[fr(300)],"d":[fr(240)]}
        if case in("a","d","e"): s+=[rpos(1400,1600,270),fr(60)]+add+wait[case]+[CLM]
        if case=="d2": s+=[rpos(1411,1740,0),fr(60)]+add+[SITS,fr(60),FACE,fr(90),CLM]
        if case=="b": s+=[rpos(1411,1740,0),fr(60)]+add+[SITS,fr(120),FACE,fr(120),CLM]
        if case=="c": s+=[rpos(1750,1600,290),fr(60)]+add+[fr(45)]
        if case=="q2": s+=[rpos(1400,1600,270),fr(120)]
        if case in("a","d","e"): s+=[do("turn",["rAct.SetAngle Z (fZz + (rAct.GetHeadingAngle player))"],D0+["float fZz = rAct.GetAngle Z"]),fr(4)]
        s+=[shot("before")]+S("pre",pk,70)
        if case=="q2": s+=add+S("pkg",pk,60)
        s+=[do("GO",["rAct.StartCombat player"],D0)]+S("run",pk,60)+S("run",pk,440)+[shot("end")]
        job(name,f"StartCombat on one ranger, his package before it: case {case} (#9952)","none",s)

    for k in("a","c","d","e","q2"): J(k,f"p56i_startcombat_ranger_{k}_9952")
    # The settler of the Prospector Saloon, whose own package 0x0010663C ends on the stool 0x00106192
    X=0x104F08; Z=3460; D0=[TT("rAct",X)]; OWN=0x10663C
    SITS={"until":fn(D0+["SetFunctionValue ((rAct.GetSitting) == 3)"]),"max_frames":2500}
    def K(case,name):
        s=[fr(200),CLM,fr(200),CLM,c("tgm"),fr(30),c("coc GSProspectorSaloonInterior"),fr(500),CLM,fr(30),do("cl",["player.UnequipItem rWep 0 1"],["ref rWep = player.GetEquippedObject 5"])]
        for i in (0x104E85,0x104C6D,0x104C80): s+=[do("dis",["rOth.Disable"],[TT("rOth",i)])]
        s+=[do("en",["rAct.Enable","rAct.SetAV Aggression 0"],D0),ppos((0,-72,Z),270),fr(30)]
        pk={"a":0x1740D0,"b":OWN,"b2":OWN,"c":OWN,"d2":0x171CEF}[case]
        if case in("b","b2"): s+=[SITS,fr(120)]+([ppos((-302,150,Z),180),fr(90)] if case=="b2" else [])
        if case=="a": s+=[rpos(-230,-72,90),fr(20),do("ADD",["rAct.AddScriptPackage rPkg"],D0+[TT("rPkg",pk)]),fr(240),rpos(-230,-72,90),fr(4)]
        if case=="c": s+=[ppos((-302,-150,Z),0),rpos(120,-150,270),do("evp",["rAct.EvaluatePackage"],D0),fr(60)]
        if case=="d2": s+=[rpos(-230,-72,90),fr(20),do("ADD",["rAct.AddScriptPackage rPkg"],D0+[TT("rPkg",pk)]),SITS,fr(120)]
        s+=[CLM,shot("before")]+S("pre",pk,70)+[do("GO",["rAct.StartCombat player"],D0)]+S("run",pk,500)+[shot("end")]
        job(name,f"StartCombat on the saloon settler, their package before it: case {case} (#9952)","none",s)
    for k in("a","b","b2","c","d2"): K(k,f"p56i_startcombat_settler_{k}_9952")


def orris():
    """#8343: Orris at the ambush."""
    O=[TT("rOrr",0x115C60)]
    def smp(tag,far):
        L=O+[TT("rPkA",0x118AAD),TT("rPkB",0x118AB2),"float fHr = GameHour","float fIa = rOrr.GetIsCurrentPackage rPkA","float fIb = rOrr.GetIsCurrentPackage rPkB","ref rPk = rOrr.GetCurrentPackage","float fPr = rOrr.GetCurrentAIProcedure","float fPt = rOrr.GetCurrentAIPackage","float fTa = rOrr.IsTalking",
           "float fXx = rOrr.GetPos X","float fYy = rOrr.GetPos Y","float fZz = rOrr.GetPos Z","float fDi = rOrr.GetDistance player",'float fSt = rOrr.GetVariable "ShootingThugsState"','float fDt = rOrr.GetVariable "DetourStage"',"float fCb = rOrr.IsInCombat","float fWo = rOrr.IsWeaponOut","float fAz = rOrr.GetAngle Z","float fGo = 0","float fMm = GetActiveMenuMode",
           "if fSt < 1","  if fDi > 280","    fGo = 1","    player.SetPos X (fXx - 200 * (dSin fAz))","    player.SetPos Y (fYy - 200 * (dCos fAz))","    player.SetPos Z (fZz + 10)","    player.SetAngle Z fAz","  endif","endif"]
        L+=["if fMm == 1009",'  float fM1 = player.AuxVarGetFlt "*orM"',"  if fTa",'    player.AuxVarSetFlt "*orM" 1',"  elseif fM1 >= 1",'    player.AuxVarSetFlt "*orM" (fM1 + 1)',"    if fM1 >= 15","      fGo = 3","      con_CloseAllMenus","    endif","  endif","endif"]
        L+=["if fPr == 43 && fDt < 3 && fMm < 1 && fDi > 110","  fGo = 4","  player.SetPos X (fXx + 90 * (dSin fAz))","  player.SetPos Y (fYy + 90 * (dCos fAz))","  player.SetPos Z (fZz + 5)","  player.SetAngle Z (fAz + 180)","endif"]
        if far: L+=['float fSeen = player.AuxVarGetFlt "*orT"',"if fDt >= 3 && fSeen < 1 && fMm < 1",'    player.AuxVarSetFlt "*orT" 1',"    fGo = 2","    player.SetPos X (fXx + 1060)","    player.SetPos Y (fYy + 1060)","    player.SetPos Z (fZz + 10)","endif"]
        return q(tag+".O",fn(L+['string_var sOut = sv_Construct "%.6f %.0f %.0f %i %.0f %.0f %.0f %.1f %.1f %.1f %.0f %.0f %.0f %.0f %.0f %.0f %.0f" fHr fIa fIb rPk fPr fPt fTa fXx fYy fZz fDi fSt fDt fCb fWo fGo fMm',"SetFunctionValue sOut"]))
    EARLY=do("clm",['if (rOrr.GetVariable "ShootingThugsState") < 1',"if GetActiveMenuMode","con_CloseAllMenus","endif","endif"],O)
    def J(name,far,n=900):
        s=[fr(200),CLM,fr(200),CLM,c("tgm"),fr(30),c("cow FreesideWorld 0 -2"),fr(500),CLM,fr(30),c("ForceWeather NVWastelandClear 1"),c("set GameHour to 12"),c("SetStage VMS19 10"),fr(30),CLM]
        s+=[ppos((1450,-7400,1040),225),fr(60),do("var",["rOrr.Enable",'rOrr.SetVariable "Hired" 1','rOrr.SetVariable "Conversation" 3','rOrr.SetVariable "OutAndAbout" 1','rOrr.SetVariable "DetourStage" 1'],O),fr(10)]
        s+=[q("ck",fn(O+['float fHi = rOrr.GetVariable "Hired"','float fQr = GetQuestRunning VMS19','float fDd = rOrr.GetDead','string_var sOut = sv_Construct "hired %.0f run %.0f dead %.0f" fHi fQr fDd',"SetFunctionValue sOut"])),
            do("mv",["rOrr.MoveTo player"],O),fr(20),do("mv2",["rOrr.SetPos X 1284","rOrr.SetPos Y (0 - 7588)","rOrr.SetPos Z 1020","rOrr.EvaluatePackage"],O)]
        for i in range(n):
            s+=[smp("run",far),fr(3)]
            if i%75==74: s+=[EARLY,shot(f"o{i:04d}")]
        job(name,"Orris at the ambush: shots, talk and how long he stays (#8343)"+(", the player 1,500 units off after the talk" if far else ""),"none",s)
    J("p56h_orris_near_8343",False); J("p56h_orris_far_8343",True)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    OUT = pathlib.Path(sys.argv[1])
    OUT.mkdir(parents=True, exist_ok=True)
    for part in (water_and_sky, ttw_sky, startcombat, orris):
        part()
