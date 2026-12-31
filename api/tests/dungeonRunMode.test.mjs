// Dungeon run mode through api/lib/simulator.js: refusals, batches, progress. rust/src/dungeon_runs.rs tests the engine's run mode and
// the merge (E1-E7, E10, E11, F4-F6, Z1). Seeded, so every number is a fixed outcome.

import test from 'node:test';
import assert from 'node:assert/strict';

import { MIXED_PARTY, BUILDS, toCsimPlayer } from '../bench/builds.mjs';
import { loadEngine } from '../eval/engine.mjs';
import { canonical, digest, withSeed } from '../lib/determinism.mjs';
import { runSimulation } from '../lib/simulator.js';
import { getTwinBackend, runTwin, twinZoneRequest } from '../../shared/twinEngine.js';
import { call } from '../../shared/wasm.js';

const engine = await loadEngine(new URL('../..', import.meta.url).pathname);
const { itemDetailMap: items, abilityDetailMap: abilityData } = engine.gameData;

const DEN = { zoneHrid: '/actions/combat/chimerical_den', difficultyTier: 0 };
const ONE_HOUR = 3600e9;

const dtos = (builds, level) => builds.map((name, i) => toCsimPlayer(BUILDS[name], { level, index: i + 1, items, abilityData }));

const apiRun = (seed, builds, level, runLimits, onProgress) =>
  withSeed(seed, () => runSimulation({ players: dtos(builds, level), zone: DEN, extra: {}, ...runLimits }, onProgress));

test('audit3-j: runSimulation refuses a non-positive time limit or run duration', async () => {
  const players = dtos(MIXED_PARTY.slice(0, 1), 100);
  for (const simulationTimeLimit of [0, -1, undefined, NaN]) {
    await assert.rejects(runSimulation({ players, zone: DEN, simulationTimeLimit }), RangeError, String(simulationTimeLimit));
  }
  for (const maxRunDurationNs of [0, -5]) {
    await assert.rejects(runSimulation({ players, zone: DEN, maxRuns: 1, maxRunDurationNs }), RangeError, String(maxRunDurationNs));
  }
  await assert.rejects(runSimulation({ players, zone: DEN, maxRuns: 0 }), RangeError);
});

test('E8 runSimulation runs long-limit runs in batches and reports progress to 1', async () => {
  const progress = [];
  const r = await apiRun(3, ['melee'], 600, { maxRuns: 5, maxRunDurationNs: 40 * ONE_HOUR }, (m) => {
    assert.equal(m.type, 'progress');
    progress.push(m.progress);
  });
  assert.equal(r.dungeonsCompleted + r.dungeonsFailed, 5);
  assert.equal(r.dungeonsTimedOut, 0);
  assert.ok(progress.length > 0);
  for (let i = 1; i < progress.length; i++) assert.ok(progress[i] >= progress[i - 1]);
  assert.equal(progress.at(-1), 1);
});

test('E9 a single batch through runSimulation is the engine run, bit for bit', async () => {
  const limits = { maxRuns: 3, maxRunDurationNs: 3 * ONE_HOUR };
  const direct = await withSeed(4, () => runTwin(getTwinBackend(), twinZoneRequest({ players: dtos(['melee'], 600), zone: DEN, runLimits: limits })));
  const viaApi = await apiRun(4, ['melee'], 600, limits);
  // runSimulation adds the idle between runs once, on top of the engine's result
  assert.equal(digest(canonical(viaApi)), digest(canonical(call('dungeon.addRunIdleTime', { result: direct }))));
});
