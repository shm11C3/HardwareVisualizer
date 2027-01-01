// Exact scores of the best thread candidates, and which process wakes the render thread.
const fs=require('fs');const o=process.argv[2];const b=fs.readFileSync(o+'/thr.bin'),N=b.length/24|0;const runs=JSON.parse(fs.readFileSync(o+'/runs.json'));
const pids=new Set(runs.map(r=>r.pid)),owner=new Map(),sw=new Map(),cur=new Map(),on=new Uint32Array(256);
for(let i=0;i<N;i++){const p=i*24;if(b[p+20]==1)owner.set(b.readUInt32LE(p+8),b.readUInt32LE(p+12))}
const rt=new Map(runs.map(r=>[r.tid,r])),wake=new Map();
for(let i=0;i<N;i++){const p=i*24,k=b[p+20],t=Number(b.readBigInt64LE(p)),a=b.readUInt32LE(p+8),q=b.readUInt32LE(p+12),c=b[p+23];
 if(k==36){on[c]=a;const x=cur.get(q);if(x!=null&&pids.has(owner.get(q)))(sw.get(q)||sw.set(q,[]).get(q)).push([x,t]);cur.delete(q);if(pids.has(owner.get(a)))cur.set(a,t)}
 else if(k==50&&rt.has(a)){const r=rt.get(a),key=r.m;const w=b[p+21]&1?'interrupt':on[c]==0?'idle':owner.get(on[c])==r.pid?'own':'pid '+owner.get(on[c]);const m=wake.get(key)||wake.set(key,{}).get(key);m[w]=(m[w]||0)+1}}
const at=(v,t)=>{let l=0,h=v.length-1;while(l<h){const m=l+h+1>>1;v[m][0]<=t?l=m:h=m-1}return v[l]&&v[l][0]<=t&&v[l][1]>=t};
const L=fs.readFileSync(o+'/pm.csv','latin1').split(/\r?\n/),H=L.find(l=>l.startsWith('Application')).split(','),ix=n=>H.indexOf(n);
for(const r of runs){const f=L.map(l=>l.split(',')).filter(v=>v.length==23&&+v[1]==r.pid).slice(20,-5).map(v=>[+v[ix('CPUStartQPC')],+v[ix('CPUStartQPC')]+ +v[ix('CPUBusy')]*1e4]);
 const s=[...sw].filter(([t])=>owner.get(t)==r.pid).map(([t,v])=>({t,s:f.filter(x=>at(v,x[0])).length,p:f.filter(x=>at(v,x[1])).length})).sort((a,b)=>b.s+b.p-a.s-a.p).slice(0,3);
 console.log(r.m.padEnd(17),r.rep,'frames',f.length,s.map(x=>`${x.t==r.tid?'RENDER':'other '} ${x.s}+${x.p}`).join(' | '))}
console.log([...wake].map(([k,m])=>k+': '+Object.entries(m).sort((a,b)=>b[1]-a[1]).slice(0,3).map(x=>x.join(' x')).join(', ')).join('\n'));
