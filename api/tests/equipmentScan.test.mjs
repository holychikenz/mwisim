// =============================================================================
// equipmentScan tests
//
// Run from api/:  npm test
//
// Three layers, and the middle one is the reason this file is long.
//
//   * candidates — rust/src/optimizer/candidates.rs.
//
//   * stats — the numerics. These are the tests that matter. An error bar that is
//     quietly wrong is far worse than no error bar, because the whole point of
//     the scan is to distinguish a real gain from a lucky one, and a reader has
//     no way to audit a confidence interval by eye. So the t machinery is pinned
//     against published quantiles, and the paired comparison is pinned against
//     cases whose answer is known by construction.
//
//   * scan — the funnel, driven by a SYNTHETIC evaluator with a closed-form
//     answer. No worker threads, no simulations; scanEquipment takes `evaluate`
//     as a parameter precisely so this is possible.
// =============================================================================

import test from 'node:test';
import assert from 'node:assert/strict';

import { applyEnhancement, enumerateEquipment } from '../lib/optimizerRules.js';
import { DEFAULT_SCAN, estimateWorkload, scanEquipment } from '../lib/equipmentScan/scan.js';

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

/** Deterministic, seedable noise in [-1, 1). Not cryptographic; just repeatable. */
function hashNoise(...parts) {
  let h = 2166136261;
  const text = parts.join('|');
  for (let i = 0; i < text.length; i += 1) {
    h ^= text.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return ((h >>> 0) / 2 ** 32) * 2 - 1;
}

function playerWith(equipment) {
  return [{ hrid: 'player1', equipment }];
}

// A build whose head and main hand both enhance, so most tests have two rows.
const TWO_SLOT_BUILD = playerWith({
  '/equipment_types/head': { hrid: '/items/cheese_helmet', enhancementLevel: 0 },
  '/equipment_types/main_hand': { hrid: '/items/cheese_sword', enhancementLevel: 0 },
});

/**
 * Build a synthetic evaluator whose objective is an exact linear function of the
 * enhancement levels, plus optional noise.
 *
 * @param {object} opts
 * @param {number} opts.base            objective at zero enhancement
 * @param {Record<string, number>} opts.weights   slotKey -> objective per level
 * @param {number} [opts.pairedNoise]   amplitude of noise that depends only on the seed
 * @param {number} [opts.jobNoise]      amplitude of noise that also depends on the job
 */
function syntheticEvaluator({ base, weights, pairedNoise = 0, jobNoise = 0 }) {
  const calls = { batches: 0, jobs: 0 };
  const evaluate = async (jobs) => {
    calls.batches += 1;
    calls.jobs += jobs.length;
    return jobs.map((job) => {
      const equipment = job.playerDTOs[0].equipment;
      let value = base;
      for (const [slotKey, weight] of Object.entries(weights)) {
        value += (equipment[slotKey]?.enhancementLevel || 0) * weight;
      }
      // Seed-only noise is what a perfectly paired design would face: it cancels
      // exactly in the difference. Job noise does not cancel.
      value += pairedNoise * hashNoise('seed', job.seed);
      value += jobNoise * hashNoise('job', job.id, job.seed);
      return {
        id: job.id,
        metrics: {
          encountersPerHour: value,
          effectiveEncountersPerHour: value,
          deathsPerHour: 0,
          experiencePerHour: value * 10,
          damagePerSecond: value / 10,
          consumablesPerHour: 0,
          consumableSecondsPerHour: 0,
          enemyKillsPerHour: value,
          outOfManaSecondsPerHour: 0,
          consumableCostsKnown: false,
          ranOutOfMana: false,
        },
      };
    });
  };
  return { evaluate, calls };
}

// ===========================================================================
// scan
// ===========================================================================

test('estimateWorkload counts the baseline once per replicate', () => {
  const workload = estimateWorkload(14, { hours: 24, replicates: 6 });
  assert.equal(workload.perReplicate, 15);
  assert.equal(workload.total, 90);
  assert.equal(workload.simulatedHours, 2160);
});

test('estimateWorkload floors the replicate count at one', () => {
  assert.equal(estimateWorkload(3, { hours: 10, replicates: 0 }).replicates, DEFAULT_SCAN.replicates);
});

test('scanEquipment recovers a known per-level value and ranks by it', async () => {
  const candidates = enumerateEquipment(TWO_SLOT_BUILD);
  // Head is worth twice the main hand per level, and both are exactly linear —
  // so the per-level figures must come back as the weights themselves.
  const { evaluate, calls } = syntheticEvaluator({
    base: 100,
    weights: { '/equipment_types/head': 2, '/equipment_types/main_hand': 1 },
    pairedNoise: 5,
  });

  const result = await scanEquipment({
    playerDTOs: TWO_SLOT_BUILD,
    candidates,
    evaluate,
    applyCandidate: applyEnhancement,
    objective: 'encountersPerHour',
    hours: 24,
    replicates: 4,
  });

  assert.equal(result.rows.length, 2);
  assert.equal(result.rows[0].slotKey, '/equipment_types/head');
  assert.equal(result.rows[1].slotKey, '/equipment_types/main_hand');
  assert.ok(Math.abs(result.rows[0].perLevel - 2) < 1e-9);
  assert.ok(Math.abs(result.rows[1].perLevel - 1) < 1e-9);
  // The whole probe bought six levels' worth.
  assert.ok(Math.abs(result.rows[0].probeDelta - 12) < 1e-9);
  // The percentage is relative to the baseline this run actually measured, which
  // the seed noise moves off 100 — not to the noiseless 100 it was built from.
  const measuredBaseline = result.rows[0].statistics.baselineMean;
  assert.ok(Math.abs(result.rows[0].perLevelPct - 2 / measuredBaseline) < 1e-12);
  // Seed-only noise cancels in the pairing, so both are called real.
  assert.ok(result.rows.every((row) => row.significant));
  assert.equal(result.inconclusive, false);
  assert.equal(result.simulationsRun, 12);
  assert.equal(calls.jobs, 12);
  assert.equal(calls.batches, 4);
});

test('scanEquipment divides by the step actually used, not the one requested', async () => {
  // An item at +17 is probed three levels. Dividing by six would halve its worth.
  const build = playerWith({
    '/equipment_types/head': { hrid: '/items/cheese_helmet', enhancementLevel: 17 },
  });
  const candidates = enumerateEquipment(build);
  assert.equal(candidates[0].step, 3);

  const { evaluate } = syntheticEvaluator({
    base: 100,
    weights: { '/equipment_types/head': 2 },
  });
  const result = await scanEquipment({
    playerDTOs: build,
    candidates,
    evaluate,
    applyCandidate: applyEnhancement,
    objective: 'encountersPerHour',
    replicates: 3,
  });

  assert.ok(Math.abs(result.rows[0].probeDelta - 6) < 1e-9);
  assert.ok(Math.abs(result.rows[0].perLevel - 2) < 1e-9);
});

test('audit-8: a run whose only significant row is a LOSS is inconclusive', async () => {
  const candidates = enumerateEquipment(TWO_SLOT_BUILD);
  const { evaluate } = syntheticEvaluator({
    base: 100,
    weights: { '/equipment_types/head': -2, '/equipment_types/main_hand': 0 },
    pairedNoise: 5,
  });
  const result = await scanEquipment({
    playerDTOs: TWO_SLOT_BUILD,
    candidates,
    evaluate,
    applyCandidate: applyEnhancement,
    objective: 'encountersPerHour',
    replicates: 4,
  });
  const head = result.rows.find((row) => row.slotKey === '/equipment_types/head');
  assert.equal(head.significant, true);
  assert.ok(head.perLevel < 0);
  assert.equal(result.inconclusive, true);
});

test('scanEquipment calls a run inconclusive when nothing clears the noise', async () => {
  const candidates = enumerateEquipment(TWO_SLOT_BUILD);
  const { evaluate } = syntheticEvaluator({
    base: 100,
    weights: { '/equipment_types/head': 0, '/equipment_types/main_hand': 0 },
    jobNoise: 20,
  });

  const result = await scanEquipment({
    playerDTOs: TWO_SLOT_BUILD,
    candidates,
    evaluate,
    applyCandidate: applyEnhancement,
    objective: 'encountersPerHour',
    replicates: 6,
  });

  assert.equal(result.inconclusive, true);
  assert.ok(result.rows.every((row) => !row.significant));
  // The noise is still measured and reported rather than swallowed.
  assert.equal(result.noise.calibrated, true);
  assert.ok(result.noise.coefficientOfVariation > 0);
});

test('scanEquipment reports progress monotonically and bounded', async () => {
  const candidates = enumerateEquipment(TWO_SLOT_BUILD);
  const { evaluate } = syntheticEvaluator({ base: 100, weights: {} });
  const seen = [];

  await scanEquipment({
    playerDTOs: TWO_SLOT_BUILD,
    candidates,
    evaluate,
    applyCandidate: applyEnhancement,
    objective: 'encountersPerHour',
    replicates: 3,
    onProgress: (progress) => seen.push(progress),
  });

  assert.ok(seen.length > 0);
  for (let i = 1; i < seen.length; i += 1) {
    assert.ok(seen[i].progress >= seen[i - 1].progress, 'progress went backwards');
  }
  assert.ok(seen.every((p) => p.progress >= 0 && p.progress <= 1));
  assert.equal(seen[seen.length - 1].progress, 1);
});

test('scanEquipment survives individual simulation failures', async () => {
  const candidates = enumerateEquipment(TWO_SLOT_BUILD);
  let call = 0;
  const evaluate = async (jobs) =>
    jobs.map((job) => {
      call += 1;
      // Fail one candidate simulation in the first batch.
      if (call === 2) return { id: job.id, error: 'worker died' };
      const level = job.playerDTOs[0].equipment['/equipment_types/head'].enhancementLevel;
      return { id: job.id, metrics: { encountersPerHour: 100 + level, effectiveEncountersPerHour: 100 + level } };
    });

  const result = await scanEquipment({
    playerDTOs: TWO_SLOT_BUILD,
    candidates,
    evaluate,
    applyCandidate: applyEnhancement,
    objective: 'encountersPerHour',
    replicates: 3,
  });

  const head = result.rows.find((row) => row.slotKey === '/equipment_types/head');
  assert.equal(head.statistics.samples, 2, 'the failed replicate should be dropped, not zeroed');
  assert.ok(Math.abs(head.perLevel - 1) < 1e-9, 'surviving replicates still give the right answer');
});

test('scanEquipment refuses a selection with nothing to scan', async () => {
  await assert.rejects(
    scanEquipment({
      playerDTOs: TWO_SLOT_BUILD,
      candidates: [],
      evaluate: async () => [],
      applyCandidate: applyEnhancement,
    }),
    /No scannable equipment/
  );
});

test('scanEquipment throws when every baseline simulation fails', async () => {
  const candidates = enumerateEquipment(TWO_SLOT_BUILD);
  const evaluate = async (jobs) =>
    jobs.map((job) =>
      job.id.startsWith('baseline')
        ? { id: job.id, error: 'boom' }
        : { id: job.id, metrics: { encountersPerHour: 100 } }
    );

  await assert.rejects(
    scanEquipment({
      playerDTOs: TWO_SLOT_BUILD,
      candidates,
      evaluate,
      applyCandidate: applyEnhancement,
      objective: 'encountersPerHour',
      replicates: 2,
    }),
    /Every baseline simulation failed/
  );
});

test('scanEquipment aborts promptly when signalled', async () => {
  const candidates = enumerateEquipment(TWO_SLOT_BUILD);
  const controller = new AbortController();
  const { evaluate } = syntheticEvaluator({ base: 100, weights: {} });
  controller.abort();

  await assert.rejects(
    scanEquipment({
      playerDTOs: TWO_SLOT_BUILD,
      candidates,
      evaluate,
      applyCandidate: applyEnhancement,
      objective: 'encountersPerHour',
      replicates: 3,
      signal: controller.signal,
    }),
    (error) => error.name === 'AbortError'
  );
});

test('scanEquipment carries the per-slot metadata a UI needs to render a row', async () => {
  const candidates = enumerateEquipment(TWO_SLOT_BUILD);
  const { evaluate } = syntheticEvaluator({
    base: 100,
    weights: { '/equipment_types/head': 2, '/equipment_types/main_hand': 1 },
  });
  const result = await scanEquipment({
    playerDTOs: TWO_SLOT_BUILD,
    candidates,
    evaluate,
    applyCandidate: applyEnhancement,
    objective: 'encountersPerHour',
    replicates: 3,
  });

  const row = result.rows[0];
  for (const key of ['rank', 'slotName', 'itemName', 'itemHrid', 'currentLevel', 'targetLevel', 'step']) {
    assert.ok(row[key] !== undefined, `row is missing ${key}`);
  }
  assert.ok(row.metrics.encountersPerHour > 0);
  assert.ok(row.deltas.encountersPerHour);
  assert.equal(result.familySize, 2);
  assert.equal(result.baseline.usableSamples, 3);
});

test('audit3-10: a gain significant per slot but not family-wise is inconclusive', async () => {
  const candidates = enumerateEquipment(TWO_SLOT_BUILD);
  const { evaluate } = syntheticEvaluator({
    base: 100,
    weights: { '/equipment_types/head': 2, '/equipment_types/main_hand': 0 },
    jobNoise: 5,
  });
  const result = await scanEquipment({
    playerDTOs: TWO_SLOT_BUILD,
    candidates,
    evaluate,
    applyCandidate: applyEnhancement,
    objective: 'encountersPerHour',
    replicates: 3,
  });
  const head = result.rows.find((row) => row.slotKey === '/equipment_types/head');
  assert.ok(head.significant && !head.significantFamilywise && head.perLevel > 0, 'fixture is the borderline case');
  assert.equal(result.inconclusive, true);
});
