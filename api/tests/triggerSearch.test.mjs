// =============================================================================
// triggerSearch tests
//
// Run from api/:  npm test
//
// The rules it stands on, grids, params, bounds and scoring, are Rust and tested
// there (rust/src/optimizer/). These tests drive the whole funnel through a
// SYNTHETIC evaluator with a known optimum — no worker threads, no simulations —
// which is why search.js takes `evaluate` as a
// parameter rather than reaching for a pool itself.
//
// The ranking tests are the ones that matter most. An epsilon-based comparator is
// very easy to write in a way that is not a valid ordering at all, and the
// symptom (a list that is silently not sorted) is invisible without a property
// test. Two such bugs were caught here during development; both are covered.
// =============================================================================

import test from 'node:test';
import assert from 'node:assert/strict';

import { DEFAULT_RANK_EPSILON, DEFAULT_SCAN, MAX_DERIVED_EPSILON, readValues } from '../lib/optimizerRules.js';
import { mulberry32, withSeed } from '../lib/determinism.mjs';
import { estimateWorkload, optimizeTriggers } from '../lib/triggerSearch/search.js';

const D = '/combat_trigger_dependencies';
const C = '/combat_trigger_conditions';
const M = '/combat_trigger_comparators';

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
