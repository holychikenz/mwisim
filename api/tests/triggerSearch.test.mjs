// =============================================================================
// triggerSearch tests
//
// Run from api/:  npm test
//
// Mostly pure-unit: grids, validity filtering, bound resolution, scoring and
// ranking are all deterministic functions. The one integration test drives the
// whole funnel through a SYNTHETIC evaluator with a known optimum — no worker
// threads, no simulations — which is why search.js takes `evaluate` as a
// parameter rather than reaching for a pool itself.
//
// The ranking tests are the ones that matter most. An epsilon-based comparator is
// very easy to write in a way that is not a valid ordering at all, and the
// symptom (a list that is silently not sorted) is invisible without a property
// test. Two such bugs were caught here during development; both are covered.
// =============================================================================

import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'fs';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';

import {
  COARSE_POINTS,
  coarseAbsoluteGrid,
  coarseAbsoluteStep,
  coarseGridSize,
  coarsePercentGrid,
  countGrid,
  fineAbsoluteGrid,
  finePercentGrid,
  gridFor,
  niceStep,
} from '../lib/triggerSearch/grids.js';

import {
  SEARCHABLE_CONDITIONS,
  applyValues,
  collectSearchParams,
  countConditions,
  describeSearchability,
  enumerateTriggers,
  readValues,
  resolveMaxValue,
  validateTriggerShape,
} from '../lib/triggerSearch/params.js';

import { DEFAULT_SCAN } from '../lib/equipmentScan/scan.js';
import { boundsFromSpawnInfo, deriveBounds, deriveEnemyBounds } from '../lib/triggerSearch/bounds.js';

import { DEFAULT_RANK_EPSILON, MAX_DERIVED_EPSILON } from '../lib/optimizerRules.js';
import { mulberry32, withSeed } from '../lib/determinism.mjs';
import { estimateWorkload, optimizeTriggers } from '../lib/triggerSearch/search.js';

const __dirname = dirname(fileURLToPath(import.meta.url));

const D = '/combat_trigger_dependencies';
const C = '/combat_trigger_conditions';
const M = '/combat_trigger_comparators';

// -----------------------------------------------------------------------------
// grids
// -----------------------------------------------------------------------------

test('niceStep rounds up to 1, 2 or 5 times a power of ten', () => {
  assert.equal(niceStep(1), 1);
  assert.equal(niceStep(1.5), 2);
  assert.equal(niceStep(4166), 5000);
  assert.equal(niceStep(168.75), 200);
  assert.equal(niceStep(0), 1, 'never returns zero — it is used as a divisor');
  assert.equal(niceStep(-5), 1);
  assert.equal(niceStep(NaN), 1);
});

test('coarsePercentGrid spans 0..100 inclusive', () => {
  assert.deepEqual(coarsePercentGrid(), [0, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100]);
  assert.equal(coarsePercentGrid(25).at(-1), 100, 'always reaches 100 even when the step does not divide it');
  assert.deepEqual(coarsePercentGrid(30), [0, 30, 60, 90, 100]);
});

test('finePercentGrid brackets the incumbent and always contains it', () => {
  assert.deepEqual(finePercentGrid(47), [37, 42, 47, 52, 57]);
  // Clamped at the low edge: the window cannot reach below 0, and 3 is not on the
  // 5-grid, so it has to be inserted explicitly.
  assert.ok(finePercentGrid(3).includes(3));
  assert.equal(Math.min(...finePercentGrid(3)), 0);
  assert.ok(finePercentGrid(98).includes(98));
  assert.equal(Math.max(...finePercentGrid(98)), 100);
});

test('coarseAbsoluteGrid starts at 1, not 0', () => {
  const grid = coarseAbsoluteGrid(50000);
  assert.equal(grid[0], 1, '`current_hp >= 0` is always true and would waste a simulation');
  assert.equal(grid.at(-1), 50000, 'reaches the ceiling');
  assert.ok(grid.length <= COARSE_POINTS + 2, `grid stays bounded, got ${grid.length}`);
  assert.deepEqual([...grid].sort((a, b) => a - b), grid, 'ascending');
  assert.equal(new Set(grid).size, grid.length, 'deduplicated');
});

test('coarseAbsoluteGrid copes with a tiny ceiling', () => {
  assert.deepEqual(coarseAbsoluteGrid(1), [1]);
  const grid = coarseAbsoluteGrid(3);
  assert.ok(grid.includes(1) && grid.includes(3));
});

test('fineAbsoluteGrid centres on the incumbent and includes it', () => {
  const grid = fineAbsoluteGrid(20000, 50000);
  assert.ok(grid.includes(20000), 'a fine pass must be able to keep the value it started from');
  assert.ok(Math.min(...grid) >= 1);
  assert.ok(Math.max(...grid) <= 50000);
  assert.deepEqual([...grid].sort((a, b) => a - b), grid);
});

test('fineAbsoluteGrid step is one fifth of the coarse step', () => {
  const coarse = coarseAbsoluteStep(50000);
  const grid = fineAbsoluteGrid(20000, 50000, coarse);
  const deltas = grid.slice(1).map((value, i) => value - grid[i]);
  assert.ok(deltas.every((d) => d === Math.round(coarse / 5)), `even spacing, got ${deltas.join()}`);
});

test('countGrid is exhaustive over small integers', () => {
  assert.deepEqual(countGrid(4), [0, 1, 2, 3, 4]);
  assert.equal(countGrid(0)[0], 0);
  assert.ok(countGrid(1e6).length <= 65, 'capped so a bad ceiling cannot explode the grid');
});

test('gridFor dispatches on kind, and a count grid ignores fine/coarse', () => {
  assert.deepEqual(gridFor({ kind: 'percentage', maxValue: 100 }, { fine: false }), coarsePercentGrid());
  assert.deepEqual(gridFor({ kind: 'percentage', maxValue: 100 }, { fine: true, current: 47 }), finePercentGrid(47));

  // A count grid is already every legal value, so refining it would only
  // re-simulate points it has measured.
  const coarseCount = gridFor({ kind: 'count', maxValue: 4 }, { fine: false });
  const fineCount = gridFor({ kind: 'count', maxValue: 4 }, { fine: true, current: 2 });
  assert.deepEqual(coarseCount, fineCount);
});

test('coarseGridSize sums the coarse grids', () => {
  const params = [
    { kind: 'percentage', maxValue: 100 },
    { kind: 'count', maxValue: 3 },
  ];
  assert.equal(coarseGridSize(params), coarsePercentGrid().length + countGrid(3).length);
  assert.equal(coarseGridSize([]), 0);
});

// -----------------------------------------------------------------------------
// params — validity
// -----------------------------------------------------------------------------

test('a single-target dependency rejects a multi-target condition', () => {
  // trigger.js:18 routes on the dependency; the single-target path has no case
  // for lowest_hp_percentage and throws mid-simulation.
  const bad = validateTriggerShape(`${D}/self`, `${C}/lowest_hp_percentage`, `${M}/less_than_equal`);
  assert.equal(bad.valid, false);
  assert.match(bad.reason, /multi-target/);

  const good = validateTriggerShape(`${D}/all_allies`, `${C}/lowest_hp_percentage`, `${M}/less_than_equal`);
  assert.equal(good.valid, true);
});

test('a comparator outside allowedComparatorHrids is rejected', () => {
  const bad = validateTriggerShape(`${D}/self`, `${C}/berserk`, `${M}/greater_than_equal`);
  assert.equal(bad.valid, false);
  assert.match(bad.reason, /not permitted/);

  assert.equal(validateTriggerShape(`${D}/self`, `${C}/berserk`, `${M}/is_inactive`).valid, true);
});

test('unknown hrids are rejected rather than thrown on', () => {
  assert.equal(validateTriggerShape('/nope', `${C}/current_hp`, `${M}/less_than_equal`).valid, false);
  assert.equal(validateTriggerShape(`${D}/self`, '/nope', `${M}/less_than_equal`).valid, false);
  assert.equal(validateTriggerShape(`${D}/self`, `${C}/current_hp`, '/nope').valid, false);
});

test('exactly the seven allowValue conditions are searchable', () => {
  assert.equal(Object.keys(SEARCHABLE_CONDITIONS).length, 7);

  const numeric = describeSearchability({
    dependencyHrid: `${D}/self`,
    conditionHrid: `${C}/current_hp`,
    comparatorHrid: `${M}/less_than_equal`,
    value: 100,
  });
  assert.deepEqual(numeric, { searchable: true, kind: 'absolute', boundKey: 'hp' });

  // A buff check reduces through !!value in trigger.js, so its number is ignored.
  const buff = describeSearchability({
    dependencyHrid: `${D}/self`,
    conditionHrid: `${C}/mystic_aura`,
    comparatorHrid: `${M}/is_inactive`,
    value: 0,
  });
  assert.equal(buff.searchable, false);
  assert.match(buff.reason, /ignores the value/);

  const count = describeSearchability({
    dependencyHrid: `${D}/all_enemies`,
    conditionHrid: `${C}/number_of_active_units`,
    comparatorHrid: `${M}/greater_than_equal`,
    value: 2,
  });
  assert.equal(count.kind, 'count');
});

// -----------------------------------------------------------------------------
// params — bound resolution
// -----------------------------------------------------------------------------

const BOUNDS_FIXTURE = {
  players: [
    { hrid: 'player1', maxHitpoints: 2025, maxManapoints: 1750 },
    { hrid: 'player2', maxHitpoints: 900, maxManapoints: 400 },
  ],
  party: { maxHitpoints: 2925, maxManapoints: 2150, size: 2 },
  enemies: {
    totalHitpoints: 40000,
    totalManapoints: 12000,
    targetHitpoints: 9000,
    targetManapoints: 3000,
    maxSpawnCount: 5,
  },
};

test('self bounds come from the OWNING player, not the enemy', () => {
  // The peer fork defaults anything that is not targeted_enemy / all_allies to the
  // enemy total, which is simply the wrong quantity for `self` + current_hp.
  assert.equal(resolveMaxValue(`${D}/self`, 'hp', BOUNDS_FIXTURE, 0), 2025);
  assert.equal(resolveMaxValue(`${D}/self`, 'hp', BOUNDS_FIXTURE, 1), 900);
  assert.equal(resolveMaxValue(`${D}/self`, 'mp', BOUNDS_FIXTURE, 1), 400);
});

test('each dependency resolves to its own ceiling', () => {
  assert.equal(resolveMaxValue(`${D}/targeted_enemy`, 'hp', BOUNDS_FIXTURE), 9000);
  assert.equal(resolveMaxValue(`${D}/targeted_enemy`, 'mp', BOUNDS_FIXTURE), 3000);
  assert.equal(resolveMaxValue(`${D}/all_enemies`, 'hp', BOUNDS_FIXTURE), 40000);
  assert.equal(resolveMaxValue(`${D}/all_enemies`, 'units', BOUNDS_FIXTURE), 5);
  assert.equal(resolveMaxValue(`${D}/all_allies`, 'hp', BOUNDS_FIXTURE), 2925);
  assert.equal(resolveMaxValue(`${D}/all_allies`, 'units', BOUNDS_FIXTURE), 2);
  assert.equal(resolveMaxValue(`${D}/all_allies`, 'percent', BOUNDS_FIXTURE), 100);
  assert.equal(resolveMaxValue('/unknown', 'hp', BOUNDS_FIXTURE), 1);
});

// -----------------------------------------------------------------------------
// params — DTO walking
// -----------------------------------------------------------------------------

function makeDTO() {
  return {
    hrid: 'player1',
    abilities: [
      { hrid: '/abilities/mystic_aura', level: 1, triggers: [
        { dependencyHrid: `${D}/self`, conditionHrid: `${C}/mystic_aura`, comparatorHrid: `${M}/is_inactive`, value: 0 },
      ] },
      { hrid: '/abilities/fireball', level: 1, triggers: [
        { dependencyHrid: `${D}/targeted_enemy`, conditionHrid: `${C}/current_hp`, comparatorHrid: `${M}/greater_than_equal`, value: 1 },
      ] },
      null,
    ],
    food: [
      { hrid: '/items/marsberry_donut', triggers: [
        { dependencyHrid: `${D}/self`, conditionHrid: `${C}/missing_hp`, comparatorHrid: `${M}/greater_than_equal`, value: 350 },
      ] },
      null,
    ],
    drinks: [
      { hrid: '/items/wisdom_coffee', triggers: [
        { dependencyHrid: `${D}/self`, conditionHrid: `${C}/wisdom_coffee`, comparatorHrid: `${M}/is_inactive`, value: 0 },
      ] },
    ],
  };
}

test('enumerateTriggers covers abilities, food AND drinks', () => {
  const rows = enumerateTriggers([makeDTO()]);
  assert.deepEqual([...new Set(rows.map((r) => r.slotKind))].sort(), ['abilities', 'drinks', 'food']);
  assert.equal(rows.length, 4);
  // Consumable thresholds are the archetypal tunable value — they must be offered.
  const donut = rows.find((r) => r.slotHrid === '/items/marsberry_donut');
  assert.equal(donut.searchable, true);
  assert.equal(donut.slotKind, 'food');
  assert.equal(rows.filter((r) => r.searchable).length, 2);
  assert.ok(rows.filter((r) => !r.searchable).every((r) => r.reason), 'every rejection carries a reason for the UI');
});

test('empty slots are skipped without throwing', () => {
  const dto = makeDTO();
  assert.equal(enumerateTriggers([dto]).filter((r) => r.slotHrid == null).length, 0);
  assert.doesNotThrow(() => enumerateTriggers([{ hrid: 'p', abilities: [null, undefined], food: [], drinks: null }]));
  assert.deepEqual(enumerateTriggers(null), []);
});

test('applyValues clones and never mutates the baseline', () => {
  const dtos = [makeDTO()];
  const { params } = collectSearchParams(
    dtos,
    enumerateTriggers(dtos)
      .filter((r) => r.searchable)
      .map(({ playerIndex, slotKind, slotIndex, triggerIndex }) => ({ playerIndex, slotKind, slotIndex, triggerIndex })),
    BOUNDS_FIXTURE
  );

  assert.equal(params.length, 2);
  assert.deepEqual(readValues(dtos, params), [1, 350]);

  const changed = applyValues(dtos, params, [42, 900]);
  assert.deepEqual(readValues(changed, params), [42, 900]);
  assert.deepEqual(readValues(dtos, params), [1, 350], 'baseline untouched — Ability state is per-run');
  assert.notEqual(changed[0], dtos[0]);
});

test('collectSearchParams reports rejections instead of dropping them silently', () => {
  const dtos = [makeDTO()];
  const { params, rejected } = collectSearchParams(
    dtos,
    [
      { playerIndex: 0, slotKind: 'abilities', slotIndex: 0, triggerIndex: 0 }, // is_inactive
      { playerIndex: 0, slotKind: 'abilities', slotIndex: 9, triggerIndex: 0 }, // no such slot
      { playerIndex: 0, slotKind: 'nonsense', slotIndex: 0, triggerIndex: 0 }, // bad slot kind
      { playerIndex: 0, slotKind: 'food', slotIndex: 0, triggerIndex: 0 }, // valid
    ],
    BOUNDS_FIXTURE
  );
  assert.equal(params.length, 1);
  assert.equal(rejected.length, 3);
  assert.ok(rejected.every((r) => r.reason));
});

test('audit3-e: an infinite derived ceiling is rejected, not gridded', () => {
  const bounds = structuredClone(BOUNDS_FIXTURE);
  bounds.players[0].maxHitpoints = Infinity;
  const { params, rejected } = collectSearchParams(
    [makeDTO()],
    [{ playerIndex: 0, slotKind: 'food', slotIndex: 0, triggerIndex: 0 }], // self missing_hp
    bounds
  );
  assert.equal(params.length, 0);
  assert.match(rejected[0].reason, /not finite/);
});

test('countConditions counts every slot kind', () => {
  assert.equal(countConditions([makeDTO()]), 4);
  assert.equal(countConditions([]), 0);
});

// -----------------------------------------------------------------------------
// bounds
// -----------------------------------------------------------------------------

test('boundsFromSpawnInfo respects the strength budget', () => {
  const spawnInfo = {
    maxSpawnCount: 3,
    maxTotalStrength: 1,
    spawns: [{ combatMonsterHrid: '/monsters/fly', difficultyTier: 0, rate: 1, strength: 1 }],
  };
  const bounds = boundsFromSpawnInfo(spawnInfo, 0);
  assert.equal(bounds.maxSpawnCount, 1, 'a budget of 1 admits exactly one spawn of strength 1');
  assert.equal(bounds.totalHitpoints, bounds.targetHitpoints);
});

test('boundsFromSpawnInfo degrades gracefully', () => {
  for (const input of [null, undefined, {}, { spawns: [] }]) {
    const bounds = boundsFromSpawnInfo(input, 0);
    assert.ok(bounds.totalHitpoints >= 1 && bounds.maxSpawnCount >= 1);
  }
});

test('deriveEnemyBounds flags an unresolved zone rather than pretending', () => {
  const unknown = deriveEnemyBounds('/actions/combat/does_not_exist', 0);
  assert.equal(unknown.resolved, false);

  const known = deriveEnemyBounds('/actions/combat/fly', 0);
  assert.equal(known.resolved, true);
  assert.ok(known.totalHitpoints >= known.targetHitpoints);
  assert.ok(known.targetHitpoints > 0);
});

test('deriveEnemyBounds scales with difficulty tier', () => {
  const t0 = deriveEnemyBounds('/actions/combat/fly', 0);
  const t2 = deriveEnemyBounds('/actions/combat/fly', 2);
  assert.ok(t2.targetHitpoints > t0.targetHitpoints, 'a higher tier means tougher monsters');
});

test('deriveBounds produces every field resolveMaxValue reads', () => {
  const fixturePath = join(__dirname, '../../fixtures/lab/cyclops.holychikenz.game.json');
  const dto = JSON.parse(readFileSync(fixturePath, 'utf8')).player.dto;
  dto.hrid = 'player1';

  // deriveBounds takes a TARGET (zone or labyrinth), not a bare zone — see
  // rust/src/optimizer/target.rs. Passing the old shape would silently fall through to the
  // unresolved-zone fallback and this test would still pass, so assert
  // `resolved` explicitly rather than trusting a positive hitpoint count.
  const bounds = deriveBounds({
    playerDTOs: [dto],
    target: { kind: 'zone', zone: { zoneHrid: '/actions/combat/fly', difficultyTier: 0 }, labyrinth: null },
  });
  assert.ok(bounds.players[0].maxHitpoints > 1, 'a real build has real hitpoints');
  assert.ok(bounds.players[0].maxManapoints > 1);
  assert.equal(bounds.party.size, 1);
  assert.equal(bounds.party.maxHitpoints, bounds.players[0].maxHitpoints);
  assert.ok(bounds.enemies.totalHitpoints > 0);
  assert.equal(bounds.enemies.resolved, true, 'the zone was actually read, not defaulted');
});

// -----------------------------------------------------------------------------
// rng
// -----------------------------------------------------------------------------

test('mulberry32 is deterministic per seed and differs across seeds', () => {
  const draw = (seed) => {
    const rng = mulberry32(seed);
    return [rng(), rng(), rng(), rng()];
  };
  assert.deepEqual(draw(42), draw(42));
  assert.notDeepEqual(draw(42), draw(43));
  assert.ok(draw(42).every((value) => value >= 0 && value < 1));
});

test('withSeed restores Math.random even when the body throws', async () => {
  const original = Math.random;
  await assert.rejects(
    withSeed(1, () => {
      assert.notEqual(Math.random, original, 'pinned inside');
      throw new Error('boom');
    }),
    /boom/
  );
  assert.equal(Math.random, original, 'restored after');
});

// -----------------------------------------------------------------------------
// search — workload estimate and the full funnel against a synthetic evaluator
// -----------------------------------------------------------------------------

test('estimateWorkload is an upper bound that accounts for every stage', () => {
  const params = [
    { kind: 'percentage', maxValue: 100, initialValue: 50 },
    { kind: 'count', maxValue: 4, initialValue: 2 },
  ];
  const workload = estimateWorkload(params);
  assert.equal(
    workload.total,
    workload.calibration + workload.initial + workload.coarse + workload.fine + workload.verify
  );
  assert.ok(workload.total > 0);

  // No parameters means nothing to search but still one baseline to report.
  const empty = estimateWorkload([]);
  assert.equal(empty.verify, 1);

  const noCalibration = estimateWorkload(params, { calibration: { repeats: 0 } });
  assert.equal(noCalibration.calibration, 0);
});

test('the time estimate counts each verification replicate at its own length', async () => {
  const { estimateSeconds } = await import('../../ui/src/utils/triggerOptimizer.js');
  const { DEFAULT_STAGES } = await import('../lib/triggerSearch/search.js');
  const params = [{ kind: 'percentage', maxValue: 100, initialValue: 50 }];
  const { verify, verifyReplicates } = estimateWorkload(params);
  // 6 finalists × 6 replicates of 12h = 6 × 72 simulated hours; 3 h/s on one worker.
  assert.equal(estimateSeconds({ verify, verifyReplicates }, DEFAULT_STAGES, 1) * 3, 6 * 72);
  // No parameters: one baseline verification at the full length.
  const empty = estimateWorkload([]);
  assert.equal(estimateSeconds({ verify: empty.verify, verifyReplicates: empty.verifyReplicates }, DEFAULT_STAGES, 1) * 3, 72);
});

/**
 * A synthetic search problem: a single percentage threshold whose score peaks at
 * a known value. Noiseless and instant, so the funnel's logic can be asserted
 * without simulating anything.
 */
function syntheticSetup({ optimum = 60, initial = 0 } = {}) {
  const playerDTOs = [
    {
      hrid: 'player1',
      abilities: [
        { hrid: '/abilities/heal', level: 1, triggers: [
          { dependencyHrid: `${D}/all_allies`, conditionHrid: `${C}/lowest_hp_percentage`, comparatorHrid: `${M}/less_than_equal`, value: initial },
        ] },
      ],
      food: [],
      drinks: [],
    },
  ];

  const params = [
    {
      playerIndex: 0,
      slotKind: 'abilities',
      slotIndex: 0,
      triggerIndex: 0,
      playerHrid: 'player1',
      slotHrid: '/abilities/heal',
      dependencyHrid: `${D}/all_allies`,
      conditionHrid: `${C}/lowest_hp_percentage`,
      comparatorHrid: `${M}/less_than_equal`,
      dependencyName: "Allies' Total",
      conditionName: 'Lowest HP %',
      comparatorName: '<=',
      kind: 'percentage',
      boundKey: 'percent',
      maxValue: 100,
      initialValue: initial,
    },
  ];

  const evaluate = async (jobs) =>
    jobs.map((job) => {
      const value = job.playerDTOs[0].abilities[0].triggers[0].value;
      return {
        id: job.id,
        metrics: { encountersPerHour: 1000 - Math.abs(value - optimum), deathsPerHour: 0 },
      };
    });

  const stages = {
    calibration: { repeats: 0 }, // noiseless, so use the epsilon floors
    initial: { hours: 1, keepPerParam: 3 },
    coarse: { hours: 2, beamWidth: 4 },
    fine: { hours: 3, keep: 3 },
    verify: { hours: 4 },
  };

  return { playerDTOs, params, evaluate, stages };
}

test('the funnel finds a known optimum', async () => {
  const { playerDTOs, params, evaluate, stages } = syntheticSetup({ optimum: 60, initial: 0 });
  const result = await optimizeTriggers({ playerDTOs, params, evaluate, stages, seedBase: 7 });

  assert.equal(result.rows[0].triggers[0].value, 60);
  assert.equal(result.rows[0].isBaseline, false);
  assert.equal(result.rows[0].significant, true, 'a 60-point gain is well outside the floor epsilon');
  assert.equal(result.inconclusive, false);
  assert.ok(result.simulationsRun > 0);
  assert.ok(result.simulationsRun <= result.estimatedSimulations, 'the estimate is an upper bound');
});

test('verification pairs every finalist with the baseline on DEFAULT_SCAN.replicates seeds and reports the family-wise verdict', async () => {
  const { playerDTOs, params, evaluate, stages } = syntheticSetup({ optimum: 60, initial: 0 });
  const verifyJobs = [];
  const spy = async (jobs, meta) => {
    if (meta?.stage === 'verify') for (const job of jobs) verifyJobs.push({ seed: job.seed, limit: job.simulationTimeLimit });
    return evaluate(jobs, meta);
  };
  const result = await optimizeTriggers({ playerDTOs, params, evaluate: spy, stages, seedBase: 7 });
  assert.equal(new Set(verifyJobs.map((j) => j.seed)).size, DEFAULT_SCAN.replicates);
  for (const j of verifyJobs) assert.equal(j.limit, stages.verify.hours / DEFAULT_SCAN.replicates * 3600e9);
  const candidates = result.rows.filter((row) => !row.isBaseline);
  assert.ok(candidates.length > 0);
  for (const row of candidates) assert.equal(row.significant, row.statistics.significantFamilywise);
});

test('the funnel finds an optimum that is off the coarse grid', async () => {
  // 63 is not a multiple of 10, so only the fine pass can reach it.
  const { playerDTOs, params, evaluate, stages } = syntheticSetup({ optimum: 63, initial: 0 });
  const result = await optimizeTriggers({ playerDTOs, params, evaluate, stages, seedBase: 7 });
  const found = result.rows[0].triggers[0].value;
  assert.ok(Math.abs(found - 63) <= 2, `fine grid resolution is 5, got ${found}`);
});

test('the funnel recommends no change when the incumbent is already optimal', async () => {
  const { playerDTOs, params, evaluate, stages } = syntheticSetup({ optimum: 60, initial: 60 });
  const result = await optimizeTriggers({ playerDTOs, params, evaluate, stages, seedBase: 7 });
  assert.equal(result.rows[0].isBaseline, true);
  assert.equal(result.rows[0].changedCount, 0);
  assert.equal(result.inconclusive, true, 'nothing beat doing nothing, and it says so');
});

test('audit-7a: a posted resumeCheckpoint is not trusted to skip phases', async () => {
  const { playerDTOs, params, evaluate, stages } = syntheticSetup();
  const full = await optimizeTriggers({ playerDTOs, params, evaluate, stages, seedBase: 7 });
  const forged = await optimizeTriggers({
    playerDTOs, params, evaluate, stages, seedBase: 7,
    resumeCheckpoint: { completedPhase: 'fine', finalists: [params.map(() => 1e9)] },
  });
  assert.equal(forged.simulationsRun, full.simulationsRun);
  assert.deepEqual(forged.rows.map((r) => r.values), full.rows.map((r) => r.values));
});

test('progress is monotonic and bounded', async () => {
  const { playerDTOs, params, evaluate, stages } = syntheticSetup();
  const seen = [];
  await optimizeTriggers({
    playerDTOs, params, evaluate, stages, seedBase: 7,
    onProgress: (progress) => seen.push(progress.progress),
  });
  assert.ok(seen.length > 0);
  assert.ok(seen.every((p) => p >= 0 && p <= 1), 'never outside 0..1');
  assert.deepEqual([...seen].sort((a, b) => a - b), seen, 'never goes backwards');
});

test('an abort signal stops the funnel', async () => {
  const { playerDTOs, params, evaluate, stages } = syntheticSetup();
  const controller = new AbortController();
  controller.abort();
  await assert.rejects(
    optimizeTriggers({ playerDTOs, params, evaluate, stages, seedBase: 7, signal: controller.signal }),
    (error) => error.name === 'AbortError'
  );
});

test('a candidate whose simulation fails does not sink the run', async () => {
  const { playerDTOs, params, stages } = syntheticSetup({ optimum: 60 });
  // Every value above 80 "fails"; the optimum at 60 must still be found.
  const evaluate = async (jobs) =>
    jobs.map((job) => {
      const value = job.playerDTOs[0].abilities[0].triggers[0].value;
      if (value > 80) return { id: job.id, error: 'MAX_TICKS exceeded' };
      return { id: job.id, metrics: { encountersPerHour: 1000 - Math.abs(value - 60), deathsPerHour: 0 } };
    });

  const result = await optimizeTriggers({ playerDTOs, params, evaluate, stages, seedBase: 7 });
  assert.equal(result.rows[0].triggers[0].value, 60);
});

test('audit3-5: a search where every simulation fails throws, naming the first error', async () => {
  const { playerDTOs, params, stages } = syntheticSetup();
  const evaluate = async (jobs) => jobs.map((job) => ({ id: job.id, error: 'unknown dependency /combat_trigger_dependencies/bogus' }));
  await assert.rejects(
    optimizeTriggers({ playerDTOs, params, evaluate, stages, seedBase: 7 }),
    /Every simulation failed: unknown dependency \/combat_trigger_dependencies\/bogus/
  );
});

test('no searchable parameters still yields a baseline row', async () => {
  const { playerDTOs, evaluate, stages } = syntheticSetup();
  const result = await optimizeTriggers({ playerDTOs, params: [], evaluate, stages, seedBase: 7 });
  assert.equal(result.rows.length, 1);
  assert.equal(result.rows[0].isBaseline, true);
  assert.equal(result.inconclusive, true);
  // The baseline ran once, at the full verify length, and the result says so.
  assert.equal(result.verifyReplicates, 1);
});

test('the reported band and per-stage epsilons reach the caller', async () => {
  const { playerDTOs, params, evaluate, stages } = syntheticSetup();
  const result = await optimizeTriggers({ playerDTOs, params, evaluate, stages, seedBase: 7 });
  assert.ok(Array.isArray(result.rows[0].triggers[0].insensitiveValues));
  for (const stage of ['initial', 'coarse', 'fine', 'verify']) {
    assert.ok(result.epsilons.byStage[stage].rank > 0, `${stage} epsilon present`);
  }
  assert.equal(result.noise.calibrated, false, 'calibration was switched off for this fixture');
  assert.equal(result.verifyReplicates, DEFAULT_SCAN.replicates);
});

test('noise calibration widens the epsilons it derives', async () => {
  const { playerDTOs, params, stages } = syntheticSetup({ optimum: 60 });
  // A noisy evaluator: the score depends on the seed as much as on the value, so
  // calibration should measure a real spread and widen the epsilons accordingly.
  const evaluate = async (jobs) =>
    jobs.map((job) => {
      const value = job.playerDTOs[0].abilities[0].triggers[0].value;
      const jitter = mulberry32(job.seed)() * 200;
      return { id: job.id, metrics: { encountersPerHour: 1000 - Math.abs(value - 60) + jitter, deathsPerHour: 0 } };
    });

  const noisy = await optimizeTriggers({
    playerDTOs, params, evaluate, seedBase: 7,
    stages: { ...stages, calibration: { repeats: 6 } },
  });

  assert.equal(noisy.noise.calibrated, true);
  assert.ok(noisy.noise.samples >= 2);
  assert.ok(noisy.noise.coefficientOfVariation > 0, 'a spread was actually measured');
  assert.ok(
    noisy.epsilons.byStage.verify.rank > DEFAULT_RANK_EPSILON,
    'the derived epsilon is wider than the floor'
  );
});

// audit2-8: the stages revisit vectors (the baseline, each stage's survivors) at
// the same hours and seed; one optimizeTriggers call simulates each only once.
test('audit2-8: optimizeTriggers never simulates the same (hours, seed, vector) twice', async () => {
  const { optimizeTriggers } = await import('../lib/triggerSearch/search.js');
  const { readValues } = await import('../lib/triggerSearch/params.js');
  const mk = (value) => ({
    hrid: '/abilities/x',
    triggers: [{
      dependencyHrid: '/combat_trigger_dependencies/self',
      conditionHrid: '/combat_trigger_conditions/missing_hp',
      comparatorHrid: '/combat_trigger_comparators/greater_than_equal',
      value,
    }],
  });
  const playerDTOs = [{ hrid: 'player1', abilities: [mk(400), mk(30), mk(2)], food: [], drinks: [] }];
  const params = [
    { playerIndex: 0, slotKind: 'abilities', slotIndex: 0, triggerIndex: 0, kind: 'absolute', maxValue: 3000, initialValue: 400 },
    { playerIndex: 0, slotKind: 'abilities', slotIndex: 1, triggerIndex: 0, kind: 'percentage', maxValue: 100, initialValue: 30 },
    { playerIndex: 0, slotKind: 'abilities', slotIndex: 2, triggerIndex: 0, kind: 'count', maxValue: 4, initialValue: 2 },
  ];
  const seen = new Map();
  const evaluate = async (jobs) => jobs.map((job) => {
    const v = readValues(job.playerDTOs, params);
    const key = `${job.simulationTimeLimit}|${job.seed}|${v.join(',')}`;
    seen.set(key, (seen.get(key) || 0) + 1);
    const noise = ((job.seed * 9301 + 49297) % 233280) / 233280 * 0.01;
    const m = 100 - Math.abs(v[0] - 1200) / 100 - Math.abs(v[1] - 60) / 20 - Math.abs(v[2] - 1) + noise;
    return { id: job.id, metrics: { encountersPerHour: m, deathsPerHour: 0, consumablesPerHour: 0 } };
  });
  const result = await optimizeTriggers({ playerDTOs, params, evaluate });
  const repeats = [...seen.entries()].filter(([, n]) => n > 1);
  assert.deepEqual(repeats, []);
  assert.equal(result.simulationsRun, [...seen.values()].reduce((a, b) => a + b, 0));
});

test('audit2-19: caller epsilon floors are clamped to [0, MAX_DERIVED_EPSILON]', async () => {
  const { optimizeTriggers } = await import('../lib/triggerSearch/search.js');
  const playerDTOs = [{ hrid: 'player1', abilities: [{ hrid: '/abilities/x', triggers: [{
    dependencyHrid: '/combat_trigger_dependencies/self',
    conditionHrid: '/combat_trigger_conditions/missing_hp',
    comparatorHrid: '/combat_trigger_comparators/greater_than_equal',
    value: 2,
  }] }], food: [], drinks: [] }];
  const params = [{ playerIndex: 0, slotKind: 'abilities', slotIndex: 0, triggerIndex: 0, kind: 'count', maxValue: 4, initialValue: 2 }];
  const evaluate = async (jobs) => jobs.map((job) => ({ id: job.id, metrics: { encountersPerHour: 100, deathsPerHour: 0, consumablesPerHour: 0 } }));
  const result = await optimizeTriggers({ playerDTOs, params, evaluate, epsilons: { rank: -1, insensitivity: 7 } });
  assert.deepEqual(result.epsilons.floors, { rank: 0, insensitivity: MAX_DERIVED_EPSILON });
});

test('per-replicate verification hours never round to 0h', async () => {
  const { replicateHours } = await import('../../ui/src/utils/triggerOptimizer.js');
  assert.equal(replicateHours(0.25, 6), 0.042);
  assert.equal(replicateHours(1, 6), 0.17);
  assert.equal(replicateHours(100, 6), 16.7);
  assert.equal(replicateHours(72, 6), 12);
});
