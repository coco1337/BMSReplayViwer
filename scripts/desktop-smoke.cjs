// Windows/WebView2 end-to-end check. Node 24+ supplies SQLite and WebSocket.
const assert = require('node:assert/strict');
const { spawn } = require('node:child_process');
const { createHash } = require('node:crypto');
const { once } = require('node:events');
const fs = require('node:fs');
const net = require('node:net');
const path = require('node:path');
const { DatabaseSync } = require('node:sqlite');
const { setTimeout: delay } = require('node:timers/promises');
const { gzipSync } = require('node:zlib');

const repo = path.resolve(__dirname, '..');

function tone(seconds, hertz) {
  const rate = 22050, frames = Math.floor(seconds * rate);
  const wave = Buffer.alloc(44 + frames * 2);
  wave.write('RIFF'); wave.writeUInt32LE(wave.length - 8, 4);
  wave.write('WAVEfmt ', 8); wave.writeUInt32LE(16, 16);
  wave.writeUInt16LE(1, 20); wave.writeUInt16LE(1, 22);
  wave.writeUInt32LE(rate, 24); wave.writeUInt32LE(rate * 2, 28);
  wave.writeUInt16LE(2, 32); wave.writeUInt16LE(16, 34);
  wave.write('data', 36); wave.writeUInt32LE(frames * 2, 40);
  for (let i = 0; i < frames; i++) wave.writeInt16LE(Math.round(3800 * Math.sin(2 * Math.PI * i * hertz / rate)), 44 + i * 2);
  return wave;
}

function createFixture(root, walMode, rollbackMode) {
  const folder = path.join(root, 'songs', 'fixture');
  const replayDir = path.join(root, 'player', 'tester', 'replay');
  fs.mkdirSync(folder, { recursive: true });
  fs.mkdirSync(replayDir, { recursive: true });
  fs.writeFileSync(path.join(root, 'config_sys.json'), JSON.stringify({ playername: 'tester' }));
  fs.writeFileSync(path.join(folder, 'bg.wav'), tone(2, 220));
  fs.writeFileSync(path.join(folder, 'key.wav'), tone(0.15, 880));
  const raw = Buffer.alloc(18);
  raw.writeInt8(4); raw.writeBigInt64LE(510000n, 1);
  raw.writeInt8(-4, 9); raw.writeBigInt64LE(1524000n, 10);
  const keyinput = gzipSync(raw).toString('base64url');
  const dbPath = path.join(root, 'songdata.db');
  const source = walMode || rollbackMode ? path.join(path.dirname(root), 'fixture-writer.db') : dbPath;
  const db = new DatabaseSync(source);
  if (walMode) db.exec('PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;');
  db.exec('CREATE TABLE song (sha256 TEXT,title TEXT,subtitle TEXT,artist TEXT,path TEXT PRIMARY KEY,level INTEGER,difficulty INTEGER,mode INTEGER)');
  if (walMode) db.exec('PRAGMA wal_checkpoint(TRUNCATE);');
  const write = db.prepare('INSERT INTO song VALUES (?, ?, ?, ?, ?, ?, ?, 7)');
  for (const [name, level, difficulty] of [['Normal', 6, 2], ['Hyper', 9, 3]]) {
    const chart = `#TITLE Synthetic Audio\n#ARTIST Replay Viewer\n#SUBTITLE ${name}\n#BPM 120\n#WAV01 bg.wav\n#WAV02 key.wav\n#00001:01\n#00018:00\n#00054:00020002`;
    const sha256 = createHash('sha256').update(chart).digest('hex');
    const chartPath = path.join(folder, `${name}.bms`);
    fs.writeFileSync(chartPath, chart);
    write.run(sha256, 'Synthetic Audio', name, 'Replay Viewer', difficulty === 2 ? path.relative(root, chartPath) : chartPath, level, difficulty);
    fs.writeFileSync(path.join(replayDir, `${sha256}.brd`), gzipSync(JSON.stringify({ sha256, player: name, keyinput })));
  }
  if (walMode) {
    fs.copyFileSync(source, dbPath);
    fs.copyFileSync(source + '-wal', dbPath + '-wal');
    fs.mkdirSync(dbPath + '-shm'); // Force the app to avoid creating a source wal-index.
  }
  if (rollbackMode) {
    db.exec(`
      PRAGMA journal_mode=DELETE;
      PRAGMA synchronous=FULL;
      PRAGMA cache_size=4;
      PRAGMA cache_spill=ON;
      CREATE TABLE padding (body BLOB);
      WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<40)
        INSERT INTO padding SELECT zeroblob(8192) FROM seq;
      BEGIN IMMEDIATE;
      UPDATE song SET title='Uncommitted title';
      UPDATE padding SET body=randomblob(8192);
    `);
    fs.copyFileSync(source, dbPath);
    fs.copyFileSync(source + '-journal', dbPath + '-journal');
    assert.equal(fs.readFileSync(dbPath + '-journal').subarray(0,8).toString('hex'), 'd9d505f920a163d7');
    db.exec('ROLLBACK');
  }
  db.close();
  return dbPath;
}

async function until(check, failure) {
  for (let i = 0; i < 120; i++) {
    const result = await check();
    if (result) return result;
    await delay(125);
  }
  throw new Error(failure);
}

async function debugPort() {
  const server = net.createServer().listen(0, '127.0.0.1');
  await once(server, 'listening');
  const port = server.address().port;
  await new Promise(resolve => server.close(resolve));
  return port;
}

async function main() {
  const exe = path.resolve(process.argv[2] ?? path.join(repo, 'target', 'release', 'replay-desktop.exe'));
  const scratch = fs.mkdtempSync(path.join(repo, 'target', 'desktop-smoke-'));
  const game = path.join(scratch, 'Endless Dream');
  const walMode = process.argv.includes('--wal');
  const rollbackMode = process.argv.includes('--rollback');
  assert(!(walMode && rollbackMode));
  const dbPath = createFixture(game, walMode, rollbackMode);
  const before = fs.readFileSync(dbPath);
  const beforeWal = walMode ? fs.readFileSync(dbPath + '-wal') : null;
  const beforeJournal = rollbackMode ? fs.readFileSync(dbPath + '-journal') : null;
  const port = await debugPort();
  const app = spawn(exe, [], { cwd: scratch, windowsHide: true, stdio: 'inherit', env: {
    ...process.env, WEBVIEW2_USER_DATA_FOLDER: path.join(scratch, 'WebView'),
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port} --disable-background-networking`,
  } });
  let startupError;
  app.on('error', error => { startupError = error; });
  let socket;
  try {
    const page = await until(async () => {
      if (startupError) throw startupError;
      if (app.exitCode !== null) throw new Error(`Desktop exited with ${app.exitCode}`);
      try {
        return (await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()).find(item => /tauri\.localhost/.test(item.url));
      } catch { return null; }
    }, 'WebView2 did not start');
    socket = new WebSocket(page.webSocketDebuggerUrl);
    await once(socket, 'open');
    let next = 0;
    const calls = new Map();
    socket.onmessage = ({ data }) => {
      const message = JSON.parse(data);
      const callback = calls.get(message.id);
      if (!callback) return;
      calls.delete(message.id);
      callback(message);
    };
    async function evaluate(expression) {
      const id = ++next;
      const message = await new Promise(resolve => {
        calls.set(id, resolve);
        socket.send(JSON.stringify({ id, method: 'Runtime.evaluate', params: { expression, returnByValue: true, userGesture: true } }));
      });
      if (message.error) throw new Error(message.error.message);
      const { result, exceptionDetails } = message.result;
      if (exceptionDetails) throw new Error(result.description || exceptionDetails.text);
      return result.value;
    }
    const element = id => `document.getElementById(${JSON.stringify(id)})`;
    const text = id => evaluate(`${element(id)}?.textContent`);
    async function waitText(id, expected) {
      try { await until(async () => (await text(id))?.includes(expected), `${id} did not show ${expected}`); }
      catch (error) { throw new Error(`${error.message}; found ${await text(id)}`); }
    }
    const select = (id, value) => evaluate(`{ const input=${element(id)}; input.value=${JSON.stringify(value)}; input.dispatchEvent(new Event('change')); }`);

    await waitText('status', 'Sample chart');
    assert.equal(await text('nNotes'), '220');
    assert.equal(await text('volume-value'), '35%');
    assert.equal(await evaluate(`${element('volume')}.getAttribute('aria-valuetext')`), '35%');
    assert.equal(await text('miss'), '5 / 2');
    await evaluate(`localStorage.setItem('replay-viewer-endless-dream', JSON.stringify({root:${JSON.stringify(game)}})); setTimeout(() => location.reload(), 20)`);
    await delay(200);
    await waitText('library-status', '7KEY songs: 1');
    await select('song-select', '0');
    await waitText('library-status', 'Charts: 2');
    await select('chart-select', '1');
    await waitText('library-status', 'Matching replays: 1');
    assert.match(await evaluate(`${element('brd-select')}.options[1].textContent`), /Hyper/);
    await select('brd-select', '0');
    await evaluate(`${element('library-open')}.click()`);
    await waitText('status', 'Replay analyzed');
    assert.equal(await text('miss'), '0 / 0');
    assert.equal(await text('time'), '00:00.000');

    await evaluate(`{
      const seek = ${element('seek')};
      seek.value = 1500;
      seek.dispatchEvent(new Event('input'));
      const lanes = ${element('lanes')};
      const rect = lanes.getBoundingClientRect();
      const gutter = Math.min(90, rect.width * .15);
      const laneWidth = (rect.width - gutter - 19) / 8;
      lanes.dispatchEvent(new MouseEvent('click', { clientX: rect.left + gutter + 4.27 * laneWidth, clientY: rect.top + 30 + (rect.height - 41) * .77 }));
      seek.value = 0;
      seek.dispatchEvent(new Event('input'));
    }`);
    assert.match(await text('detail'), /Press \+10\.000 ms/);
    assert.match(await text('detail'), /Release \+24\.000 ms/);

    await evaluate(`{
      window.startedSounds=[];
      const createGain=AudioContext.prototype.createGain;
      AudioContext.prototype.createGain=function(){
        const node=createGain.call(this);
        window.observedMasterGain=node.gain;
        return node;
      };
      const nativeStart=AudioBufferSourceNode.prototype.start;
      AudioBufferSourceNode.prototype.start=function(at,offset){
        window.startedSounds.push([at,offset,this.buffer.duration,Math.abs(this.buffer.getChannelData(0)[10])]);
        return nativeStart.call(this,at,offset);
      };
      ${element('play')}.click();
    }`);
    const sounds = await until(async () => {
      const result = await evaluate('window.startedSounds');
      return result?.length >= 2 ? result : null;
    }, 'BGM and keysound were not scheduled');
    assert(sounds[0][2] >= 1.99 && sounds[1][2] < 0.2);
    assert(sounds.every(sound => sound[3] > 0));
    assert(Math.abs(sounds[1][0] - sounds[0][0] - 0.5) < 0.03);
    assert.notEqual(await text('time'), '00:00.000');
    const volumeTo = value => evaluate(`{ const slider=${element('volume')}; slider.value=${value}; slider.dispatchEvent(new Event('input')); slider.dispatchEvent(new Event('change')); }`);
    await evaluate('window.firstMasterGain=window.observedMasterGain');
    assert(Math.abs((await evaluate('window.observedMasterGain.value')) - 0.35) < 0.005);
    await volumeTo(0);
    assert.equal(await text('volume-value'), '0%');
    await until(() => evaluate('window.observedMasterGain.value===0'), 'master gain did not mute');
    await volumeTo(100);
    assert.equal(await text('volume-value'), '100%');
    await until(() => evaluate('window.observedMasterGain.value===1'), 'master gain did not reach original volume');
    assert.equal(await evaluate('window.observedMasterGain===window.firstMasterGain'), true);
    assert.match(await text('play'), /Pause/);
    await volumeTo(42);
    await evaluate(`${element('play')}.click(); ${element('seek')}.value=1000; ${element('seek')}.dispatchEvent(new Event('input')); window.startedSounds.length=0; ${element('play')}.click()`);
    const resumed = await until(async () => (await evaluate('window.startedSounds'))?.[0], 'BGM did not resume after seeking');
    assert(Math.abs(resumed[1] - 1) < 0.005);
    const beforeReload = await evaluate('performance.timeOrigin');
    await evaluate('setTimeout(() => location.reload(), 20)');
    await until(async () => {
      try { return (await evaluate('performance.timeOrigin')) > beforeReload; } catch { return false; }
    }, 'viewer did not reload');
    await waitText('volume-value','42%');
    assert.equal(await evaluate(`${element('volume')}.valueAsNumber`),42);
    assert.deepEqual(fs.readFileSync(dbPath), before);
    if (walMode) {
      assert.deepEqual(fs.readFileSync(dbPath + '-wal'), beforeWal);
      assert.deepEqual(fs.readdirSync(dbPath + '-shm'), []);
      console.log('Source WAL was unchanged and its unavailable wal-index path was untouched.');
    }
    if (rollbackMode) {
      assert.deepEqual(fs.readFileSync(dbPath + '-journal'), beforeJournal);
      assert(!fs.existsSync(dbPath + '-wal') && !fs.existsSync(dbPath + '-shm'));
      console.log('Hot rollback recovered from the private copy; original DB and rollback journal were unchanged.');
    }
    console.log('Desktop smoke passed: native sample parity, matching BRD, channel 54 press/release, BGM/keysound timing, seek, live master volume, volume persistence and read-only DB.');
  } finally {
    socket?.close();
    app.kill();
  }
}

main().catch(error => { console.error(error); process.exitCode = 1; });
