// Vercel checks out source only: npm install does not build the Rust/WASM engine.
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const root = path.resolve(__dirname, '..');
const home = os.homedir();
const cargoHome = process.env.CARGO_HOME || path.join(home, '.cargo');
const env = {
  ...process.env,
  RUSTUP_TOOLCHAIN: process.env.RUSTUP_TOOLCHAIN || '1.95.0',
  PATH: [path.join(cargoHome, 'bin'), process.env.PATH].join(path.delimiter),
};
const wasmTarget = 'wasm32-unknown-unknown';

function run(command, args, options = {}) {
  const result = spawnSync(command, args, {
    cwd: root, env, encoding: 'utf8', windowsHide: true, stdio: 'inherit', ...options,
  });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`${command} ${args.join(' ')} failed (${result.status ?? result.signal}).`);
}
function probe(command, args) {
  const result = spawnSync(command, args, { cwd: root, env, encoding: 'utf8', windowsHide: true });
  return result.status === 0 ? result.stdout.trim() : undefined;
}

function installRustup() {
  if (probe('rustup', ['toolchain', 'list']) !== undefined) return;
  if (process.platform === 'win32') throw new Error('Install Rustup first: https://rust-lang.org/install');
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'replayviewer-rustup-'));
  const file = path.join(dir, 'rustup-init.sh');
  try {
    run('curl', ['--proto', '=https', '--tlsv1.2', '--fail', '--silent', '--show-error', '--location',
      '--output', file, 'https://sh.rustup.rs']);
    run('sh', [file, '-y', '--no-modify-path', '--profile', 'minimal', '--default-toolchain', 'none']);
  } finally {
    if (fs.existsSync(file)) fs.unlinkSync(file);
    fs.rmdirSync(dir);
  }
}

function build() {
  const lock = fs.readFileSync(path.join(root, 'Cargo.lock'), 'utf8');
  const wasmBindgenVersion = lock.match(/^name = "wasm-bindgen"\r?\nversion = "([^"]+)"$/m)?.[1];
  if (!wasmBindgenVersion) throw new Error('Could not find wasm-bindgen in Cargo.lock.');

  installRustup();
  if (!probe('rustc', ['--version'])) {
    run('rustup', ['toolchain', 'install', env.RUSTUP_TOOLCHAIN, '--profile', 'minimal']);
  }
  run('rustup', ['target', 'add', wasmTarget]);

  const tools = path.join(root, 'target', 'wasm-tools');
  const cli = path.join(tools, 'bin', process.platform === 'win32' ? 'wasm-bindgen.exe' : 'wasm-bindgen');
  if (probe(cli, ['--version']) !== `wasm-bindgen ${wasmBindgenVersion}`) {
    run('cargo', ['install', 'wasm-bindgen-cli', '--version', '=' + wasmBindgenVersion, '--locked', '--root', tools]);
  }

  run(process.execPath, [path.join(root, 'scripts', 'build-web.cjs')]);
  for (const name of ['replay_wasm.mjs', 'replay_wasm_bg.wasm', 'synthetic.bms', 'synthetic.brd']) {
    const file = path.join(root, 'web', 'pkg', name);
    if (!fs.existsSync(file) || !fs.statSync(file).isFile() || fs.statSync(file).size === 0) {
      throw new Error(`Missing generated web asset: pkg/${name}`);
    }
  }
  run(process.execPath, [path.join(root, 'scripts', 'smoke-test.cjs'), '--wasm']);
  console.log('Verified: WASM engine, bindings, and synthetic sample are in web/pkg.');
}

try {
  build();
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
