// Node 22.15+. Run from tools with node make_dartboard.mjs.
// Coordinates are glTF (right, up, toward player). Dimensions follow fnv-game/darts.rs.
import { writeFileSync } from 'node:fs';
import { crc32, deflateSync } from 'node:zlib';

const { PI, sin, cos, hypot, atan2, floor } = Math;
const turn = 2 * PI;
const rings = [.64, 1.28, 6.65, 7.3, 10.8, 11.5];
const order = [20,1,18,4,13,6,10,15,2,17,3,19,7,16,8,11,14,9,12,5];
const primitives = [], materials = [], bufferViews = [], accessors = [], images = [];
const parts = [];
let length = 0;
function append(bytes) {
    parts.push(bytes, Buffer.alloc((-bytes.length) & 3));
    length += bytes.length + ((-bytes.length) & 3);
}
function view(bytes) {
    const i = bufferViews.push({buffer:0, byteOffset:length, byteLength:bytes.length}) - 1;
    append(bytes);
    return i;
}
function attribute(values, size, bounds = {}) {
    const data = size === 1 ? new Uint16Array(values) : new Float32Array(values);
    return accessors.push({
        bufferView:view(Buffer.from(data.buffer)), componentType:size === 1 ? 5123 : 5126,
        count:values.length / size, type:['','SCALAR','VEC2','VEC3'][size], ...bounds
    }) - 1;
}

function word(n, big = false) {
    const b = Buffer.alloc(4);
    if (big) b.writeUInt32BE(n); else b.writeUInt32LE(n);
    return b;
}
function chunk(name, bytes) {
    const body = Buffer.concat([Buffer.from(name), bytes]);
    return Buffer.concat([word(bytes.length,true),body,word(crc32(body),true)]);
}
function texture(name, n, pixels) {
    const png = Buffer.concat([
        Buffer.from('89504e470d0a1a0a','hex'),
        chunk('IHDR',Buffer.concat([word(n,true),word(n,true),Buffer.from([8,2,0,0,0])])),
        chunk('IDAT',deflateSync(pixels)), chunk('IEND',Buffer.alloc(0))
    ]);
    images.push({name,bufferView:view(png),mimeType:'image/png'});
}

// Cut fibre ends, streaks of compressed bundles and pinholes in the high-wear areas.
let seed = 2783;
function random() {
    seed = (Math.imul(seed,1664525) + 1013904223) >>> 0;
    return seed / 4294967296;
}
const n = 1024, stride = n*3+1;
const color = Buffer.alloc(n*stride), normal = Buffer.alloc(n*stride);
const height = Float32Array.from({length:n*n}, () => random()-.5);
for (let i=0; i<780; i++) {
    const spread = i<340 ? 85 : 730;
    const x = floor(n/2+(random()-.5)*spread);
    const y = floor(n/2+(random()-.5)*spread)-(i<180 ? 224 : 0);
    height[y*n+x] -= 2;
    height[y*n+x+1] -= .85;
}
for (let j=0; j<n; j++) for (let i=0; i<n; i++) {
    const x = (i+.5)/32-16, y = 16-(j+.5)/32;
    const r = hypot(x,y), angle = atan2(x,y);
    const light = floor(angle*20/turn+.5) & 1;
    const band = (r>=rings[2] && r<rings[3]) || r>=rings[4];
    const red = [167,44,31], green = [30,105,77];
    const dye = r>rings[5] ? [29,28,26] : r<rings[0] ? red : r<rings[1] ? green :
        band ? (light ? green : red) : light ? [231,207,159] : [40,35,30];
    const k = j*n+i, p = j*stride+1+3*i;
    const grain = height[k]*38 + height[(k+1)%height.length]*12
        + height[floor(j/8)*n+i]*13 + height[floor(j/23)*n+floor(i/21)]*10;
    const dx = height[k]-height[(k+1)%height.length];
    const dy = height[(k+n)%height.length]-height[k];
    const scale = 124/hypot(dx,dy,2);
    for (let c=0; c<3; c++) {
        color[p+c] = Math.max(0,Math.min(255,dye[c]+Math.round(grain/6)*6));
        normal[p+c] = 128+Math.round([dx,dy,2][c]*scale/4)*4;
    }
}
texture('Pressed bristle',n,color);
const half = n/2, row = half*3+1;
const relief = Buffer.alloc(half*row);
for (let j=0; j<half; j++)
    normal.copy(relief,j*row+1,j*stride+1,j*stride+row);
texture('Cut ends',half,relief);

let xyz = [], normals = [], indices = [];
function vertex(x,y,z,a,b,c) {
    const len = hypot(a,b,c);
    normals.push(a/len,b/len,c/len);
    return xyz.push(x,y,z)/3-1;
}
function quad(a,b,c,d) {
    indices.push(a,b,c,a,c,d);
}
function finish(name, rgb, metallicFactor, roughnessFactor, textured=false) {
    const pbr = {baseColorFactor:[...rgb,1],metallicFactor,roughnessFactor};
    const mat = {name,pbrMetallicRoughness:pbr};
    const axes = [0,1,2].map(i=>xyz.filter((_,k)=>k%3===i));
    const attributes = {
        POSITION:attribute(xyz,3,{min:axes.map(a=>Math.min(...a)),max:axes.map(a=>Math.max(...a))}),
        NORMAL:attribute(normals,3)
    };
    if (textured) {
        const uv = axes[0].flatMap((x,i)=>[.5+x/32,.5-axes[1][i]/32]);
        attributes.TEXCOORD_0 = attribute(uv,2);
        pbr.baseColorTexture = {index:0};
        mat.normalTexture = {index:1};
    }
    primitives.push({attributes,indices:attribute(indices,1),material:materials.push(mat)-1});
    xyz = []; normals = []; indices = [];
}

// Revolve a profile of (radius, depth), from inside to outside on the front.
function lathe(profile, steps=160) {
    for (let k=1; k<profile.length; k++) {
        const [r,d] = profile[k-1], [s,e] = profile[k];
        const start = xyz.length/3;
        for (let i=0; i<steps; i++) {
            const a = turn*i/steps, x = cos(a), y = sin(a);
            for (const [radius,depth] of [profile[k-1],profile[k]])
                vertex(radius*x,radius*y,-depth,x*(e-d),y*(e-d),s-r);
            const u = start+2*i, v = start+2*((i+1)%steps);
            if (r===0) indices.push(u,u+1,v+1);
            else if (s===0) indices.push(u,u+1,v);
            else quad(u,u+1,v+1,v);
        }
    }
}
lathe([[0,1.1],[15.32,1.1],[15.46,1.16],[15.54,1.31],[15.54,3.62],[15.4,3.8]]);
finish('Sisal',[1,1,1],0,.89,true);
lathe([[15.29,1.12],[15.35,1.01],[15.6,1.01],[15.75,1.13],[15.758,1.28],
       [15.758,3.55],[15.71,3.7],[15.55,3.8],[0,3.8]],112);
finish('Blackened steel binding',[.028,.025,.023],.55,.43);

function hoop(radius,depth,width,steps=160) {
    lathe(Array.from({length:9},(_,i)=>{
        const a = i*turn/8;
        return [radius-width*cos(a),depth-width*sin(a)];
    }),steps);
}
// Sweep a round wire along a planar path, sharing the join at each bend.
// Sections sit on the bisector of the two segments and the in-plane offset is
// mitred (1/cos of half the turn), so sharp corners stay flush instead of
// leaving a spur.
function wire(path,depth,width) {
    let prev;
    const dir = (p,q) => { const l = hypot(q[0]-p[0],q[1]-p[1]) || 1; return [(q[0]-p[0])/l,(q[1]-p[1])/l]; };
    for (let i=0; i<path.length; i++) {
        const [x,y] = path[i];
        const din = dir(path[Math.max(0,i-1)],path[i]), dout = dir(path[i],path[Math.min(i+1,path.length-1)]);
        const i0 = i ? din : dout, o0 = i<path.length-1 ? dout : din;
        const sx = i0[0]+o0[0], sy = i0[1]+o0[1], sl = hypot(sx,sy) || 1;
        const tx = sx/sl, ty = sy/sl;
        const miter = 1/Math.max(.3,tx*i0[0]+ty*i0[1]), start = xyz.length/3;
        for (let j=0; j<8; j++) {
            const angle = turn*j/8;
            const nx = -ty*cos(angle), ny = tx*cos(angle), nz = sin(angle);
            vertex(x+nx*width*miter,y+ny*width*miter,-depth+nz*width,nx,ny,nz);
            const k = (j+1)%8;
            if (i) quad(prev+j,prev+k,start+k,start+j);
        }
        prev = start;
    }
}
for (const r of rings) hoop(r,1.04,.06,r<2 ? 64 : 160);
for (let i=0; i<20; i++) {
    const a = (i+.5)*turn/20;
    wire([1.28,11.5].map(r=>[r*sin(a),r*cos(a)]),1.048,.056);
}
// Spring clips pin both rails down. Nickel staples seated across both rails.
for (let i=0; i<4; i++) {
    const a = (i*5+.5)*turn/20;
    for (const r of [12.07,14.98]) {
        const ends = [r-.24,r+.24].map(v=>[v*sin(a),v*cos(a)]);
        wire(ends,.898,.084);
        for (const end of ends) pin(...end);
    }
}
finish('Nickel spider',[.63,.59,.51],.82,.29);

function pin(x,y) {
    const start = xyz.length;
    lathe([[.068,.875],[.068,1.12]],6);
    for (let i=start; i<xyz.length; i+=3) {
        xyz[i]+=x; xyz[i+1]+=y;
    }
}

// Hand-bent enamel digits. Each pair of digits in a path is a point on a 4 by 8 grid.
const digits = [
    '103041473818070110', '062820', '07183847460040',
    '083847452443413000', '3830 180242',
    '4808043443413000', '38180701103041433404', '084810',
    '1030414334140507183847453414030110', '10304147381807051444'
];
hoop(12.07,.96,.072,120);
hoop(14.98,.96,.072,120);
for (let i=0; i<20; i++) {
    const a = i*turn/20, label = String(order[i]);
    for (let j=0; j<label.length; j++) {
        const cx = 13.52*sin(a)+(j-(label.length-1)/2)*1.48;
        for (const stroke of digits[label[j]].split(' ')) {
            const path = stroke.match(/../g).map(([x,y])=>
                [cx+(x-2)*.274,13.52*cos(a)+(y-4)*.245]);
            wire(path,.875,.106);
            // Short pins set the wire into the catch ring at two points.
            pin(...path[0]);
            pin(...path[Math.floor(path.length/2)]);
        }
    }
}
finish('Ivory enamel',[.92,.78,.52],.14,.35);

function disc(x,y,r,front,back) {
    const offset = xyz.length;
    lathe([[0,front],[r*.85,front],[r,front+.05],[r,back],[0,back]],24);
    for (let i=offset; i<xyz.length; i+=3) {
        xyz[i]+=x; xyz[i+1]+=y;
    }
}
// Rolled seams on the outside of the binding.
for (const d of [1.43,3.39]) lathe([[15.758,d],[15.785,d+.02],[15.758,d+.09]],112);
for (const x of [-16.06,16.06]) disc(x,0,.32,3.17,3.43);
finish('Brass hardware',[.59,.31,.087],.76,.36);
for (const x of [-16.06,16.06]) {
    disc(x,0,.86,3.4,3.8);
    wire([[x-.2,-.07],[x+.2,.07]],3.165,.04);
}
finish('Wall mount',[.08,.065,.05],.64,.49);

const triangles = primitives.reduce((sum,p)=>sum+accessors[p.indices].count/3,0);
const doc = {
    asset:{version:'2.0',generator:'NVForever saloon dartboard'}, scene:0,
    scenes:[{nodes:[0]}], nodes:[{mesh:0}], meshes:[{primitives}],
    materials, images, textures:images.map((_,source)=>({source})),
    accessors, bufferViews, buffers:[{byteLength:length}]
};
const json = Buffer.from(JSON.stringify(doc));
const header = Buffer.concat([json,Buffer.alloc((-json.length)&3,32)]);
const size = 28+header.length+length;
console.log({triangles,size});
if (triangles>25000 || size>2621440) throw Error('Board exceeds budget');
writeFileSync('../assets/dartboard.glb',Buffer.concat([
    Buffer.from('glTF'),word(2),word(size),word(header.length),Buffer.from('JSON'),
    header,word(length),Buffer.from('BIN\0'),...parts
]));
