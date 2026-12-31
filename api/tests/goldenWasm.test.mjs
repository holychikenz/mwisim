// fixtures/golden, recorded from the JavaScript that rust/ replaces, against the wasm build: bit for bit, key order included.
// rust/src/golden_tests.rs does the same natively. tools/golden/pending.json lists what is not ported yet, for both.

import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

import { withSeed } from '../lib/determinism.mjs';
import { runGuildTrialSimulation, runSimulation } from '../lib/simulator.js';
import { wasmBackend } from '../lib/twin/wasm.mjs';
import { reviveTwinResult } from '../../shared/twinEngine.js';
import { call, ensureCatalog, initWasm } from '../../shared/wasm.js';
import { encode } from '../../tools/golden/encode.mjs';

const ROOT = fileURLToPath(new URL('../..', import.meta.url));
const json = (path) => JSON.parse(readFileSync(join(ROOT, path), 'utf8'));
const DATA = 'src/combatsimulator/data';

process.env.CSIM_ENGINE = 'wasm';
await initWasm();
const maps = Object.fromEntries(readdirSync(join(ROOT, DATA)).filter((f) => f.endsWith('.json')).map((f) => [f.slice(0, -5), json(`${DATA}/${f}`)]));
ensureCatalog(maps);
await (await wasmBackend()).ensureCatalog(maps);

/** The maze goldens give each room's seconds as a line up to a limit, not level by level (also in golden_tests.rs). */
const expand = ({ table, ...args }) => (table ? { ...args, tables: Object.fromEntries(Object.entries(table).map(([room, { limit, base, slope }]) =>
  [room, Array.from({ length: 501 }, (_, level) => (level <= limit ? base + slope * level : Infinity))])) } : args);

/** What is still a JavaScript entry point over Rust, on a seeded stream. */
const runners = {
  'dungeon.runSimulation': ({ seed, options }) => withSeed(seed, () => runSimulation(options)),
  'trial.runGuildTrialSimulation': ({ seed, options }) => withSeed(seed, () => runGuildTrialSimulation(options)),
  // A call, on an instance that has the engine's data.
  'optimizer.job': async (args) => (await wasmBackend()).call('optimizer.job', args),
};

const pending = json('tools/golden/pending.json');
const files = readdirSync(join(ROOT, 'fixtures/golden')).filter((f) => f !== 'builds.json'); // builds.json is input
const lines = (file) => readFileSync(join(ROOT, 'fixtures/golden', file), 'utf8').trimEnd().split('\n');
/** What pending.json calls a line: its file, then its function, a tool's path, or the module of its constants. An entry there is the beginning of the lines that are not ported. */
const nameOf = (file, { fn, args }) => `${file} ${{ constants: `constants ${args.module}`, 'optimizer.plan': args.path }[fn] ?? fn}`;
const isPending = (name) => pending.some((p) => name.startsWith(p));

test('every entry of the pending list still names a golden', () => {
  const names = files.flatMap((file) => (file.endsWith('.jsonl') ? lines(file).map((line) => nameOf(file, JSON.parse(line))) : [file]));
  assert.deepEqual(pending.filter((p) => !names.some((name) => name.startsWith(p))), []);
});

for (const file of files.filter((f) => f.endsWith('.jsonl') && !isPending(f))) {
  test(`golden ${file}`, async () => {
    for (const [i, line] of lines(file).entries()) {
      const { fn, args, ...want } = JSON.parse(line);
      if (isPending(nameOf(file, { fn, args }))) continue;
      let got;
      try {
        got = { value: encode(await (runners[fn] ?? ((given) => call(fn, expand(given))))(reviveTwinResult(args))) };
      } catch (e) {
        got = { error: e.message, errorKind: e.name, ...(e.status !== undefined && { status: e.status, extra: encode(e.extra) }) };
      }
      assert.equal(JSON.stringify(got), JSON.stringify(want), `${file}:${i + 1} ${fn}`);
    }
  });
}

test('a failed call throws its own kind of error', () => {
  assert.throws(() => call('nope'), { name: 'Error', message: /no function "nope"/ });
  assert.throws(() => call('js.numStr'), TypeError);
});
