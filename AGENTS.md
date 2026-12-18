# Codex project instructions

## Goal

Develop BMS Replay Timing Viewer as **one Rust-centered project with two distribution targets**:
1. Windows desktop application (downloadable installer or portable executable, Tauri 2 preferred).
2. Browser HTML viewer deployed to Vercel. Use the existing UI and compile the same Rust analysis core to WebAssembly.

The owner is a game server programmer. Prioritize correctness, clear module boundaries, reproducible tests, and minimal operational cost over unnecessary features. Windows 7KEY keyboard players are the initial audience. Keep the public interface and documentation in English. Add a language option only when requested. Do not publish, push, or create paid services without the owner confirming destination and visibility.

## Starting point

- `web/index.html` is the working browser-only prototype. Preserve visual functionality when migrating.
- `fixtures/synthetic.bms`, `synthetic.brd`, and `synthetic.json` are original generated fixtures, not actual song assets.
- Use `node scripts/smoke-test.cjs` to establish the JS behavior. Inspect the existing parser and pairing code rather than guessing its behavior.
- This is a new project, not a git clone of Endless Dream.

## Recommended architecture

    Cargo.toml                    # Rust workspace
    crates/replay-core/           # format decoding, time reconstruction, matching, stats
    crates/replay-wasm/           # wasm-bindgen facade; no filesystem assumptions
    apps/desktop/src-tauri/       # Tauri native IPC and local DB/file access
    web/                         # shared UI, backend adapter, static output
    fixtures/                    # synthetic fixtures only
    .github/workflows/           # tests, Windows release, web build

Prefer a common serializable result DTO (notes, input events, holds, pairs, lane stats, metadata). Keep byte-oriented parsing and RNG/shuffle math independent from UI and filesystem. The web frontend should call the WASM core locally, never send files to Vercel. The Tauri frontend can use native commands calling the same core; give it a local file/database adapter, with minimal capabilities. For file:// offline HTML behavior, retain the current standalone prototype until a standalone WASM packaging strategy is implemented and tested.

## Format facts established from an Endless Dream replay

- .brd is gzip-compressed UTF-8 JSON. It has a chart SHA-256, optional `laneShufflePattern`, RANDOM option and seed, and `keyinput`.
- `keyinput` is URL-safe Base64 of a second gzip stream. Decode padded or unpadded Base64.
- The inner event stream uses fixed 9-byte records: signed i8 key + little-endian i64 timestamp, in microseconds for the tested format. Positive = press; negative = release. 1–7 correspond to key lanes; 8 is scratch. Treat scratch variants (e.g. 9) and other formats as requiring explicit verification against upstream.
- For standard 7KEY, original BMS lane channels are 11 12 13 14 15 18 19 16 (scratch last in internal indexing).
- The tested standard RANDOM pattern is **destination lane -> source lane**. To transform a chart note, locate the destination index whose pattern value equals the source lane. Validate a permutation of 0..7. Don't assume S-RANDOM is equivalent.
- BMS #BPM, #BPMxx / #xxx08, hexadecimal #xxx03, #STOPxx / #xxx09, variable measure #xxx02 and per-measure subdivisions determine chart times. Initial beat clock is zero. STOP takes effect after notes on that same beat, using active BPM. Preserve precision; validate against implementation/source for edge cases. Decode UTF-8 and Shift-JIS.
- Match by lane and timestamp, with sequence-preserving minimum-cost alignment; a matched pair is one note + one press. Default permitted range ±100 ms, with configurable offset added to input timestamps. Do not call these pairs the official LR2 or Endless Dream judgments. Never discard raw events.
- Verify chart bytes' SHA-256 before predicting pairing. Fail closed for unsupported chart/random/replay modes instead of producing misleading results. Supported scope: single-player 7KEY, NORMAL/MIRROR/RANDOM, dedicated `5x` long-note endpoints (`#LNTYPE 1`) and `#LNOBJ`. Preserve the press's own release when computing long-note end error. Reject unsupported long-note encodings, DP, mines and chart RANDOM blocks.
- Cross-check any added format assumption with upstream Endless Dream or jbms-parser source and fresh synthetic tests before expanding scope.

## Implementation sequence

### 1. Rust core first
- Inspect available Rust tooling; install as needed on the owner's development machine with approval when necessary.
- Create Cargo workspace + core unit/integration tests. Suggested crates: flate2 (Rust backend for wasm), base64, serde/serde_json, sha2, encoding_rs, thiserror; use current compatible versions and commit Cargo.lock.
- Decode raw replay with bounds on decompression size, count, duration, and allocation. Validate length, time order, key values, metadata, chart hashes, and shuffle. Handle bad input with errors rather than panics. Bound matching memory; use safe per-lane or sparse alignment.
- Use synthetic fixture plus smaller edge-case fixtures. Test BPM changes, STOP, fractional measure, inverse shuffle distinction, offsets, unmatched events, corrupt gzip/base64, malformed chart and mismatched hash.
- Run fmt/clippy/tests and compare DTO output to prototype before touching the UI.

### 2. Shared UI and WASM
- Split inline script/CSS when helpful. Preserve controls: lanes with actual input overlay, note error ms, raw press/release and hold length, time seek/wheel, chart/replay selection, playback speed, statistics, matching tolerance, manual offset.
- Implement a backend adapter selecting browser wasm vs native Tauri invoke. Both should consume equivalent DTOs. Avoid keeping separate production matching engines after parity is proven, but keep the old HTML as a reference until then.
- Build static web assets with wasm-pack or wasm-bindgen plus frontend build tooling. Verify on local HTTP and test using Chrome/Edge. Update Vercel config only once a working build command and output directory exist.
- No analytics, third-party upload or cloud database for user files.

### 3. Desktop version
- Create Tauri 2 app wrapping shared frontend. Windows is priority; Mac/Linux optional later.
- Add file dialog, config for Endless Dream root/player directory, discover songdata.db and replay folders, read DB using SQLite read-only with parameterized SHA-256 query. Do not modify the game's DB.
- Display replay list with song title/artist, and resolve relative/absolute chart paths safely. Handle duplicate/absent SHA rows and missing files. User can manually select a chart.
- Keep paths and settings on the user's machine. Never recursively scan an entire drive by default.

### 4. Git and distribution
- Initialize a local git repo with the owner; preserve .gitignore rules. Do not commit personal game data or deployment secrets. No license is assumed until owner chooses.
- GitHub Actions: tests on PR/push, build WASM, generate Windows Tauri installer on version tags, publish release artifacts only when approved. Pin and review actions. Build on Windows runner; verify installation/run on Windows.
- Vercel: initially import this repository with static output directory `web` (vercel.json). After Rust/WASM migration, deploy generated web build. If Vercel lacks Rust toolchain, compile WASM in GitHub Actions then deploy a prebuilt artifact via Vercel CLI; secrets only in repository/environment settings. Do not deploy twice from both Git integration and CI.
- Use GitHub Releases for installer/portable ZIP. Add download link to web app after release URL exists. Do not imply a release exists before CI verifies it.

## Acceptance conditions

- Same chart + replay + tolerance + offset => same results desktop/web.
- Both files can be selected manually; hash mismatch produces a clear error.
- 7KEY overlay shows chart and input at actual timestamps, including unmatched inputs, no hidden offset.
- Private sample inputs never leave user machine; only synthetic data in source repository.
- README has setup/build/test/release commands tested on relevant platform, support matrix and known limitations.
- No claims of build/release success without actual verification.

## First Codex prompt

Read this file and README. Inspect the HTML and fixtures and run the smoke test. Implement only the Rust replay-core in the first milestone; write tests including baseline parity and invalid input. Do not create the Tauri/WASM layers or push to GitHub until the core tests pass and the owner reviews the structure. If Rust is missing, explain the installation requirement before proceeding.
