// Synthetic check of eval.js: real frame times of the paused game (a file of an earlier run) with drift, and known costs added per condition.
const fs=require('fs');const src='../cs2-final/';const L=fs.readFileSync(src+'ref.csv','utf8').split(/\r?\n/),h=L[0].replace(/^\uFEFF/,'').split(','),i=n=>h.indexOf(n);const W0=fs.readFileSync(src+'windows.csv','utf8').trim().split('\n').slice(1).map(l=>l.split(','));
const F=L.slice(1).filter(x=>x).map(x=>x.split(',')).map(x=>[+x[i('CPUStartQPC')],+x[i('FrameTime')]]);
// Noise between neighbouring "off"-like stretches: sd of paired differences for 2.4 s out of each real window.
const med=a=>{a=[...a].sort((x,y)=>x-y);return a[a.length>>1]},sd=a=>{const m=a.reduce((x,y)=>x+y)/a.length;return Math.sqrt(a.reduce((x,y)=>x+(y-m)**2,0)/(a.length-1))};
for(const len of [3,2.4]){const V={};for(const w of W0.filter(w=>w[0]=='paused')){const a=+w[3],b=a+len*1e7;(V[w[1]]??={})[w[2]]=med(F.filter(x=>x[0]>=a&&x[0]+x[1]*1e4<=b).map(x=>x[1]))}for(const c of ['threads','both']){const s=sd(Object.values(V).map(v=>v[c]-v.off));console.log(`real windows cut to ${len} s, ${c}-off: sd ${s.toFixed(2)} ms, so 12 rounds give about +/-${(2.201*s/Math.sqrt(12)).toFixed(2)} ms`)}}
// Frames of the paused parts only, as a pool in their real order.
const pool=W0.filter(w=>w[0].startsWith('paused')&&w[2]=='off').flatMap(w=>F.filter(x=>x[0]>=+w[3]&&x[0]<+w[4]).map(x=>x[1]));
const add={off:0,pm:0.9,'pm-noinput':0.8,'pm-nogpu':0.5,'pm-present':0.1,light:0};const C=Object.keys(add);let hit=0,tot=0;
fs.mkdirSync('synout',{recursive:true});let t=1e9,k=+(process.argv[2]||0);const first=[0,1,5,2,4,3];const ref=[],win=[];
for(let r=0;r<12;r++)for(let p=0;p<6;p++){const c=C[(first[p]+r)%6];const drift=0.4*Math.sin((r*6+p)/9);const a=t,end=t+3.6e7;while(t<end){ref.push(t);t+=Math.round((pool[k++%pool.length]+drift+add[c])*1e4)}win.push([r,p,c,a+0.95e7,a+3.35e7,0.04,c=='off'?0:130,'true','',' exit 0 in 0.09s'].join(','))}
fs.writeFileSync('synout/ref.csv','# freq=10000000 lost_events=0 lost_buffers=0 orphan_stops=0 open=0\nstart,stop,thread,process,chain\n'+ref.map(x=>`${x},${x+900},7,9,0x1`).join('\n'));fs.writeFileSync('synout/windows.csv','round,place,condition,from,to,session_s,rows,front,last,note\n'+win.join('\n'));
console.log('added: pm 0.9, without input 0.8, without GPU 0.5, present only 0.1, light 0');
