// args: out label pid
const fs=require('fs');const [,,o,l,ps]=process.argv,pid=+ps,b=fs.readFileSync(`${o}/${l}.bin`),N=b.length/24|0;
const L=fs.readFileSync(`${o}/${l}-pm.csv`,'latin1').split(/\r?\n/),h=L.find(x=>x.startsWith('Application,')).split(','),i=n=>h.indexOf(n);
let f=L.filter(x=>x.startsWith('Cities2.exe,'+pid+',')&&x.split(',').length==h.length).map(x=>x.split(',')).map(x=>({s:+x[i('CPUStartQPC')],f:+x[i('FrameTime')],cb:+x[i('CPUBusy')],cw:+x[i('CPUWait')],g:+x[i('GPUBusy')]})).slice(20,-5);
const t0=Number(b.readBigInt64LE(0)),t1=Number(b.readBigInt64LE((N-1)*24));f=f.filter(x=>x.s>t0&&x.s+x.f*1e4<t1);
const own=new Set();for(let k=0;k<N;k++)if(b[k*24+20]==1&&b.readUInt32LE(k*24+12)==pid)own.add(b.readUInt32LE(k*24+8));
const R=new Map(),on=new Map();for(let k=0;k<N;k++){const p=k*24;if(b[p+20]!=36)continue;const t=Number(b.readBigInt64LE(p)),A=b.readUInt32LE(p+8),B=b.readUInt32LE(p+12);if(own.has(B)&&on.has(B)){(R.get(B)||R.set(B,[]).get(B)).push([on.get(B),t]);on.delete(B)}if(own.has(A))on.set(A,t)}
const at=(v,t)=>{let a=0,z=v.length-1;while(a<z){const m=a+z+1>>1;v[m][0]<=t?a=m:z=m-1}return v[a]};const run=(v,t)=>{const x=at(v,t);return x[0]<=t&&x[1]>=t};
const thru=(v,a,z)=>{const x=at(v,a);return x[0]<=a&&x[1]>=z};
const T=[...R].map(([t,v])=>({t,share:v.reduce((s,x)=>s+x[1]-x[0],0)/(t1-t0),st:f.filter(x=>run(v,x.s)).length,pr:f.filter(x=>run(v,x.s+x.cb*1e4)).length,en:f.filter(x=>run(v,x.s+(x.cb+x.cw)*1e4)).length,th:f.filter(x=>thru(v,x.s+x.cb*1e4,x.s+(x.cb+x.cw)*1e4)).length,mid:[.2,.4,.6,.8].map(q=>f.filter(x=>run(v,x.s+x.cb*q*1e4)).length/f.length)})).sort((a,b)=>b.st+b.pr-a.st-a.pr).slice(0,3);
const q=(a,p)=>[...a].sort((x,y)=>x-y)[Math.floor((a.length-1)*p)];
console.log(`## ${l} frames ${f.length}`);for(const x of T)console.log(`  thr ${x.t} runs ${(x.share*100).toFixed(0)}% start ${x.st} present ${x.pr} presentEnd ${x.en} throughPresent ${x.th} mid-frame ${x.mid.map(m=>(m*100).toFixed(0)).join('/')}%`);
const s=[...f].sort((a,b)=>a.f-b.f),n=s.length,g=[['fastest 25%',s.slice(0,n>>2)],['middle 50%',s.slice(n>>2,n*3>>2)],['slowest 25%',s.slice(n*3>>2)],['slowest 5%',s.slice(Math.floor(n*.95))]];
for(const [k,a] of g)console.log(`  ${k}: frame ${q(a.map(x=>x.f),.5).toFixed(1)} ms, GPU busy ${q(a.map(x=>x.g),.5).toFixed(1)} ms, share ${(q(a.map(x=>x.g/x.f),.5)*100).toFixed(0)}%`);
