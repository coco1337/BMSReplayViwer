# Desktop builds

The desktop script packages the native Rust/Tauri application. The [web/WASM build](README.md#run-the-web-viewer-locally) is separate.

| Build on | Command from the project root | Output in `dist/desktop/` |
| --- | --- | --- |
| Windows x64 | `node scripts/build-desktop.cjs --target windows` | `ReplayViewer-windows-x64.exe` |
| Linux x64 | `node scripts/build-desktop.cjs --target linux` | `ReplayViewer-linux-x64.tar.gz` |
| macOS, Apple Silicon | `node scripts/build-desktop.cjs --target macos --arch arm64` | `ReplayViewer-macos-arm64.zip` |
| macOS, Intel | `node scripts/build-desktop.cjs --target macos --arch x64` | `ReplayViewer-macos-x64.zip` |

You need Rust stable for the matching host and Node.js 20 or newer. If `--arch` is omitted, the script uses the architecture of the current Node process. Linux ARM64 is available on a native ARM64 host with `--arch arm64`. A successful build replaces the artifact with the same name. The script does not cross-compile Windows, Linux, and macOS from one OS.

- **Windows:** Install the MSVC Build Tools and Windows SDK to compile. The portable executable needs the Microsoft Edge WebView2 Runtime to run.
- **Linux:** On Ubuntu 24.04, install `build-essential pkg-config libwebkit2gtk-4.1-dev libxdo-dev libayatana-appindicator3-dev librsvg2-dev`. Extract the archive and launch `./ReplayViewer` in a graphical session. The app needs WebKitGTK 4.1 and GTK 3 at runtime. Older glibc versions than the build host's are not guaranteed to work.
- **macOS:** Install the Xcode Command Line Tools. Extract the ZIP to get `ReplayViewer.app`. The app is ad-hoc signed, not Developer ID signed or notarized.

Windows x64 has been built and tested here. Linux and macOS builds are defined but still need testing on those systems.

## Build several platforms from GitHub Actions

After this workflow is present on the default branch of a GitHub repository, go to **Actions → Desktop builds → Run workflow** and select `all`, `windows`, `linux`, or `macos`. The macOS option builds both Apple Silicon and Intel packages. Download the output from the workflow run's artifacts. This workflow does not publish releases or deploy the website.

For CLI tests, run `node --test scripts/build-desktop.test.cjs`. On Windows, use Node.js 24 or newer to test the built app with `node scripts/desktop-smoke.cjs dist/desktop/ReplayViewer-windows-x64.exe`.
