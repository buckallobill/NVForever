"""Write the capture jobs that open the original's menus and prompts for their words (#8362).

python make_job.py <folder>: menus7, screens, screens2, screens3 and screens4 as <name>.steps.json.
"""
import json
import pathlib
import sys

OUT = pathlib.Path(sys.argv[1])

def script(*b,f={},value="1"):
    return "\n".join(["float fM","float fV","ref rBox","ref rFn",*[f"ref {n}" for n in f],"Begin Function { }",'let fM := GetModIndex "FalloutNV.esm"',*[f"let {n} := BuildRef fM {v}" for n,v in f.items()],*b,f"SetFunctionValue {value}","End",""])
def do(*b,**f): return [{"script":script(*b,f=f)}]
def fr(n): return [{"frames":n}]
def shot(l): return [{"screenshot":l}]
def con(l): return [{"console":l}]
def menu(l):
    return {"query":script("if MenuMode 1059","let fV := 1059","elseif MenuMode","let fV := 1","endif",value="fV"),"label":l,"field":"menu"}
HELP=do("if MenuMode 1059","CloseActiveMenu","endif")
def view(l,n=70):
    return fr(n)+[menu(l)]+shot(l)+HELP+fr(40)+[menu(l+"_b")]+shot(l+"_b")
CLOSE=do("CloseActiveMenu 1")+fr(60)
def save(name,s): json.dump({"format":"fnv.capture.steps/1","name":name,"title":name,"start":"any","steps":s},(OUT / (name + ".steps.json")).open("w"),indent=1)
def menus(name):
    s=con("tgm")+fr(60)
    s+=do("ShowSleepWaitMenu 0")+view("wait")+CLOSE
    s+=do("ShowSleepWaitMenu 1")+view("sleep")+CLOSE
    s+=do("ShowNameMenu")+view("name")+CLOSE
    s+=do("let rFn := (begin function {int iQ} end)","ShowQuantityMenu rFn 10 4")+view("quantity")+CLOSE
    s+=do("let rBox := player.PlaceAtMe rB 1 100 0",'AuxVarSetRef "*box" rBox 0 player',rB=0x167bf7)+fr(60)+do('let rBox := AuxVarGetRef "*box" 0 player',"rBox.Unlock","rBox.Activate player 1")+view("container")+CLOSE
    s+=do("ShowRecipeMenu rR",rR=0x13b2c0)+view("recipe")+CLOSE
    s+=do("rCl.Enable","rCl.MoveTo player 120 0 0",rCl=0x8CD28)+fr(120)+do("rCl.ShowBarterMenu",rCl=0x8CD28)+view("barter")+CLOSE
    s+=do("rCl.ShowRepairMenu",rCl=0x8CD28)+view("repair")+CLOSE
    s+=do("player.RemoveAllItems")+fr(60)+do("rCl.ShowRepairMenu",rCl=0x8CD28)+view("repair_none")+CLOSE
    save(name,s)

def click(p): return do(f'ClickMenuButton "{p}" 1')+fr(50)
def key(k): return do(f"TapKey {k}")+fr(60)
def screens(name):
    s=con("tgm")+fr(60)
    s+=do("ShowSleepWaitMenu 0")+view("wait")+CLOSE
    # quantity: a stack of the player's side clicked in the container
    s+=do("let rBox := player.PlaceAtMe rB 1 100 0",'AuxVarSetRef "*box" rBox 0 player',rB=0x167bf7)+fr(60)+do('let rBox := AuxVarGetRef "*box" 0 player',"rBox.Unlock","rBox.Activate player 1")+view("container")
    s+=do("SetCursorPos 330 135")+fr(20)+do("TapKey 256")+view("quantity")+CLOSE
    # hacking
    s+=do("let rBox := player.PlaceAtMe rB 1 100 0",'AuxVarSetRef "*box" rBox 0 player',rB=0x166b32)+fr(60)+do("player.SetAV Science 100",'let rBox := AuxVarGetRef "*box" 0 player',"rBox.ShowHackingMiniGame")+view("hack",150)
    for i in range(5):
        s+=do(*[f"SetCursorPos {270+i%2*160} {230+i*40}"])+fr(20)+do("TapKey 256")+fr(110)+shot(f"hack{i}")
    s+=CLOSE+CLOSE
    # crippled limbs
    s+=con("tgm")+fr(30)+do("player.DamageAV LeftAttackCondition 500","player.DamageAV PerceptionCondition 500","player.DamageAV RightMobilityCondition 500")+fr(90)+shot("hud_crippled")
    s+=key(15)+fr(120)+view("stats_cnd")+click("StatsMenu#30")+view("stats_eff")+click("StatsMenu#28")+click("StatsMenu#59")+view("stats_drbag")+key(15)+fr(100)+CLOSE
    s+=con("tgm")+do("player.ResetHealth")+fr(60)
    # V.A.T.S. with a gecko in front
    s+=do("player.PlaceAtMe rC 1 500 0",rC=0x16a164)+fr(240)+key(47)+view("vats",200)+key(18)+fr(120)+CLOSE
    # Caravan
    s+=do("player.AddItem rCap 2000 1","player.AddItem rD 1 1",rCap=0xF,rD=0x15f8c3)+fr(60)
    s+=do("rCl.Enable","rCl.MoveTo player 120 0 0",rCl=0x8CD28)+fr(120)+do("rCl.AddItem rCap 2000 1","rCl.ShowCaravanMenu rDk 0 0.5",rCap=0xF,rCl=0x8CD28,rDk=0x15d7a2)+view("car1",240)+CLOSE
    save(name,s)

def screens2(name):
    s=con("tgm")+fr(60)
    s+=do("let rBox := player.PlaceAtMe rB 1 100 0",'AuxVarSetRef "*box" rBox 0 player',rB=0x167bf7)+fr(60)+do('let rBox := AuxVarGetRef "*box" 0 player',"rBox.Unlock","rBox.Activate player 1")+view("container")
    s+=do("SetCursorPos 384 140")+fr(30)+do("TapKey 256")+view("quantity")+CLOSE+CLOSE
    # caravan
    s+=do("player.AddItem rCap 2000 1","player.AddItem rD 1 1",rCap=0xF,rD=0x15f8c3)+fr(60)
    s+=do("rCl.Enable","rCl.MoveTo player 120 0 0",rCl=0x8CD28)+fr(120)+do("rCl.AddItem rCap 2000 1","rCl.ShowCaravanMenu rDk 0 0.5",rCap=0xF,rCl=0x8CD28,rDk=0x15d7a2)+view("car1",240)
    s+=key(17)+shot("car2")+key(33)+fr(120)+view("car3",60)+key(20)+shot("car4")+key(33)+fr(200)+view("car5",100)+key(28)+fr(200)+shot("car6")+CLOSE+CLOSE
    # no effects
    s+=do("player.RemoveAllItems")+fr(60)+do("player.EquipItem rP",rP=0x15038)+key(15)+fr(120)+HELP+click("StatsMenu#30")+shot("noeff")+key(15)+fr(100)+CLOSE
    # hacking to the lock
    s+=do("let rBox := player.PlaceAtMe rB 1 100 0",'AuxVarSetRef "*box" rBox 0 player',rB=0x166b32)+fr(60)+do("player.SetAV Science 25",'let rBox := AuxVarGetRef "*box" 0 player',"rBox.ShowHackingMiniGame")+fr(150)+HELP+fr(900)+shot("hk")
    for r in range(17):
        for x in (390,440,500,642,695,750): s+=do(f"SetCursorPos {x} {223+r*20}")+fr(8)+do("TapKey 256")+fr(26)
        s+=shot(f"hk{r}")
    s+=CLOSE+CLOSE
    save(name,s)

def at(x,y,n=60): return do(f"SetCursorPos {x} {y}")+fr(25)+do("TapKey 256")+fr(n)
def screens3(name):
    s=con("tgm")+con("tmm 1")+fr(60)
    things={"safe_locked":(0x167bf7,"rBox.Lock 50"),"footlocker":(0x1678d3,""),"footlocker_empty":(0x1678d3,"rBox.RemoveAllItems"),"terminal":(0x166b32,""),"stool":(0x17119a,""),
      "book":(0x160227,""),"stimpak":(0x15169,""),"pistol":(0x434f,""),"pistol_owned":(0x434f,"rBox.SetOwnership rOwn"),"footlocker_owned":(0x1678d3,"rBox.SetOwnership rOwn"),
      "pump":(0x154351,""),"sink":(0x165c3b,""),"door":(0x1735c4,""),"door_locked":(0x1735c4,"rBox.Lock 100"),"door_key":(0x1735c4,"rBox.Lock 255"),"gecko_dead":(0x17af40,"rBox.KillActor")}
    for n,(base,extra) in things.items():
        d=110 if "door" in n else 85
        s+=do("let rBox := player.PlaceAtMe rB 1 300 0",'AuxVarSetRef "*box" rBox 0 player',rB=base)+fr(40)+do('let rBox := AuxVarGetRef "*box" 0 player',f"rBox.MoveTo player {d} 0 5")+fr(80)
        if extra: s+=do('let rBox := AuxVarGetRef "*box" 0 player',extra,rOwn=0x104C6E)+fr(60)
        for a in (5,25,40,50,58): s+=con(f"player.setangle x {a}")+fr(20)+shot(f"q_{n}_{a}")
        s+=do('let rBox := AuxVarGetRef "*box" 0 player',"rBox.Disable","rBox.MarkForDelete")+fr(20)
    s+=con("player.setangle x 0")
    s+=key(50)+fr(150)+view("map")+key(15)+fr(100)+CLOSE
    s+=do("player.AddItem rCap 2000 1","player.AddItem rD 1 1",rCap=0xF,rD=0x15f8c3)+fr(60)
    s+=do("rCl.Enable","rCl.MoveTo player 120 0 0",rCl=0x8CD28)+fr(120)+do("rCl.AddItem rCap 2000 1","rCl.ShowCaravanMenu rDk 0 0.5",rCap=0xF,rCl=0x8CD28,rDk=0x15d7a2)+view("dar1",240)
    s+=at(1173,540)+shot("dar2")+at(1173,618,150)+view("dar3")+shot("dar3x")
    for i in range(6): s+=at(1173,618,120)+view(f"dar{4+i}",20)
    s+=CLOSE+CLOSE
    save(name,s)

def screens4(name):
    s=con("tgm")+con("tmm 1")+fr(60)
    s+=do("player.AddItem rCap 2000 1","player.AddItem rD 1 1",rCap=0xF,rD=0x15f8c3)+fr(60)
    s+=do("rCl.Enable","rCl.MoveTo player 120 0 0",rCl=0x8CD28)+fr(120)+do("rCl.AddItem rCap 2000 1","rCl.ShowCaravanMenu rDk 0 0.5",rCap=0xF,rCl=0x8CD28,rDk=0x15d7a2)+view("ear1",240)
    s+=at(1173,540)+at(1173,618,150)+view("ear2")+at(860,315,120)+view("ear3",20)+at(1168,660,200)+view("ear4",300)
    for i in range(3): s+=at(500+i*60,600,150)+view(f"ear{5+i}",20)
    for i,k in enumerate((17,30,31,33,19,18)): s+=key(k)+fr(120)+shot(f"eak{i}")
    s+=CLOSE+CLOSE+fr(200)+shot("ear_after")
    # the map with nothing else on, and what a click on its middle marker answers
    s+=do("rCl.Disable",rCl=0x8CD28)+key(15)+fr(130)+HELP+fr(60)+click("StatsMenu#1")+shot("pip")+do("TapKey 61")+fr(100)+HELP+fr(40)+shot("pip_data")+click("MapMenu#33")+shot("pip_map")+key(15)+fr(100)+CLOSE
    save(name,s)


for name, job in (("menus7", menus), ("screens", screens), ("screens2", screens2), ("screens3", screens3), ("screens4", screens4)):
    job(name)
