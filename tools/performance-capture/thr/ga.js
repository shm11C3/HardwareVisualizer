// Analyse one recording of one application. Args: thr.bin pm.csv pid [gpushare.csv]
const fs=require('fs');const [,,bin,pmf,pidS,gf]=process.argv,pid=+pidS;const b=fs.readFileSync(bin),N=b.length/24|0;
const L=fs.readFileSync(pmf,'latin1').split(/\r?\n/),H=L.find(l=>l.startsWith('Application')).split(','),ix=n=>H.indexOf(n)-H.length;const chains={};const rows=L.map(l=>l.split(',')).filter(v=>v.length>=H.length&&+v[v.length+ix('ProcessID')]==pid);const col=(v,n)=>v[v.length+ix(n)];for(const v of rows)chains[col(v,'SwapChainAddress')]=(chains[col(v,'SwapChainAddress')]||0)+1;const main=Object.entries(chains).sort((a,b)=>b[1]-a[1])[0][0];
let f=rows.filter(v=>col(v,'SwapChainAddress')==main&&(ix('FrameType')<-H.length||!/Gen|XeSS|AFMF|DLSS/i.test(col(v,'FrameType')||''))).map(v=>({s:+col(v,'CPUStartQPC'),f:+col(v,'FrameTime'),cb:+col(v,'CPUBusy'),g:+col(v,'GPUBusy')})).filter(x=>x.s&&x.f>0).slice(20,-5);
const t0=Number(b.readBigInt64LE(0)),t1=Number(b.readBigInt64LE((N-1)*24));f=f.filter(x=>x.s>t0&&x.s+x.f*1e4<t1);
const own=new Map();for(let i=0;i<N;i++){const p=i*24;if(b[p+20]==1)own.set(b.readUInt32LE(p+8),b.readUInt32LE(p+12))}
const seg=new Map(),cur=new Map(),disk=new Map(),on=new Uint32Array(256);let prev=0,ooo=0;const add=(id,c)=>(seg.get(id)||seg.set(id,[]).get(id)).push(c);
for(let i=0;i<N;i++){const p=i*24,t=Number(b.readBigInt64LE(p)),A=b.readUInt32LE(p+8),B=b.readUInt32LE(p+12),k=b[p+20],F=b[p+21],c=b[p+23];if(t<prev)ooo++;prev=t;
 if(k==36){on[c]=A;for(const [id,st] of [[B,F==5?'W':'Q'],[A,'R']]){if(own.get(id)!=pid)continue;const x=cur.get(id);if(x){x.e=t;add(id,x)}cur.set(id,{s:t,e:0,k:st})}}
 else if(k==50&&own.get(A)==pid){const x=cur.get(A);if(x&&x.k=='W'){x.e=t;x.by=on[c];x.dpc=F&1;add(A,x);cur.set(A,{s:t,e:0,k:'Q'})}}
 else if(k==10&&own.get(A)==pid)(disk.get(A)||disk.set(A,[]).get(A)).push(t)}
const at=(v,t)=>{let l=0,h=v.length-1;while(l<h){const m=l+h+1>>1;v[m].s<=t?l=m:h=m-1}return l};const hit=(v,t)=>{const x=v[at(v,t)];return x&&x.k=='R'&&x.s<=t&&x.e>=t};
const over=(v,a,z,fn)=>{if(v)for(let i=at(v,a);i<v.length&&v[i].s<z;i++){const x=Math.max(a,v[i].s),y=Math.min(z,v[i].e);if(y>x)fn(v[i],x,y)}};
const sc=[...seg].map(([t,v])=>({t,a:f.filter(x=>hit(v,x.s)).length,p:f.filter(x=>hit(v,x.s+x.cb*1e4)).length})).sort((x,y)=>y.a+y.p-x.a-x.p);
const pc=x=>(100*x).toFixed(1)+'%',q=(a,p)=>[...a].sort((x,y)=>x-y)[Math.floor((a.length-1)*p)],R=sc[0].t;
console.log(`events ${N} (${((t1-t0)/1e7).toFixed(1)} s, out of order ${ooo}), threads ${seg.size}, swap chains ${Object.values(chains).join('/')}`);console.log(`frames ${f.length}, frame ms median ${q(f.map(x=>x.f),.5).toFixed(2)} p99 ${q(f.map(x=>x.f),.99).toFixed(2)}, GPU busy ${pc(f.reduce((s,x)=>s+x.g,0)/f.reduce((s,x)=>s+x.f,0))}`);
console.log('present thread candidates (start+present of '+f.length+'):',sc.slice(0,4).map(x=>`${x.t}: ${x.a}+${x.p}`).join(' | '));
// Walk back from the render thread through the threads of this program that woke it.
const walk=(id,a,z,d,o)=>over(seg.get(id),a,z,(c,x,y)=>{if(c.k!='W'){o[c.k]+=y-x;const m=o.who;if(c.k=='R')m[id]=(m[id]||0)+y-x;return}
 if(!c.dpc&&own.get(c.by)==pid&&c.by!=id&&d<12){o.hop=Math.max(o.hop,d+1);walk(c.by,x,y,d+1,o);return}
 const io=(disk.get(id)||[]).some(t=>t>=c.s&&Math.abs(t-c.e)<3000);const r=io?'disk':c.dpc?'interrupt':c.by==0?'idle cpu':own.get(c.by)==pid?'own (loop)':'other program '+own.get(c.by);o.wait[r]=(o.wait[r]||0)+y-x});
const report=(name,fs)=>{if(!fs.length)return;let tot=0;const d={R:0,Q:0,W:0},o={R:0,Q:0,wait:{},who:{},hop:0};for(const x of fs){const z=x.s+x.f*1e4;tot+=z-x.s;over(seg.get(R),x.s,z,(c,l,h)=>d[c.k]+=h-l);walk(R,x.s,z,0,o)}
 console.log(`\n${name} (${fs.length})\n  render thread: running ${pc(d.R/tot)} ready ${pc(d.Q/tot)} waiting ${pc(d.W/tot)}\n  following the threads that wake it (up to ${o.hop} steps): running ${pc(o.R/tot)} ready ${pc(o.Q/tot)} | waits: ${Object.entries(o.wait).sort((a,b)=>b[1]-a[1]).slice(0,5).map(([k,t])=>k+' '+pc(t/tot)).join(', ')||'none'}\n  time by thread: ${Object.entries(o.who).sort((a,b)=>b[1]-a[1]).slice(0,6).map(([k,t])=>k+' '+pc(t/tot)).join(', ')}`)};
const m=q(f.map(x=>x.f),.5),hi=q(f.map(x=>x.f),.95);report('all frames',f);report('slowest 5%',f.filter(x=>x.f>=hi&&x.f>m*1.2));
const T=(t1-t0);console.log('\nbusiest threads:',[...seg].map(([t,v])=>[t,v.reduce((s,c)=>s+(c.k=='R'?c.e-c.s:0),0)/T,v.reduce((s,c)=>s+(c.k=='Q'?c.e-c.s:0),0)/T]).sort((a,b)=>b[1]-a[1]).slice(0,8).map(x=>`${x[0]} ${pc(x[1])} (ready ${pc(x[2])})`).join(', '));
if(gf){const g={};for(const l of fs.readFileSync(gf,'utf8').trim().split('\n').slice(1)){const [t,p,e,r]=l.split(',');const x=g[p+'|'+e]??={t0:+t,r0:+r};x.t1=+t;x.r1=+r}console.log('GPU time by process:',Object.entries(g).map(([k,x])=>[k,(x.r1-x.r0)/(x.t1-x.t0||1)]).filter(x=>x[1]>.005).sort((a,b)=>b[1]-a[1]).slice(0,6).map(x=>(x[0].startsWith(pid+'|')?'GAME ':'pid ')+x[0]+' '+pc(x[1])).join(', '))}
