import assert from 'node:assert/strict';
import { test } from 'node:test';
import {ChartPlayer, DEFAULT_VOLUME} from '../web/chart-player.mjs';
import {createFolderPlayer, indexSongFolder} from '../web/web-song-folder.mjs';

const cues = [
  { sample: 1, time_us: 0, background: true },
  { sample: 2, time_us: 0, background: false },
];
function node(context) {
  return {
    context,
    connect(target) { this.target = target; },
    disconnect() { this.target = null; },
  };
}

class TestContext {
  destination = node(this);
  currentTime = 1;
  gains = [];
  sources = [];
  async resume() {}
  async decodeAudioData() { return { length: 1, numberOfChannels: 1, duration: 3 }; }
  createDynamicsCompressor() { return this.compressor = node(this); }
  createGain() {
    const result = {
      ...node(this),
      gain: {
        value: 1, ramp: [],
        setValueAtTime(value) { this.value = value; },
        cancelScheduledValues() {},
        linearRampToValueAtTime(value, end) { this.ramp.push({ value, end }); this.value = value; },
      },
    };
    this.gains.push(result);
    return result;
  }
  createBufferSource() {
    const source = { ...node(this), playbackRate: {}, start() {}, stop() {} };
    this.sources.push(source);
    return source;
  }
}

test('BGM and key sounds share a volume stage; live changes retain the playback graph', async () => {
  const ctx = new TestContext();
  const player = new ChartPlayer({ samples: [1, 2], cues, unavailable: 0 }, async () => new ArrayBuffer(2), () => ctx, () => {});
  try {
    await player.start(0, 1);
    const [master] = ctx.gains;
    assert.equal(master.gain.value, DEFAULT_VOLUME / 100);
    assert.equal(ctx.compressor.target, master);
    assert.equal(master.target, ctx.destination);
    assert.equal(ctx.sources.length, 2);
    assert.ok(ctx.sources.every(source => source.target === ctx.compressor));
    player.setVolume(100);
    player.setVolume(0);
    player.setVolume(NaN);
    assert.deepEqual(master.gain.ramp.map(change => change.value), [1, 0]);
    assert.ok(master.gain.ramp.every(change => change.end > ctx.currentTime));
    assert.equal(ctx.gains.length, 1);
    assert.equal(ctx.sources.length, 2);
    player.stop();
    assert.equal(master.target, null);
    await player.start(0, 1);
    assert.equal(ctx.gains[1].gain.value, 0, 'pause/resume retains the selected volume');
  } finally {
    player.dispose();
  }
});

test('browser song-folder audio uses the same master volume', async () => {
  let context;
  const previous = globalThis.AudioContext;
  globalThis.AudioContext = class extends TestContext {
    constructor() { super(); context = this; }
  };
  const file = name => ({
    webkitRelativePath: 'Music/' + name, size: 10, arrayBuffer: async () => new ArrayBuffer(2),
  });
  const folder = indexSongFolder([file('bg.wav'), file('key.wav')]);
  const player = createFolderPlayer({ cues, files: { 1: 'bg.wav', 2: 'key.wav' } }, folder, () => {});
  try {
    player.setVolume(24);
    await player.start(0, 1);
    assert.equal(context.gains[0].gain.value, 0.24);
    assert.equal(context.compressor.target, context.gains[0]);
    assert.equal(context.sources.length, 2);
    player.setVolume(200);
    assert.equal(context.gains[0].gain.value, 1, 'gain never exceeds unity');
  } finally {
    player.dispose();
    if (previous === undefined) delete globalThis.AudioContext;
    else globalThis.AudioContext = previous;
  }
});
