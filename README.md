# BMS Replay Timing Viewer

Compare chart notes with replayed key presses lane by lane. ReplayViewer visualizes timing for 7KEY BMS in LR2oraja Endless Dream and compatible beatoraja-family replays. It shows early and late presses, unmatched events, and long-note press/release timing. It does not reproduce the game's judgments.

## Get started

The viewer opens with a synthetic chart and replay. Try **Play**, then click a note or press in the overlay to inspect it. Use **Restore sample** to return to the demo.

### Windows desktop

If a Windows build has been published, download `ReplayViewer-windows-x64.exe` from that release. Otherwise, [build it from source](BUILD-DESKTOP.md). The x64 executable is portable; it needs the Microsoft Edge WebView2 Runtime.

- **Open a chart and replay directly:** Expand **Choose files manually**, choose the original `.bms`, `.bme`, or `.bml` chart and its `.brd` replay, then select **Analyze**.
- **Browse the Endless Dream library:** Select **Connect Endless Dream folder** and choose the installation folder. If the app cannot find the profile automatically, use **Select player folder** and choose the profile or its `replay` folder. Search by song title or artist, then select **Song → Difficulty → Replay → Open selected replay**. ReplayViewer looks for matching chart hashes in the selected replay folder, not in nested folders.
- **Listen while reviewing:** Select **Play** to play the timing overlay with the chart's BGM and keysounds. The viewer looks for local WAV, OGG, and MP3 files within the chart folder. If audio is missing or unsupported by the system webview, the overlay still works.

### Web viewer

Open the hosted web viewer if one has been published, or [run it locally](#run-the-web-viewer-locally). Use **Select chart** and **Select replay**, then select **Analyze**. To play BGM and keysounds in Chrome or Edge, use **Select song folder** and choose the folder containing the chart (the base for its `#WAV` paths). Use **Clear folder** for visual-only playback.

If you only need a single file to open offline, `reference/standalone.html` is an older, self-contained prototype. It supports the sample and standard charts, but not long notes, chart audio, or the desktop song database. Use the desktop or WASM viewer for current features.

## Review a replay

| Control | What it does |
| --- | --- |
| Play / Pause or **Space** | Start or pause the timeline. Playback speed applies to both audio and the overlay. |
| **Volume** | Adjust BGM and keysounds together while playing. It starts at 35%; 0% mutes audio, and 100% keeps the original playback level. Your setting is saved locally. |
| Timeline slider, overview, or scroll over the lanes | Jump to a section. Arrow keys seek by 250 ms; use the nearby buttons to skip a second or move between measures. |
| Click a chart note or key press | Show the event time and timing error. Long notes show press/release errors and hold length when those inputs exist. |
| Select a row in **Timing by lane** | Highlight that lane. Mean timing shows bias; standard deviation shows consistency. |
| **Matching tolerance** and **Input offset (ms)** | The default tolerance is ±100 ms; the default offset is 0 ms. The offset is added to replay input times. Negative timing errors mean early presses; positive errors mean late presses. |

## Supported files and common errors

- **Charts:** Single-player 7KEY BMS, including scratch; UTF-8 and Shift-JIS; BPM changes, STOP events, and variable measure lengths. The current desktop and WASM viewers support `#LNTYPE 1` long notes and `#LNOBJ`.
- **Replays:** Compatible `.brd` files with 9-byte key-input records, key codes ±1 through ±8, and NORMAL, MIRROR, or RANDOM. MIRROR and RANDOM require the recorded lane shuffle. DP, mines, `#LNTYPE 2`, in-chart RANDOM/conditional blocks, S-RANDOM, and scratch key code ±9 are not supported by the current Rust engine.
- **SHA-256 mismatch:** Select the exact chart file the replay was recorded against. A similarly named or edited chart is not enough.
- **File or analysis limit:** A chart and a replay can each be up to 8 MiB. The Rust engine also limits timeline length, event count, and matching work.
- **Song database is changing or needs recovery:** Let Endless Dream finish scanning or close it cleanly, then reconnect. Reconnect or restart the viewer to refresh the song list.
- **No matching replay in the library:** Check the chosen profile and difficulty. If the database points to a moved chart, use **Choose files manually**.

## Privacy

No account is needed. The desktop app queries a temporary copy of the local `songdata.db` and its SQLite journal (if present). Single-database rollback recovery runs only on the temporary copy; multi-database recovery is not attempted. It does not change the original database or its SQLite sidecar files. The temporary snapshot stays on this computer and is removed when the app releases it. Folder selection is stored locally in the system webview. The web viewer processes selected chart, replay, and audio files in your browser; it does not upload them. Only synthetic examples are intended for this repository. Do not commit your own charts, replays, song databases, or music.

## Build from source

### Desktop

See [Desktop builds](BUILD-DESKTOP.md) for Windows x64, Linux, macOS (Apple Silicon and Intel), required system packages, and the manual GitHub Actions workflow. The script builds for the current native OS, not from a single cross-compile host. Windows x64 has been tested; the Linux and macOS configurations still need native verification.

### Run the web viewer locally

From the project root, with Rust stable and Node.js 20 or newer:

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked --root target/wasm-tools
node scripts/build-web.cjs
node scripts/serve-web.cjs
```

Open [http://127.0.0.1:8080/](http://127.0.0.1:8080/) in a current Chrome or Edge browser. Match the `wasm-bindgen-cli` version to the `wasm-bindgen` package in `Cargo.lock` when updating dependencies. Open the WASM viewer over HTTP or HTTPS, not via `file://`.

The web build generates `web/pkg/`, which is intentionally ignored by Git. For static hosting, deploy the built `web/` directory **including** that folder.

**Vercel:** Import the repository using framework preset **Other**, the repository root as Root Directory, and **Node.js 24.x**. The checked-in `vercel.json` runs `node scripts/build-vercel.cjs` and serves `web/`. The script prepares Rust and the matching wasm-bindgen CLI from `Cargo.lock`, builds the browser engine, and verifies that the synthetic replay analyzes successfully before Vercel publishes. The first build may take longer while it installs the toolchain.

After deployment, open the site and check that the sample displays 220 chart notes. If the engine does not load, check the deployment log and confirm that `/pkg/replay_wasm_bg.wasm` responds with HTTP 200.

### Tests

```sh
cargo fmt --all --check
cargo test --workspace --locked
node --test scripts/build-desktop.test.cjs
node scripts/smoke-test.cjs --pair-digests
node scripts/smoke-test.cjs --wasm --pair-digests
```

Run the last command after building the web viewer. For a Windows GUI test with Node.js 24 or newer, run `node scripts/desktop-smoke.cjs dist/desktop/ReplayViewer-windows-x64.exe`. It uses synthetic files and a temporary WebView2 profile.

## Project layout

- `crates/replay-core/` — BMS and BRD parsing, validation, timing, and matching
- `crates/replay-wasm/` — WebAssembly bindings for local browser analysis
- `apps/desktop/src-tauri/` — Tauri app, local library, and local audio
- `web/` — Shared UI and web entry point
- `fixtures/` and `reference/` — Synthetic test files and the standalone prototype
