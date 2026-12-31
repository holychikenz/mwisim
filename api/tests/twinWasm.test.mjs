// =============================================================================
// api/lib/twin/wasm.mjs: a trap (WebAssembly.RuntimeError) drops the instance,
// and the next call re-instantiates it. Skipped without a built rust/pkg/.
// =============================================================================

import { test } from 'node:test';
import assert from 'node:assert';
import { existsSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

import combatMonsterDetailMap from '../../src/combatsimulator/data/combatMonsterDetailMap.json' with { type: 'json' };
import { NATIVE_BIN, nativeBackend } from '../lib/twin/native.mjs';
import { wasmBackend, wasmTestHooks } from '../lib/twin/wasm.mjs';

const skip = !existsSync(fileURLToPath(new URL('../../rust/pkg/csim_twin_bg.wasm', import.meta.url))) && 'wasm engine not built';
const TINY = '{"seed":1,"draws":1,"pow":[],"numbers":[]}';

test('a trap re-instantiates the wasm twin on the next call', { skip }, async () => {
  const b = await wasmBackend();
  const first = JSON.parse(await b.selftest(TINY));
  const loads = wasmTestHooks.loads;
  assert.equal(JSON.parse(await b.selftest(TINY)).ok, true);
  assert.equal(wasmTestHooks.loads, loads, 'no trap, no reload');
  wasmTestHooks.trapNextRun = true;
  await assert.rejects(b.run('{}'), WebAssembly.RuntimeError);
  assert.deepEqual(JSON.parse(await b.selftest(TINY)), first);
  assert.equal(wasmTestHooks.loads, loads + 1);
  const res = JSON.parse(await b.run('{}'));
  assert.equal(res.ok, false); // the fresh instance answers, and with its data loaded:
  assert.doesNotMatch(res.error, /load_data/);
  assert.equal(wasmTestHooks.loads, loads + 1);
});

test('an instance or a child that replaces a dead one is handed the game data again', { skip }, async (t) => {
  const job = { playersData: [], zoneConfig: { zoneHrid: '/actions/combat/fly', difficultyTier: 0 }, extraBuffs: [], simulationTimeLimit: 1e9, seed: 1, dropCreditCosts: { '/items/sugar': 1 } };
  const score = async (b) => { await b.ensureCatalog({ combatMonsterDetailMap }); return b.call('optimizer.job', { job }); };
  const wasm = await wasmBackend();
  const { metrics } = await score(wasm);
  assert.equal(metrics.dropCreditSecondsPerHour, 0);
  wasmTestHooks.trapNextRun = true;
  await assert.rejects(wasm.call('js.numStr', { xs: [1] }), WebAssembly.RuntimeError);
  assert.deepEqual(await score(wasm), { metrics });
  await assert.rejects(wasm.call('optimizer.job', { job: { ...job, zoneConfig: null } }), { name: 'Error', message: /needs `labyrinth`/ });

  if (!existsSync(NATIVE_BIN)) return;
  const native = nativeBackend({ stallMs: 2000 });
  t.after(() => native.close());
  assert.deepEqual(await score(native), { metrics });
  assert.deepEqual(await score(native), { metrics });
  await assert.rejects(native.call('nope'), /no function "nope"/);
  const dying = native.run('{"kind":"zone"}'); // the child is told to end while a request is out
  native.close();
  await dying.catch(() => {});
  await new Promise((resolve) => { setTimeout(resolve, 200); });
  assert.deepEqual(await score(native), { metrics });
});

test('a trap in the shared instance says what to do, then and at every later call', { skip }, async () => {
  const { call } = await import('../../shared/wasm.js'); // dead from here on: keep this test last
  const stopped = { name: 'RuntimeError', message: /^csim's engine stopped \(.+\): reload the page/ };
  assert.throws(() => call('lab.runDepth', { tables: { '/monsters/siren': Array(501).fill(-Infinity) }, options: { runs: 1 } }), stopped);
  assert.throws(() => call('dungeon.clampRunCount', { value: 5 }), stopped);
});
