// api/eval/engine.mjs, through which twin:check and some tests call the engine, has its own copy of runSimulation's few lines
// (its header says why). The first test is all that stands between that copy and a check that has quietly stopped simulating what the
// product simulates. The second holds eval:check's gear to the build table. The corpus's own guards are in rust/crates/csim-tools/src/{cases,eval}.rs.

import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

import { canonical, digest, withSeed } from '../lib/determinism.mjs';
import { allEvalCases, seedsFor, EVAL_HOURS } from '../eval/cases.mjs';
import { loadEngine } from '../eval/engine.mjs';
import { runSimulation } from '../lib/simulator.js';
import { BUILDS, partyBuilds, toCsimPlayer } from '../bench/builds.mjs';

test('eval/engine.mjs reproduces runSimulation() bit for bit', async () => {
  const engine = await loadEngine();
  const { itemDetailMap: items, abilityDetailMap: abilityData } = engine.gameData;
  const cases = allEvalCases();

  // One solo and one five-player dungeon: the two shapes whose calling
  // conventions differ most (single player vs. structuredClone of five, open
  // zone vs. dungeon wave machinery).
  for (const id of ['melee-solo', 'dungeon-den-600']) {
    const kase = cases.find((c) => c.id === id);
    assert.ok(kase, `case ${id} missing from the catalogue`);

    const seed = seedsFor(id, 1)[0];

    const viaHarness = await withSeed(seed, () => engine.runZone(kase, EVAL_HOURS));

    // The product path, built from the same catalogue declaration so the only
    // difference under test is the calling convention itself.
    const players = partyBuilds(kase).map((name, i) =>
      toCsimPlayer(BUILDS[name], { level: kase.level, index: i + 1, items, abilityData })
    );
    const viaProduct = await withSeed(seed, () =>
      runSimulation({
        players,
        zone: { zoneHrid: `/actions/combat/${kase.zone}`, difficultyTier: kase.tier },
        simulationTimeLimit: EVAL_HOURS * 3600e9,
        extra: {},
      })
    );

    assert.equal(
      digest(canonical(viaHarness)),
      digest(canonical(viaProduct)),
      `${id}: api/eval/engine.mjs and api/lib/simulator.js no longer agree. One of them changed ` +
        `how the engine is called, and twin:check runs through the former.`
    );
  }
});

test('eval:check runs the builds of bench/builds.mjs, with the triggers of the current game data', async () => {
  const { gameData: { itemDetailMap: items, abilityDetailMap: abilityData } } = await loadEngine();
  const recorded = JSON.parse(readFileSync(new URL('../../fixtures/golden/builds.json', import.meta.url)));
  const live = Object.fromEntries(Object.entries(BUILDS).map(([name, build]) => [name, toCsimPlayer(build, { level: 1, index: 1, items, abilityData })]));
  assert.deepEqual(recorded, JSON.parse(JSON.stringify(live)));
});
