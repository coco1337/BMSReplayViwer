let loading;

export function loadBackend() {
  if (!loading) {
    loading = import('./pkg/replay_wasm.mjs')
      .then(async ({ default: init, BrowserReplay }) => {
        await init();
        return BrowserReplay;
      })
      .catch(error => {
        loading = undefined;
        throw new Error('Could not load the WASM engine. Build the web version and open it over HTTP or HTTPS.', { cause: error });
      });
  }
  return loading;
}

async function sampleBytes(name) {
  const response = await fetch(new URL(`./pkg/${name}`, import.meta.url));
  if (!response.ok) throw new Error('Could not read the sample files.');
  return new Uint8Array(await response.arrayBuffer());
}

export function readSample() {
  return Promise.all([sampleBytes('synthetic.bms'), sampleBytes('synthetic.brd')]);
}
