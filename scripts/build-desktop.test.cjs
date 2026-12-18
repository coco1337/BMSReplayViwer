const assert = require('node:assert/strict');
const { test } = require('node:test');
const { spawnSync } = require('node:child_process');
const path = require('node:path');
const { tripleFor, plist } = require('./build-desktop.cjs');

test('native release targets', () => {
  assert.equal(tripleFor('windows', 'x64', 'win32', 'x64'), 'x86_64-pc-windows-msvc');
  assert.equal(tripleFor('linux', 'x64', 'linux', 'x64'), 'x86_64-unknown-linux-gnu');
  assert.equal(tripleFor('linux', 'arm64', 'linux', 'arm64'), 'aarch64-unknown-linux-gnu');
  assert.equal(tripleFor('macos', 'x64', 'darwin', 'x64'), 'x86_64-apple-darwin');
  assert.equal(tripleFor('macos', 'arm64', 'darwin', 'arm64'), 'aarch64-apple-darwin');
});

test('rejects selecting a different host or invalid target before building', () => {
  assert.throws(() => tripleFor('macos', 'x64', 'win32', 'x64'), /native OS/);
  assert.throws(() => tripleFor('macos', 'x64', 'darwin', 'arm64'), /native OS/);
  assert.throws(() => tripleFor('windows', 'arm64', 'win32', 'arm64'), /Unsupported/);
  assert.throws(() => tripleFor('__proto__', 'x64'), /Unsupported/);
  const cli = path.join(__dirname, 'build-desktop.cjs');
  const bad = spawnSync(process.execPath, [cli, '--target', 'unknown'], { encoding: 'utf8' });
  assert.equal(bad.status, 1);
  assert.match(bad.stderr, /Unsupported target/);
});

test('macOS bundle metadata preserves executable and escapes XML', () => {
  const value = plist({ identifier: 'app.test', productName: "A & B's <Viewer>", version: '0.1.0' });
  assert.match(value, /<key>CFBundleExecutable<\/key><string>replay-desktop<\/string>/);
  assert.match(value, /A &amp; B&apos;s &lt;Viewer&gt;/);
  assert.match(value, /<key>CFBundlePackageType<\/key><string>APPL<\/string>/);
});
