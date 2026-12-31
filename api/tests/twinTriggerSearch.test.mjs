// =============================================================================
// A small seeded trigger search on the native twin ranks exactly as recorded:
// the search in Rust (wasm), its jobs on csim-native. Skipped without a built csim-native.
// =============================================================================

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';

import { loadGameData } from '../lib/simulator.js';
import { canonical, digest } from '../lib/determinism.mjs';
import { BUILDS, toCsimPlayer } from '../bench/builds.mjs';
import { NATIVE_BIN, nativeBackend } from '../lib/twin/native.mjs';
import '../../ui/src/workers/optimizerData.js'; // hands Rust the game data, as in the host
import { call } from '../../shared/wasm.js';
import { runSearch } from '../../ui/src/workers/searchLoop.js';

const skip = !existsSync(NATIVE_BIN) && 'native engine not built';

const player = toCsimPlayer(BUILDS.melee, { level: 200, index: 1, items: loadGameData('itemDetailMap'), abilityData: loadGameData('abilityDetailMap') });
const path = 'optimize-triggers';
const stages = { calibration: { repeats: 2 }, initial: { hours: 0.5, keepPerParam: 2 }, coarse: { hours: 0.5, beamWidth: 2 }, fine: { hours: 0.5, keep: 2 }, verify: { hours: 1 } };
const body = { players: [player], zone: { zoneHrid: '/actions/combat/gobo_planet', difficultyTier: 0 }, stages, seedBase: 11 };

async function search() {
  const twin = await nativeBackend();
  const selection = call('optimizer.preview', { path, body, poolSize: 2 }).json.selection.slice(0, 2);
  // Two jobs at a time, as the page's workers would.
  const createPool = async () => ({ run: async (jobs) => {
    const results = new Array(jobs.length);
    let next = 0;
    const worker = async () => {
      for (let i = next++; i < jobs.length; i = next++) results[i] = { id: jobs[i].id, metrics: (await twin.call('optimizer.job', { job: jobs[i] })).metrics };
    };
    await Promise.all([worker(), worker()]);
    return results;
  }, async destroy() {} });
  let last;
  assert.equal(await runSearch({ path, body: { ...body, selection }, poolSize: 2, createPool, send: (frame) => { last = frame; } }), undefined);
  assert.equal(last.type, 'result', last.error);
  // The recording is of the search alone, without what the tool adds.
  const { target, reportedMetrics, consumableCostsKnown, pricedConsumables, ...result } = last.result;
  return result;
}

test('a seeded trigger search ranks exactly as recorded on the twin', { skip, timeout: 300_000 }, async () => {
  const native = await search();
  assert.equal(native.rows.length, 2);
  // 31 search simulations + verification: the baseline and one finalist on 6 paired seeds (was 2 on one seed).
  assert.equal(native.simulationsRun, 54);
  // Re-pinned for audit-9 (paired, replicated verification): stages 1-3 are unchanged; the verify rows are
  // now replicate means with paired statistics, and the finalist's -0.9% is no longer called significant.
  // Re-pinned for the Dragon patch constants (opening cooldowns, stamina, XP) and live data v1.20261223.0.
  assert.equal(digest(canonical(native)), '32f11bb26fc89e2cb01b737ae8b117dd652f3e1cba7b90ffcf3b175cc3f54956');
});
