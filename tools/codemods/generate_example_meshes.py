# Original procedural demonstration assets; GPL-3.0-or-later.
# Copyright (C) 2026 NVForever contributors. AI-assisted-by: Codex.
import argparse
import json
import struct
import zlib
from pathlib import Path


def png(color):
    def chunk(tag, data):
        return struct.pack('>I', len(data)) + tag + data + struct.pack('>I', zlib.crc32(tag + data) & 0xffffffff)
    pixels = bytes([0, *color, *color, 0, *color, *color])
    return b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', 2, 2, 8, 6, 0, 0, 0)) + chunk(b'IDAT', zlib.compress(pixels, 9)) + chunk(b'IEND', b'')


def make(parts, color):
    positions = [(-.5,-.5,-.5),(.5,-.5,-.5),(.5,.5,-.5),(-.5,.5,-.5),(-.5,-.5,.5),(.5,-.5,.5),(.5,.5,.5),(-.5,.5,.5)]
    uv = [(0,0),(1,0),(1,1),(0,1),(0,0),(1,0),(1,1),(0,1)]
    indices = [0,2,1,0,3,2,4,5,6,4,6,7,0,1,5,0,5,4,1,2,6,1,6,5,2,3,7,2,7,6,3,0,4,3,4,7]
    binary = bytearray(); views=[]
    def add(data, target=None):
        while len(binary)%4: binary.append(0)
        offset=len(binary);binary.extend(data); view={'buffer':0,'byteOffset':offset,'byteLength':len(data)}
        if target is not None:view['target']=target
        views.append(view);return len(views)-1
    pos=add(b''.join(struct.pack('<3f',*p) for p in positions),34962)
    tex=add(b''.join(struct.pack('<2f',*p) for p in uv),34962)
    idx=add(struct.pack('<36H',*indices),34963)
    img=add(png(color))
    nodes=[{'name':'root','children':list(range(1,len(parts)+1))}]
    # Match nvf-play::space::to_bevy: game +Z becomes glTF +Y and
    # game +Y (north/forward) becomes glTF -Z. Extents only permute.
    for name, translation, scale in parts:
        x, y, z = translation
        sx, sy, sz = scale
        nodes.append({'name':name, 'mesh':0, 'translation':[x, z, -y], 'scale':[sx, sz, sy]})
    doc={'asset':{'version':'2.0','generator':'NVForever original primitive examples'},'scene':0,'scenes':[{'nodes':[0]}], 'nodes':nodes,
      'meshes':[{'primitives':[{'attributes':{'POSITION':0,'TEXCOORD_0':1},'indices':2,'material':0}]}],
      'materials':[{'pbrMetallicRoughness':{'baseColorTexture':{'index':0},'metallicFactor':0.0,'roughnessFactor':0.8}}],
      'textures':[{'source':0}], 'images':[{'bufferView':img,'mimeType':'image/png'}],
      'buffers':[{'byteLength':len(binary)}], 'bufferViews':views,
      'accessors':[{'bufferView':pos,'componentType':5126,'count':8,'type':'VEC3','min':[-.5,-.5,-.5],'max':[.5,.5,.5]},
                   {'bufferView':tex,'componentType':5126,'count':8,'type':'VEC2'},
                   {'bufferView':idx,'componentType':5123,'count':36,'type':'SCALAR'}]}
    j=json.dumps(doc,sort_keys=True,separators=(',',':'),ensure_ascii=True).encode('ascii')
    j+=b' '*((-len(j))%4);binary.extend(b'\0'*((-len(binary))%4))
    return struct.pack('<4sII',b'glTF',2,12+8+len(j)+8+len(binary))+struct.pack('<I4s',len(j),b'JSON')+j+struct.pack('<I4s',len(binary),b'BIN\0')+binary


def main():
    parser=argparse.ArgumentParser();parser.add_argument('--output-root',type=Path,required=True);args=parser.parse_args()
    assets={
      'bounty-camp/assets/bounty_kiosk.glb':([('pedestal',[0,0,32],[24,24,64]),('screen',[0,0,72],[32,8,20])],(45,120,130,255)),
      'wasteland-companion/assets/camp_beacon.glb':([('base',[0,0,8],[28,28,16]),('beacon',[0,0,40],[12,12,64])],(230,170,50,255)),
      'wasteland-buggy/assets/mojave_buggy.glb':([('chassis',[0,0,28],[120,64,24]),('wheel_fl',[-40,38,12],[24,12,24]),('wheel_fr',[40,38,12],[24,12,24]),('wheel_rl',[-40,-38,12],[24,12,24]),('wheel_rr',[40,-38,12],[24,12,24]),('steering_wheel',[0,15,46],[18,4,18])],(170,80,35,255))}
    for relative,(parts,color) in assets.items():
        path=args.output_root/relative;path.parent.mkdir(parents=True,exist_ok=True);path.write_bytes(make(parts,color))
if __name__=='__main__':main()
