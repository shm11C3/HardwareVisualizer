const fs=require('fs'),S=process.argv[2];let p=S+'/thr/rec/src/main.rs',t=fs.readFileSync(p,'utf8');const e=(a,b)=>{if(t.split(a).length!==2)throw 'x '+t.split(a).length+a.slice(0,80);t=t.replace(a,()=>b)};
e('c.cur.extend([v.3, v.4, v.5, 0]);','c.cur.extend([v.3, v.4, v.5, r.BufferContext.Anonymous.ProcessorIndex as u8]);');fs.writeFileSync(p,t);
p=S+'/thr/an.js';t=fs.readFileSync(p,'utf8');
e('disk=new Map();for(let i=0;i<N;i++){const t=T[i];if(K[i]==36){','disk=new Map(),onCpu=new Uint32Array(256);for(let i=0;i<N;i++){const t=T[i],cpu=b[i*24+23];if(K[i]==36){onCpu[cpu]=A[i];');
e('c.by=B[i];','c.by=onCpu[cpu];');fs.writeFileSync(p,t);
