import { ChartPlayer } from './chart-player.mjs';

const $ = id => document.getElementById(id);
const invoke = (command, args) => globalThis.__TAURI__.core.invoke(command, args);
const CONFIG_KEY = 'replay-viewer-endless-dream';
const basename = path => path.split(/[\\/]/).at(-1);
let context;
const contextForAudio = () => context ??= new AudioContext();

function wrap({ id, timeline, audio }) {
  const player = new ChartPlayer(audio, sample => invoke('read_sample', { id, sample }), contextForAudio,
    text => { $('audio-status').textContent = text; });
  return {
    timeline, audio: player,
    align: (toleranceMs, offsetMs) => invoke('match_replay', { id, toleranceMs, offsetMs }),
    dispose() { player.dispose(); return invoke('close_replay', { id }); },
  };
}

export async function openDemo() { return wrap(await invoke('open_demo')); }

function options(select, choices, label, caption) {
  const placeholder = new Option(caption, '');
  select.replaceChildren(placeholder, ...choices.map((choice, index) => new Option(label(choice), String(index))));
  select.disabled = choices.length === 0;
}

function replayLabel(replay) {
  const random = ['NORMAL', 'MIRROR', 'RANDOM'][replay.random_option];
  const date = replay.modified ? new Date(replay.modified * 1000).toLocaleString('en-US') : '';
  return [replay.name, replay.player, random, date].filter(Boolean).join(' · ');
}

export function mountDesktop(loadReplay, setStatus) {
  const stylesheet = document.createElement('link');
  stylesheet.rel = 'stylesheet';
  stylesheet.href = new URL('desktop.css', import.meta.url);
  document.head.append(stylesheet);
  $('desktop-library').hidden = false;
  $('chartFile').closest('label').style.display = 'none';
  $('replayFile').closest('label').style.display = 'none';
  $('load').hidden = true;
  const songSelect = $('song-select'), chartSelect = $('chart-select'), brdSelect = $('brd-select');
  let catalog, songs = [], charts = [], replays = [], revision = 0, connecting = false;
  const manual = {};

  function status(message, error = false) {
    $('library-status').textContent = message;
    $('library-status').classList.toggle('warn', error);
  }

  function clearCharts() {
    charts = [];
    options(chartSelect, [], () => '', 'Select difficulty');
    clearReplays();
  }

  function clearReplays() {
    replays = [];
    options(brdSelect, [], () => '', 'Select replay');
    $('library-open').disabled = true;
  }

  async function search() {
    const token = ++revision;
    songs = [];
    options(songSelect, [], () => '', 'Select song');
    clearCharts();
    try {
      const results = await invoke('find_songs', { query: $('song-query').value });
      if (token !== revision) return;
      songs = results;
      options(songSelect, songs, song => `${song.title || 'Untitled'} · ${song.artist || 'Unknown artist'} (${song.charts})`, 'Select song');
      const count = !songs.length ? 'No 7KEY songs found.' : songs.length === 250 ? 'Showing up to 250 songs. Search by song title or artist.' : `7KEY songs: ${songs.length}`;
      status(catalog.replay_dir ? count : `${count} · Select the player folder.`);
    } catch (error) { if (token === revision) status(String(error), true); }
  }

  async function connect(root, replayDir = null) {
    connecting = true;
    ++revision;
    $('game-folder').disabled = $('player-folder').disabled = $('song-query').disabled = $('song-submit').disabled = true;
    options(songSelect, [], () => '', 'Select song');
    clearCharts();
    status('Opening the song database…');
    try {
      catalog = await invoke('connect_game', { root, replayDir });
      try { localStorage.setItem(CONFIG_KEY, JSON.stringify({ root, replayDir })); } catch { /* session works without persistence */ }
      $('game-path').textContent = catalog.root;
      $('game-path').title = catalog.replay_dir ?? catalog.database;
      await search();
    } catch (error) {
      if (catalog) await search();
      status(String(error), true);
    } finally {
      connecting = false;
      $('game-folder').disabled = false;
      $('player-folder').disabled = $('song-query').disabled = $('song-submit').disabled = !catalog;
    }
  }

  async function chooseFolder(player) {
    if (connecting) return;
    try {
      const path = await invoke('pick_folder');
      if (path !== null) await (player ? connect(catalog.root, path) : connect(path));
    } catch (error) { status(String(error), true); }
  }

  $('game-folder').onclick = () => chooseFolder(false);
  $('player-folder').onclick = () => chooseFolder(true);
  $('song-search').onsubmit = event => { event.preventDefault(); if (catalog && !connecting) search(); };

  songSelect.onchange = async () => {
    const token = ++revision;
    clearCharts();
    const song = songs[songSelect.value];
    if (!song) return;
    try {
      const results = await invoke('find_charts', { title: song.title, artist: song.artist });
      if (token !== revision) return;
      charts = results;
      const kinds = ['Unspecified difficulty', 'BEGINNER', 'NORMAL', 'HYPER', 'ANOTHER', 'INSANE'];
      options(chartSelect, charts, chart => [kinds[chart.difficulty] ?? `Difficulty ${chart.difficulty}`, chart.level ? `Lv.${chart.level}` : '', chart.subtitle, basename(chart.path)].filter(Boolean).join(' · '), 'Select difficulty');
      status(`${song.title} · ${song.artist} · Charts: ${charts.length}`);
    } catch (error) { if (token === revision) status(String(error), true); }
  };

  chartSelect.onchange = async () => {
    const token = ++revision;
    clearReplays();
    const chart = charts[chartSelect.value];
    if (!chart) return;
    status('Finding replays with a matching chart hash…');
    try {
      const result = await invoke('find_replays', { chartId: chart.id });
      if (token !== revision) return;
      replays = result.replays;
      options(brdSelect, replays, replayLabel, 'Select replay');
      const skipped = result.skipped ? ` · Unreadable files: ${result.skipped}` : '';
      status(`SHA-256 ${result.sha256.slice(0, 12)}… · Matching replays: ${replays.length}${skipped}`);
    } catch (error) { if (token === revision) status(String(error), true); }
  };

  brdSelect.onchange = () => { $('library-open').disabled = !replays[brdSelect.value]; };
  $('library-open').onclick = () => {
    const chart = charts[chartSelect.value], replay = replays[brdSelect.value];
    if (!chart || !replay) return;
    return loadReplay(async () => wrap(await invoke('open_catalog_replay', { chartId: chart.id, replayName: replay.name })), 'Replay analyzed. Select Play for the timing overlay and chart audio.');
  };

  for (const [kind, id] of [['chart', 'manual-chart'], ['replay', 'manual-brd']]) {
    $(id).onclick = async () => {
      try {
        const path = await invoke('pick_input', { chart: kind === 'chart' });
        if (!path) return;
        manual[kind] = path;
        $(id).textContent = basename(path);
        $(id).title = path;
        $('manual-open').disabled = !(manual.chart && manual.replay);
      } catch (error) { setStatus(String(error), true); }
    };
  }
  $('manual-open').onclick = () => loadReplay(async () => wrap(await invoke('open_manual_replay', { ...manual })), 'Analysis complete.');

  options(songSelect, [], () => '', 'Select song');
  clearCharts();
  status('Connect the Endless Dream folder to browse songs.');
  try {
    const saved = JSON.parse(localStorage.getItem(CONFIG_KEY));
    if (saved?.root) connect(saved.root, saved.replayDir);
  } catch { /* malformed settings are replaced on connect */ }
}
