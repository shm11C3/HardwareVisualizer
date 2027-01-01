const fs=require('fs');const d=process.argv[2];const W=fs.readFileSync(d+'/windows.csv','utf8').trim().split('\n').slice(1).map(l=>l.split(','));const R=fs.readFileSync(d+'/ref.csv','utf8').trim().split('\n').slice(2).map(l=>+l.split(',')[0]);
const med=a=>{a=[...a].sort((x,y)=>x-y);return a[a.length>>1]};const C=['off','pm','pm-noinput','pm-nogpu','pm-present','light'];const V={};
for(const w of W){const f=[];for(let i=1;i<R.length;i++)if(R[i-1]>=+w[3]&&R[i]<=+w[4])f.push((R[i]-R[i-1])/1e4);(V[w[0]]??={})[w[2]]=[med(f),+w[1],w[7]]}
console.log('round '+C.join(' '));for(const r in V)console.log(r.padEnd(5),C.map(c=>V[r][c][0].toFixed(2)+'@'+V[r][c][1]).join('  '));
console.log('in front',W.filter(w=>w[7]=='true').length,'of',W.length);
for(let p=0;p<6;p++){const a=Object.values(V).flatMap(o=>Object.values(o).filter(x=>x[1]==p).map(x=>x[0]));console.log('place',p,(a.reduce((x,y)=>x+y)/a.length).toFixed(3))}
// against the mean of the other conditions in the round
for(const c of C){const D=Object.values(V).map(o=>o[c][0]-C.filter(x=>x!=c).reduce((s,x)=>s+o[x][0],0)/5);const m=D.reduce((a,b)=>a+b)/12,s=Math.sqrt(D.reduce((a,b)=>a+(b-m)**2,0)/11)/Math.sqrt(12)*2.201;console.log(c.padEnd(12),'against the other five',m.toFixed(3),'+-',s.toFixed(3),'median',med(D).toFixed(3))}
