import { ChartPlayer } from './chart-player.mjs';

const MAX_FILE_BYTES = 32 * 1024 * 1024;
const FORMATS = ['wav', 'ogg', 'mp3'];
let context;

function relativeName(raw) {
  const path = raw.trim().replace(/^"(.*)"$/, '$1').replaceAll('\\', '/');
  if (path.startsWith('/') || path.includes(':')) return null;
  const parts = path.split('/').filter(part => part && part !== '.');
  return parts.length && !parts.includes('..') ? parts.join('/') : null;
}

export function indexSongFolder(files) {
  const exact = new Map(), folded = new Map();
  for (const file of files) {
    const slash = file.webkitRelativePath.indexOf('/');
    if (slash < 0) continue;
    const name = file.webkitRelativePath.slice(slash + 1);
    if (!FORMATS.includes(name.split('.').at(-1).toLowerCase()) || file.size > MAX_FILE_BYTES) continue;
    exact.set(name, file);
    const key = name.toLowerCase();
    folded.set(key, folded.has(key) ? null : file);
  }
  return { find: name => exact.get(name) ?? folded.get(name.toLowerCase()) };
}

function resolveSample(folder, raw) {
  const path = relativeName(raw);
  if (!path) return null;
  const exact = folder.find(path);
  if (exact) return exact;
  const dot = path.lastIndexOf('.');
  const stem = dot > path.lastIndexOf('/') + 1 ? path.slice(0, dot) : path;
  for (const format of FORMATS) {
    const file = folder.find(`${stem}.${format}`);
    if (file) return file;
  }
  return null;
}

export function createFolderPlayer(plan, folder, showStatus) {
  const used = new Set(plan.cues.map(cue => cue.sample));
  const resolved = new Map();
  for (const sample of used) {
    const name = plan.files[sample];
    const file = name && resolveSample(folder, name);
    if (file) resolved.set(sample, file);
  }
  const manifest = {
    samples: [...resolved.keys()],
    cues: plan.cues.filter(cue => resolved.has(cue.sample)),
    unavailable: used.size - resolved.size,
  };
  return new ChartPlayer(manifest, sample => resolved.get(sample).arrayBuffer(),
    () => context ??= new AudioContext(), showStatus);
}
