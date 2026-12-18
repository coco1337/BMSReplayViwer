// Native Tauri release builds. Existing web/WASM build is intentionally separate.
const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const { parseArgs } = require('node:util');

const root = path.resolve(__dirname, '..');
const platforms = { win32: 'windows', linux: 'linux', darwin: 'macos' };
const targets = {
  windows: { x64: 'x86_64-pc-windows-msvc' },
  linux: { x64: 'x86_64-unknown-linux-gnu', arm64: 'aarch64-unknown-linux-gnu' },
  macos: { x64: 'x86_64-apple-darwin', arm64: 'aarch64-apple-darwin' },
};

function tripleFor(target, arch, host = process.platform, hostArch = process.arch) {
  if (!Object.hasOwn(targets, target) || !Object.hasOwn(targets[target], arch)) {
    throw new Error(`Unsupported target: ${target}/${arch}.`);
  }
  if (platforms[host] !== target || hostArch !== arch) {
    throw new Error(`Build ${target}/${arch} on its native OS/architecture, or use the Desktop builds workflow. This host is ${platforms[host] ?? host}/${hostArch}.`);
  }
  return targets[target][arch];
}

function run(cmd, args, capture = false) {
  const result = spawnSync(cmd, args, {
    cwd: root, encoding: 'utf8', windowsHide: true,
    stdio: capture ? ['ignore', 'pipe', 'inherit'] : 'inherit',
  });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`${cmd} failed (${result.status ?? result.signal}).`);
  return result.stdout;
}

function plist({ identifier, productName, version }) {
  const xml = value => value.replace(/[&<>"']/g, c => ({
    '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&apos;',
  })[c]);
  const fields = {
    CFBundleIdentifier: identifier,
    CFBundleExecutable: 'replay-desktop',
    CFBundleName: productName,
    CFBundleDisplayName: productName,
    CFBundlePackageType: 'APPL',
    CFBundleInfoDictionaryVersion: '6.0',
    CFBundleVersion: version,
    CFBundleShortVersionString: version,
    CFBundleIconFile: 'icon.icns',
  };
  return '<?xml version="1.0" encoding="UTF-8"?>\n' +
    '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">\n' +
    '<plist version="1.0"><dict>\n' +
    Object.entries(fields).map(([k, v]) => `  <key>${k}</key><string>${xml(v)}</string>\n`).join('') +
    '</dict></plist>\n';
}

function main(args = process.argv.slice(2)) {
  const { values: opt } = parseArgs({
    args, options: { target: { type: 'string' }, arch: { type: 'string' },
      help: { type: 'boolean', short: 'h' } },
  });
  if (opt.help) {
    console.log('Usage: node scripts/build-desktop.cjs [--target windows|linux|macos] [--arch x64|arm64]\nDefaults to current OS/architecture. Windows requires x64 MSVC.');
    return;
  }
  const target = opt.target ?? platforms[process.platform];
  const arch = opt.arch ?? process.arch;
  const triple = tripleFor(target, arch);
  const rustHost = run('rustc', ['-vV'], true).match(/^host: (.+)$/m)?.[1]?.trim();
  if (rustHost !== triple) {
    throw new Error(`Expected the ${triple} Rust toolchain; rustc reports ${rustHost ?? 'no host'}.`);
  }

  const targetDir = path.join(root, 'target');
  // Explicit native triple and out dir avoid consuming a stale binary from a
  // previous build configured for a different host.
  run('cargo', ['build', '-p', 'replay-desktop', '--release', '--locked', '--target', triple, '--target-dir', targetDir]);

  const exe = path.join(targetDir, triple, 'release', target === 'windows' ? 'replay-desktop.exe' : 'replay-desktop');
  const output = path.join(root, 'dist', 'desktop');
  const name = `ReplayViewer-${target}-${arch}`;
  fs.mkdirSync(output, { recursive: true });
  // Create the artifact in a unique folder on the output filesystem. A failed
  // packaging command must not leave a partial artifact labeled as finished.
  const outputRoot = fs.realpathSync(output);
  const temp = fs.realpathSync(fs.mkdtempSync(path.join(outputRoot, '.replayviewer-')));
  if (path.dirname(temp) !== outputRoot || !path.basename(temp).startsWith('.replayviewer-')) {
    throw new Error('Refusing to use a staging directory outside the intended artifact folder.');
  }
  try {
    let file;
    if (target === 'windows') {
      file = `${name}.exe`;
      fs.copyFileSync(exe, path.join(temp, file));
    } else if (target === 'linux') {
      file = `${name}.tar.gz`;
      const folder = path.join(temp, name);
      fs.mkdirSync(folder);
      fs.copyFileSync(exe, path.join(folder, 'ReplayViewer'));
      fs.chmodSync(path.join(folder, 'ReplayViewer'), 0o755);
      fs.writeFileSync(path.join(folder, 'README.txt'),
        'Extract the complete archive and open ReplayViewer in a graphical session.\nOn Debian/Ubuntu, install libwebkit2gtk-4.1-0 and libgtk-3-0 (libgtk-3-0t64 on Ubuntu 24.04).\nUse a Linux distribution with a glibc version at least as recent as the build machine.\n');
      run('tar', ['-czf', path.join(temp, file), '-C', temp, name]);
    } else {
      file = `${name}.zip`;
      const app = path.join(temp, 'ReplayViewer.app');
      const contents = path.join(app, 'Contents');
      fs.mkdirSync(path.join(contents, 'MacOS'), { recursive: true });
      fs.mkdirSync(path.join(contents, 'Resources'));
      const dst = path.join(contents, 'MacOS', 'replay-desktop');
      fs.copyFileSync(exe, dst);
      fs.chmodSync(dst, 0o755);
      const tauri = path.join(root, 'apps', 'desktop', 'src-tauri');
      fs.copyFileSync(path.join(tauri, 'icons', 'icon.icns'), path.join(contents, 'Resources', 'icon.icns'));
      fs.writeFileSync(path.join(contents, 'Info.plist'), plist(JSON.parse(fs.readFileSync(path.join(tauri, 'tauri.conf.json'), 'utf8'))));
      run('plutil', ['-lint', path.join(contents, 'Info.plist')]);
      // Ad-hoc signing is for local execution, not Developer ID/notarization.
      run('codesign', ['--force', '--sign', '-', app]);
      run('codesign', ['--verify', '--strict', app]);
      run('ditto', ['-c', '-k', '--keepParent', app, path.join(temp, file)]);
    }
    fs.renameSync(path.join(temp, file), path.join(output, file));
    console.log(path.join(output, file));
  } finally {
    fs.rmSync(temp, { recursive: true, force: true });
  }
}

module.exports = { tripleFor, main, plist };
if (require.main === module) {
  try {
    main();
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
