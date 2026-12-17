import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';

function decodePngRgba(data){
 if(data.subarray(0,8).toString('hex')!=='89504e470d0a1a0a')throw Error('Invalid PNG');
 const w=data.readUInt32BE(16),h=data.readUInt32BE(20);
 let i=8;const parts=[];
 while(i<data.length){const n=data.readUInt32BE(i),tag=data.toString('ascii',i+4,i+8);if(tag==='IDAT')parts.push(data.subarray(i+8,i+8+n));i+=n+12;if(tag==='IEND')break;}
 const raw=zlib.inflateSync(Buffer.concat(parts)),px=Buffer.alloc(w*h*4),stride=w*4;let off=0;
 for(let r=0;r<h;r++){
  const f=raw[off++],dst=r*stride;
  for(let x=0;x<stride;x++){
   const c=raw[off++],a=x>=4?px[dst+x-4]:0,b=r?px[dst-stride+x]:0,ul=r&&x>=4?px[dst-stride+x-4]:0;
   let p=0;if(f===1)p=a;else if(f===2)p=b;else if(f===3)p=(a+b)>>1;else if(f===4){const q=a+b-ul,da=Math.abs(q-a),db=Math.abs(q-b),dc=Math.abs(q-ul);p=da<=db&&da<=dc?a:db<=dc?b:ul;}
   px[dst+x]=(c+p)&255;
  }
 }
 return {w,h,at:(u,v)=>{const x=Math.min(w-1,Math.max(0,Math.floor(u*w))),y=Math.min(h-1,Math.max(0,Math.floor(v*h))),o=(y*w+x)*4;return [px[o],px[o+1],px[o+2],px[o+3]];}};
}

function assertOrientationMatchesMaster(img,label){
 // Upper-right (0.70, 0.28) must be saturated blue orb, never frosted white
 const ur=img.at(0.70,0.28);
 if(!(ur[2]-ur[0]>120&&ur[3]>220))throw Error(`${label} upper-right orb mismatch: ${ur.join(',')}`);
 // Upper-left (0.24, 0.24) must be light tile ground, never the old upper-left blue/cyan orb
 const ul=img.at(0.24,0.24);
 if(!(ul[0]>215&&ul[1]>220&&ul[2]>225&&ul[2]-ul[0]<35))throw Error(`${label} upper-left still has legacy orb: ${ul.join(',')}`);
 // Lower-left (0.28, 0.68) must be bright frosted white glass pane
 const ll=img.at(0.28,0.68);
 if(!(ll[0]>225&&ll[1]>228&&ll[2]>235&&ll[3]>220))throw Error(`${label} lower-left glass mismatch: ${ll.join(',')}`);
}

const build=process.argv[2]?path.resolve(process.argv[2]):path.resolve('build');
const png=fs.readFileSync(path.join(build,'icon.png'));
if(png.readUInt32BE(16)!==1024||png.readUInt32BE(20)!==1024)throw Error('Master PNG size');
assertOrientationMatchesMaster(decodePngRgba(png),'icon.png@1024');

const ico=fs.readFileSync(path.join(build,'icon.ico'));
if(ico.readUInt16LE(0)!==0||ico.readUInt16LE(2)!==1||ico.readUInt16LE(4)!==7)throw Error('ICO header');
const expected=[16,24,32,48,64,128,256];
for(let i=0;i<expected.length;i++){
 const o=6+i*16,s=ico[o]||256,n=ico.readUInt32LE(o+8),pos=ico.readUInt32LE(o+12);
 if(s!==expected[i]||ico[o+1]!==ico[o]||pos+n>ico.length)throw Error(`ICO frame ${i}`);
 const p=ico.subarray(pos,pos+n);
 if(p.subarray(1,4).toString('ascii')!=='PNG'||p.readUInt32BE(16)!==s||p.readUInt32BE(20)!==s)throw Error(`ICO ${s} PNG`);
 const smallPath=path.join(build,'brand','small-sizes',`Fylura_${s}.png`);
 if(s<=64&&fs.existsSync(smallPath)&&!fs.readFileSync(smallPath).equals(p))throw Error(`ICO ${s} not native`);
 assertOrientationMatchesMaster(decodePngRgba(p),`icon.ico@${s}`);
}
for(const variant of ['installerIcon.ico','uninstallerIcon.ico','installerHeaderIcon.ico']){
 if(!fs.readFileSync(path.join(build,variant)).equals(ico))throw Error(`${variant} out of sync with icon.ico`);
}
const icns=fs.readFileSync(path.join(build,'icon.icns'));
if(icns.toString('ascii',0,4)!=='icns'||icns.readUInt32BE(4)!==icns.length)throw Error('ICNS header');
let pos=8,count=0;
while(pos<icns.length){
 const n=icns.readUInt32BE(pos+4);
 if(n<=8||pos+n>icns.length||icns.toString('ascii',pos+9,pos+12)!=='PNG')throw Error('ICNS slot');
 assertOrientationMatchesMaster(decodePngRgba(icns.subarray(pos+8,pos+n)),`icon.icns#${count}`);
 pos+=n;count++;
}
if(count!==11||pos!==icns.length)throw Error('ICNS count');
console.log('Fylura PNG/ICO/ICNS content, orientation parity, and native small frames: PASS');
