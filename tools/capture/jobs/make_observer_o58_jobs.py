"""Writes the capture jobs of observer batch o58 (2026-12-26 and 27, #10174).

    python tools/capture/jobs/make_observer_o58_jobs.py OUT_FOLDER

Each job is run unattended with tools/capture/capture_run.py (docs/handoff/xnvse-capture.md),
one at a time behind the game locks, on the save nvfairport. Families marked TTW ran in a Tale of
Two Wastelands profile, on a copy of a save in Doc Mitchell's house. What they showed is in the
spec notes, cited by the job's name. One job is not here: p93a_vats_weapon_label_10152 was made
with an older job maker that is not in the repo.

Traps met here:
- a function with more than about 20 arguments to sv_Construct returns nothing: split the reading;
- the laser detonator opens a message box when it is added, and every later picture shows it:
  close menu 1001 after each item;
- a message box stops the clock (Megaton's explosion opens one after 10 to 15 s): close it inside
  the condition of an "until" step, or the step waits for good;
- a Powder Ganger placed by script is not the player's enemy until SetEnemy makes its faction so;
- StartCombat alone makes a fight that proves nothing about who would start one;
- grass hides the foot of a small explosion: set them off in the air, against the sky;
- three runs ended early, each at another kind of step (placing, equipping, disabling an actor):
  no step to avoid is known, so write a job so that what it read before the end still counts;
- pictures fail for a whole run ("StretchBlt failed") when the game's memory is short: three runs
  that loaded a big interior from an outdoor save had 7 MB as their largest free block. Going
  through a small cell with `pcb` before and after the load, one place to a run, gave them;
- the time that counts for a clip is GameHour (120 s to the hour at TimeScale 30), not frames.
"""

import json
import math
import pathlib
import random
import sys

HERE = pathlib.Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent), str(HERE)]

from make_observer_o56_jobs import CLM  # noqa: E402
from make_observer_o57_jobs import (  # noqa: E402
    HEADING, JOBS, NVM, POP, RUNWAY, S0, SPOT, T, TT, G, Line, act, bare, c, do, fn, fr, num, put, q, rm, rq,
    runway, save, shot)

NEUTRAL = "0x00104F07"


# Along the runway: P(a, l) is the point a units ahead of the start and l to the right.
u=(math.sin(math.radians(75)),math.cos(math.radians(75))); r_=(math.sin(math.radians(165)),math.cos(math.radians(165)))
P=lambda a,l:(33182+a*u[0]+l*r_[0],-118183+a*u[1]+l*r_[1])
MK={'A':(0x1644FF,0x1644F3),'B':(0x122B82,0x122B83)}
def at(key,base,a,l,z,az=75): 
    x,y=P(a,l)
    return [do("m",["ref rMk = player.PlaceAtMe rX 1 0 0",'player.AuxVarSetRef "*m85" rMk'],[TT("rX",0x3B)]),fr(4),do("m2",[f"rMk.SetPos X {num(x)}",f"rMk.SetPos Y {num(y)}",f"rMk.SetPos Z {num(z)}",f"rMk.SetAngle Z {az}"],[G("rMk","m85")]),fr(6),do("m3",["ref rNew = rMk.PlaceAtMe rB 1 0 0",f'player.AuxVarSetRef "*{key}" rNew'],[G("rMk","m85"),TT("rB",base)]),fr(5)]

# The Capital Wasteland (TTW)
F3="Fallout3.esm"
def F(v,i): return T(v,"%06X"%i,F3)
P1={"script":"Begin Function { }\nif MenuMode 1001\n  con_CloseAllMenus\nendif\nSetFunctionValue 1\nEnd\n"}
CLM={"script":'Begin Function { }\nif GetActiveMenuMode\n  con_CloseAllMenus\nendif\nSetFunctionValue 1\nEnd\n'}
def sq(l,decl,parts):
    r=[]
    for k,(d,fmt,vs) in enumerate(parts): r.append(q(f"{l}.{'abcdefg'[k]}",fn(decl+d+[f'string_var sOut = sv_Construct "{fmt}" {vs}',"SetFunctionValue sOut"])))
    return r


def thin_smoke():
    """#10052: swamp gas, chimney and ashtray smoke with and without the cloud."""
    def at(x,y,z,h,p): return [do("cam",[f"player.SetPos X {num(x)}",f"player.SetPos Y {num(y)}",f"player.SetPos Z {num(z)}",f"player.SetAngle Z {h}",f"player.SetAngle X {num(p)}"]),fr(60)]
    def tog(ids,on): return do("tog",[("r%d.Enable 0" if on else "r%d.Disable 0")%i for i in range(len(ids))],[TT("r%d"%i,x) for i,x in enumerate(ids)])
    def rd(l): return rq("rd."+l,["GameHour","player.GetPos X","player.GetPos Y","player.GetPos Z","player.GetAngle Z","player.GetAngle X","MenuMode"],[])
    def scene(l,cam,ids):
        s=at(*cam)+[fr(840),rd(l)]
        for i in range(4): s+=[shot(f"{l}.on{i}"),fr(120)]
        s+=[tog(ids,False),fr(240)]
        for i in range(3): s+=[shot(f"{l}.off{i}"),fr(120)]
        s+=[tog(ids,True),fr(900)]
        for i in range(4): s+=[shot(f"{l}.re{i}"),fr(120)]
        return s
    def hour(h): return [c("set TimeScale to 30"),fr(20),do("hh",[f"SetGameHour {h}"]),fr(400),c("set TimeScale to 1")]
    GAS=(0x1699A5,0x1699A6); CH=(0x1400C7,)
    def out(cell): return [c("cow WastelandNV "+cell),fr(700),POP,c("CloseAllMenus"),fr(60),c("fw 000FFC88"),fr(120)]
    s=S0+[c("tgm"),c("tcl"),do("ctl",["DisablePlayerControls 0 0 0 1 0 0 0"]),c("tm"),fr(20)]
    gas=(-47031,-27775,5535,0,12); gas2=(-47031,-27500,5700,0,55); chi=(-75825,69900,6250,0,-15); chi2=(-75825,69950,6850,0,45)
    s+=out("-12 -7")+hour(12)+scene("gas12",gas,GAS)+scene("gasdown12",gas2,GAS)+hour(23)+scene("gas23",gas,GAS)
    s+=out("-19 17")+hour(12)+scene("chim12",chi,CH)+scene("chimdown12",chi2,CH)+hour(23)+scene("chim23",chi,CH)
    s+=[c("coc WestsidePawnShopInterior"),fr(700),POP,do("mig",["r0.Disable 0"],[TT("r0",0xF18BD)]),fr(60)]
    s+=scene("ashN",(-282,890,535,0,8),(0xFADEA,))+scene("ashclose",(-282,925,525,0,5),(0xFADEA,))+scene("ashdown",(-282,935,590,0,50),(0xFADEA,))
    s+=[c("tm"),fr(20)]
    save("p67a_thin_smoke_10052","Swamp gas, chimney and ashtray smoke with and without the cloud (#10052)",s)


def ganger_standing():
    """#10085: what makes a placed Powder Ganger hostile. Nothing did but SetEnemy."""
    L=Line(*SPOT,HEADING)
    BOY=0x43E94; HOST=0x16BA69
    def cloak(k):
        if k=='boy': return [do("ck",["player.AddItem rI 1 1","player.EquipItem rI 0 1"],[TT("rI",BOY)])]
        av={'c75':"player.SetAV Chameleon 75",'c100':"player.SetAV Chameleon 100",'inv':"player.SetAV Invisibility 100"}
        return [do("ck",[av[k]])] if k in av else []
    UN=[c("player.DispelAllSpells"),do("un",["player.SetAV Chameleon 0","player.SetAV Invisibility 0"]),fr(150)]
    def pre(l): return rq("pre."+l,["GameHour","player.GetAV Chameleon","player.GetAV Invisibility","player.IsInCombat","GetPCDetectionState","player.IsSneaking"])
    def sm(l): return rq("s."+l,["GameHour","rA.GetDetectionValue player","rA.GetDetected player","rA.GetLineOfSight player","rA.GetDistance player","rA.GetHeadingAngle player","rA.IsInCombat","rA.IsCombatTarget player","rA.GetIsAlerted","GetPCDetectionState","player.GetAV Chameleon","player.GetAV Invisibility","rA.GetCurrentAIProcedure","rA.IsWeaponOut"],[G("rA","h68")])
    def attrs(): return ["rNew.SetLevel 1","rNew.RemoveFromAllFactions","rNew.SetAV Perception 5","rNew.SetAV Aggression 2","rNew.SetAV Assistance 0","rNew.SetAV Confidence 4","rNew.SetAV Health 5000"]
    F=f"{(HEADING+180)%360:.2f}"
    def pos(o,d): return [f"{o}.SetPos {a} {num(v)}" for a,v in zip("XYZ",L.at(d))]+[f"{o}.SetAngle Z {F}"]
    def make(d,att,ai0):
        """made at a marker at its place, so that it is never near the player"""
        return [do("m1",["ref rMk = player.PlaceAtMe rX 1 0 0",'player.AuxVarSetRef "*m68" rMk'],[TT("rX",0x3B)]),fr(5),
                do("m2",pos("rMk",d),[G("rMk","m68")]),fr(20),
                do("m3",["ref rNew = rMk.PlaceAtMe rB 1 0 0",'player.AuxVarSetRef "*h68" rNew',f"rNew.SetAngle Z {F}"]+(attrs() if att else [])+(["rNew.SetActorsAI 0"] if ai0 else []),[G("rMk","m68"),TT("rB",HOST)]),fr(60)]
    AION=do("ai",["rA.SetActorsAI 1"],[G("rA","h68")])
    def home(): return [do("hm",["SetGameHour 12"]),put("player",L.at(0),L.h),fr(30)]
    def watch(l,n,ev): return [x for _ in range(n) for x in (sm(l),fr(ev-1))]
    START=runway()+[act("player.SetAV Sneak 50"),fr(60)]
    def rel(l): return rq("rel."+l,["rA.GetFactionRelation player","rA.GetAV Aggression","rA.GetDisposition player","rA.GetShouldAttack player","rA.IsInCombat","rA.GetDetected player","rA.GetAV Confidence","rA.GetAV Assistance","GameHour"],[G("rA","h68")])
    def worn(l): return q("worn."+l,fn(["ref rO = player.GetEquippedObject 2","ref rW = player.GetEquippedObject 5","ref rH = player.GetEquippedObject 0",'string_var sOut = sv_Construct "%i %i %i" rO rW rH',"SetFunctionValue sOut"]))
    def plain(d): return [do("m9",["ref rNew = player.PlaceAtMe rB 1 600 0",'player.AuxVarSetRef "*h68" rNew']+pos("rNew",d),[TT("rB",HOST)]),fr(60)]
    s=[c("CloseAllMenus"),c("tgm"),fr(60),POP,worn("start"),act("player.MoveTo {0}",forms=[RUNWAY]),fr(600),POP,c("CloseAllMenus")]
    def set_(l):
        o=[]
        for i in range(2):
            for m,f in(("plain",lambda:plain(500)),("mk",lambda:make(500,False,True)+[AION])):
                o+=home()+f()+[rel(f"{l}.{m}.{i}")]+watch(f"X.{l}-{m}.500.{i}",12,15)+[rel(f"{l}.{m}.{i}.end")]+rm("h68")+[fr(60)]
        return o
    s+=set_("fresh")+[c("killall"),fr(60)]+set_("killall")+[bare(),fr(60),worn("bare")]+set_("bare")+[act("player.AddItem {0} 1 1","player.EquipItem {0} 0 1",forms=["0x000E3778"]),fr(60),worn("rifle")]+set_("rifle")
    save("p68c_is_the_ganger_hostile_10085","What makes the placed Powder Ganger hostile (#10085)",s)


def cloaks():
    """#10085: a cloak before a fight (p68h) and in one (p68i), against a real enemy. p68a to p68g are
    earlier forms: without SetEnemy (a, d), StartCombat alone (b, e), one marker per actor (f, g)."""
    L=Line(*SPOT,HEADING)
    BOY=0x43E94; HOST=0x16BA69
    def cloak(k):
        if k=='boy': return [do("ck",["player.AddItem rI 1 1","player.EquipItem rI 0 1"],[TT("rI",BOY)])]
        av={'c75':"player.SetAV Chameleon 75",'c100':"player.SetAV Chameleon 100",'inv':"player.SetAV Invisibility 100"}
        return [do("ck",[av[k]])] if k in av else []
    UN=[c("player.DispelAllSpells"),do("un",["player.SetAV Chameleon 0","player.SetAV Invisibility 0"]),fr(150)]
    def pre(l): return rq("pre."+l,["GameHour","player.GetAV Chameleon","player.GetAV Invisibility","player.IsInCombat","GetPCDetectionState","player.IsSneaking"])
    def sm(l): return rq("s."+l,["GameHour","rA.GetDetectionValue player","rA.GetDetected player","rA.GetLineOfSight player","rA.GetDistance player","rA.GetHeadingAngle player","rA.IsInCombat","rA.IsCombatTarget player","rA.GetIsAlerted","GetPCDetectionState","player.GetAV Chameleon","player.GetAV Invisibility","rA.GetCurrentAIProcedure","rA.IsWeaponOut"],[G("rA","h68")])
    def attrs2(k): return ([] if k in('P',) else ['rNew.SetAV Aggression 2'] if k=='A' else attrs())
    def attrs(): return ["rNew.SetLevel 1","rNew.RemoveFromAllFactions","rNew.SetAV Perception 5","rNew.SetAV Aggression 2","rNew.SetAV Assistance 0","rNew.SetAV Confidence 4","rNew.SetAV Health 5000"]
    F=f"{(HEADING+180)%360:.2f}"
    def pos(o,d): return [f"{o}.SetPos {a} {num(v)}" for a,v in zip("XYZ",L.at(d))]+[f"{o}.SetAngle Z {F}"]
    MK=[do("m1",["ref rMk = player.PlaceAtMe rX 1 0 0",'player.AuxVarSetRef "*m68" rMk'],[TT("rX",0x3B)]),fr(20)]
    def rm(*k): return [do("rm",["if rA","  rA.StopCombat","  rA.Disable 0","endif"],[G("rA","h68")]),fr(60)]
    def make(d,att,ai0):
        return [do("m2",pos("rMk",d),[G("rMk","m68")]),fr(20),
                do("m3",["ref rNew = rMk.PlaceAtMe rB 1 0 0",'player.AuxVarSetRef "*h68" rNew',f"rNew.SetAngle Z {F}"]+attrs2(att)+(["rNew.SetActorsAI 0"] if ai0 else []),[G("rMk","m68"),TT("rB",HOST)]),fr(60)]
    AION=do("ai",["rA.SetActorsAI 1"],[G("rA","h68")])
    def home(): return [do("hm",["SetGameHour 12"]),put("player",L.at(0),L.h),fr(30)]
    def watch(l,n,ev): return [x for _ in range(n) for x in (sm(l),fr(ev-1))]
    START=runway()+[act("player.SetAV Sneak 50"),fr(60)]
    def rel(l): return rq("rel."+l,["GameHour","rA.GetFactionRelation player","rA.GetAV Aggression","rA.GetDisposition player","rA.GetShouldAttack player"],[G("rA","h68")])
    K=('boy','c75','c100','inv','none')
    def tr(l,k,d,su): return home()+cloak(k)+[fr(150),pre(l)]+make(d,su,True)+[rel(l),AION]+watch(l,28,30)+rm("h68")+UN
    def fight(l,k,d,su):
        s=home()+[pre(l)]+make(d,su,False)+[rel(l)]+watch("a."+l,10,15)
        s+=[do("sc2",["if rA.IsInCombat == 0","  rA.StartCombat player","endif"],[G("rA","h68")])]+watch("b."+l,12,15)
        return s+cloak(k)+watch(l,50,30)+rm("h68")+UN
    A=[(f"{su}.{k}.{d}.{r}",k,d,su) for r in range(6) for d in(500,1500) for su,ks in(('P',K[r%5:]+K[:r%5]),('S',('boy','c75','none') if r%2==0 else ()),('A',('boy','c75') if r%3==0 else ())) for k in ks]
    B=[(f"{su}.{k}.{d}.{r}",k,d,su) for r in range(6) for d in(500,1500) for su,ks in(('P',K[r%5:]+K[:r%5]),('S',('boy','c75') if r%3==0 else ())) for k in ks]
    for nm,T,f,n in(("p68h_cloak_enemy_faction_10085",A,tr,15),("p68i_cloak_mid_fight_10085",B,fight,10)):
        J=[T[i:i+n] for i in range(0,len(T),n)]; print(nm,len(T),len(J))
        for i,j in enumerate(J):
            s=list(START)+[do('en',['SetEnemy rF rP 0 0','SetEnemy rG rP 0 0'],[TT('rF',0x101F42),TT('rG',0x136E0F),TT('rP',0x1B2A4)]),fr(60)]+MK
            for t in j: s+=f(*t)
            save(f"{nm}_{i}","Cloaks before a hostile, by item and by script (#10085)",s+[c("tgm")])


def barter_key():
    """#10010: a key in a merchant's stock."""
    CL=lambda x,y,w=45:[do("cur",[f"SetCursorPos {x} {y}"]),fr(20),c("TapKey 256"),fr(w)]
    def st(l): return [q(f"st.{l}.{n}",fn([TT("rIt",i),TT("rVen",0x172678),f"float fCn = {o}.GetItemCount rIt","SetFunctionValue fCn"])) for n,o,i in(("pl.misc","player",0x90B7F),("pl.key","player",KEY),("ven.misc","rVen",0x90B7F),("ven.key","rVen",KEY),("pl.quest","player",QST),("pl.caps","player",0xF))]+[q(f"st.{l}.menu",fn(["float fMm = GetActiveMenuMode","SetFunctionValue fMm"]))]
    KEY,QST=[int(x,16) for x in ("90B7E", "123054")]
    OPEN=[do("op",["rCl.ShowBarterMenu"],[TT("rCl",0x8CD28)]),fr(90)]
    START=S0+[c("tgm"),c("coc NovacGiftShop"),fr(700),POP,c("CloseAllMenus"),fr(60),do("mv",["player.MoveTo rCl 0 (0 - 90) 0","player.RemoveAllItems"],[TT("rCl",0x8CD28)]),fr(60),
     do("gv",["player.AddItem rCap 100000 1","player.AddItem rQ 1 1","player.AddItem rJ 1 1"],[TT("rCap",0xF),TT("rQ",QST),TT("rJ",0x34057)]),fr(20)]+st("start")
    ADD=[do("ad",["rV.AddItem rM 1 1"],[TT("rV",0x172678),TT("rM",0x90B7F)]),fr(60)]+st("added")
    def pages(l,n): 
        s=[shot(l+".p0")]
        for i in range(n): s+=[do("cur",["SetCursorPos 950 330"])]+[x for _ in range(6) for x in (c("TapKey 208"),fr(8))]+[fr(20),shot(f"{l}.p{i+1}")]
        return s
    EMP=[do("em",["rVen.RemoveAllItems"],[TT("rVen",0x172678)]),fr(30)]
    s=START+EMP+ADD+OPEN+st("open")+[shot("all")]+CL(718,76)+CL(718,76)+[shot("misc")]
    for i in range(1,17): s+=CL(692,388,20)+([shot(f"scroll{i:02d}")] if i%2==0 else [])
    s+=[c("CloseAllMenus"),fr(90)]+OPEN+CL(718,76)+CL(718,76)
    for i in range(7): s+=CL(850,140,25)+[c("TapKey 28"),fr(15),shot(f"buy{i:02d}")]+st(f"buy{i:02d}")
    s+=[shot("deal")]+st("deal")+CL(1006,520,2)+st("accepted0")+[fr(10)]+st("accepted10")+[fr(60),shot("accepted")]+st("accepted")+CL(298,76)+CL(298,76)+[shot("player.misc"),c("CloseAllMenus"),fr(60)]+st("closed")+[fr(60)]+st("later")
    save("p69c_quest_item_bought_10010","The storeroom key listed and bought from Cliff Briscoe (#10010)",s)
    s=START+EMP+[do("adk",["rV.AddItem rM 1 1"],[TT("rV",0x172678),TT("rM",KEY)]),fr(60)]+st("added")+OPEN+[shot("all")]+CL(718,76)+CL(718,76)+[shot("misc")]
    for i in range(1,5): s+=CL(692,388,20)+([shot(f"scroll{i:02d}")] if i%2==0 else [])
    s+=[c("CloseAllMenus"),fr(60)]+st("closed")
    save("p69d_key_in_stock_10010","A key record in Cliff Briscoe's stock (#10010)",s)


def package_interval():
    """#9141: how often an actor out of the loaded area chooses a package."""
    import random; random.seed(71)
    ACT=dict(chet=0x104C79,trudy=0x104C6D,sunny=0x104E85,doc=0x104C0F,cliff=0x8CD28,jeannie=0x8D74C,dusty=0xB8FA6,nash=0xE2882,klamath=0xF83AA,lindsay=0x104A39,alice=0xEC7B8,sal=0x11267A)
    N=list(ACT); GR=[N[i:i+4] for i in range(0,12,4)]
    def rd4(l):
        s=[]
        for g,n in enumerate(GR):
            D=[TT(f"r{k}",ACT[x]) for k,x in enumerate(n)]+["float fH = GameHour"]; v=["fH"]; f="%.5f"
            for k in range(4):
                D+=[f"int iL{k} = r{k}.GetActorProcessingLevel",f"ref rP{k} = r{k}.GetCurrentPackage",f"float fX{k} = r{k}.GetPos X",f"float fY{k} = r{k}.GetPos Y"]; v+=[f"iL{k}",f"rP{k}",f"fX{k}",f"fY{k}"]; f+=" %.0f %i %.0f %.0f"
            s.append(q(f"{l}.g{g}",fn(D+[f'string_var sOut = sv_Construct "{f}" '+" ".join(v),"SetFunctionValue sOut"])))
        return s
    def cells(l): return [q(f"{l}.c{g}",fn([TT(f"r{k}",ACT[x]) for k,x in enumerate(n)]+[y for k in range(4) for y in(f"ref rC{k} = r{k}.GetParentCell",f"ref rW{k} = r{k}.GetParentWorldspace",f"float fZ{k} = r{k}.GetPos Z")]+['string_var sOut = sv_Construct "%i %i %.0f %i %i %.0f %i %i %.0f %i %i %.0f" '+" ".join(f"rC{k} rW{k} fZ{k}" for k in range(4)),"SetFunctionValue sOut"])) for g,n in enumerate(GR)]
    def watch(l,sec,cl=20):
        s=[]
        for i in range(int(sec*2)): s+=rd4(l)+([] if i%cl else cells(l))+[fr(27)]
        return s
    s=rd4("boot")+cells("boot")+S0+[c("tgm"),fr(20)]+rd4("boot2")+cells("boot2")
    s+=[c("cow WastelandNV -17 0"),fr(700),POP,c("CloseAllMenus"),fr(60),do("hh",["SetGameHour 12"])]+watch("t00.h12",40)
    H=[23,10,2,14,22,9,1,13,23,10,3,15,22,9,2,12]
    for i,h in enumerate(H): s+=[do("hh",[f"SetGameHour {h}"])]+watch(f"t{i+1:02d}.h{h}",38+random.random()*22)
    s+=[c("set TimeScale to 600"),fr(10)]+watch("fast",70,4)+[c("set TimeScale to 30"),fr(20),c("tgm")]
    save("p71a_low_process_interval_9141","How often an actor out of the loaded area chooses a package (#9141, #10008, #3052)",s)
    random.seed(71)
    AA=['chet','jeannie','alice','cliff','lindsay']
    def one(l):
        D=["float fH = GameHour"]; v=["fH"]; f="%.5f"
        for k,x in enumerate(AA): D+=[TT(f"r{k}",ACT[x]),f"int iL{k} = r{k}.GetActorProcessingLevel",f"ref rP{k} = r{k}.GetCurrentPackage",f"float fX{k} = r{k}.GetPos X"]; v+=[f"iL{k}",f"rP{k}",f"fX{k}"]; f+=" %.0f %i %.0f"
        return q(l,fn(D+[f'string_var sOut = sv_Construct "{f}" '+" ".join(v),"SetFunctionValue sOut"]))
    s=S0+[c("tgm"),fr(20),c("cow WastelandNV -17 0"),fr(700),POP,c("CloseAllMenus"),fr(60)]
    for i in range(12):
        B=[22,23,20][0 if i%4<2 else i%4-1]
        s+=[do("hh",["SetGameHour 14"]),fr(300),do("hh",[f"SetGameHour {B-0.04-0.03*random.random():.4f}"])]
        for j in range(260): s+=[one(f"x.{i:02d}.{B}"),fr(7)]
    save("p71c_natural_hour_crossing_9141","A package boundary passed at the normal speed of time (#9141)",s+[c("tgm")])
    random.seed(71)
    s=S0+[c("tgm"),fr(20),c("cow WastelandNV -17 0"),fr(700),POP,c("CloseAllMenus"),fr(60)]
    for i,B in enumerate((22,23,22)):
        s+=[do("hh",["SetGameHour 14"]),fr(300),do("hh",[f"SetGameHour {B-0.05:.4f}"])]
        for j in range(300): s+=[one(f"n.{i:02d}.{B}"),fr(29)]
    for ts,sec in ((600,440),(150,300)):
        s+=[c(f"set TimeScale to {ts}"),fr(5)]
        for j in range(int(sec*60/7)): s+=[one(f"f.{ts}.0"),fr(6)]
    s+=[c("set TimeScale to 30"),fr(10),c("tgm")]
    save("p71d_package_interval_long_9141","How often an actor far away looks at its packages, long watch (#9141)",s)


def unseen_actors():
    """#10008, #3052: people of never visited places (TTW)."""
    import random; random.seed(74)
    ACT=dict(shorty=0x28029,red=0x25252,kimba=0x27F3D,timebomb=0x2805B,gob=0x3B3D,moriarty=0x3B3C,roe=0x36F73,moira=0x2D2BC,birch=0x2A2C5,joe=0x36F7D,pappy=0x27FAA)
    ACT['cliffnv']=None
    N=list(ACT); GR=[N[i:i+4] for i in range(0,12,4)]
    def TT(v,i): return T(v,"08CD28") if i is None else T(v,"%06X"%i,F3)
    def rd4(l):
        s=[]
        for g,n in enumerate(GR):
            D=[TT(f"r{k}",ACT[x]) for k,x in enumerate(n)]+["float fH = GameHour"]; v=["fH"]; f="%.5f"
            for k in range(4):
                D+=[f"int iL{k} = r{k}.GetActorProcessingLevel",f"ref rP{k} = r{k}.GetCurrentPackage",f"float fX{k} = r{k}.GetPos X",f"float fY{k} = r{k}.GetPos Y"]; v+=[f"iL{k}",f"rP{k}",f"fX{k}",f"fY{k}"]; f+=" %.0f %i %.0f %.0f"
            s.append(q(f"{l}.g{g}",fn(D+[f'string_var sOut = sv_Construct "{f}" '+" ".join(v),"SetFunctionValue sOut"])))
        return s
    def cells(l): return [q(f"{l}.c{g}",fn([TT(f"r{k}",ACT[x]) for k,x in enumerate(n)]+[y for k in range(4) for y in(f"ref rC{k} = r{k}.GetParentCell",f"ref rW{k} = r{k}.GetParentWorldspace",f"float fZ{k} = r{k}.GetPos Z")]+['string_var sOut = sv_Construct "%i %i %.0f %i %i %.0f %i %i %.0f %i %i %.0f" '+" ".join(f"rC{k} rW{k} fZ{k}" for k in range(4)),"SetFunctionValue sOut"])) for g,n in enumerate(GR)]
    def watch(l,sec,cl=20):
        s=[]
        for i in range(int(sec*2)): s+=[P1]+rd4(l)+([] if i%cl else cells(l))+[fr(26)]
        return s
    s=[P1]+rd4("boot")+cells("boot")+[c("tgm"),fr(20)]+watch("t00.start",60,10)
    for i,h in enumerate([23,10,2,14,22,9,1,13]): s+=[do("hh",[f"SetGameHour {h}"])]+watch(f"t{i+1:02d}.h{h}",38+random.random()*22)
    s+=[c("set TimeScale to 600"),fr(10)]+watch("fast",70,4)+[c("set TimeScale to 30"),fr(20)]
    save("p74a_ttw_unseen_actors_10008","People of never visited Capital Wasteland interiors (#10008, #3052)",s)


def collar():
    """#8275: the bomb collar's count when the player is moved out of a speaker's cell."""
    DM="DeadMoney.esm"
    def Y(v,i): return T(v,"%06X"%i,DM)
    Q=Y("rQ",0x6E93)
    def rd(l,ref): return q("r."+l,fn([Q,Y("rR",ref),"float fH = GameHour",'float fN = GetVariable "iNumRadii" rQ','float fT = GetVariable "fCollarTimer" rQ','float fB = GetVariable "bBoom" rQ','float fI = rR.GetVariable "bInRadius"','float fA = rR.GetVariable "bActive"',"float fD = rR.GetDistance player","ref rC = player.GetParentCell","float fX = player.GetDead","float fM = MenuMode",'string_var sOut = sv_Construct "%.6f %.0f %.2f %.0f %.0f %.0f %.0f %i %.0f %.0f" fH fN fT fB fI fA fD rC fX fM',"SetFunctionValue sOut"]))
    def go(ref,dx=0,dy=0): return do("go",[f"player.MoveTo rR {num(dx)} {num(dy)} 0"],[Y("rR",ref)])
    VAULT=0x344A
    def watch(l,ref,n,ev=30): return [x for _ in range(n) for x in (rd(l,ref),fr(ev-1))]
    def reset(): return [c("set NVDLC01BombCollarQuest.iNumRadii to 0"),c("set NVDLC01BombCollarQuest.bBoom to 0"),c("set NVDLC01BombCollarQuest.fCollarTimer to 10"),fr(10)]
    s=S0+[c("tgm"),c("set NVDLC01Collars to 1"),c("StartQuest NVDLC01BombCollarQuest"),fr(60)]

    R=dict(radio=(0x1331F,'NVDLC01Restaurant',0x1061F,'NVDLC01ClinicMainFloor'),speaker=(0x8BCA,'NVDLC01ClinicMainFloor',0x525E,'NVDLC01Restaurant'))
    def coc(x): return [c("coc "+x)]
    s+=coc('NVDLC01ClinicMainFloor')+[fr(700),POP,c("CloseAllMenus")]+watch("control",0x8BCA,4)
    for k,(ref,cell,far,oth) in R.items():
        for t in range(3):
            L=f"{k}.{t}"
            s+=coc(cell)+[fr(500),POP,go(far),fr(90)]+reset()+watch(L+".far0",ref,3)+[go(ref,60,60),fr(20)]+watch(L+".in",ref,4)
            s+=coc(oth)+[x for _ in range(4) for x in (rd(L+".after",ref),)]+[fr(60),POP]+watch(L+".after",ref,16 if t<2 else 40)
            s+=coc(cell)+[fr(120),POP,go(far),fr(30)]+watch(L+".back",ref,8)
        s+=reset()+watch(k+".ctl0",ref,2)+[go(ref,60,60),fr(20)]+watch(k+".ctlin",ref,4)+[go(far)]+watch(k+".ctlout",ref,8)
    save("p72b_collar_left_in_range_8275","The collar's count when the player is moved out of a speaker's cell (#8275)",s)


def sliver_of_health():
    """#10011: does an actor with less than a point of Health live?"""
    CR=0x1CF9F
    def st(l): return rq("s."+l,["rA.GetAV Health","rA.GetDead","rA.GetPos Z","rA.GetHealthPercentage","rA.IsInCombat"],[G("rA","a73")])
    s=runway()+[fr(60)]
    for nm,b in (("man",0x104F07),("molerat",CR)):
        for i in range(3):
            for left in (0.9,0.5,0.1,0.01,0):
                l=f"{nm}.{left}.{i}"
                s+=[do("mk",["ref rNew = player.PlaceAtMe rB 1 200 0",'player.AuxVarSetRef "*a73" rNew',"rNew.SetAV Aggression 0"],[TT("rB",b)]),fr(50),st(l+".before"),
                   do("dm",["float fHp = rA.GetAV Health",f"float fDm = fHp - {left}","rA.DamageAV Health fDm"],[G("rA","a73")]),st(l+".after"),fr(5),st(l+".after"),fr(180),st(l+".3s")]
                if left in(0.1,0.5) and i==0: s+=[do("fc",["player.SetAngle Z (player.GetAngle Z + player.GetHeadingAngle rA)"],[G("rA","a73")]),fr(30),act("TapControl 22"),fr(120),shot(l+".vats"),act("TapControl 22"),fr(120),shot(l+".left"),fr(1),c("CloseAllMenus"),fr(60)]
                s+=rm("a73")
    save("p73b_sliver_of_health_10011","Does an actor with less than a point of Health live (#10011)",s+[c("tgm")])
    s=runway()+[fr(60)]
    for nm,b in (("man",0x104F07),("molerat",CR)):
        for i in range(3):
            for left in (2,1.5,1.01,1,0.99):
                l=f"{nm}.{left}.{i}"
                s+=[do("mk",["ref rNew = player.PlaceAtMe rB 1 200 0",'player.AuxVarSetRef "*a73" rNew',"rNew.SetAV Aggression 0"],[TT("rB",b)]),fr(50),st(l+".before"),
                   do("dm",["float fHp = rA.GetAV Health",f"float fDm = fHp - {left}","rA.DamageAV Health fDm"],[G("rA","a73")]),st(l+".after"),fr(5),st(l+".after"),fr(180),st(l+".3s")]
                if left in(1.5,) and i==0: s+=[do("fc",["player.SetAngle Z (player.GetAngle Z + player.GetHeadingAngle rA)"],[G("rA","a73")]),fr(30),act("TapControl 22"),fr(120),shot(l+".vats"),act("TapControl 22"),fr(120),shot(l+".left"),fr(1),c("CloseAllMenus"),fr(60)]
                s+=rm("a73")
    save("p73c_sliver_of_health_10011","Does an actor with less than a point of Health live (#10011)",s+[c("tgm")])


def items_on_traps():
    """#10030: loose items dropped on a plate, a bear trap and a tripwire."""
    X,Y,Z=2560,7900,8449          # flat floor of the cell TestTraps
    VA={'plate':(0x47A7F,("armed","justPressed","button")),'wire':(0x290EE,("armed","button","init")),'bear':(0x28666,("justActivated","disarmed","damageVictim"))}
    def mkat(key,base,x,y,z,az=0): return [do("m",["ref rMk = player.PlaceAtMe rX 1 0 0",'player.AuxVarSetRef "*m75" rMk'],[TT("rX",0x3B)]),fr(4),do("m2",[f"rMk.SetPos X {num(x)}",f"rMk.SetPos Y {num(y)}",f"rMk.SetPos Z {num(z)}",f"rMk.SetAngle Z {az}"],[G("rMk","m75")]),fr(6),do("m3",["ref rNew = rMk.PlaceAtMe rB 1 0 0",f'player.AuxVarSetRef "*{key}" rNew'],[G("rMk","m75"),TT("rB",base)])]
    def st(l,k): return rq("s."+l,["GameHour","rI.GetPos Z","rI.GetDistance rT"]+[f'rT.GetVariable "{v}"' for v in VA[k][1]]+["rT.GetPos Z","rI.GetPos X","rI.GetPos Y"],[G("rI","i75"),G("rT","t75")])
    def trial(l,k,item,h):
        s=mkat("t75",VA[k][0],X,Y,Z+(17 if k=='wire' else 1))+[fr(60)]+mkat("i75",item,X,Y,Z+h)
        for _ in range(30): s+=[st(l,k),fr(5)]
        return s+([shot(l)] if l.endswith('.0') else [])+[do("cl",["rI.Disable","rI.MarkForDelete","rT.Disable","rT.MarkForDelete"],[G("rI","i75"),G("rT","t75")]),fr(20)]
    s=S0+[c("tgm"),c("coc TestTraps"),fr(700),POP,c("CloseAllMenus"),fr(60),put("player",(2560,8150,8449),180),do("lk",["player.SetAngle X 20"]),fr(60)]
    IT=dict(mug=0x3406C,fatman=0x432C)
    for t in range(3):
        for k in VA:
            s+=trial(f"{k}.actor.0h.{t}",k,0x1CF9F,2)
            for n,i in IT.items():
                for h in (15,40,100): s+=trial(f"{k}.{n}.{h}h.{t}",k,i,h)
    save("p75a_items_on_traps_10030","A loose item dropped on a plate, a bear trap and a tripwire (#10030)",s+[c("tgm")])
    s=S0+[c("tgm"),c("coc TestTraps"),fr(700),POP,c("CloseAllMenus"),fr(60),put("player",(2560,8150,8449),180),do("lk",["player.SetAngle X 20"]),fr(60)]
    IT=dict(can=int("22104",16),skull=int("3405E",16),knife=0x4334,battery=0x33BC6,gnome=0x5B634)
    for t in range(2):
        for k in VA:
            for n,i in IT.items(): s+=trial(f"{k}.{n}.40h.{t}",k,i,40)
    save("p75b_items_on_traps_by_layer_10030","Light items of three collision layers on the traps (#10030)",s+[c("tgm")])


def temporary_variables():
    """#9324: JIP's named variables over a load in one run. The two jobs run together, in this order."""
    def rd(tag):
        out=[]
        for who in ("*nvfPlay","nvfPlay","*nvfMenu","nvfMenu"):
            k=("star" if who[0]=="*" else "plain")+who.strip("*")[3:]
            L=f"{tag}.{k}."
            out+=[q(L+"flt",fn([f'float fV = player.AuxVarGetFlt "{who}F"','SetFunctionValue fV'])),
                  q(L+"str",fn([f'string_var sV = player.AuxVarGetStr "{who}S"','SetFunctionValue sV'])),
                  q(L+"ref",fn([f'ref rV = player.AuxVarGetRef "{who}R"','string_var sV = "none"','if rV','  sV = GetFormIDString rV','endif','SetFunctionValue sV'])),
                  q(L+"map",fn([f'float fV = player.RefMapGetFlt "{who}M"','SetFunctionValue fV'])),
                  q(L+"smap",fn([f'float fV = AuxStringMapArrayGetFloat "{who}T" "k1"','SetFunctionValue fV']))]
        return out
    S=[fr(200)]+rd("s1menu")
    for who,v in (("*nvfPlay",3),("nvfPlay",4)):
        S+=[do("set",[f'player.AuxVarSetFlt "{who}F" {v}.5',f'player.AuxVarSetStr "{who}S" "abc{v}"',f'player.AuxVarSetRef "{who}R" rB',f'player.RefMapSetFlt "{who}M" {v}.25',f'AuxStringMapArraySetFloat "{who}T" "k1" {v}.75'],[TT("rB",0x104C0C)])]
    S+=[fr(30),q("s2.playtime",fn(["float fV = GameHour","SetFunctionValue fV"]))]+rd("s2set")+[c("set GameHour to 3.33"),fr(30),q("s2.hour",fn(["float fV = GameHour","SetFunctionValue fV"])),fr(900),c("load nvfairport"),fr(3000)]
    save("p80a_temp_vars_before_load_9324","Named variables before a load (#9324)",S)
    save("p80b_temp_vars_after_load_9324","Named variables after a load (#9324)",[fr(200),q("s3.hour",fn(["float fV = GameHour","SetFunctionValue fV"]))]+rd("s3load"))


def quest_list_order():
    """#3199: whose quest list orders a topic (TTW). p81b and p81d gave no answer."""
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
    HQ=[(NVM,0x154234),(NVM,0x116B58)]
    HSET=[do("hs1",["set VStoryEventChipTurnedIn to 1","set VStoryEventSecuritronsUpgraded to 1","set VStoryEventKimballAssassination to 1","set VStoryEventSecuritronsFort to 1"]),
          do("hs2",["set VDialogueMrHouse.EldoradoQuest to 3","set VDialogueMrHouse.DamQuest to 2"]),fr(5),
          q("house.vars",fn(["float f1 = VDialogueMrHouse.EldoradoQuest","float f2 = VDialogueMrHouse.DamQuest","float f3 = VStoryEventKimballAssassination",'string_var sOut = sv_Construct "%.0f %.0f %.0f" f1 f2 f3',"SetFunctionValue sOut"]))]
    def house(): return HSET+[do("sq",["StartQuest rQ"],[F2("rQ",NVM,0x154234)]),fr(60)]+trial("house",0x125BB5,None,HQ,times=3)
    S1=[fr(200),POP,fr(200),POP,c("tgm"),fr(60)]
    save("p81a_house_at_the_dam_ttw_3199","House's line at the dam on TTW's data (#3199)",S1+house())
    HH="HonestHearts.esm"; WQ,DQ=(HH,0xFB64),(HH,0xFB65)
    def facs(*fs): return [do("fx",[f"rA.AddToFaction rF{i} 0" for i in range(len(fs))],[G("rA","g57")]+[F2(f"rF{i}",HH,f) for i,f in enumerate(fs)]),fr(10),
        q("facs",fn([G("rA","g57")]+[F2(f"rF{i}",HH,f) for i,f in enumerate(fs)]+[f"float f{i} = rA.GetInFaction rF{i}" for i in range(len(fs))]+['string_var sOut = sv_Construct "'+" ".join(["%.0f"]*len(fs))+'" '+" ".join(f"f{i}" for i in range(len(fs))),"SetFunctionValue sOut"]))]
    s=list(S1)
    for n,f,t in (("white",(0xF675,0xA4A2),1),("dead",(0xF675,0xA926),2),("both",(0xF675,0xA4A2,0xA926),3),("both2",(0xF675,0xA926,0xA4A2),3)):
        s+=trial(n,NEU,None,[WQ,DQ],times=t,setup=facs(*f))
    save("p81b_first_or_last_list_ttw_3199","Whose quest list counts, two tribes' lines (#3199)",s)
    def tribes():
        IN={"white":(HH,0x11970),"dead1":(HH,0x108C1),"dead2":(HH,0x108C2),"dead3":(HH,0x108C3),"greet":(NVM,0xC8)}
        s=list(S1)
        for k,(p,f) in IN.items():
            s+=[do("h_"+k,["SetOnDialogTopicEventHandler (Begin Function {ref rFm}",f'  player.AuxVarSetFlt "*n_{k}" ((player.AuxVarGetFlt "*n_{k}") + 1)',"End) 1 rI"],[F2("rI",p,f)])]
        def cnt(l): return [q("n."+l,fn([f'float f{i} = player.AuxVarGetFlt "*n_{k}"' for i,k in enumerate(IN)]+['string_var sOut = sv_Construct "white %.0f dead %.0f %.0f %.0f greeting %.0f" '+" ".join(f"f{i}" for i in range(5)),"SetFunctionValue sOut"]))]
        s+=cnt("start")
        for n,f,t in (("white",(0xF675,0xA4A2),2),("dead",(0xF675,0xA926),2),("both",(0xF675,0xA4A2,0xA926),4),("both2",(0xF675,0xA926,0xA4A2),4)):
            for i in range(t): s+=trial(f"{n}.{i}",NEU,None,[WQ,DQ],times=1,setup=facs(*f),shots=((60,"a"),))+cnt(f"{n}.{i}")
        save("p81d_first_or_last_list_by_line_3199","Whose quest list counts, two tribes' lines, by the line spoken (#3199)",s)
    tribes()
    PRI=0; REF=0x3846; BS="BrokenSteel.esm"; WQ0,WQ3,BIG=(BS,0x3853),(BS,0x4C75),(BS,0x382D)
    INF=[0x71D9,0x3804,0x3805,0x3806,0x3807,0x9533,0x3808,0x3809,0x380A,0x380B,0x380C]
    s=list(S1)
    for f in INF: s+=[do(f"h_{f:X}",["SetOnDialogTopicEventHandler (Begin Function {ref rFm}",f'  player.AuxVarSetFlt "*n_{f:X}" ((player.AuxVarGetFlt "*n_{f:X}") + 1)',"End) 1 rI"],[F2("rI",BS,f)])]
    def cnt(l):
        r=[]
        for k,part in enumerate((INF[:6],INF[6:])):
            r+=[q(f"n{k}."+l,fn([f'float f{i} = player.AuxVarGetFlt "*n_{f:X}"' for i,f in enumerate(part)]+['string_var sOut = sv_Construct "'+" ".join(f"{f:X}:%.0f" for f in part)+'" '+" ".join(f"f{i}" for i in range(len(part))),"SetFunctionValue sOut"]))]
        return r
    def qst(l): return [q("q."+l,fn([G("rA","g57"),F2("rQ0",*WQ0),F2("rQ3",*WQ3),F2("rB",*BIG)]+["int a = GetQuestRunning rQ0","int b = GetStage rQ0","float cc = GetQuestPriority rQ0" if PRI else "float cc = -1","int d = GetQuestRunning rQ3","int ee = GetStage rQ3","float f = GetQuestPriority rQ3" if PRI else "float f = -1","int g = rA.GetIsID rB","int hh = rA.GetTalkedToPC","float dd = GameDaysPassed",'string_var sOut = sv_Construct "WQ run %.0f stage %.0f prio %.0f | WQ03 run %.0f stage %.0f prio %.0f | isBigsley %.0f talked %.0f day %.3f" a b cc d ee f g hh dd',"SetFunctionValue sOut"]))]
    def talk(l):
        A=G("rA","g57")
        s=qst(l)+cnt(l+".pre")+[do("sc1",["rA.StartConversation player GREETING"],[A]),fr(25),do("sc2",["if (MenuMode 1009) == 0","  rA.StartConversation player rT","endif"],[A,F2("rT",NVM,0xC8)]),fr(45),shot(l)]+cnt(l+".post")+[fr(120),CLM,fr(60),CLM,fr(200)]
        return s
    day=lambda:[c("set TimeScale to 3000"),fr(2100),c("set TimeScale to 30"),fr(120),CLM]
    def bring(copy):
        if copy: x=[do("mk",["ref rNew = player.PlaceAtMe rB 1 90 0",'player.AuxVarSetRef "*g57" rNew'],[F2("rB",*BIG)])]
        else: x=[do("mk",["rB.Enable","rB.MoveTo player 0 90 0",'player.AuxVarSetRef "*g57" rB'],[F2("rB",BS,REF)])]
        return x+[fr(60),do("fa",["rA.RemoveFromAllFactions","rA.SetAV Aggression 0","rA.StopCombat"],[G("rA","g57")]),fr(120)]
    near=lambda:[do("nr",["rA.MoveTo player 0 90 0"],[G("rA","g57")]),fr(120)]
    s+=[do("st",["StartQuest rQ0","SetStage rQ3 10"],[F2("rQ0",*WQ0),F2("rQ3",*WQ3)]),fr(120)]+bring(True)
    for t in ("copy.d0.1","copy.d0.2","copy.d0.3"): s+=talk(t)
    s+=day()+near()+talk("copy.d1.1")+talk("copy.d1.2")+day()+near()+talk("copy.d2.1")
    s+=[do("stp",["StopQuest rQ0"],[F2("rQ0",*WQ0)]),fr(60)]+talk("copy.nowq.1")+talk("copy.nowq.2")+day()+near()+talk("copy.nowq.d3")
    s+=[do("sta",["StartQuest rQ0"],[F2("rQ0",*WQ0)]),fr(60)]+day()+near()+talk("copy.again.d4")+[do("off",["rA.Disable"],[G("rA","g57")]),fr(60)]
    s+=bring(False)+talk("ref.1")+talk("ref.2")
    s+=[do("stp",["StopQuest rQ0"],[F2("rQ0",*WQ0)]),fr(60)]+talk("ref.nowq")
    save("p81e_bigsley_opening_line_3199","Bigsley's opening line with both water quests running (TTW, #3199)",s)


def dad_and_the_bridge():
    """#10114: Dad after MQ05 10, and Rivet City's bridge (TTW)."""
    def dad(l):
        D=[F("rD",0x19D09)]
        return sq(l,D,[(["ref rPkg = rD.GetCurrentPackage","float fHr = GameHour"],"%.4f pkg %i","fHr rPkg"),
          (["float fX = rD.GetPos X","float fY = rD.GetPos Y","float fZ = rD.GetPos Z","float fE = rD.GetDistance player"],"pos %.0f %.0f %.0f dist %.0f","fX fY fZ fE"),
          (["int iS = rD.GetSitting","int iMo = rD.IsMoving","int iMe = GetActiveMenuMode","int iLv = player.GetLevel"],"sit %.0f mov %.0f menu %.0f plvl %.0f","iS iMo iMe iLv"),
          ([F("rM4",0x14E8A),F("rM5",0x14E8B),"int iA = GetStage rM4","int iB = GetStage rM5"],"mq4 %.0f mq5 %.0f","iA iB"),
          (["int iL = rD.GetActorProcessingLevel"],"lvl %.0f","iL"),(["ref rCel = rD.GetParentCell"],"cell %i","rCel"),(["ref rCeP = player.GetParentCell"],"pc %i","rCeP")])
    def w(l,sec): return [x for i in range(sec) for x in ([P1]+dad(f"{l}.{i:03d}")+[fr(52)])]
    def follow(l,n): 
        s=[]
        for k in range(n): s+=[CLM,do("fo",["if rD.GetDistance player > 600","  player.MoveTo rD 0 -150 0","endif"],[F("rD",0x19D09)])]+w(f"{l}{k}",15)
        return s
    s=[do("xp",["SetNumericGameSetting iXPBase 10000000","SetNumericGameSetting iXPBumpBase 10000000"]),P1,fr(200),P1,c("tgm"),do("gl",["set bInDCWasteland to 1"]),
       do("q4",["StartQuest rM4","SetStage rM4 10","SetStage rM4 70","SetStage rM4 75","rD.Enable"],[F("rM4",0x14E8A),F("rD",0x19D09)]),fr(60),
       do("mv",["player.MoveTo rD 0 -250 0"],[F("rD",0x19D09)]),fr(300),CLM]+dad("arr")+w("pod",40)+[CLM,shot("dad_before"),
       do("esc",["SetStage rM4 200"],[F("rM4",0x14E8A)]),do("esc2",["set MQ05.dadescort to 1"]),do("esc3",["rD.EvaluatePackage"],[F("rD",0x19D09)]),fr(30),
       q("escvar",fn([F("rI",0x594CE),"float fV = MQ05.dadescort","float fB = rI.GetDisabled","SetFunctionValue fV"]))]+w("stay",60)+[shot("dad_60s")]+w("stay2",60)+[shot("dad_120s")]+follow("fol",10)+[shot("dad_end")]
    save("p82a_dad_leaves_the_pod_10114","Dad after MQ05 10, bridge never extended (#10114)",s)
    def br(l): return sq(l,[F("rI",0x594CE)],[(["float fD = player.GetDistance rI","float fV = GetStage MQ05","float fH = GameHour"],"%.4f dist %.0f mq5 %.0f","fH fD fV"),(["int iO = rI.GetOpenState"],"open %.0f","iO"),(["int iA = rI.IsAnimPlaying"],"anim %.0f","iA")])
    s=[do("xp",["SetNumericGameSetting iXPBase 10000000","SetNumericGameSetting iXPBumpBase 10000000"]),P1,fr(200),P1,c("tgm"),do("gl",["set bInDCWasteland to 1"]),do("m",["player.MoveTo rI 0 -250 0"],[F("rI",0x634CC)]),fr(500)]+[P1,fr(30)]*8+[do("lk",["player.SetAngle Z 154","player.SetAngle X -8"]),fr(60)]+br("br.before")+[CLM,shot("bridge_before"),do("s5",["SetStage rM5 10"],[F("rM5",0x14E8B)])]
    for i in range(40): s+=[P1,fr(55)]+br(f"br.{i:02d}")+([CLM,shot(f"bridge_{i:02d}")] if i in(5,20,39) else [])
    save("p82b_rivet_city_bridge_10114","The bridge after MQ05 10 (#10114)",s)


def megaton():
    """#10059: Megaton's explosion from Tenpenny Tower's balcony (TTW). The pictures were taken from
    outside the game at the logged seconds: a message box stops the job's own."""
    UN=lambda t:{"until":fn(["if MenuMode 1001","  con_CloseAllMenus","endif",f'float fT = ((GameHour - (player.AuxVarGetFlt "*nk")) * 120)',f"int iOk = fT >= {t}","SetFunctionValue iOk"]),"max_frames":400000}
    TM='float fT = ((GameHour - (player.AuxVarGetFlt "*nk")) * 120)'
    TI=lambda l:sq(l,[TM],[(["float fH = GameHour"],"t %.2f hour %.3f","fT fH"),(["ref rWth = GetCurrentWeather"],"t %.2f weather %i","fT rWth"),(["float fPc = GetCurrentWeatherPercent"],"t %.2f wpc %.2f","fT fPc"),(["float fX = player.GetPos X","float fY = player.GetPos Y","float fZ = player.GetPos Z","float fA = player.GetAngle Z","float fP = player.GetAngle X"],"pos %.0f %.0f %.0f ang %.1f %.1f","fX fY fZ fA fP")])
    PLC=do("pl",["player.SetPos X -62730","player.SetPos Y -66687","player.SetPos Z 17706","player.SetAngle Z 56","player.SetAngle X -1"])
    s=[do("xp",["SetNumericGameSetting iXPBase 10000000","SetNumericGameSetting iXPBumpBase 10000000"]),P1,fr(200),P1,c("tgm"),c("set TimeScale to 30"),c("set GameHour to 11.5"),fr(200),do("m",["player.MoveTo rI"],[F("rI",0x1E95D)]),fr(500)]+[P1,fr(60)]*15+[*TI("arrived"),do("fp",["DisablePlayerControls 0 0 0 1 0 0 0"]),c("tcl"),fr(60),PLC,fr(300),*TI("placed"),fr(300),PLC,CLM,c("tm"),fr(60),*TI("before"),fr(90)]
    for tag,fov in (("d",None),("z",20)):
        if fov: s+=[c(f"fov {fov}"),fr(300),PLC,fr(30),P1,fr(30),*TI("zbefore"),fr(90)]
        s+=[do("t0",['player.AuxVarSetFlt "*nk" GameHour',"rM.PlaceAtMe rE 1"],[F("rM",0x1E6FA),T("rE","01E6FB","FalloutNV.esm")])]
        for t in (3,9,15,30,45): s+=[P1,UN(t),*TI(f"{tag}.{t}"),P1,fr(40)]
        s+=[UN(100)]
    s+=[c("tm")]
    save("p83a_megaton_from_the_balcony_10059","Megaton's explosion from Tenpenny Tower (#10059)",s)


def impact_dust():
    """#10052: dust with the sword's impact set and the pistol's."""
    START=[fr(200),CLM]*2
    def clk(l): return q(l+".t",fn(["float fHr = GameHour",'string_var sOut = sv_Construct "%.6f" fHr',"SetFunctionValue sOut"]))
    def at(h,p): return do("at",["SetGameHour 12","player.SetPos X (0 - 67900)","player.SetPos Y 1400",f"player.SetAngle Z {h}",f"player.SetAngle X {p}"])
    def gun(w,a): return [do("gun",["player.AddItem rW 1 1","player.AddItem rA 50 1","player.EquipItem rW 0 1"],[TT("rW",w),TT("rA",a)]),fr(150),do("out",["player.SetWeaponOut 1"]),fr(240),CLM,fr(30)]
    def burst(l,n,gap=0,speed=0.1):
        s=[c(f"sgtm {speed}"),fr(10),clk(l+"_000"),shot(l+"_000"),do("fire",["TapControl 4"])]
        for i in range(1,n): s+=([fr(gap)] if gap else [])+[clk(f"{l}_{i:03d}"),shot(f"{l}_{i:03d}")]
        return s+[c("sgtm 1"),fr(500)]
    s=START+[c("tgm"),fr(20),c("cow WastelandNV -17 0"),fr(600),CLM,c("ForceWeather NVWastelandClear 1"),fr(30),do("ps",["player.SetPos X (0 - 67900)","player.SetPos Y 1400","player.SetPos Z 8500"]),fr(240),c("killall"),fr(60)]

    def iset(l,f): return [do("iset",["SetImpactDataSet rW rS"],[TT("rW",0x434F),TT("rS",f)]),q(l+".set",fn([TT("rW",0x434F),TT("rI",0x1E37D),TT("rJ",0x56D0D),"ref rS = GetImpactDataSet rW","float fA = GetImpactDataTrait rI 0","float fB = GetImpactDataTrait rJ 0",'string_var sOut = sv_Construct "%i %.3f %.3f" rS fA fB',"SetFunctionValue sOut"]))]
    def dur(v): return do("dur",[f"SetImpactDataTraitNumeric rI 0 {v}"],[TT("rI",0x1E37D)])
    s+=gun(0x434F,0x4241)+[c("tm"),fr(10),c("fov 40"),fr(20)]
    for k in range(3):
        for tag,f in (("pis",0x19083),("swd",0x56D0E)): s+=iset(f"{tag}{k}",f)+[at(60,22),fr(90)]+burst(f"{tag}{k}",110,1)
    s+=iset("back",0x19083)+[dur("1.0")]+iset("long",0x19083)
    for k in range(2): s+=[at(60,22),fr(90)]+burst(f"lng{k}",150,1)
    s+=[dur("0.25")]+iset("end",0x19083)
    s+=[do("ar",["player.AddItem rB 1 1","player.EquipItem rB 0 1"],[TT("rB",0x13316D)]),fr(150),do("out",["player.SetWeaponOut 1"]),fr(240),CLM]
    for p in (45,75):
        for k in range(2): s+=[at(60,p),fr(90)]+burst(f"prd{p}_{k}",150,2,0.2)
    s+=[c("tm")]
    save("p84a_sword_impact_dust_10052","Dust with the sword's impact set and the pistol's (#10052)",s)


def obstacle():
    """#9535: what a parked vertibird cuts from the navmesh, and whether its wreck does."""
    def goal(k,a,l):
        x,y=P(a,l); return [do("g",["rT.MoveTo player"],[TT("rT",MK[k][1])]),fr(6),do("g2",[f"rT.SetPos X {num(x)}",f"rT.SetPos Y {num(y)}","rT.SetPos Z 6060"],[TT("rT",MK[k][1])]),fr(4),q("goal",fn([TT("rT",MK[k][1]),"float fX = rT.GetPos X","float fY = rT.GetPos Y",'string_var sOut = sv_Construct "%.0f %.0f" fX fY',"SetFunctionValue sOut"]))]
    def smpl(l,ks): return [q(f"s.{l}.{k}",fn([G("rA","w"+k),"ref rPk = rA.GetCurrentPackage","float fH = GameHour","float fX = rA.GetPos X","float fY = rA.GetPos Y","float fZ = rA.GetPos Z","int iT = rA.GetCurrentAIPackage","int iM = rA.IsMoving",'string_var sOut = sv_Construct "%.6f %.1f %.1f %.1f %.0f %.0f %i" fH fX fY fZ iT iM rPk',"SetFunctionValue sOut"])) for k in ks]
    MADE=set()
    def ready(k,ln):
        if k not in MADE:
            MADE.add(k); return at("w"+k,0x104F07,0,ln,6062)+[do("fa",["rA.RemoveFromAllFactions","rA.SetAV Aggression 0","rA.SetAV Confidence 4"],[G("rA","w"+k)])]
        x,y=P(0,ln); return [do("bk",[f"rA.SetPos X {num(x)}",f"rA.SetPos Y {num(y)}","rA.SetPos Z 6062","rA.SetAngle Z 75"],[G("rA","w"+k)]),fr(4)]
    def run(l,plan,n=110):   # plan: {'A':(lane,goal_a,goal_l)}
        s=[]
        for k,(ln,ga,gl) in plan.items(): s+=goal(k,ga,gl)+ready(k,ln)
        s+=[fr(50)]+[do("pk",["rA.AddScriptPackage rP"],[G("rA","w"+k),TT("rP",MK[k][0])]) for k in plan]
        for i in range(n): s+=smpl(l,plan)+[fr(10)]+([shot(l)] if i==n//3 else [])
        return s+[do("cl",["rA.RemoveScriptPackage rP"],[G("rA","w"+k),TT("rP",MK[k][0])]) for k in plan]+[fr(40)]+[do("aw",["rA.SetRestrained 0"],[G("rA","w"+k)]) for k in plan]
    def vs(l): return [q("v."+l,fn([G("rV","v85"),"float fS = rV.GetDestructionStage","float fD = rV.GetDisabled","float fZ = rV.GetPos Z","float fA = rV.GetAngle Z",'string_var sOut = sv_Construct "stage %.0f disabled %.0f z %.0f ang %.0f" fS fD fZ fA',"SetFunctionValue sOut"]))]
    def cond(l,mid=True,veh=True):
        s=(vs(l) if veh else [])+run(l+".p",{'A':(500,4500,500),'B':(0,4500,0)})+run(l+".q",{'A':(-500,4500,-500),'B':(700,4500,700)})
        return s+(run(l+".m",{'A':(0,2250,0)},80) if mid else [])
    px,py=P(1100,1000)
    s=runway()+[fr(60),put("player",(px,py,6062),0),do("lk",["player.SetAngle Z 20","player.SetAngle X 0"]),fr(60)]
    s+=cond("none",veh=False)
    s+=at("v85",0xAC3AE,2250,0,6056)+[fr(400),shot("vertibird")]+cond("placed")
    s+=[do("off",["rV.Disable"],[G("rV","v85")]),fr(200),do("on",["rV.Enable"],[G("rV","v85")]),fr(400)]+cond("cycled")
    s+=[do("dmg",["rV.DamageObject 700"],[G("rV","v85")]),fr(600)]+vs("hit")+[do("dmg",["rV.DamageObject 5000"],[G("rV","v85")]),fr(900),shot("wreck")]+cond("wreck")
    s+=[do("off",["rV.Disable"],[G("rV","v85")]),fr(400)]+cond("gone",mid=False)
    save("p85a_obstacle_cut_9535","What a parked vertibird cuts from the navmesh (#9535)",s+[c("tgm")])
    MADE.clear()
    px,py=P(1500,4000)
    def one(l): return vs(l)+run(l+".p",{'B':(0,4500,0)},100)
    s=runway()+[fr(60),put("player",(px,py,6062),0),do("lk",["player.SetAngle Z -5","player.SetAngle X 0"]),fr(60)]
    s+=run("none.p",{'B':(0,4500,0)},100)
    s+=at("v85",0xAC3AE,2250,0,6056)+[fr(400)]+one("whole")
    s+=[do("off",["rV.Disable"],[G("rV","v85")]),fr(400)]+one("gone")
    s+=[do("on",["rV.Enable"],[G("rV","v85")]),fr(400)]+one("back")
    for k in range(4): s+=[do("dmg",["rV.DamageObject 100"],[G("rV","v85")]),fr(200)]+vs(f"hit{k}")
    s+=[shot("hit")]+[fr(900)]+[shot("wreck")]+one("wreck")
    save("p85b_obstacle_wreck_9535","Does a destroyed or disabled vertibird still cut (#9535)",s+[c("tgm")])


def pipboy_light():
    """#8950: the Pip-Boy light without a Pip-Boy, and with its controls locked."""
    PB=0x15038
    def L(l): return [q("L."+l,fn([TT("rPb",PB),"float fL = TogglePipBoyLight","float fE = player.GetEquipped rPb","float fM = GetActiveMenuMode","float fC = player.GetItemCount rPb",'string_var sOut = sv_Construct "light %.0f worn %.0f menu %.0f has %.0f" fL fE fM fC',"SetFunctionValue sOut"]))]
    def hold(l,s=2): 
        return L(l+".before")+[do("hk",["int iK = GetControl 14","HoldKey iK"]),fr(int(60*s))]+L(l+".held")+[do("rk",["int iK = GetControl 14","ReleaseKey iK"]),fr(30)]+L(l+".after")+[c("CloseAllMenus"),fr(60),shot(l)]
    OFF=[act("TogglePipBoyLight 0"),fr(60)]; ON=[act("TogglePipBoyLight 1"),fr(60)]
    def eq(v,k=PB): return [do("eq",[f"player.{v} rPb"+(" 0 1" if v=="EquipItem" else "")],[TT("rPb",k)]),fr(120)]
    LK=lambda v:[act(("DisablePlayerControls 0 1 0 0 0 0 0") if v else "EnablePlayerControls 1 1 1 1 1 1 1"),fr(60)]
    s=runway(h=23)+[fr(60),do("lk",["player.SetAngle X 25"])]+LK(0)+OFF
    base=list(s)
    for r in range(3):
        t=lambda n:f"{n}.{r}"
        s+=eq("EquipItem")+hold(t("worn_on"))+hold(t("worn_off"))+OFF
        s+=eq("UnequipItem")+hold(t("bare_key"))+OFF+L(t("bare_script0"))+ON+L(t("bare_script1"))+[shot(t("bare_script"))]+hold(t("bare_after_script"))+OFF
        s+=eq("EquipItem")+ON+L(t("lit"))+[shot(t("lit"))]+eq("UnequipItem")+L(t("lit_taken_off"))+[shot(t("lit_taken_off"))]+hold(t("lit_taken_off_key"))+OFF
        s+=LK(1)+hold(t("bare_locked"))+OFF+eq("EquipItem")+hold(t("worn_locked"))+OFF+LK(0)
    save("p86a_pipboy_light_without_a_pipboy_8950","The Pip-Boy light with no Pip-Boy worn, and with its controls locked (#8950)",s+[c("tgm")])
    s=list(base)
    s+=L("start")+LK(1)+hold("worn_locked")+OFF+LK(0)+ON+L("lit")+[shot("lit")]
    s+=eq("UnequipItem")+L("lit_taken_off")+[shot("lit_taken_off")]+hold("lit_taken_off_key")+OFF
    s+=LK(1)+hold("bare_locked")+OFF+LK(0)
    s+=[do("ri",["player.RemoveItem rPb 1 1"],[TT("rPb",PB)]),fr(120)]+L("gone")+hold("gone_key")+hold("gone_key2")+OFF+L("gone_script0")+ON+L("gone_script1")+[shot("gone_script1")]+OFF+LK(1)+hold("gone_locked")+LK(0)
    save("p86b_pipboy_light_without_a_pipboy_8950","The Pip-Boy light with the Pip-Boy taken off, then gone (#8950)",s+[c("tgm")])


def end_idle():
    """#9506: a package's end idle, then another package; Dad's death scene (TTW)."""
    def mv(ref,a,l):
        x,y=P(a,l); return [do("g",["rT.MoveTo player"],[TT("rT",ref)]),fr(6),do("g2",[f"rT.SetPos X {num(x)}",f"rT.SetPos Y {num(y)}","rT.SetPos Z 6060"],[TT("rT",ref)]),fr(4)]
    PK={"wave":(0x127465,0x127463),"point":(0x127A67,0x127A59)}
    def smp1(l): return [q("s."+l,fn([G("rA","w1"),"ref rPk = rA.GetCurrentPackage","float fH = GameHour","float fX = rA.GetPos X","float fY = rA.GetPos Y","int iT = rA.GetCurrentAIPackage","int iI = rA.IsIdlePlaying","int iM = rA.IsMoving",'string_var sOut = sv_Construct "%.6f %.1f %.1f %.0f %.0f %.0f %i" fH fX fY iT iI iM rPk',"SetFunctionValue sOut"]))]
    s=runway()+[fr(60)]; px,py=P(300,500); s+=[put("player",(px,py,6062),345),fr(30)]
    base=list(s)
    for r in range(3):
      for n,(pk,mk_) in PK.items():
        for mc in (1,0):
            l=f"{n}.mc{mc}.{r}"
            s+=mv(0x146951,0,0)+mv(mk_,600,0)+[do("fl",[f"SetPackageFlag rP 2 {mc}"],[TT("rP",pk)]),q("flag."+l,fn([TT("rP",pk),"float fF = GetPackageFlag rP 2","SetFunctionValue fF"]))]
            s+=at("w1",0x146AE8,250,0,6062)+[do("fa",["rA.RemoveFromAllFactions","rA.SetAV Aggression 0","rA.SetAV Confidence 4"],[G("rA","w1")]),fr(120),do("pk",["rA.AddScriptPackage rP"],[G("rA","w1"),TT("rP",pk)])]
            for i in range(190): s+=smp1(l)+[fr(5)]+([shot(l)] if i==60 and r==0 else [])
            s+=[do("cl",["rA.Disable"],[G("rA","w1")]),fr(20)]
        s+=[do("fl",["SetPackageFlag rP 2 1"],[TT("rP",pk)])]
    save("p87a_package_end_idle_then_walk_9506","A package's end idle, then the actor's own package walks them off (#9506)",s+[c("tgm")])
    s=list(base)
    for r in range(2):
      for how in ("next","drop"):
        for mc in (1,0):
            l=f"{how}.mc{mc}.{r}"; pk,m1=PK["wave"]; p2,m2=PK["point"]
            s+=mv(0x146951,0,0)+mv(m1,600,0)+mv(m2,1300,0)+[do("fl",[f"SetPackageFlag rP 2 {mc}"],[TT("rP",pk)]),q("flag."+l,fn([TT("rP",pk),"float fF = GetPackageFlag rP 2","SetFunctionValue fF"]))]
            s+=at("w1",0x146AE8,250,0,6062)+[do("fa",["rA.RemoveFromAllFactions","rA.SetAV Aggression 0","rA.SetAV Confidence 4"],[G("rA","w1")]),fr(120),do("pk",["rA.AddScriptPackage rP"],[G("rA","w1"),TT("rP",pk)])]
            for i in range(120):
                s+=smp1(l)+[fr(5)]
                if i==40: s+=[do("sw",["rA.AddScriptPackage rP"] if how=="next" else ["rA.RemoveScriptPackage"],[G("rA","w1"),TT("rP",p2)]),q("sw."+l,fn(["float fH = GameHour",'string_var sOut = sv_Construct "%.6f" fH',"SetFunctionValue sOut"]))]
            s+=[do("rs",["rA.RemoveScriptPackage"],[G("rA","w1")]),fr(60),do("cl",["rA.Disable"],[G("rA","w1")]),fr(90)]
    s+=[do("fl",["SetPackageFlag rP 2 1"],[TT("rP",PK["wave"][0])])]
    save("p87c_next_package_during_the_end_idle_9506","A new package while the end idle plays (#9506)",s+[c("tgm")])
    def dd(l):
        D=[F("rD",0x19D09)]; r=[]
        for k,d,f,v in (("a",["ref rPkg = rD.GetCurrentPackage","float fH = GameHour","float fX = rD.GetPos X","float fY = rD.GetPos Y","float fZ = rD.GetPos Z"],"%.6f pos %.0f %.0f %.0f pkg %i","fH fX fY fZ rPkg"),("b",["int iT = rD.GetCurrentAIPackage","int iI = rD.IsIdlePlaying","int iM = rD.IsMoving"],"type %.0f idle %.0f mov %.0f","iT iI iM"),("c",["int iD = rD.GetDead"],"dead %.0f","iD"),("e",['float fV = rD.GetVariable "deathtrigger"'],"trig %.0f","fV")):
            r.append(q(f"d.{l}.{k}",fn(D+d+[f'string_var sOut = sv_Construct "{f}" {v}',"SetFunctionValue sOut"])))
        return r
    s=[P1,fr(200),P1,c("tgm"),do("mk",["rD.Enable","SetEssential rB 0","rD.MoveTo rM -120 0 0"],[F("rD",0x19D09),F("rB",0x19A1F),F("rM",0x9DF4A)]),fr(60),do("mv",["player.MoveTo rM 0 -350 0"],[F("rM",0x9DF4A)]),fr(500)]+[P1,fr(30)]*4+[do("fc",["float fA = player.GetAngle Z + (player.GetHeadingAngle rD)","player.SetAngle Z fA","player.SetAngle X 5"],[F("rD",0x19D09)]),fr(60),CLM]+dd("before")+[shot("dad_before"),do("go",["set MQ05.deathscene to 1"]),do("pi",["rD.PlayIdle LooseMtHtHeadA"],[F("rD",0x19D09)])]
    for i in range(300): s+=([P1] if i%15==0 else [])+dd("run")+[fr(5)]+([CLM,shot(f"dad_{i:03d}")] if i in(15,45,75,105,150,200,250,299) else [])
    save("p87b_dads_death_scene_9506","Dad's end idle in the overload scene (TTW, #9506)",s)


def response_pause():
    """#9017: the time between the responses of one line."""
    LN=[("doc4",0x104C0C,0x10748C),("doc3",0x104C0C,0x10748D),("sunny3",0x104E84,0x1055D3),("sunny5",0x104E84,0x104E5F),("davison6",0x7F8E1,0x7EA82)]
    def t(l,k): return [q("t."+l,fn([G("rA",k),"float fT = GetTimePlayed 0","float fH = GameHour",'string_var sTx = GetUIString "DialogMenu/NOGLOW_BRANCH/DM_SpeakerText/string"',"float fN = sv_Length sTx",'float fV = GetUIFloat "DialogMenu/NOGLOW_BRANCH/DM_SpeakerText/visible"',"int iK = rA.IsTalking","int iM = GetActiveMenuMode",'string_var sOut = sv_Construct "%.3f %.6f len %.0f vis %.0f talk %.0f menu %.0f" fT fH fN fV iK iM',"sv_Destruct sTx","SetFunctionValue sOut"]))]
    s=runway()+[fr(60)]
    for r in range(2):
      for n,b,tp in LN:
        x=f"{n}.{r}"; px,py=P(100,0)
        s+=at("w1",b,100,0,6062,255)+[put("player",(33182,-118183,6062),75),do("fa",["rA.RemoveFromAllFactions","rA.SetAV Aggression 0"],[G("rA","w1")]),fr(120),do("st",["rA.StartConversation player rTp"],[G("rA","w1"),TT("rTp",tp)])]
        for i in range(1500 if n in("sunny5","davison6") else 1100): s+=t(x,"w1")+([shot(x)] if i==150 and r==0 else [])
        s+=[c("CloseAllMenus"),fr(60),c("CloseAllMenus"),do("cl",["rA.Disable"],[G("rA","w1")]),fr(60)]
    x="world.doc4"; s+=at("w1",0x104C0C,100,0,6062,255)+[fr(100),do("st",["rA.SayTo player rTp 1"],[G("rA","w1"),TT("rTp",0x10748C)])]
    for i in range(1100): s+=t(x,"w1")
    save("p88a_pause_between_responses_9017","The time between the responses of one line (#9017)",s+[c("tgm")])


def generic_form_edges():
    """#7902: GenericAddForm's edges on list codes 5 and 7."""
    FM={"A":0,"B":0,"C":0,"D":0}
    ids=[int(x,16) for x in ("17b790", "1787bb", "1768bc", "175d70")]
    def rd_(code,li="rL"): 
        return ["int k = 0",f"ref rX = GenericGetForm {code} {li} 0",'string_var sI = ""',"while (rX) && (k < 12)","  if rX == rA",'    let sI += "A"',"  elseif rX == rB",'    let sI += "B"',"  elseif rX == rC",'    let sI += "C"',"  elseif rX == rD",'    let sI += "D"',"  else",'    let sI += "?"',"  endif","  let k += 1",f"  let rX := GenericGetForm {code} {li} k","loop"]
    def one(l,code,n,op):
        return [q(l,fn([TT("rA",ids[0]),TT("rB",ids[1]),TT("rC",ids[2]),TT("rD",ids[3]),TT("rB0",0x104F07),"ref rL = TempCloneForm rB0","int j = 0",f"while (GenericGetForm {code} rL 0) && (j < 60)",f"  GenericDeleteForm {code} rL 0","  let j += 1","loop"]+[f"int iP{i} = GenericAddForm {code} rL r{x} -2" for i,x in enumerate("ABC"[:n])]+op+rd_(code)+[f'string_var sOut = sv_Construct "cleared %.0f ret %.0f %i order [%z] n %.0f" j iR rR sI k',"SetFunctionValue sOut"])),fr(4)]
    s=S0[:]
    for code in (5,7):
        for n in (0,1,3):
            for i in (-3,-2,-1,0,n-1,n,n+1,999): s+=one(f"add.c{code}.n{n}.i{i}",code,n,["ref rR",f"int iR = GenericAddForm {code} rL rD {i}"])
        for i in (-1,-2,-3,0,2,3): s+=one(f"del.c{code}.n3.i{i}",code,3,["int iR = 0",f"ref rR = GenericDeleteForm {code} rL {i}"])
    save("p89a_generic_form_leveled_spells_7902","GenericAddForm's edges on list codes 5 and 7 (#7902)",s)


def turned_globe():
    """#6068: the turned globe and a plain one from the same sides."""
    FP=[act("if IsPC1stPerson == 0","  TapControl 13","endif"),fr(40)]
    def globe(l,ref,cell):
        o=S0+[c("tgm"),c("coc MS14MrGutsyVoice"),fr(400),POP,c("pcb"),fr(60),c("coc "+cell),fr(600),POP,c("CloseAllMenus"),fr(60),c("pcb"),fr(120),c("tcl"),c("tm"),do("li",["SetGameHour 12","TogglePipBoyLight 1"]),fr(30)]+FP
        for d,(dx,dy,az) in {"south":(0,-75,0),"north":(0,75,180),"west":(-75,0,90),"east":(75,0,270),"top":(0,-14,0)}.items():
            z=-95 if d!="top" else -45
            o+=[do("mv",[f"player.MoveTo rO {dx} {dy} {z}",f"player.SetAngle Z {az}",f"player.SetAngle X {5 if d!='top' else 80}"],[TT("rO",ref)]),fr(40),c("CloseAllMenus"),fr(20),q(f"at.{l}.{d}",fn([TT("rO",ref),"float fH = player.GetHeadingAngle rO","float fA = rO.GetAngle Z","int iF = IsPC1stPerson","float fM = GetActiveMenuMode",'string_var sOut = sv_Construct "head %.1f globe %.1f first %.0f menu %.0f" fH fA iF fM',"SetFunctionValue sOut"])),shot(f"{l}.{d}")]
        return o
    save("p89c_plain_globe_6068","A plain globe from five sides (#6068)",globe("plain",0x105C95,"GSDocMitchellHouse"))
    save("p89d_turned_globe_6068","The turned globe from five sides (#6068)",globe("turned",0x103B28,"SSHQ01"))


def children_on_seats():
    """#8727, #10014: heights of children and adults, standing, on a couch, on bedding."""
    NB=int(str(NEUTRAL),16)
    def nd(l,who):
        P=["float fMm = MenuMode"]
        out=[]; 
        for k,b in enumerate(("Bip01","Bip01 Pelvis","Bip01 Head","Bip01 L Foot")):
            P+=[f"float fX{k} = 0",f"float fY{k} = 0",f"float fZ{k} = 0",f'int iO{k} = rA.GetNifBlockTranslationAlt "{b}" (fX{k}) (fY{k}) (fZ{k}) 1']; out+=[f"fX{k}",f"fY{k}",f"fZ{k}"]
        P+=["float fSc = rA.GetScale","float fPx = rA.GetPos X","float fPy = rA.GetPos Y","float fPz = rA.GetPos Z","float fPa = rA.GetAngle Z","float fSi = rA.GetSitting","float fSl = rA.GetSleeping","float fHh = GameHour"]
        V=["fHh","fSi","fSl","fSc","fPx","fPy","fPz","fPa"]
        return [q("n1."+l,fn([who]+P+[f'string_var sOut = sv_Construct "{" ".join(["%.4f"]+["%.2f"]*7)}" '+" ".join(V),"SetFunctionValue sOut"])),
                q("n2."+l,fn([who]+P+[f'string_var sOut = sv_Construct "{" ".join(["%.2f"]*6)}" '+" ".join(out[:6]),"SetFunctionValue sOut"])),
                q("n3."+l,fn([who]+P+[f'string_var sOut = sv_Construct "{" ".join(["%.2f"]*6)}" '+" ".join(out[6:]),"SetFunctionValue sOut"]))]
    def cam(x,y,z,h,p): return [do("cam",[f"player.SetPos X {num(x)}",f"player.SetPos Y {num(y)}",f"player.SetPos Z {num(z)}",f"player.SetAngle Z {h}",f"player.SetAngle X {p}"]),fr(40)]
    def settle(l,who,n=10): return [x for i in range(n) for x in (nd(f"{l}.w{i}",who)[0],fr(120))]
    def look(l,who,cams):
        s=[]
        for i in range(4): s+=nd(f"{l}.r{i}",who)+[fr(60)]
        for i,k in enumerate(cams): s+=cam(*k)+nd(f"{l}.c{i}",who)+[shot(f"{l}.cam{i}")]
        return s
    def off(*ids): return [do("off",["rO.Disable 0"],[TT("rO",i)]) for i in ids]
    def z(l,who): return q("z."+l,fn([who]+["float fX = 0","float fY = 0","float fP = 0","float fH = 0","float fB = 0",'int i1 = rA.GetNifBlockTranslationAlt "Bip01 Pelvis" (fX) (fY) (fP) 1','int i2 = rA.GetNifBlockTranslationAlt "Bip01 Head" (fX) (fY) (fH) 1',"float fT = GameHour","float fA = rA.GetPos X","float fC = rA.GetPos Y","float fZ = rA.GetPos Z","float fS = rA.GetSitting","float fL = rA.GetSleeping",'string_var sOut = sv_Construct "%.6f sit %.0f sleep %.0f pos %.2f %.2f %.2f pelvis %.2f head %.2f" fT fS fL fA fC fZ fP fH',"SetFunctionValue sOut"]))
    def make(k,base): return [do("ad",["ref rNew = player.PlaceAtMe rB 1 60 0",f'player.AuxVarSetRef "*{k}" rNew'],[TT("rB",base)]),fr(60),do("fa",["rA.RemoveFromAllFactions","rA.SetAV Aggression 0"],[G("rA",k)])]
    def disable(k): return [do("dis",["rA.Disable 0"],[G("rA",k)]),fr(60)]
    def run(l,who,n,gap=3): return [x for i in range(n) for x in (z(l,who),fr(gap))]
    KIDS=(("kid06",0x103866),("kid07",0x103867)); MAN=0x163BEA; BOY=0x163CB5; PE=TT("rA",0xFF26C); CO=0x10ABB2; CC=((150,330,1,57,32),(252,262,1,0,31))
    base0=S0+[c("tgm"),c("tcl"),do("ctl",["DisablePlayerControls 0 0 0 1 0 0 0"]),do("hh",["SetGameHour 11.8"]),fr(60)]
    s=base0+[c("coc NellisMuseum"),fr(700),POP,c("CloseAllMenus"),fr(60)]+off(0x1064CB,0x10ABB4,0x10ABB7,0x10ABBA)+cam(150,330,1,57,32)
    def stand(l,who): return [do("st",["rA.SetRestrained 1","rA.SetPos X 205","rA.SetPos Y 349","rA.SetPos Z 2","rA.SetAngle Z 270"],[who]),fr(240)]+[x for i in range(4) for x in (z("stand."+l,who),fr(40))]+[shot("stand."+l)]
    s+=stand("pete",PE)+[do("dis",["rA.SetRestrained 0","rA.Disable 0"],[PE]),fr(60)]
    for k,b in KIDS+(("boy",BOY),("man",MAN)): s+=make("a"+k,b)+stand(k,G("rA","a"+k))+disable("a"+k)
    def couch(l,who):
        o=[do("nr",["rA.SetPos X 215","rA.SetPos Y 349","rA.SetPos Z 2","rA.SetAngle Z 270"],[who]),fr(60)]
        for i in range(7): o+=[do("act",["if rA.GetSitting == 0","  rF.Activate rA 1","endif"],[who,TT("rF",CO)])]+run("couch."+l,who,50,3)
        return o+look("couch."+l,who,CC)
    for k,b in (KIDS[0],("boy",BOY),("man",MAN)): s+=make("b"+k,b)+couch(k,G("rA","b"+k))+disable("b"+k)
    save("p90a_children_standing_and_on_the_couch_8727","Heights of children standing, and on Pete's couch (#8727)",s)
    BE=0x172FFE; CF=((28930,31900,5008,53,43),(29027,31850,5008,0,43))
    s=base0+[do("hh",["SetGameHour 21"]),fr(60),c("cow WastelandNV 7 7"),fr(900),POP,c("CloseAllMenus"),fr(60)]+cam(28930,31900,5008,53,43)
    FO=TT("rA",0xE684B); s+=run("bed.fore",FO,10,20)+look("bed.fore",FO,CF[:1])+[do("dis",["rA.Disable 0"],[FO]),fr(120)]
    for k,b in (("man",MAN),("boy",BOY),("man2",MAN)):
        w=G("rA","c"+k)
        s+=make("c"+k,b)+[do("ow",["rF.SetOwnership rB"],[TT("rF",BE),TT("rB",b)]),do("nr",["rA.SetPos X 28970","rA.SetPos Y 31972","rA.SetPos Z 5010"],[w]),fr(60),do("pk",["rA.AddScriptPackage rP"],[w,TT("rP",0xE7397)])]
        s+=run("bed."+k,w,260,3)+[do("ac",["if rA.GetSleeping == 0","  rF.Activate rA 1","endif"],[w,TT("rF",BE)])]+run("bed."+k,w,180,3)+look("bed."+k,w,CF)+disable("c"+k)
    save("p90b_adult_on_the_forecasters_bedding_10014","An adult and a child on the Forecaster's bedding (#10014)",s)
    s=base0+[c("coc NellisMuseum"),fr(700),POP,c("CloseAllMenus"),fr(60)]+off(0x1064CB,0x10ABB4,0x10ABB7,0x10ABBA)+cam(150,330,1,57,32)
    s+=disable("zz")[1:]+[do("dis",["rA.Disable 0"],[PE]),fr(60)]
    def couch(l,who):
        o=[do("nr",["rA.SetPos X 210","rA.SetPos Y 397","rA.SetPos Z 2"],[who]),fr(60)]
        for i in range(3): o+=[do("act",["if rA.GetSitting == 0","  rF.Activate rA 1","endif"],[who,TT("rF",CO)])]+run("couch."+l,who,260,2)
        return o+look("couch."+l,who,CC)
    for k,b in (("adult",NB),KIDS[0],("boy",BOY),("man",MAN)): s+=make("b"+k,b)+couch(k,G("rA","b"+k))+disable("b"+k)
    save("p90c_children_on_the_couch_8727","Heights of a child and an adult settled on Pete's couch (#8727)",s)


def pete_on_the_couch():
    """#8727: Pete on his couch."""
    NB=int(str(NEUTRAL),16)
    def nd(l,who):
        P=["float fMm = MenuMode"]
        out=[]; 
        for k,b in enumerate(("Bip01","Bip01 Pelvis","Bip01 Head","Bip01 L Foot")):
            P+=[f"float fX{k} = 0",f"float fY{k} = 0",f"float fZ{k} = 0",f'int iO{k} = rA.GetNifBlockTranslationAlt "{b}" (fX{k}) (fY{k}) (fZ{k}) 1']; out+=[f"fX{k}",f"fY{k}",f"fZ{k}"]
        P+=["float fSc = rA.GetScale","float fPx = rA.GetPos X","float fPy = rA.GetPos Y","float fPz = rA.GetPos Z","float fPa = rA.GetAngle Z","float fSi = rA.GetSitting","float fSl = rA.GetSleeping","float fHh = GameHour"]
        V=["fHh","fSi","fSl","fSc","fPx","fPy","fPz","fPa"]
        return [q("n1."+l,fn([who]+P+[f'string_var sOut = sv_Construct "{" ".join(["%.4f"]+["%.2f"]*7)}" '+" ".join(V),"SetFunctionValue sOut"])),
                q("n2."+l,fn([who]+P+[f'string_var sOut = sv_Construct "{" ".join(["%.2f"]*6)}" '+" ".join(out[:6]),"SetFunctionValue sOut"])),
                q("n3."+l,fn([who]+P+[f'string_var sOut = sv_Construct "{" ".join(["%.2f"]*6)}" '+" ".join(out[6:]),"SetFunctionValue sOut"]))]
    def cam(x,y,z,h,p): return [do("cam",[f"player.SetPos X {num(x)}",f"player.SetPos Y {num(y)}",f"player.SetPos Z {num(z)}",f"player.SetAngle Z {h}",f"player.SetAngle X {p}"]),fr(40)]
    def settle(l,who,n=10): return [x for i in range(n) for x in (nd(f"{l}.w{i}",who)[0],fr(120))]
    def look(l,who,cams):
        s=[]
        for i in range(4): s+=nd(f"{l}.r{i}",who)+[fr(60)]
        for i,k in enumerate(cams): s+=cam(*k)+nd(f"{l}.c{i}",who)+[shot(f"{l}.cam{i}")]
        return s
    def seat(who,f,near): 
        """put near it and told to use it"""
        return [do("nr",[f"rA.SetPos {a} {num(v)}" for a,v in zip("XYZ",near)],[who]),fr(60),do("act",["rF.Activate rA 1"],[who,TT("rF",f)])]
    def adult(at): return [do("ad",["ref rNew = player.PlaceAtMe rB 1 60 0",'player.AuxVarSetRef "*a70" rNew'],[TT("rB",NB)]),fr(60)]
    AD=G("rA","a70")
    def off(*ids): return [do("off",["rO.Disable 0"],[TT("rO",i)]) for i in ids]
    s=S0+[c("tgm"),c("tcl"),do("ctl",["DisablePlayerControls 0 0 0 1 0 0 0"]),do("hh",["SetGameHour 11.8"]),fr(60)]
    # 1 Pete
    PE=TT("rA",0xFF26C); CC=((150,330,1,57,32),(252,262,1,0,31)); CO=0x10ABB2; NR=(210,397,2)

    s+=[c("coc NellisMuseum"),fr(700),POP,c("CloseAllMenus"),fr(60)]+off(0x1064CB,0x10ABB4,0x10ABB7,0x10ABBA)+cam(150,330,1,57,32)
    def tryhard(l,who,n):
        o=[do("nr",["rA.SetPos X 215","rA.SetPos Y 349","rA.SetPos Z 2","rA.SetAngle Z 270"],[who]),fr(60)]
        for i in range(n): o+=[do("act",["if rA.GetSitting == 0","  rF.Activate rA 1","endif"],[who,TT("rF",CO)]),fr(240)]+nd(f"{l}.w{i}",who)[:1]
        return o
    s+=tryhard("pete.act",PE,8)+look("pete",PE,CC)
    s+=[do("ev",["rA.EvaluatePackage"],[PE])]+settle("pete.box",PE,130)+look("petebox",PE,CC)+[do("of",["rA.Disable 0"],[PE]),fr(120)]
    s+=[do("ad",["ref rNew = player.PlaceAtMe rB 1 60 0",'player.AuxVarSetRef "*a70" rNew'],[TT("rB",0xFED41)]),fr(60)]+tryhard("copy.act",AD,8)+look("copy",AD,CC)
    save("p70b_pete_on_the_couch_8727","Does a child sit on the couch, and how high (#8727)",s)


def missing_glow_map():
    """#9218: a shape whose glow map is missing."""
    W=(("ponder","OldWorldBlues.esm","00E1B0"),("deton","LonesomeRoad.esm","007670"),("knife","DeadMoney.esm","010589"),("plasma","FalloutNV.esm","004343"),("tenmm","FalloutNV.esm","00434F"))
    def has(l): return [q("w."+l,fn(["ref rEq = player.GetEquippedObject 5","int iOut = player.IsWeaponOut","float fHr = GameHour",'string_var sOut = sv_Construct "%i out %.0f hour %.2f" rEq iOut fHr',"SetFunctionValue sOut"]))]
    def hold(f,i): return [do("eq",[f'ref rWp = GetFormFromMod "{f}" "{i}"',"player.AddItem rWp 1 1","player.EquipItem rWp 0 1"]),fr(150),POP,fr(60),POP,fr(60),do("dr",["if player.IsWeaponOut == 0","  TapKey 19","endif"]),fr(150)]
    F=[c("TapKey 33"),fr(90)]
    def views(l,n): 
        s=has(l)
        for i in range(n): s+=[shot(f"{l}.first{i}"),fr(100)]
        return s+F+[shot(f"{l}.third"),fr(20)]+F
    def world(l,f,i,n=2):
        """a copy of the item in front of the eyes: the world model, its textures without the first person's prefix"""
        s=[do("wp",[f'ref rWp = GetFormFromMod "{f}" "{i}"',"player.SetAngle X 0","ref rNew = player.PlaceAtMe rWp 1 60 0",'player.AuxVarSetRef "*w94" rNew']),fr(20)]
        for k in range(n): s+=[do("wa",["float fA = player.GetAngle Z","float fX = player.GetPos X + 45 * (Sin fA)","float fY = player.GetPos Y + 45 * (Cos fA)","float fZ = player.GetPos Z + 112","rA.SetPos X fX","rA.SetPos Y fY","rA.SetPos Z fZ",f"rA.SetAngle Z {90*k}"],[G("rA","w94")]),fr(3),shot(f"{l}.world{k}"),fr(60)]
        return s+[do("wd",["rA.Disable"],[G("rA","w94")]),fr(30)]
    W=[W[2],W[3],W[4],W[1]]
    s=S0+[c("tgm"),c("tm"),do("rm",["player.RemoveAllItems"]),fr(120),c("tcl"),c("coc MS14MrGutsyVoice"),fr(500),POP,c("CloseAllMenus"),fr(60)]
    for n,f,i in W: s+=hold(f,i)+views("dark."+n,7 if n=="knife" else 3)+world("dark."+n,f,i,4)
    s+=[c("coc TechatticupMineInterior"),fr(600),POP,c("CloseAllMenus"),fr(60)]
    for n,f,i in W: s+=hold(f,i)+views("mine."+n,1)+world("mine."+n,f,i)
    save("p94b_missing_glow_map_9218","Does a shape whose glow map is missing glow, knife first (#9218)",s+[c("tm"),c("tgm")])


def explosion_size():
    """#10168: one explosion model at two radii, on the ground and in the air."""
    EX=(("fragbig",0x179DA),("fragsmall",0x109A0F),("missbig",0x5F9CD),("misssmall",0x10BA97))
    TM='float fT = ((GameHour - (player.AuxVarGetFlt "*nk")) * 120)'
    px,py=P(0,0); mx,my=P(3000,0)
    def tm(l): return q("t."+l,fn([TM,"SetFunctionValue fT"]))
    def boom(l,e):
        s=[do("t0",['player.AuxVarSetFlt "*nk" GameHour',"rM.PlaceAtMe rE 1"],[G("rM","m95"),TT("rE",e)])]
        for t in (0.3,0.6,1.0,1.5): s+=[{"until":fn([TM,f"int iOk = fT >= {t}","SetFunctionValue iOk"]),"max_frames":4000},tm(f"{l}.{t}.a"),shot(f"{l}.{t}"),tm(f"{l}.{t}.b")]
        return s+[fr(700)]
    s=runway()+[fr(60),c("tgm"),c("set TimeScale to 30"),do("hh",["SetGameHour 12"]),put("player",(px,py,6062),0),do("lk",["player.SetAngle Z 75","player.SetAngle X 0"]),fr(60),
     do("mk",["ref rMk = player.PlaceAtMe rX 1 0 0",'player.AuxVarSetRef "*m95" rMk'],[TT("rX",0x3B)]),fr(5),do("mp",[f"rMk.SetPos X {num(mx)}",f"rMk.SetPos Y {num(my)}","rMk.SetPos Z 6062"],[G("rMk","m95")]),fr(30),c("tm"),fr(60)]
    base=list(s)
    for r,f in (("1",None),("2",None),("z",30)):
        if f: s+=[c(f"fov {f}"),fr(120)]

        s+=[shot(f"{r}.empty")]
        for k,e in EX: s+=boom(f"{r}.{k}",e)
        s+=[shot(f"{r}.empty2")]
    save("p95a_explosion_size_by_radius_10168","The same explosion model at two radii (#10168)",s+[c("tm"),c("tgm")])
    s=list(base)
    n=lambda v:f"{v:.1f}"
    def at(d):
        x,y=P(d,0)
        return [put("player",(px,py,6062),0),do("lk",["player.SetAngle Z 75","player.SetAngle X 0"]),do("mp",[f"rMk.SetPos X {num(x)}",f"rMk.SetPos Y {num(y)}",f"rMk.SetPos Z {6062+120+d*0.09:.1f}"],[G("rMk","m95")]),c("TapControl 2"),fr(40),put("player",(px,py,6062),0),do("lk",["player.SetAngle Z 75","player.SetAngle X 0"]),fr(60)]
    D=dict(EX)
    for r in range(3):
        for l,k,d in (("fragbig","fragbig",3000),("fragsmall","fragsmall",3000),("fragnear","fragsmall",3000*192/900),("missbig","missbig",3000),("misssmall","misssmall",3000),("missnear","misssmall",3000*128/1000)):
            s+=at(d)+[shot(f"{r}.{l}.none")]+boom(f"{r}.{l}",D[k])
    save("p95b_explosion_size_in_the_air_10168","The same explosion model at two radii, in the air (#10168)",s+[c("tm"),c("tgm")])


def missing_effect_texture():
    """#9218: an effect shape or a particle system whose own texture is missing."""
    px,py=P(0,0)
    def bas(v,f,i): return f'ref {v} = GetFormFromMod "{f}" "{i}"'
    def place(d,z,a,ex=()):
        return [do("pl",[bas("rB","DeadMoney.esm",ex[0])]+([f'SetModelPath "{ex[1]}" rB'] if ex[1] else [])+["ref rNew = player.PlaceAtMe rB 1 0 0",'player.AuxVarSetRef "*x96" rNew',"float fA = player.GetAngle Z",f"float fX = player.GetPos X + {d} * (Sin fA)",f"float fY = player.GetPos Y + {d} * (Cos fA)",f"float fZ = player.GetPos Z + {z}","rNew.SetPos X fX","rNew.SetPos Y fY","rNew.SetPos Z fZ",f"rNew.SetAngle Z {a}"]),fr(40)]
    def ck(l): return [q("m."+l,fn([G("rA","x96"),"string_var sP = GetModelPath rA","int iD = rA.GetDisabled","float fR = rA.GetDistance player",'string_var sOut = sv_Construct "%z dis %.0f dist %.0f" sP iD fR',"SetFunctionValue sOut"]))]
    GONE=[do("go",["rA.Disable"],[G("rA","x96")]),fr(40)]
    def still(l,path,d,z,n):
        s=[]
        for a in range(0,360,90):
            s+=place(d,z,a,("010EF4",path))+ck(f"{l}.{a}")+[shot(f"{l}.{a}")]
            if a==0:
                for i in range(n): s+=[fr(60),shot(f"{l}.t{i}")]
            s+=GONE
        return s
    def fire(l,d,n=16):
        s=place(d,0,0,("013412",None))+ck(l+".fw")
        for i in range(n): s+=[shot(f"{l}.fw{i:02d}"),fr(110)]
        return s+[do("pg",["rA.PlayGroup Forward 1"],[G("rA","x96")])]+sum([[shot(f"{l}.fwf{i:02d}"),fr(110)] for i in range(n)],[])+GONE
    E1="DLC05\\\\effects\\\\outerspace\\\\DLC05SpaceWindowCover01.NIF".replace("\\\\","\\"); H1="DLC05\\Dungeons\\MZ\\Misc\\DLC05HealArch01.NIF"
    def allof(l,f): return still(l+".earth",E1,420,110,1)+still(l+".arch",H1,420,60,3)+f
    s=runway(h=12)+[fr(60),c("tm"),fr(1),put("player",(px,py,6062),75),fr(30),do("lk",["player.SetAngle X 0"]),fr(30),shot("day.none")]
    s+=allof("day",[])+[do("lk",["player.SetAngle X (0 - 12)"]),fr(20)]+fire("day",5500,8)
    s+=[do("hh",["SetGameHour 1"]),fr(200),shot("night.none")]+fire("night",5500)
    s+=[c("tcl"),c("coc MS14MrGutsyVoice"),fr(500),POP,c("CloseAllMenus"),fr(60),do("lk",["player.SetAngle X 0","player.SetAngle Z 0"]),fr(20),shot("dark.none")]+allof("dark",fire("dark",3500))
    save("p96a_missing_effect_texture_9218","An effect shape or particle system whose own texture is missing (#9218)",s+[c("tm"),c("tgm")])
    s=S0+[c("tgm"),c("tm"),c("tcl"),c("coc MS14MrGutsyVoice"),fr(500),POP,c("CloseAllMenus"),fr(60),do("lk",["player.SetAngle X (0 - 28)","player.SetAngle Z 0"]),fr(20)]
    s+=place(4500,0,0,("013412",None))+ck("dark.fw")+[do("pg",["rA.PlayGroup Forward 1"],[G("rA","x96")])]
    for i in range(130): s+=[shot(f"dark.fwf{i:03d}"),fr(13)]
    save("p96b_missing_particle_texture_9218","The fireworks' particle systems, whose texture is missing (#9218)",s+GONE+[c("tm"),c("tgm")])


FAMILIES = (thin_smoke, ganger_standing, cloaks, barter_key, package_interval, unseen_actors, collar, sliver_of_health, items_on_traps, temporary_variables, quest_list_order, dad_and_the_bridge, megaton, impact_dust, obstacle, pipboy_light, end_idle, response_pause, generic_form_edges, turned_globe, children_on_seats, pete_on_the_couch, missing_glow_map, explosion_size, missing_effect_texture)


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    for family in FAMILIES:
        family()
    out = pathlib.Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    for name, job in JOBS.items():
        (out / f"{name}.steps.json").write_text(json.dumps(job), encoding="utf-8")
        print(name, len(job["steps"]), "steps", round(sum(s.get("frames", 1) for s in job["steps"]) / 3600, 1), "min")


if __name__ == "__main__":
    main()
