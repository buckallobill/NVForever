# Klein's talk in the original, step by step: skips lines, picks choices by where they are on the screen, takes a picture after each.
# README.md says what it needs. As run on 2026-12-31, but for the folder, which now comes from NVF_ORIGINAL_TEST.
import sys,os,time,shutil,subprocess,ctypes
from pathlib import Path
R=Path(os.environ['NVF_ORIGINAL_TEST']); G=R/'Game2'; O=R/'off/owb'; A=O/'aside'; S=O/'shots'; u=ctypes.windll.user32
def procs(): return subprocess.run(['tasklist','/FO','CSV','/NH'],capture_output=True,text=True).stdout.lower()
def mouse(f,x=0,y=0): u.mouse_event(f,x,y,0,0)
def front():
    t=ctypes.create_unicode_buffer(200); u.GetWindowTextW(u.GetForegroundWindow(),t,200); return t.value
def send(lines,limit=60):
    mark=f'mark{time.time():.3f}'; p=G/'LuckDriver.tmp.txt'; p.write_text('\n'.join(lines+['!log '+mark])+'\n','ascii'); os.replace(p,G/'LuckDriver.in.txt'); t=time.time()
    while time.time()-t<limit:
        if mark in (G/'LuckDriver.log').read_text('latin-1'): return True
        if 'falloutnv.exe' not in procs(): print('GAME IS GONE'); return False
        time.sleep(.15)
    print('no answer in time'); return False
def shot(name):
    from PIL import Image
    old=set(G.glob('ScreenShot*.bmp')); send(['HoldKey 183','!wait 12','ReleaseKey 183','!wait 20']); new=[x for x in G.glob('ScreenShot*.bmp') if x not in old]
    if not new: print('no picture; in front:',front()); return
    time.sleep(.2); q=S/(name+'.png'); Image.open(new[-1]).convert('RGB').save(q); new[-1].unlink(); print(q)
def setup():
    A.mkdir(exist_ok=True); D=G/'Data'; P=D/'NVSE/Plugins'
    for n in('CaravanPack','ClassicPack','MercenaryPack','TribalPack','DeadMoney','HonestHearts','LonesomeRoad','GunRunnersArsenal'):
        for f in D.iterdir():
            if f.stem.lower()==n.lower() and f.suffix.lower() in('.esm','.nam'): shutil.move(f,A/f.name)
    for f in(P/'jip_nvse.dll',P/'Scripts/gr_casino_luck.txt'):
        if f.exists(): shutil.move(f,A/f.name)
    for i in('Fallout.ini','FalloutPrefs.ini'): shutil.copy2(G/i,O/('keep-'+i))
    print(sorted(x.name for x in D.glob('*.es*')))
def restore():
    D=G/'Data'; P=D/'NVSE/Plugins'
    for f in list(A.iterdir()): shutil.move(f,P/f.name if f.name=='jip_nvse.dll' else P/'Scripts'/f.name if f.suffix=='.txt' else D/f.name)
    for i in('Fallout.ini','FalloutPrefs.ini'): shutil.copy2(O/('keep-'+i),G/i)
    (G/'LuckDriver.in.txt').unlink(missing_ok=True); print('restored',len(list(D.glob('*.es*'))),'plugins')
def start():
    o=procs()
    if any(x in o for x in('"falloutnv.exe"','"nvforever.exe"','"cargo.exe"','"modorganizer.exe"','"obs64.exe"')): sys.exit('a game or build is running')
    ctypes.windll.kernel32.SetThreadExecutionState(0x80000003); mouse(1,1,0); mouse(1,-1,0); (G/'LuckDriver.log').unlink(missing_ok=True)
    subprocess.Popen([str(G/'nvse_loader.exe')],cwd=G,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL); t=time.time()
    while time.time()-t<60 and not((G/'LuckDriver.log').exists() and 'first game loop' in (G/'LuckDriver.log').read_text('latin-1')): time.sleep(.5)
    time.sleep(6); print('front:',front())
KEY=lambda n,a=20:[f'HoldKey {n}','!wait 6',f'ReleaseKey {n}',f'!wait {a}']
def con(lines):
    f=G/'owb_con.txt'; f.unlink(missing_ok=True); send(KEY(41,40)+['scof "owb_con.txt"']+[x for l in lines for x in (l,'!wait 8')]+['scof "owb_end.txt"','!wait 4']+KEY(41,40)); print(f.read_text('latin-1').strip() if f.exists() else 'no text'); f.unlink(missing_ok=True); (G/'owb_end.txt').unlink(missing_ok=True)
def kind(n):   # CHOICES: the long edge of the list box; HUD: the bar at the bottom left, so the talk is over
    import numpy as np; from PIL import Image
    m=np.asarray(Image.open(S/(n+'.png'))).astype(int); y=(m[...,0]>200)&(m[...,1]>130)&(m[...,2]<140)
    if y[330:580,90:710].mean(1).max()>.9: return 'CHOICES'
    b=np.where(y[300:560,195:605].mean(1)>.9)[0]
    if len(b): return 'BOX %d'%(300+b.max()-30)
    if y[540:552,50:240].mean(1).max()>.9: return 'HUD'
def run(n,first):   # skip on to the next choices or the end of the talk; message boxes get their OK
    for i in range(first,first+60):
        k=kind(n+'-%02d'%(i-1)) if (S/(n+'-%02d.png'%(i-1))).exists() else None
        if k and k[:3]!='BOX': print(k,n+'-%02d'%(i-1)); return
        if k: at(402,int(k[4:])); goto(400,200)
        else: send(KEY(256,45))
        shot(n+'-%02d'%i)
    print('STILL TALKING')
def goto(x,y):
    mouse(1,-900,-900); time.sleep(.3)
    for n,(a,b) in ((round(x/4),(10,0)),(round(y/4),(0,10))):
        for _ in range(n): mouse(1,a,b); time.sleep(.02)
    time.sleep(.3)
def at(x,y): goto(x,y); send(KEY(256,40))
if __name__=='__main__':
    c,*a=sys.argv[1:]
    if c=='setup': setup()
    elif c=='restore': restore()
    elif c=='start': start()
    elif c=='send': print(send(a))
    elif c=='shot': shot(a[0])
    elif c=='skip':   # skip lines with the pointer parked in the corner, a picture after each
        goto(400,200)
        for i in range(int(a[1])):
            send(KEY(256,45)); n=a[0]+'-%02d'%i; shot(n); k=kind(n)
            if k: print(k); break
    elif c=='pick':   # choose at x,y; picture of the first line after it
        at(int(a[1]),int(a[2])); send(['!wait 30']); shot(a[0])
    elif c=='go':   # go NAME X Y : choose, picture, then skip to the next choices or the end of the talk
        at(int(a[1]),int(a[2])); send(['!wait 30']); shot(a[0]+'-00'); goto(400,200)
        run(a[0],1)
    elif c=='run': goto(400,200); run(a[0],int(a[1]))
    elif c=='con': con(a)
    elif c=='move': mouse(1,int(a[0]),int(a[1])); time.sleep(.3)
    elif c=='at': at(*map(int,a[:2]))
    elif c=='click': send(KEY(256,40))
    elif c=='key': send(KEY(*map(int,a)))
