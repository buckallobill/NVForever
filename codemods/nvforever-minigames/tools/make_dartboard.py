"""Run with Blender. A system Python subprocess paints indexed PNGs."""
import os,sys,random,math,subprocess,traceback
from pathlib import Path
from math import sin,cos,pi,tau
os.chdir(Path(__file__).resolve().parent)
order=[20,1,18,4,13,6,10,15,2,17,3,19,7,16,8,11,14,9,12,5]
def paint():
 import numpy as np
 from PIL import Image,ImageDraw,ImageFont
 rng=np.random.default_rng(217)
 random.seed(38)
 U=random.uniform
 def noise(w,h):
  return np.asarray(Image.fromarray(rng.standard_normal((h,w)).astype('f')).resize((n,n),Image.Resampling.BICUBIC))
 def finish(a,name,k):
  Image.fromarray(np.clip(a,0,255).astype('uint8')).quantize(k,dither=0).save(name+'.png',optimize=True)
 n=1280
 z,x=np.mgrid[:n,:n].astype('f')
 x=(x+.5)*32/n-16
 z=16-(z+.5)*32/n
 r=np.hypot(x,z)
 t=np.arctan2(x,z)
 black=np.floor(t*10/pi+.5)%2==0
 ring=((r>=6.65)&(r<7.3))|((r>=10.8)&(r<11.5))
 ids=np.where(r<.64,2,np.where(r<1.28,3,np.where(r>11.5,4,np.where(ring,2+(~black),1*~black))))
 a=np.array([[39,34,29],[222,193,144],[160,46,33],[39,95,73],[30,29,26]],'f')[ids]
 mask=Image.new('L',(n,n))
 d=ImageDraw.Draw(mask)
 for i,v in enumerate(order):
  angle=i*pi/10
  cx,cy=640+539*sin(angle),640-539*cos(angle)
  f=ImageFont.truetype('C:/Windows/Fonts/ROCKB.TTF',108)
  s=str(v)
  l,b,h,j=d.textbbox((0,0),s,font=f)
  d.text((cx-(l+h)/2,cy-(b+j)/2),s,font=f,fill=255)
  q=angle+pi/20
  d.line([(640+rr*sin(q),640-rr*cos(q)) for rr in (598,614)],145,3)
 for rr in (475,481,617,621):
  d.ellipse((640-rr,640-rr,640+rr,640+rr),outline=170,width=2)
 alpha=np.asarray(mask)/255.*np.clip(.95+.18*noise(390,390),0,1)
 a+=(np.array([237,206,153])-a)*alpha[:,:,None]
 fiber=rng.normal(size=(190,3800))[(r*8).astype(int),((t+pi)*600).astype(int)]
 grain=noise(n,n)*8+noise(110,110)*4+noise(16,16)*4+fiber*5
 grain+=np.where(r<11.5,8*np.exp(-r*r/3)+9*np.exp(-(x*x+(z-7)**2/7)),0)
 grain-=(np.minimum.reduce([abs(r-v) for v in (.64,1.28,6.65,7.3,10.8,11.5)]) < .085)*19
 a+=grain[:,:,None]
 def hits(a,points):
  for cx,cy in points:
   ix,iy=int(n/2+cx*n/span),int(n/2-cy*n/span)
   yy,xx=np.mgrid[-6:7,-6:7]
   dist=np.hypot(xx+yy*U(-.45,.45),yy*U(.6,1.3))
   w=U(.55,1.65)
   patch=a[iy-6:iy+7,ix-6:ix+7]
   patch+=((dist<w+1.1)*(yy<0)*47)[:,:,None]
   patch[dist<w]*=.24
 span=32
 hits(a,[(random.gauss(0,.72),random.gauss(7,1.3)) for _ in range(290)]+[(random.gauss(0,.74),random.gauss(0,.75)) for _ in range(180)]+[(U(-10,10),U(-10,10)) for _ in range(420)])
 finish(a,'Sisal',40)
 n=768
 span=40
 y,x=np.mgrid[:n,:n]
 warp=x+noise(9,6)*5+noise(20,12)*1.4
 for _ in range(15):
  dx,dy=x-U(0,n),y-U(0,n)
  warp+=dx*1.8*np.exp(-(dx**2+dy**2*.18)/170)
 g=noise(65,6)*10+noise(400,18)*9+noise(n,n)*5+noise(13,9)*5
 g+=np.sin(warp*.81)*5+np.sin(warp*.27)*6+np.sin(warp*1.63)*3
 g+=np.array([4,-7,9,-5,0])[x*5//n]
 g-=37*np.exp(-np.maximum(0,np.hypot(x-384,y-390)-298)/13)
 g+=13*np.exp(-np.minimum.reduce([x,y,767-x,767-y])/5)
 a=np.array([94,59,39])+g[:,:,None]*[1,.83,.64]
 hits(a,[(i,j) for i,j in [(U(-19,19),U(-19,19)) for _ in range(250)] if math.hypot(i,j)>16])
 for _ in range(190):
  i,j=random.randrange(765),random.randrange(720)
  a[j:j+random.randrange(3,47),i]+=U(-32,36)
 finish(a,'Walnut',16)
if '--paint' in sys.argv:
 paint()
 sys.exit()
import bpy
from mathutils import Vector
log=open('build.log','w',buffering=1)
def build():
 subprocess.run(['python',os.path.abspath(__file__),'--paint'],check=True,stdout=log,stderr=log)
 print('painted',file=log)
 bpy.ops.object.select_all(action='SELECT')
 bpy.ops.object.delete()
 scene=bpy.context.scene
 def material(name,color,metal=0,tex=False):
  m=bpy.data.materials.new(name)
  m.use_nodes=True
  m.diffuse_color=(*color,1)
  p=m.node_tree.nodes.get('Principled BSDF')
  p.inputs['Base Color'].default_value=m.diffuse_color
  p.inputs['Metallic'].default_value=metal
  p.inputs['Roughness'].default_value=.56 if metal else .91
  if tex:
   im=m.node_tree.nodes.new('ShaderNodeTexImage')
   im.image=bpy.data.images.load(os.path.abspath(name+'.png'))
   m.node_tree.links.new(im.outputs[0],p.inputs['Base Color'])
  return m
 sisal=material('Sisal',(.2,)*3,tex=True)
 wood=material('Walnut',(.1,.04,.02),tex=True)
 steel=material('Pewter',(.37,.32,.25),.65)
 brass=material('Tarnished brass',(.48,.245,.069),.73)
 rim=material('Blued hoop',(.037,.029,.023),.42)
 dark=material('Recess',(.009,.006,.004))
 V=[]; F=[]
 def face(*pts):
  i=len(V);V.extend(pts);F.append(tuple(range(i,len(V))))
 def flush(m,span=32):
  mesh=bpy.data.meshes.new(m.name)
  mesh.from_pydata(V,[],F);mesh.update()
  obj=bpy.data.objects.new(m.name,mesh);scene.collection.objects.link(obj)
  mesh.materials.append(m)
  uv=mesh.uv_layers.new()
  for loop in mesh.loops:
   x,y,z=V[loop.vertex_index]
   uv.data[loop.index].uv=(.5+x/span,.5+z/span)
  V.clear();F.clear()
  return obj
 def pt(r,t,y=1.1):return (r*sin(t),y,r*cos(t))
 def strip(profile,N=160):
  for i in range(N):
   t=(i-4)*tau/N;u=t+tau/N
   for (r,y),(s,b) in zip(profile,profile[1:]):
    face(pt(r,t,y),pt(r,u,y),pt(s,u,b),pt(s,t,b))
 for i in range(160):
  t=i*tau/160
  face((0,1.1,0),pt(.64,t+tau/160),pt(.64,t))
  face((0,2.6,0),pt(15.785,t,2.6),pt(15.785,t+tau/160,2.6))
 strip([(r,1.1) for r in (.64,1.28,6.65,7.3,10.8,11.5,15.785)])
 flush(sisal)
 strip([(15.785,1.1),(15.785,2.6)])
 flush(rim)
 for r in (.64,1.28,6.65,7.3,10.8,11.5,15.74):
  strip([(r-.036,1.1),(r-.015,1.054),(r+.015,1.054),(r+.036,1.1)])
 for i in range(20):
  t=(i+.5)*pi/10
  def point(r,x,y):return (r*sin(t)+x*cos(t),y,r*cos(t)-x*sin(t))
  profile=[(-.033,1.1),(-.012,1.05),(.012,1.05),(.033,1.1)]
  for a,b in zip(profile,profile[1:]):
   face(point(1.28,*a),point(1.28,*b),point(11.5,*b),point(11.5,*a))
 flush(steel)
 print('model',file=log)

 def box(center,size,m,bevel,rot=0):
  bpy.ops.mesh.primitive_cube_add(size=1,location=center)
  o=bpy.context.object;o.name=m.name
  o.dimensions=size
  bpy.ops.object.transform_apply(location=False,rotation=False,scale=True)
  mod=o.modifiers.new('Edge','BEVEL');mod.width=bevel;mod.segments=2
  bpy.ops.object.modifier_apply(modifier=mod.name)
  o.data.materials.append(m)
  if m==wood:
   for loop in o.data.loops:
    x,y,z=o.data.vertices[loop.vertex_index].co
    o.data.uv_layers.active.data[loop.index].uv=(.5+(center[0]+x-.48*(y+.6))/40,.5+(z-.46*(y+.6))/40)
  o.rotation_euler.y=rot
 for i in range(5):box((8*i-16,3.2,0),(7.98,1.2,40),wood,.094)
 for i,(x,z) in enumerate([(-18,18),(18,18),(18,-18),(-18,-18)]):
  for rad,y,h,m in [(.49,2.59,.045,dark),(.42,2.53,.14,brass)]:
   bpy.ops.mesh.primitive_cylinder_add(vertices=24,radius=rad,depth=h,location=(x,y,z),rotation=(pi/2,0,0))
   o=bpy.context.object;o.name=m.name;o.data.materials.append(m)
   mod=o.modifiers.new('Lip','BEVEL');mod.width=.055;mod.segments=2
   bpy.ops.object.modifier_apply(modifier=mod.name)
  box((x,2.454,z),(.59,.018,.085),dark,.007,[.6,-.35,1.3,.22][i])
 bpy.ops.export_scene.gltf(filepath=os.path.abspath('dartboard.glb'),export_format='GLB',export_yup=True,export_image_format='AUTO',export_cameras=False,export_lights=False)
 print('export',os.stat('dartboard.glb').st_size,file=log)
 scene.render.engine='BLENDER_WORKBENCH'
 sh=scene.display.shading
 sh.light='STUDIO';sh.color_type='TEXTURE';sh.show_cavity=True;sh.cavity_type='BOTH'
 sh.curvature_ridge_factor=1.15;sh.curvature_valley_factor=1.4
 scene.view_settings.view_transform='Standard'
 scene.world.color=(.042,.035,.029)
 scene.render.resolution_x=scene.render.resolution_y=1024
 scene.render.resolution_percentage=100
 bpy.ops.object.camera_add()
 cam=scene.camera=bpy.context.object
 cam.data.type='ORTHO'
 for name,pos,scale in [('front',(0,-80,0),43),('angle',(36,-68,24),49)]:
  cam.location=pos;cam.rotation_euler=(Vector((0,2.4,0))-cam.location).to_track_quat('-Z','Y').to_euler()
  cam.data.ortho_scale=scale
  scene.render.filepath=os.path.abspath('preview_'+name+'.png')
  bpy.ops.render.render(write_still=True)
  print(name,file=log)
try:build()
except Exception:traceback.print_exc(file=log)
finally:log.close()
