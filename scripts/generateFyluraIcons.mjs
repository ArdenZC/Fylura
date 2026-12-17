import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';
import { fileURLToPath } from 'node:url';
// Fylura source of truth (aligned 1:1 with build/icon.png):
// blue orb at upper right (cx=644, cy=380, r=220), frosted glass pane at lower left (x=160, y=344, 520x520, r=96).
// Native small-size frames (16–64px) are optically redrawn with 4x4 supersampling so taskbar/titlebar icons stay razor-sharp.
const repo=path.resolve(path.dirname(fileURLToPath(import.meta.url)),'..');
const argv=process.argv.slice(2), idx=argv.indexOf('--output');
if(idx!==-1&&!argv[idx+1])throw Error('--output requires a path');
const build=idx===-1?path.join(repo,'build'):path.resolve(argv[idx+1]);
const icoSizes=[16,24,32,48,64,128,256];
const icnsSlots=[['icp4',16],['icp5',32],['icp6',64],['ic07',128],['ic08',256],['ic09',512],['ic10',1024],['ic11',32],['ic12',64],['ic13',256],['ic14',512]];
const sizes=[...new Set([...icoSizes,...icnsSlots.map(([,s])=>s),1024])];
const clamp=(x,a=0,b=1)=>Math.min(b,Math.max(a,x));
const smooth=t=>{const c=clamp(t);return c*c*(3-2*c);};
const mix=(a,b,t)=>a+(b-a)*clamp(t);
const between=(a,b,t)=>[0,1,2].map(i=>mix(a[i],b[i],t));
function over(dst,src,alpha){
 const sa=clamp(alpha),da=dst[3]/255,outA=sa+da*(1-sa);
 if(!outA)return [0,0,0,0];
 const k=sa/outA,j=da*(1-sa)/outA;
 return [src[0]*k+dst[0]*j,src[1]*k+dst[1]*j,src[2]*k+dst[2]*j,255*outA];
}
function roundedBoxSdf(u,v,x,y,w,h,r){
 const qx=Math.abs(u-(x+w/2))-(w/2-r),qy=Math.abs(v-(y+h/2))-(h/2-r);
 return Math.hypot(Math.max(qx,0),Math.max(qy,0))+Math.min(Math.max(qx,qy),0)-r;
}
function pixel(u,v,size){
 const small=size<=64,edge=1024/size,aa=Math.max(1,edge*.62),cover=d=>clamp(.5-d/aa);
 let p=[0,0,0,0];
 // Full-bleed 1024x1024 rounded squircle matching build/icon.png bounds (0..1023, r=224)
 const d=roundedBoxSdf(u,v,0,0,1024,1024,224);
 const tile=cover(d);
 if(!tile)return p;
 const bgT=clamp((u+v)/2048);
 p=over(p,between([248,250,253],[226,233,242],bgT),tile);
 // Subtle crisp outer tile definition so light taskbar backgrounds keep a clean boundary
 const tileRim=clamp((d+edge*.85)/aa+.5)-clamp(d/aa+.5);
 p=over(p,[24,48,80],tileRim*.085*tile);

 // Upper-right blue orb: top=160, right=160, size=440 -> center (644, 380), radius 220
 const cx=644,cy=380,orbR=220;
 const dx=u-cx,dy=v-cy,dist=Math.hypot(dx,dy);
 const halo=smooth(1-Math.max(dist-orbR,0)/115);
 if(halo>0&&dist>orbR)p=over(p,[12,126,255],halo*.14*tile);
 const sphere=cover(dist-orbR)*tile;
 if(sphere){
  const g=clamp(((u-(cx-orbR))+(v-(cy-orbR)))/(4*orbR));
  const c=between([0,122,255],[79,172,254],g);
  p=over(p,c,sphere);
 }

 // Lower-left frosted glass pane: left=160, bottom=160, size=520 -> x=160, y=344, r=96
 const pw=520,ph=520,px=160,py=344,pr=96;
 // Soft drop shadow beneath the glass pane onto the tile
 const sd=roundedBoxSdf(u,v,px,py+18,pw,ph,pr);
 if(sd>-12&&sd<72){
  const sh=smooth(1-Math.max(sd,0)/68);
  p=over(p,[14,34,64],sh*.095*tile);
 }
 const pd=roundedBoxSdf(u,v,px,py,pw,ph,pr);
 const pane=cover(pd)*tile;
 if(pane){
  // Frosted refraction of the upper-right blue orb through the lower-left white glass
  const orbFrost=smooth(1-Math.max(dist-(orbR-54),0)/195);
  const baseFrost=between([250,252,255],[242,246,252],clamp(((u-px)+(v-py))/(pw+ph)));
  const frostColor=between(baseFrost,[132,206,255],orbFrost*.92);
  p=over(p,frostColor,pane*(small?(size<=24?.96:.93):.88));
  const border=small?(size<=24?1.2:1.05)*edge:Math.max(4,edge*.75);
  const borderCov=clamp((pd+border)/aa+.5)-clamp(pd/aa+.5);
  p=over(p,[255,255,255],borderCov*(small?.96:.9)*tile);
 }
 return p;
}
function render(size){
 const raw=Buffer.alloc((size*4+1)*size),scale=1024/size,n=size<=64?4:1;let k=0;
 for(let y=0;y<size;y++){
  raw[k++]=0;
  for(let x=0;x<size;x++){
   const sum=[0,0,0,0];
   for(let j=0;j<n;j++)for(let i=0;i<n;i++){
    const p=pixel((x+(i+.5)/n)*scale,(y+(j+.5)/n)*scale,size);
    for(let t=0;t<4;t++)sum[t]+=p[t];
   }
   for(let t=0;t<4;t++)raw[k++]=Math.round(sum[t]/(n*n));
  }
 }
 return png(size,raw);
}
const ct=Array.from({length:256},(_,i)=>{let c=i;for(let k=0;k<8;k++)c=(c&1)?0xedb88320^(c>>>1):c>>>1;return c>>>0;});
function crc(b){let c=0xffffffff;for(const x of b)c=ct[(c^x)&255]^(c>>>8);return(c^0xffffffff)>>>0;}
function chunk(tag,payload){
 const len=Buffer.alloc(4),sum=Buffer.alloc(4),t=Buffer.from(tag,'ascii');
 len.writeUInt32BE(payload.length);sum.writeUInt32BE(crc(Buffer.concat([t,payload])));
 return Buffer.concat([len,t,payload,sum]);
}
function png(s,raw){
 const h=Buffer.alloc(13);h.writeUInt32BE(s,0);h.writeUInt32BE(s,4);h[8]=8;h[9]=6;
 return Buffer.concat([Buffer.from([137,80,78,71,13,10,26,10]),chunk('IHDR',h),chunk('IDAT',zlib.deflateSync(raw,{level:9})),chunk('IEND',Buffer.alloc(0))]);
}
// Preserve the approved high-resolution icon; only optical small-frame work
// is redrawn. The tracked 1024px master remains untouched.
function decodeMasterPng(data){
 if(data.subarray(0,8).toString('hex')!=='89504e470d0a1a0a')throw Error('Invalid PNG master');
 const w=data.readUInt32BE(16),h=data.readUInt32BE(20),depth=data[24],type=data[25],interlace=data[28];
 if(w!==1024||h!==1024||depth!==8||type!==6||interlace!==0)throw Error('Expected 1024px RGBA PNG master');
 let i=8;const parts=[];
 while(i<data.length){const n=data.readUInt32BE(i),tag=data.toString('ascii',i+4,i+8);if(tag==='IDAT')parts.push(data.subarray(i+8,i+8+n));i+=n+12;if(tag==='IEND')break;}
 const raw=zlib.inflateSync(Buffer.concat(parts)),pixels=Buffer.alloc(w*h*4),stride=w*4;let offset=0;
 for(let row=0;row<h;row++){
  const filter=raw[offset++];if(filter>4)throw Error('Unsupported PNG filter');
  const dst=row*stride;
  for(let x=0;x<stride;x++){
   const c=raw[offset++],a=x>=4?pixels[dst+x-4]:0,b=row?pixels[dst-stride+x]:0,ul=row&&x>=4?pixels[dst-stride+x-4]:0;
   let pred=0;
   if(filter===1)pred=a;else if(filter===2)pred=b;else if(filter===3)pred=Math.floor((a+b)/2);
   else if(filter===4){const p=a+b-ul,da=Math.abs(p-a),db=Math.abs(p-b),dc=Math.abs(p-ul);pred=da<=db&&da<=dc?a:db<=dc?b:ul;}
   pixels[dst+x]=(c+pred)&255;
  }
 }
 return pixels;
}
function downsampleMaster(pixels,size){
 if(1024%size)throw Error('Expected integral icon scale');
 const f=1024/size,out=Buffer.alloc((size*4+1)*size);let at=0;
 for(let y=0;y<size;y++){
  out[at++]=0;
  for(let x=0;x<size;x++){
   let r=0,g=0,b=0,a=0;
   for(let dy=0;dy<f;dy++)for(let dx=0;dx<f;dx++){
    const p=((y*f+dy)*1024+x*f+dx)*4,al=pixels[p+3];
    r+=pixels[p]*al;g+=pixels[p+1]*al;b+=pixels[p+2]*al;a+=al;
   }
   out[at++]=a?Math.round(r/a):0;out[at++]=a?Math.round(g/a):0;out[at++]=a?Math.round(b/a):0;
   out[at++]=Math.round(a/(f*f));
  }
 }
 return png(size,out);
}
function ico(m){
 const h=Buffer.alloc(6+16*icoSizes.length);h.writeUInt16LE(1,2);h.writeUInt16LE(icoSizes.length,4);
 let off=h.length;const payload=[];
 for(const [i,s] of icoSizes.entries()){
  const b=m.get(s),o=6+i*16;h[o]=s===256?0:s;h[o+1]=s===256?0:s;
  h.writeUInt16LE(1,o+4);h.writeUInt16LE(32,o+6);h.writeUInt32LE(b.length,o+8);h.writeUInt32LE(off,o+12);
  off+=b.length;payload.push(b);
 }
 return Buffer.concat([h,...payload]);
}
function icns(m){
 const blocks=icnsSlots.map(([type,s])=>{
  const b=m.get(s),h=Buffer.alloc(8);h.write(type,0,4,'ascii');h.writeUInt32BE(b.length+8,4);return Buffer.concat([h,b]);
 });
 const h=Buffer.alloc(8);h.write('icns',0,4,'ascii');h.writeUInt32BE(8+blocks.reduce((n,b)=>n+b.length,0),4);
 return Buffer.concat([h,...blocks]);
}
fs.mkdirSync(build,{recursive:true});
const approvedMaster=fs.readFileSync(path.join(build,'icon.png'));
const sourcePixels=decodeMasterPng(approvedMaster);
const frames=new Map(sizes.map(s=>[s,s===1024?approvedMaster:s<=64?render(s):downsampleMaster(sourcePixels,s)]));
fs.writeFileSync(path.join(build,'icon.png'),frames.get(1024));
const icoData=ico(frames);
for(const name of ['icon.ico','installerIcon.ico','uninstallerIcon.ico','installerHeaderIcon.ico'])fs.writeFileSync(path.join(build,name),icoData);
fs.writeFileSync(path.join(build,'icon.icns'),icns(frames));
const qa=path.join(build,'brand','small-sizes');fs.mkdirSync(qa,{recursive:true});
for(const s of [16,24,32,48,64])fs.writeFileSync(path.join(qa,`Fylura_${s}.png`),frames.get(s));
console.log('Fylura PNG, ICO and ICNS generated; 16–64 px are optical native-size rasters');
