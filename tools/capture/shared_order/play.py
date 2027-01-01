# play.py TRY REF N : load owbtest0 and make the same choices as REF up to choice N, checking each list against REF's
import sys,glob,time; T,REF,N=sys.argv[1],sys.argv[2],sys.argv[3]; sys.argv=['x']; import owb, numpy as np; from PIL import Image
C=[('3',390,414),('4',300,426),('5',300,500),('6',300,416),('7',300,500),('8',300,440),('9',300,512),('A',300,524),('B',300,483),('C',300,500),('D',300,428)]
if REF=='r2a': C=C[:7]+[('E',300,404),('F',300,512),('G',300,464),('H',300,416),('I',300,404)]
def last(p): return sorted(glob.glob('shots/%s-??.png'%p))[-1]
def mask(f): m=np.asarray(Image.open(f)).astype(int)[370:560,115:700]; return (m[...,0]>190)&(m[...,1]>120)&(m[...,2]<150)
def same(a,b): a,b=mask(a),mask(b); return (a&b).sum()/max(1,(a|b).sum())
owb.send(['load owbtest0','!wait 450']); owb.con(['getstage 01002FCB','getstage 01002FCD']); owb.send(['HoldKey 17','!wait 120','ReleaseKey 17','!wait 60'])
owb.shot(T+'-1-00'); owb.goto(400,200); owb.run(T+'-1',1); prev='1'
for k,x,y in C:
    s=same(last(T+'-'+prev),last(REF+'-'+prev)); print('list before',k,'matches %.2f'%s)
    if s<.8: sys.exit('OTHER LIST')
    owb.at(x,y); owb.send(['!wait 30']); owb.shot('%s-%s-00'%(T,k)); owb.goto(400,200); owb.run(T+'-'+k,1); prev=k
    if k in 'CDFI': owb.con(['getstage 01002FCB','getstage 01002FCD'])
    if k==N: break
