const { spawnSync } = require('node:child_process');
const { copyFileSync, existsSync, renameSync } = require('node:fs');
const path = require('node:path');

const root = path.resolve(__dirname, '..');
const target = path.join(root, 'target');
const output = path.join(root, 'web', 'pkg');
const localCli = path.join(target, 'wasm-tools', 'bin', process.platform === 'win32' ? 'wasm-bindgen.exe' : 'wasm-bindgen');
const cli = existsSync(localCli) ? localCli : 'wasm-bindgen';

function run(command, args) {
  const { status, error } = spawnSync(command, args, { cwd: root, stdio: 'inherit' });
  if (error) throw error;
  if (status !== 0) process.exit(status || 1);
}

run('cargo', ['build', '--locked', '--release', '-p', 'replay-wasm', '--target', 'wasm32-unknown-unknown', '--target-dir', target]);
const wasm = path.join(target, 'wasm32-unknown-unknown', 'release', 'replay_wasm.wasm');
run(cli, [wasm, '--target', 'web', '--no-typescript', '--out-dir', output]);
renameSync(path.join(output, 'replay_wasm.js'), path.join(output, 'replay_wasm.mjs'));
for (const name of ['synthetic.bms', 'synthetic.brd']) {
  copyFileSync(path.join(root, 'fixtures', name), path.join(output, name));
}
