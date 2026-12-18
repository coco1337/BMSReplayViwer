const DECODE_BUDGET = 256 * 1024 * 1024;
const LOOKAHEAD = 0.15;
const VOLUME_RAMP_SECONDS = 0.015;
export const DEFAULT_VOLUME = 35;

export class ChartPlayer {
  constructor(manifest, readSample, audioContext, showStatus) {
    this.manifest = manifest;
    this.readSample = readSample;
    this.audioContext = audioContext;
    this.showStatus = showStatus;
    this.buffers = new Map();
    this.sources = new Set();
    this.generation = 0;
    this.disposed = false;
    this.volume = DEFAULT_VOLUME;
    this.available = manifest.samples.length > 0;
  }

  setVolume(percent) {
    if (!Number.isFinite(percent)) return;
    const next = Math.max(0, Math.min(100, percent));
    if (next === this.volume) return;
    this.volume = next;
    if (this.masterGain) {
      const { context, gain } = this.masterGain;
      const now = context.currentTime;
      const current = gain.value;
      gain.cancelScheduledValues(now);
      gain.setValueAtTime(current, now);
      gain.linearRampToValueAtTime(next / 100, now + VOLUME_RAMP_SECONDS);
    }
  }

  activate() {
    const missing = this.manifest.unavailable;
    if (!this.available) {
      this.showStatus(missing ? `Missing audio files: ${missing}. The timing overlay can still play.` : 'No local audio is available.');
    } else {
      this.showStatus(missing ? `BGM and keysounds available · Missing audio files: ${missing}` : 'BGM and keysounds available');
    }
  }

  async decode(context) {
    let remaining = DECODE_BUDGET;
    let unavailable = this.manifest.unavailable;
    for (const sample of this.manifest.samples) {
      if (this.disposed) return 0;
      try {
        const buffer = await context.decodeAudioData(await this.readSample(sample));
        if (this.disposed) return 0;
        const size = buffer.length * buffer.numberOfChannels * 4;
        if (size > remaining) { unavailable++; continue; }
        remaining -= size;
        this.buffers.set(sample, buffer);
      } catch {
        unavailable++;
      }
    }
    if (this.disposed) return 0;
    this.showStatus(unavailable ? `Unplayable audio files: ${unavailable}. Available audio will still play.` : 'BGM and keysounds ready');
    let end = 0;
    for (const cue of this.manifest.cues) {
      const buffer = this.buffers.get(cue.sample);
      if (buffer) end = Math.max(end, cue.time_us / 1000 + buffer.duration * 1000);
    }
    return end;
  }

  async start(position, speed) {
    this.stop();
    const generation = this.generation;
    const context = this.audioContext();
    await context.resume();
    if (generation !== this.generation) return null;
    if (!this.loading) {
      this.showStatus('Loading BGM and keysounds…');
      this.loading = this.decode(context);
    }
    const end = await this.loading;
    if (generation !== this.generation) return null;
    if (!this.buffers.size) return { end, clock: null };

    const start = context.currentTime + 0.05;
    const origin = position / 1000;
    const cues = this.manifest.cues;
    const output = context.createDynamicsCompressor();
    this.output = output;
    const masterGain = context.createGain();
    this.masterGain = masterGain;
    masterGain.gain.setValueAtTime(this.volume / 100, context.currentTime);
    output.connect(masterGain);
    masterGain.connect(context.destination);
    const clock = () => (origin + Math.max(0, context.currentTime - start) * speed) * 1000;
    let next = 0;
    while (next < cues.length && cues[next].time_us / 1_000_000 < origin) {
      const cue = cues[next++];
      this.queue(cue, output, context, start, origin - cue.time_us / 1_000_000, speed);
    }
    const fill = () => {
      const now = context.currentTime;
      while (next < cues.length) {
        const cue = cues[next];
        const at = start + (cue.time_us / 1_000_000 - origin) / speed;
        if (at > now + LOOKAHEAD) break;
        next++;
        this.queue(cue, output, context, Math.max(now, at), Math.max(0, now - at) * speed, speed);
      }
    };
    fill();
    this.timer = setInterval(fill, 25);
    return { end, clock };
  }

  queue(cue, output, context, at, offset, speed) {
    const buffer = this.buffers.get(cue.sample);
    if (!buffer || offset >= buffer.duration) return;
    const source = context.createBufferSource();
    source.buffer = buffer;
    source.playbackRate.value = speed;
    source.connect(output);
    this.sources.add(source);
    source.onended = () => { this.sources.delete(source); source.disconnect(); };
    source.start(at, offset);
  }

  stop() {
    this.generation++;
    clearInterval(this.timer);
    for (const source of this.sources) {
      source.onended = null;
      source.stop();
      source.disconnect();
    }
    this.sources.clear();
    this.output?.disconnect();
    this.output = null;
    this.masterGain?.disconnect();
    this.masterGain = null;
  }

  dispose() {
    this.disposed = true;
    this.stop();
    this.buffers.clear();
  }
}
