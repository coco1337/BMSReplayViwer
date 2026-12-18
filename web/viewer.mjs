import { DEFAULT_VOLUME } from './chart-player.mjs';
import { loadBackend, readSample } from './wasm-backend.mjs';
import { createFolderPlayer, indexSongFolder } from './web-song-folder.mjs';
const $=id=>document.getElementById(id), LANES=['1','2','3','4','5','6','7','S'], DISPLAY=[7,0,1,2,3,4,5,6], C={green:'#59e1cc',early:'#8db5ff',late:'#ff9c82',extra:'#c796f1',white:'#e7edf6',blue:'#8daefa'};
let data, replay, notes=[], hits=[], pairs=[], byLane=[], pos=0, running=false, frameTime=0, duration=0, highlighted=-1, selected=null, points=[], offset=0, zoom=1800;
let files={}, request=0, pending=false, songFolder, timelineDuration=0;
let alignmentRequest=0, playbackRequest=0, starting=false, audioClock, frame;
let longNotesByLane=[], longReleases=[];
const native = Boolean(globalThis.__TAURI__?.core);
const VOLUME_KEY = 'replay-viewer-volume';
let masterVolume = DEFAULT_VOLUME;
try {
  const saved = localStorage.getItem(VOLUME_KEY);
  if (saved !== null && /^\d{1,3}$/.test(saved) && Number(saved) <= 100) masterVolume = Number(saved);
} catch { /* Browser storage may be disabled. */ }

function updateVolume() {
  const label = `${masterVolume}%`;
  $('volume').value = masterVolume;
  $('volume').setAttribute('aria-valuetext', label);
  $('volume-value').textContent = label;
  replay?.audio?.setVolume(masterVolume);
}
$('volume').addEventListener('input', event => {
  masterVolume = event.currentTarget.valueAsNumber;
  updateVolume();
});
$('volume').addEventListener('change', () => {
  try { localStorage.setItem(VOLUME_KEY, String(masterVolume)); }
  catch { /* The current session can still use the slider. */ }
});
updateVolume();
const fmt=(t)=>{t=Math.max(0,t);let m=Math.floor(t/60000),s=Math.floor(t/1000)%60,ms=Math.floor(t)%1000;return String(m).padStart(2,'0')+':'+String(s).padStart(2,'0')+'.'+String(ms).padStart(3,'0')};
const signed=(n,d=1)=>Number.isFinite(n)?(n>0?'+':'')+n.toFixed(d):'—';
const num=n=>n.toLocaleString('en-US');
function lower(arr,t,key=x=>x.t){let l=0,r=arr.length;while(l<r){let m=(l+r)>>1;if(key(arr[m])<t)l=m+1;else r=m}return l}
function visible(arr,a,b,key=x=>x.t){return arr.slice(lower(arr,a,key),lower(arr,b+.0001,key))}
function setStatus(s,error=false){$('status').textContent=s;$('status').classList.toggle('warn',error)}
function settings() {
  return [Number($('window').value), Math.max(-500, Math.min(500, Number($('offset').value) || 0))];
}

function updateDuration(value) {
  duration = Math.ceil(value);
  $('seek').max = duration;
  $('duration').textContent = fmt(duration);
}

function install(timeline, alignment, withAudio) {
  const { chart, replay_metadata: meta, events, presses } = timeline;
  data = { measures: chart.measure_times_us.map(time => time / 1000) };
  notes = chart.notes.map((note, i) => ({
    t: note.time_us / 1000, end: note.end_time_us == null ? null : note.end_time_us / 1000,
    l: note.lane, i, kind: 'note',
  }));
  longNotesByLane = LANES.map(() => []);
  for (const note of notes) if (note.end !== null) longNotesByLane[note.l].push(note);
  hits = presses.map(({ lane, event_index, release_event_index }, i) => ({
    t: events[event_index].time_us / 1000,
    end: release_event_index === null ? null : events[release_event_index].time_us / 1000,
    k: events[event_index].key, l: lane, i, kind: 'hit',
  }));
  timelineDuration = Math.max((events.at(-1)?.time_us ?? 0) / 1000, data.measures.at(-1) || 0) + 300;
  updateDuration(timelineDuration);
  $('title').textContent = chart.title;
  $('subtitle').textContent = `${chart.artist} · ${chart.initial_bpm} BPM (initial) · ${meta.player || 'Player'} · Random option ${meta.randomoption}`;
  $('verified').hidden = false;
  selected = null;
  highlighted = -1;
  pos = native || withAudio ? 0 : Math.min(1500, duration);
  applyAlignment(alignment);
  $('detail').textContent = 'Click a chart note or key press in a lane.';
}

function applyAlignment({ options, pairs: matches, lanes, timing }) {
  offset = options.offset_ms;
  $('window').value = options.tolerance_ms;
  $('windowLabel').textContent = `±${options.tolerance_ms} ms`;
  $('offset').value = offset;
  for (const note of notes) note.pair = null;
  for (const hit of hits) hit.pair = null;
  pairs = matches.map(({ note_index, press_index, error_ms, release }) => {
    const note = notes[note_index], hit = hits[press_index];
    const pair = { note, hit, err: error_ms, release };
    note.pair = hit.pair = pair;
    return pair;
  });
  longReleases = pairs.filter(pair => pair.release).sort((a, b) => a.hit.end - b.hit.end);
  byLane = lanes.map(lane => lane.timing);
  $('nNotes').textContent = num(notes.length);
  $('nHits').textContent = num(hits.length);
  $('mean').textContent = timing.mean_ms === null ? '—' : `${signed(timing.mean_ms)} ms`;
  $('std').textContent = timing.std_dev_ms === null ? '—' : `${timing.std_dev_ms.toFixed(1)} ms`;
  $('miss').textContent = `${num(notes.length - pairs.length)} / ${num(hits.length - pairs.length)}`;
  $('mean').className = timing.mean_ms < 0 ? 'early' : timing.mean_ms > 0 ? 'late' : 'neutral';
  renderStats();
  if (selected) showDetail(selected);
  else draw();
}

async function recalc() {
  if (!replay || pending) return;
  const current = replay, token = ++alignmentRequest;
  try {
    const result = await current.align(...settings());
    if (current === replay && token === alignmentRequest && !pending) applyAlignment(result);
  } catch (error) {
    if (current === replay && token === alignmentRequest && !pending) setStatus(`Could not apply matching settings: ${error.message ?? error} (previous analysis kept)`, true);
  }
}

function renderStats() {
  if (!byLane.length) return;
  $('laneStats').innerHTML = DISPLAY.map(lane => {
    const { matched, mean_ms, std_dev_ms } = byLane[lane];
    const color = mean_ms < 0 ? 'early' : mean_ms > 0 ? 'late' : 'neutral';
    return `<tr data-lane="${lane}" class="${highlighted === lane ? 'active' : ''}"><td>${LANES[lane]}</td><td>${num(matched)}</td><td class="${color}">${signed(mean_ms)}</td><td>${std_dev_ms?.toFixed(1) ?? '—'}</td></tr>`;
  }).join('');
}

function releaseColor(release) {
  if (!release?.within_tolerance) return C.extra;
  return release.error_ms < 0 ? C.early : C.late;
}

function drawLongNotes(ctx, lo, hi, y, lx, width, showN, showH, showL, showE) {
  if (showN) for (const lane of DISPLAY) {
    const holds = longNotesByLane[lane], x = lx(lane);
    const dimmed = highlighted >= 0 && highlighted !== lane;
    // Valid chart holds on a lane cannot overlap, so ends are sorted as well as starts.
    for (let i = lower(holds, lo, note => note.end); i < holds.length && holds[i].t <= hi; i++) {
      const note = holds[i], end = note.end, pair = note.pair;
      const startY = y(Math.max(lo, note.t)), endY = y(Math.min(hi, end));
      ctx.globalAlpha = dimmed ? .13 : .42;
      ctx.fillStyle = selected === note ? C.white : pair ? C.blue : C.extra;
      ctx.fillRect(x + width * .16, endY, width * .23, startY - endY);
      points.push({ x: x + width * .27, y: (startY + endY) / 2, l: lane, event: note });
      if (end > hi) continue;
      ctx.globalAlpha = dimmed ? .25 : 1;
      ctx.fillStyle = pair?.release?.within_tolerance ? C.blue : C.extra;
      ctx.fillRect(x + 3, endY - 2, width * .43 - 3, 4);
      points.push({ x: x + width * .27, y: endY, l: lane, event: note });
      if (showH && showL && pair?.release) {
        ctx.globalAlpha = dimmed ? .12 : .62;
        ctx.strokeStyle = releaseColor(pair.release);
        ctx.lineWidth = 1;
        ctx.setLineDash(pair.release.within_tolerance ? [] : [3, 3]);
        ctx.beginPath();
        ctx.moveTo(x + width * .43, endY);
        ctx.lineTo(x + width * .74, y(pair.hit.end + offset));
        ctx.stroke();
        ctx.setLineDash([]);
      }
    }
  }
  if (showH) for (const pair of visible(longReleases, lo - offset, hi - offset, pair => pair.hit.end)) {
    const { hit, release } = pair, x = lx(hit.l), releaseY = y(hit.end + offset);
    ctx.globalAlpha = highlighted < 0 || highlighted === hit.l ? 1 : .25;
    ctx.fillStyle = releaseColor(release);
    ctx.fillRect(x + width * .52, releaseY - 2, width * .43 - 2, 4);
    points.push({ x: x + width * .74, y: releaseY, l: hit.l, event: hit });
    if (showE && width > 45) {
      ctx.font = '10px system-ui';
      ctx.textAlign = 'right';
      ctx.fillText(`Release ${signed(release.error_ms, 0)}`, x + width - 4, releaseY - 5);
    }
  }
  ctx.globalAlpha = 1;
}

function fit(canvas){let rect=canvas.getBoundingClientRect(),dpr=window.devicePixelRatio||1,w=rect.width,h=rect.height;if(canvas.width!==Math.round(w*dpr)||canvas.height!==Math.round(h*dpr)){canvas.width=Math.round(w*dpr);canvas.height=Math.round(h*dpr)}let ctx=canvas.getContext('2d');ctx.setTransform(dpr,0,0,dpr,0,0);return {ctx,w,h}}
function draw(){if(!data)return;const {ctx,w,h}=fit($('lanes'));ctx.clearRect(0,0,w,h);ctx.fillStyle='#111820';ctx.fillRect(0,0,w,h);const gutter=Math.min(90,w*.15),x0=gutter,ww=w-gutter-19,lw=ww/8,top=30,bottom=h-11,base=top+(bottom-top)*.77,scale=(bottom-top)/zoom,lo=pos-(bottom-base)/scale,hi=pos+(base-top)/scale,y=t=>base-(t-pos)*scale,lx=l=>x0+DISPLAY.indexOf(l)*lw;points=[];ctx.font='11px system-ui';ctx.textBaseline='middle';
for(const l of DISPLAY){let x=lx(l);ctx.globalAlpha=highlighted<0||highlighted===l?1:.28;ctx.fillStyle=l===7?'#241c24':l%2===1?'#182538':'#1c2530';ctx.fillRect(x,top,lw-1,bottom-top);ctx.fillStyle=l===7?'#e7a0a0':'#b9c5d5';ctx.textAlign='center';ctx.fillText(LANES[l],x+lw/2,15);ctx.globalAlpha=1}
ctx.textAlign='right';let step=zoom>2500?500:zoom>1200?250:100;for(let t=Math.ceil(Math.max(0,lo)/step)*step;t<=hi;t+=step){let yy=y(t);ctx.strokeStyle='#354253';ctx.globalAlpha=.52;ctx.beginPath();ctx.moveTo(x0,yy);ctx.lineTo(w-19,yy);ctx.stroke();ctx.globalAlpha=1;ctx.fillStyle='#8794a6';ctx.fillText(fmt(t).slice(0,-1),gutter-8,yy)}
for(const t of visible(data.measures,Math.max(0,lo),hi,x=>x)){let yy=y(t);ctx.strokeStyle='#8693a5';ctx.lineWidth=1;ctx.beginPath();ctx.moveTo(x0,yy);ctx.lineTo(w-19,yy);ctx.stroke();ctx.fillStyle='#bfcbda';ctx.fillText('M'+data.measures.indexOf(t),gutter-8,yy-10)}
ctx.save();ctx.beginPath();ctx.rect(x0,top,ww,bottom-top);ctx.clip();
const showN=$('showNotes').checked,showH=$('showHits').checked,showL=$('showLines').checked,showE=$('showErrors').checked,showHold=$('showHold').checked,color=$('showColor').checked;let vn=visible(notes,lo-200,hi+200),vh=visible(hits,lo-offset-500,hi-offset+500);
drawLongNotes(ctx,lo,hi,y,lx,lw,showN,showH,showL,showE);
if(showHold&&showH)for(let hit of hits){if(hit.end===null||hit.t+offset>hi||hit.end+offset<lo)continue;ctx.globalAlpha=highlighted<0||highlighted===hit.l?.22:.06;ctx.fillStyle=C.green;let yy=y(hit.end+offset),yy2=y(hit.t+offset);ctx.fillRect(lx(hit.l)+lw*.60,yy,lw*.24,yy2-yy);ctx.globalAlpha=1}
if(showN&&showH&&showL)for(let n of vn){let p=n.pair;if(!p)continue;ctx.globalAlpha=highlighted<0||highlighted===n.l?.56:.12;ctx.strokeStyle=p.err<0?C.early:C.late;ctx.lineWidth=1;ctx.beginPath();ctx.moveTo(lx(n.l)+lw*.45,y(n.t));ctx.lineTo(lx(n.l)+lw*.69,y(p.hit.t+offset));ctx.stroke();ctx.globalAlpha=1}
for(let n of vn){if(!showN||n.t<lo||n.t>hi)continue;let x=lx(n.l),yy=y(n.t);ctx.globalAlpha=highlighted<0||highlighted===n.l?1:.23;ctx.fillStyle=n.l===7?'#f19b96':n.l%2===1?C.blue:C.white;ctx.fillRect(x+3,yy-3.5,lw-7,7);if(!n.pair){ctx.strokeStyle=C.extra;ctx.lineWidth=1.3;ctx.strokeRect(x+3,yy-4,lw-7,8)}if(selected===n){ctx.strokeStyle='#fff';ctx.lineWidth=2;ctx.strokeRect(x+1,yy-6,lw-3,12)}points.push({x:x+lw*.27,y:yy,l:n.l,event:n});ctx.globalAlpha=1}
for(let hit of vh){let ht=hit.t+offset;if(!showH||ht<lo||ht>hi)continue;let x=lx(hit.l),yy=y(ht),p=hit.pair;ctx.globalAlpha=highlighted<0||highlighted===hit.l?1:.23;ctx.fillStyle=!p?C.extra:color?(Math.abs(p.err)<2?C.green:p.err<0?C.early:C.late):C.green;ctx.fillRect(x+lw*.52,yy-2.5,lw*.43-2,5);ctx.strokeStyle='#102323';ctx.lineWidth=1;ctx.strokeRect(x+lw*.52,yy-2.5,lw*.43-2,5);
if(showE&&p&&lw>38&&Math.abs(p.err)*scale>7){ctx.font='10px system-ui';ctx.textAlign='right';ctx.fillStyle=p.err<0?C.early:C.late;ctx.fillText(signed(p.err,0),x+lw-4,yy+(p.err>0?11:-10))}
if(selected===hit){ctx.strokeStyle='#fff';ctx.lineWidth=2;ctx.strokeRect(x+lw*.50,yy-5,lw*.48-1,10)}points.push({x:x+lw*.75,y:yy,l:hit.l,event:hit});ctx.globalAlpha=1}
ctx.restore();ctx.strokeStyle='#f3b76b';ctx.lineWidth=1.5;ctx.beginPath();ctx.moveTo(x0,base);ctx.lineTo(w-19,base);ctx.stroke();ctx.fillStyle='#f3b76b';ctx.font='bold 11px system-ui';ctx.textAlign='right';ctx.fillText('Now',gutter-8,base);
$('time').textContent=fmt(pos);$('seek').value=Math.round(pos);$('measure').textContent='M'+Math.max(0,lower(data.measures,pos+.0001,x=>x)-1);renderOverview();}
function renderOverview(){if(!data)return;const {ctx,w,h}=fit($('overview'));ctx.clearRect(0,0,w,h);ctx.fillStyle='#111820';ctx.fillRect(0,0,w,h);ctx.strokeStyle='#4b5868';ctx.beginPath();ctx.moveTo(0,h/2);ctx.lineTo(w,h/2);ctx.stroke();for(const p of pairs){const x=p.note.t/duration*w,yy=h/2+Math.max(-100,Math.min(100,p.err))/100*(h/2-3);ctx.globalAlpha=.6;ctx.fillStyle=p.err<0?C.early:C.late;ctx.fillRect(x,yy,1.5,1.5)}
ctx.globalAlpha=1;ctx.fillStyle='#59e1cc20';ctx.fillRect((pos-zoom*.23)/duration*w,0,zoom/duration*w,h);ctx.strokeStyle=C.green;ctx.beginPath();ctx.moveTo(pos/duration*w,0);ctx.lineTo(pos/duration*w,h);ctx.stroke()}
function setPosition(t){pos=Math.max(0,Math.min(duration,t));draw()}
function pause() {
  ++playbackRequest;
  running = starting = false;
  audioClock = null;
  cancelAnimationFrame(frame);
  replay?.audio?.stop();
  $('play').textContent = '▶ Play';
}

function tick(t) {
  if (!running) return;
  const elapsed = Math.min(100, t - frameTime);
  frameTime = t;
  setPosition(audioClock ? audioClock() : pos + elapsed * Number($('speed').value));
  if (pos >= duration) pause();
  else frame = requestAnimationFrame(tick);
}

async function toggle() {
  if (!data || pending) return;
  if (running || starting) { pause(); return; }
  if (pos >= duration) pos = 0;
  const token = ++playbackRequest;
  const audio = replay?.audio;
  if (audio?.available) {
    starting = true;
    $('play').textContent = '❚❚ Pause';
    try {
      const result = await audio.start(pos, Number($('speed').value));
      if (token !== playbackRequest || !result) return;
      audioClock = result.clock;
      if (result.end > duration) updateDuration(result.end);
    } catch (error) {
      if (token !== playbackRequest) return;
      audio.stop();
      $('audio-status').textContent = `Could not play audio. (${error.message ?? error})`;
    }
  }
  starting = false;
  running = true;
  frameTime = performance.now();
  $('play').textContent = '❚❚ Pause';
  frame = requestAnimationFrame(tick);
}
function showDetail(event) {
  selected = event;
  const pair = event.pair;
  const note = pair?.note ?? (event.kind === 'note' ? event : null);
  const hit = pair?.hit ?? (event.kind === 'hit' ? event : null);
  const isLong = note?.end != null;
  const detail = $('detail');
  detail.replaceChildren();
  function append(tag, text, tone = '') {
    const line = document.createElement(tag);
    line.textContent = text;
    line.className = tone;
    detail.append(line);
  }
  const title = pair ? `${isLong ? 'Press ' : ''}${signed(pair.err, 3)} ms` : `${event.kind === 'note' ? 'Unmatched note' : 'Unmatched press'}`;
  append('strong', title, pair ? pair.err < 0 ? 'early' : 'late' : '');
  append('div', `Lane ${LANES[event.l]} · ${event.kind === 'note' ? 'Chart' : 'Press'}${isLong ? ' · long note' : ''}`);
  if (pair) append('div', `Chart ${fmt(note.t)} / Press ${fmt(hit.t + offset)}`);
  else append('div', `Time ${fmt(event.t + (hit ? offset : 0))}`);
  if (isLong) {
    const release = pair?.release;
    if (release) {
      const status = release.within_tolerance ? '' : ' · outside tolerance';
      append('div', `Release ${signed(release.error_ms, 3)} ms${status} · Chart ${fmt(note.end)} / Input ${fmt(hit.end + offset)}`);
    } else {
      append('div', `Chart end ${fmt(note.end)} · ${pair ? 'no release recorded' : 'press not matched'}`);
    }
    append('div', `Chart hold ${(note.end - note.t).toFixed(3)} ms`, 'muted');
  }
  if (hit?.end != null) append('div', `Key hold ${(hit.end - hit.t).toFixed(3)} ms`, 'muted');
  draw();
}
$('lanes').addEventListener('click',e=>{let rect=e.currentTarget.getBoundingClientRect(),x=e.clientX-rect.left,y=e.clientY-rect.top;let nearest=points.map(p=>({...p,dist:Math.hypot((p.x-x)*.55,p.y-y)})).sort((a,b)=>a.dist-b.dist)[0];if(nearest&&nearest.dist<Math.min(22,rect.width/20))showDetail(nearest.event)});
$('lanes').addEventListener('wheel',e=>{e.preventDefault();pause();setPosition(pos+e.deltaY*zoom/1800)},{passive:false});
$('overview').addEventListener('click',e=>{let r=e.currentTarget.getBoundingClientRect();pause();setPosition((e.clientX-r.left)/r.width*duration)});
$('seek').oninput=()=>{pause();setPosition(+$('seek').value)};$('play').onclick=toggle;$('back').onclick=()=>{pause();setPosition(pos-1000)};$('forward').onclick=()=>{pause();setPosition(pos+1000)};$('prev').onclick=()=>{if(!data)return;pause();setPosition(data.measures[Math.max(0,lower(data.measures,pos-5,x=>x)-1)])};$('next').onclick=()=>{if(!data)return;pause();setPosition(data.measures[Math.min(data.measures.length-1,lower(data.measures,pos+5,x=>x))])};
$('speed').onchange = () => {
  if ((!native && !replay?.audio?.available) || (!running && !starting)) return;
  if (audioClock) setPosition(audioClock());
  pause();
  toggle();
};
$('zoom').oninput=()=>{zoom=+$('zoom').value;$('zoomLabel').textContent=(zoom/1000).toFixed(1)+' s';draw()};$('window').oninput=()=>{$('windowLabel').textContent='±'+$('window').value+' ms'};$('window').onchange=recalc;$('offset').onchange=recalc;
for(let id of ['showNotes','showHits','showLines','showErrors','showHold','showColor'])$(id).onchange=draw;
$('laneStats').onclick=e=>{let row=e.target.closest('tr[data-lane]');if(row){let l=+row.dataset.lane;highlighted=highlighted===l?-1:l;renderStats();draw()}};$('allLanes').onclick=()=>{highlighted=-1;renderStats();draw()};
$('reset').onclick=()=>{$('zoom').value=1800;$('window').value=100;$('offset').value=0;for(let id of ['showNotes','showHits','showLines','showErrors'])$(id).checked=true;for(let id of ['showHold','showColor'])$(id).checked=false;highlighted=-1;$('zoom').oninput();recalc()};
window.addEventListener('keydown',e=>{if(['INPUT','SELECT','BUTTON','TEXTAREA'].includes(e.target.tagName))return;if(e.code==='Space'){e.preventDefault();toggle()}if(e.code==='ArrowLeft'||e.code==='ArrowRight'){e.preventDefault();pause();setPosition(pos+(e.code==='ArrowRight'?250:-250))}});
new ResizeObserver(()=>draw()).observe($('lanes'));
function updateLoadButton() {
  $('load').disabled = pending || !files.chart || !files.replay;
  for (const id of ['window', 'offset', 'reset']) $(id).disabled = pending;
}

async function loadReplay(open, success) {
  const id = ++request;
  let candidate;
  pending = true;
  updateLoadButton();
  pause();
  setStatus('Verifying SHA-256 and decoding key input…');
  try {
    candidate = await open();
    if (id !== request) return;
    const alignment = await candidate.align(...settings());
    if (id !== request) return;
    candidate.setSongFolder?.(songFolder);
    install(candidate.timeline, alignment, candidate.audio?.available);
    const previous = replay;
    replay = candidate;
    candidate = undefined;
    showAudioStatus();
    await disposeReplay(previous);
    if (id !== request) return;
    setStatus(success);
  } catch (error) {
    if (id === request) {
      const previous = replay ? ' (previous analysis kept)' : '';
      setStatus(`Analysis failed: ${error.message ?? error}${previous}`, true);
    }
  } finally {
    await disposeReplay(candidate);
    if (id === request) {
      pending = false;
      updateLoadButton();
    }
  }
}

async function disposeReplay(instance) {
  try { await instance?.dispose(); }
  catch (error) { console.error('Could not close replay', error); }
}

async function openWasm(readBytes, inputs) {
  const [BrowserReplay, [chart, brd]] = await Promise.all([loadBackend(), readBytes()]);
  const instance = new BrowserReplay(chart, brd);
  try {
    let plan;
    return {
      inputs,
      timeline: JSON.parse(instance.timeline()),
      align: (...args) => JSON.parse(instance.align(...args)),
      setSongFolder(folder) {
        this.audio?.dispose();
        this.audio = folder && inputs ? createFolderPlayer(
          plan ??= JSON.parse(instance.audio_plan()), folder, text => { $('audio-status').textContent = text; },
        ) : null;
      },
      dispose() {
        this.audio?.dispose();
        instance.free();
      },
    };
  } catch (error) {
    instance.free();
    throw error;
  }
}

function showAudioStatus() {
  if (replay.audio) {
    replay.audio.setVolume(masterVolume);
    replay.audio.activate();
  }
  else $('audio-status').textContent = 'Visual playback only.';
}

function applySongFolderToCurrentReplay() {
  if (!replay?.inputs) return;
  const sameFiles = replay.inputs.chart === files.chart && replay.inputs.brd === files.replay;
  pause();
  replay.setSongFolder(sameFiles ? songFolder : undefined);
  updateDuration(timelineDuration);
  setPosition(replay.audio?.available ? 0 : pos);
  showAudioStatus();
}

function clearSongFolder() {
  songFolder = undefined;
  $('songFolder').value = '';
  $('songFolderChosen').textContent = 'Optional';
  $('clearSongFolder').hidden = true;
}

async function fileBytes(file) {
  if (file.size > 8 * 1024 * 1024) throw new Error('The file exceeds the 8 MiB limit.');
  return new Uint8Array(await file.arrayBuffer());
}

function fileSelected(kind, element, label) {
  ++request;
  pending = false;
  files[kind] = element.files[0];
  $(label).textContent = files[kind]?.name || 'Choose';
  setStatus('Select a chart and replay, then select Analyze.');
  updateLoadButton();
}

function restoreSample() {
  files = {};
  clearSongFolder();
  applySongFolderToCurrentReplay();
  $('chartFile').value = '';
  $('replayFile').value = '';
  $('chartChosen').textContent = 'synthetic.bms';
  $('replayChosen').textContent = 'synthetic.brd';
  return loadReplay(() => openWasm(readSample), 'Sample chart and replay loaded. Select your own chart and replay above to analyze them.');
}

$('chartFile').onchange = event => fileSelected('chart', event.target, 'chartChosen');
$('replayFile').onchange = event => fileSelected('replay', event.target, 'replayChosen');
$('load').onclick = () => {
  const { chart, replay: brd } = files;
  if (!chart || !brd || pending) return;
  return loadReplay(() => openWasm(() => Promise.all([fileBytes(chart), fileBytes(brd)]), { chart, brd }), 'Analysis complete. Your files are processed in this browser only.');
};
$('zoomLabel').textContent = `${(zoom / 1000).toFixed(1)} s`;
if (native) {
  const { mountDesktop, openDemo } = await import('./desktop.mjs');
  mountDesktop(loadReplay, setStatus);
  $('sampleBtn').onclick = () => loadReplay(openDemo, 'Sample chart and replay loaded.');
} else {
  $('songFolderPicker').hidden = !('webkitdirectory' in $('songFolder'));
  $('songFolder').onchange = event => {
    const selected = event.target.files;
    if (!selected.length) return;
    songFolder = indexSongFolder(selected);
    $('songFolderChosen').textContent = selected[0].webkitRelativePath.split('/')[0];
    $('clearSongFolder').hidden = false;
    applySongFolderToCurrentReplay();
  };
  $('clearSongFolder').onclick = () => {
    clearSongFolder();
    applySongFolderToCurrentReplay();
  };
  $('sampleBtn').onclick = restoreSample;
}
$('sampleBtn').disabled = false;
$('sampleBtn').onclick();
