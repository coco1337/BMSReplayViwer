/* Run under Node 20+. Real DOM/canvas rendering requires separate browser testing. */
const fs=require('fs'),vm=require('vm'),assert=require('node:assert/strict'),path=require('node:path');
const root=path.resolve(__dirname,'..');
const html=fs.readFileSync(path.join(root,'reference/standalone.html'),'utf8');
const extract=html.match(/<script id="sample-data" type="application\/json">([\s\S]*?)<\/script>\s*<script>([\s\S]*?)<\/script>/);
assert(extract,'embedded demo and script should exist');
const expected=JSON.parse(fs.readFileSync(path.join(root,'fixtures/synthetic.json'),'utf8'));
assert.deepEqual(JSON.parse(extract[1]),expected,'embedded demo must match fixture');
const canvas=new Proxy({}, {get(t,k){return t[k]||(()=>{})},set(t,k,v){t[k]=v;return true}});
const els={};
function el(id){if(!els[id])els[id]={id,value:id==='zoom'?'1800':id==='window'?'100':id==='offset'?'0':id==='speed'?'1':'',textContent:id==='sample-data'?extract[1]:'',checked:['showNotes','showHits','showLines','showErrors'].includes(id),classList:{toggle(){}},replaceChildren(){},append(){},addEventListener(){},getBoundingClientRect(){return {width:800,height:id==='overview'?65:580,left:0,top:0}},getContext(){return canvas}};return els[id]}
const chart=fs.readFileSync(path.join(root,'fixtures/synthetic.bms')),brd=fs.readFileSync(path.join(root,'fixtures/synthetic.brd'));
const ctx={console,document:{getElementById:el,createElement:()=>el(Symbol())},window:{devicePixelRatio:1,addEventListener(){}},ResizeObserver:class{observe(){}},DecompressionStream,Blob,Response,TextDecoder,Uint8Array,DataView,atob,crypto:globalThis.crypto||require('node:crypto').webcrypto,performance,requestAnimationFrame(){},URL,setTimeout,chartBytes:new Uint8Array(chart),chartFile:new Blob([chart]),brdFile:new Blob([brd])};
vm.createContext(ctx);
vm.runInContext(extract[2],ctx);
const read=s=>vm.runInContext(s,ctx);
const notesExpected=JSON.stringify(expected.notes);
const hitsExpected=JSON.stringify(expected.events.filter(e=>e[1]>0));
(async()=>{
  const baseline=read('JSON.stringify({n:notes.length,h:hits.length,p:pairs.length,stats:stats(pairs)})');
  assert.equal(read('JSON.stringify(notes.map(x=>[x.t,x.l]))'),notesExpected);
  assert.equal(read('JSON.stringify(hits.map(x=>[x.t,x.k]))'),hitsExpected);
  // Restore the actual generated fixture from bytes, including SHA verification.
  await read('(async()=>{files={chart:chartFile,replay:brdFile};await openFiles()})()');
  assert(els.status.textContent.includes('Analysis complete'),els.status.textContent);
  assert.equal(read('JSON.stringify(notes.map(x=>[x.t,x.l]))'),notesExpected);
  assert.equal(read('JSON.stringify(hits.map(x=>[x.t,x.k]))'),hitsExpected);
  assert.equal(read('JSON.stringify({n:notes.length,h:hits.length,p:pairs.length,stats:stats(pairs)})'),baseline);
  assert.equal(read('pairs.length'),expected.notes.length-5,'five deliberately skipped notes');
  ctx.synthetic=new TextEncoder().encode('#PLAYER 1\n#TITLE timing test\n#BPM 120\n#BPM01 240\n#STOP01 48\n#00011:01000000\n#00018:00010000\n#00008:00010000\n#00009:00010000\n#00019:00000100\n#00102:0.5\n#00111:0001\n#00211:01');
  assert.deepEqual(JSON.parse(read('JSON.stringify(chartParse(synthetic,{randomoption:0}).notes)')),[[0,0],[500,5],[1000,6],[1750,0],[2000,0]]);
  ctx.badFile=new Blob([chart,'\n#TITLE wrong hash']);
  await read('(async()=>{files={chart:badFile,replay:brdFile};await openFiles()})()');
  assert(els.status.textContent.includes('SHA-256 mismatch'),els.status.textContent);
  assert.equal(read('JSON.stringify(notes.map(x=>[x.t,x.l]))'),notesExpected);
  const printDigests=process.argv.includes('--pair-digests');
  const wasm=process.argv.includes('--wasm')?await openWasm():null;
  try{
    if(wasm) checkTimeline(wasm);
    for(const [win,off] of [[100,0],[25,-8],[180,19]]){
      if(!printDigests&&!wasm) break;
      els.window.value=String(win);
      els.offset.value=String(off);
      read('recalc()');
      const payload=read('JSON.stringify(pairs.map(p=>[p.note.i,p.hit.i,Math.round(p.err*1000)]))');
      if(printDigests) console.log(win,off,read('pairs.length'),require('node:crypto').createHash('sha256').update(payload).digest('hex'));
      if(wasm){
        const result=JSON.parse(wasm.align(win,off));
        assert.equal(JSON.stringify(result.pairs.map(p=>[p.note_index,p.press_index,Math.round(p.error_ms*1000)])),payload);
        checkStats(result.timing,JSON.parse(read('JSON.stringify(stats(pairs))')));
        const lanes=JSON.parse(read('JSON.stringify(byLane.map(l=>({n:l.n,mean:l.mean,std:l.std})))'));
        result.lanes.forEach((lane,i)=>checkStats(lane.timing,lanes[i]));
      }
    }
    if(wasm) console.log('Rust WASM matched prototype notes, raw inputs, holds, pairs and statistics.');
  }finally{
    wasm?.free();
  }
  console.log('Prototype smoke tests passed:',baseline);
})().catch(e=>{console.error(e);process.exitCode=1});

async function openWasm(){
  const pkg=path.join(root,'web/pkg');
  const bindings=require('node:url').pathToFileURL(path.join(pkg,'replay_wasm.mjs'));
  const {default:init,BrowserReplay}=await import(bindings.href);
  await init({module_or_path:fs.readFileSync(path.join(pkg,'replay_wasm_bg.wasm'))});
  assert.throws(()=>new BrowserReplay(Buffer.concat([chart,Buffer.from('\n#TITLE wrong hash')]),brd),/SHA-256 mismatch/);
  return new BrowserReplay(chart,brd);
}

function checkTimeline(wasm){
  const timeline=JSON.parse(wasm.timeline());
  assert.deepEqual(timeline.chart.notes.map(n=>[n.time_us/1000,n.lane]),expected.notes);
  assert.deepEqual(timeline.chart.measure_times_us.map(t=>t/1000),expected.measures);
  assert.deepEqual(timeline.events.map(e=>[e.time_us/1000,e.key]),expected.events);
  assert.equal(JSON.stringify(timeline.presses.map(({event_index,release_event_index,lane})=>[
    timeline.events[event_index].time_us/1000,release_event_index===null?null:timeline.events[release_event_index].time_us/1000,lane,
  ])),read('JSON.stringify(hits.map(h=>[h.t,h.end,h.l]))'));
}

function checkStats(actual,previous){
  assert.equal(actual.matched,previous.n);
  if(previous.n===0){
    assert.equal(actual.mean_ms,null);
    assert.equal(actual.std_dev_ms,null);
  }else{
    assert(Math.abs(actual.mean_ms-previous.mean)<1e-10);
    assert(Math.abs(actual.std_dev_ms-previous.std)<1e-10);
  }
}
