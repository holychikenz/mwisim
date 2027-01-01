// api/cli.js starts the Rust command line and passes on what it says. The command line itself: rust/crates/csim-tools/src/cli.rs, and
// every recorded one through this entry point in goldenWasm.test.mjs.

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { cpSync, mkdirSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const ROOT = fileURLToPath(new URL('../..', import.meta.url));
const node = (...args) => spawnSync(process.execPath, args, { cwd: ROOT, encoding: 'utf8' });

test('the arguments, the output and the exit code are the command line\'s own', () => {
  const ran = node('api/cli.js', '--time', '0.01', '--level', '60');
  assert.equal(ran.status, 0, ran.stderr);
  assert.match(ran.stdout, /Duration: 0\.01 hours\n {2}Player Level: 60\n[^]*Encounters: [1-9]/);
  const refused = node('api/cli.js', '--zone', '/actions/combat/nope');
  assert.deepEqual([refused.status, refused.stdout, refused.stderr], [1, '', 'Unknown zone: /actions/combat/nope (see --list-zones)\n']);
});

test('without the Rust build it says what to run', () => {
  const dir = mkdtempSync(join(tmpdir(), 'csim-cli-'));
  try {
    mkdirSync(join(dir, 'api'));
    cpSync(join(ROOT, 'api/cli.js'), join(dir, 'api/cli.mjs'));
    const { status, stdout, stderr } = node(join(dir, 'api/cli.mjs'), '--help');
    assert.deepEqual([status, stdout, stderr], [1, '', 'csim command line not built: run ./build.sh rust\n']);
  } finally {
    rmSync(dir, { recursive: true });
  }
});
