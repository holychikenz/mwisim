// =============================================================================
// equipmentScan tests
//
// Run from api/:  npm test
//
// Three layers, and the middle one is the reason this file is long.
//
//   * candidates — pure data predicates over the bundled itemDetailMap. Cheap.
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

import {
  DEFAULT_STEP,
  MAX_ENHANCEMENT_LEVEL,
  applyEnhancement,
  enumerateEquipment,
  hasLiveEnhancementBonus,
  liveEnhancementStats,
  multiplierRatio,
} from '../lib/equipmentScan/candidates.js';

import {
  incompleteBeta,
  mean,
  pairedComparison,
  sidakAlpha,
  studentTCritical,
  studentTTwoSidedP,
  variance,
} from '../lib/equipmentScan/stats.js';

import { DEFAULT_SCAN, estimateWorkload, scanEquipment } from '../lib/equipmentScan/scan.js';

import {
  MIRROR_OF_PROTECTION,
  PROTECTION_PRICING,
  breakEvenHours,
  chooseProtection,
  forcedProtectLevel,
  isUsableEnhancementCost,
  marginalCostFromTargets,
  pickProtectionRow,
} from '../../shared/enhancementRoi.js';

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
// candidates
// ===========================================================================

test('MAX_ENHANCEMENT_LEVEL comes from the multiplier table and is +20', () => {
  assert.equal(MAX_ENHANCEMENT_LEVEL, 20);
});

test('enumerateEquipment marks a normal item scannable and steps it by six', () => {
  const rows = enumerateEquipment(TWO_SLOT_BUILD);
  assert.equal(rows.length, 2);
  for (const row of rows) {
    assert.equal(row.scannable, true);
    assert.equal(row.step, DEFAULT_STEP);
    assert.equal(row.targetLevel, 6);
    assert.equal(row.reason, null);
  }
});

test('enumerateEquipment clamps the step at the cap rather than overshooting it', () => {
  // An over-cap level indexes past the multiplier table, yielding undefined and
  // hence NaN stats: a simulation that neither throws nor means anything.
  const rows = enumerateEquipment(
    playerWith({ '/equipment_types/head': { hrid: '/items/cheese_helmet', enhancementLevel: 17 } })
  );
  assert.equal(rows[0].scannable, true);
  assert.equal(rows[0].step, 3);
  assert.equal(rows[0].targetLevel, MAX_ENHANCEMENT_LEVEL);
  assert.equal(rows[0].requestedStep, DEFAULT_STEP);
});

test('enumerateEquipment skips an item already at the cap', () => {
  const rows = enumerateEquipment(
    playerWith({ '/equipment_types/head': { hrid: '/items/cheese_helmet', enhancementLevel: 20 } })
  );
  assert.equal(rows[0].scannable, false);
  assert.match(rows[0].reason, /already at \+20/);
});

test('enumerateEquipment skips charms, skilling and combat: they only move experience', () => {
  for (const hrid of ['/items/advanced_alchemy_charm', '/items/expert_attack_charm']) {
    const rows = enumerateEquipment(playerWith({ '/equipment_types/charm': { hrid, enhancementLevel: 0 } }));
    assert.equal(rows[0].scannable, false);
    assert.match(rows[0].reason, /no simulated combat stat gains/);
  }
});

test('enumerateEquipment reports an unknown hrid rather than throwing', () => {
  const rows = enumerateEquipment(
    playerWith({ '/equipment_types/head': { hrid: '/items/not_a_real_item', enhancementLevel: 0 } })
  );
  assert.equal(rows[0].scannable, false);
  assert.equal(rows[0].reason, 'unknown item');
});

test('enumerateEquipment ignores empty slots', () => {
  const rows = enumerateEquipment(
    playerWith({
      '/equipment_types/head': null,
      '/equipment_types/body': { hrid: '', enhancementLevel: 0 },
    })
  );
  assert.equal(rows.length, 0);
});

test('hasLiveEnhancementBonus mirrors the engine gate on the BASE stat', () => {
  // Equipment.getCombatStat consults the bonus only when the base stat is
  // truthy, so a bonus on an absent stat is dead weight in the engine and must
  // be dead weight here too.
  assert.equal(
    hasLiveEnhancementBonus({
      equipmentDetail: { combatStats: { armor: 2 }, combatEnhancementBonuses: { armor: 0.04 } },
    }),
    true
  );
  assert.equal(
    hasLiveEnhancementBonus({
      equipmentDetail: { combatStats: { armor: 0 }, combatEnhancementBonuses: { armor: 0.04 } },
    }),
    false
  );
  assert.equal(
    hasLiveEnhancementBonus({
      equipmentDetail: { combatStats: { armor: 2 }, combatEnhancementBonuses: {} },
    }),
    false
  );
  assert.equal(hasLiveEnhancementBonus({}), false);
});

test('audit-10: a task badge is unscannable, since task damage is not simulated', () => {
  // combatUtilities.js TASK_DAMAGE_APPLIES = false: a badge probe would equal the baseline.
  const rows = enumerateEquipment(
    playerWith({
      '/equipment_types/trinket': { hrid: '/items/expert_task_badge', enhancementLevel: 3 },
    })
  );
  assert.equal(rows[0].scannable, false);
  assert.match(rows[0].reason, /no simulated combat stat/);
});

test('an ordinary item gains several stats', () => {
  const rows = enumerateEquipment(
    playerWith({ '/equipment_types/head': { hrid: '/items/cheese_helmet', enhancementLevel: 0 } })
  );
  assert.ok(rows[0].gainedStats.includes('armor'));
  assert.equal(rows[0].scannable, true);
});

test('liveEnhancementStats lists exactly the stats the engine will move', () => {
  const stats = liveEnhancementStats({
    equipmentDetail: {
      combatStats: { armor: 2, criticalRate: 0 },
      combatEnhancementBonuses: { armor: 0.04, criticalRate: 0.002, evasion: 0.1 },
    },
  });
  // criticalRate has a zero base so the engine ignores it; evasion has no base
  // stat at all. Only armor survives.
  assert.deepEqual(stats, ['armor']);
});

test('multiplierRatio is exactly 1 for a single level and above 1 for six', () => {
  assert.equal(multiplierRatio(0, 1), 1);
  // The table is convex, so a six-level probe buys more per level than the next
  // single level does. The reported per-level figure is optimistic by this much.
  assert.ok(multiplierRatio(0, 6) > 1);
  assert.ok(multiplierRatio(0, 6) < 1.5);
  assert.equal(multiplierRatio(20, 20), null);
});

test('applyEnhancement deep-clones and never mutates the caller', () => {
  const [row] = enumerateEquipment(TWO_SLOT_BUILD);
  const applied = applyEnhancement(TWO_SLOT_BUILD, row);
  assert.equal(applied[0].equipment[row.slotKey].enhancementLevel, 6);
  assert.equal(TWO_SLOT_BUILD[0].equipment[row.slotKey].enhancementLevel, 0);
  assert.notEqual(applied[0], TWO_SLOT_BUILD[0]);
});

test('applyEnhancement clamps to the cap and rejects an empty slot', () => {
  const [row] = enumerateEquipment(TWO_SLOT_BUILD);
  const applied = applyEnhancement(TWO_SLOT_BUILD, { ...row, targetLevel: 99 });
  assert.equal(applied[0].equipment[row.slotKey].enhancementLevel, MAX_ENHANCEMENT_LEVEL);
  assert.throws(
    () => applyEnhancement(TWO_SLOT_BUILD, { ...row, slotKey: '/equipment_types/feet' }),
    /has nothing in/
  );
});

// ===========================================================================
// stats — the numerics
// ===========================================================================

test('incompleteBeta obeys the reflection identity across the branch boundary', () => {
  for (const [a, b] of [[0.5, 3], [2, 5], [7, 0.5], [1, 1]]) {
    for (const x of [0.05, 0.2, 0.5, 0.8, 0.95]) {
      const left = incompleteBeta(a, b, x);
      const right = 1 - incompleteBeta(b, a, 1 - x);
      assert.ok(Math.abs(left - right) < 1e-10, `I_${x}(${a},${b}) mismatch: ${left} vs ${right}`);
    }
  }
  assert.equal(incompleteBeta(2, 3, 0), 0);
  assert.equal(incompleteBeta(2, 3, 1), 1);
});

test('audit-9: studentTCritical is not capped at 1000', () => {
  // df = 1 is the Cauchy distribution: the two-sided critical value is tan(π/2·(1−α)).
  for (const alpha of [1e-4, 1e-3, 0.05]) {
    const exact = Math.tan((Math.PI / 2) * (1 - alpha));
    const got = studentTCritical(alpha, 1);
    assert.ok(Math.abs(got - exact) / exact < 1e-6, `alpha ${alpha}: ${got} vs ${exact}`);
  }
});

test('studentTCritical matches published two-sided 95% quantiles', () => {
  // Any statistics table. These are the numbers the confidence intervals rest on.
  const expected = { 1: 12.706, 2: 4.303, 5: 2.571, 10: 2.228, 20: 2.086, 30: 2.042 };
  for (const [df, value] of Object.entries(expected)) {
    const actual = studentTCritical(0.05, Number(df));
    assert.ok(
      Math.abs(actual - value) < 0.001,
      `t(0.05, ${df}) = ${actual}, expected ${value}`
    );
  }
  // Converges on the normal quantile as df grows.
  assert.ok(Math.abs(studentTCritical(0.05, 100000) - 1.95996) < 0.001);
});

test('studentTCritical matches published quantiles at other confidence levels', () => {
  assert.ok(Math.abs(studentTCritical(0.01, 5) - 4.032) < 0.001);
  assert.ok(Math.abs(studentTCritical(0.1, 5) - 2.015) < 0.001);
  // Monotone: a stricter test demands a larger t.
  assert.ok(studentTCritical(0.001, 5) > studentTCritical(0.01, 5));
  assert.ok(studentTCritical(0.01, 5) > studentTCritical(0.05, 5));
});

test('studentTTwoSidedP is 1 at zero and falls monotonically', () => {
  assert.ok(Math.abs(studentTTwoSidedP(0, 5) - 1) < 1e-12);
  assert.ok(studentTTwoSidedP(1, 5) > studentTTwoSidedP(2, 5));
  assert.ok(studentTTwoSidedP(2, 5) > studentTTwoSidedP(4, 5));
  // Round-trip against the quantile.
  assert.ok(Math.abs(studentTTwoSidedP(studentTCritical(0.05, 9), 9) - 0.05) < 1e-9);
});

test('sidakAlpha tightens with the number of comparisons', () => {
  assert.equal(sidakAlpha(0.05, 1), 0.05);
  // Fourteen slots tested at once: about a 51% chance of one false positive
  // under a true null unless the per-test bar moves.
  assert.ok(Math.abs(sidakAlpha(0.05, 14) - 0.003657) < 1e-5);
  assert.ok(sidakAlpha(0.05, 14) < sidakAlpha(0.05, 5));
  // By construction the family-wise rate is held at alpha.
  const n = 14;
  assert.ok(Math.abs(1 - (1 - sidakAlpha(0.05, n)) ** n - 0.05) < 1e-12);
});

test('mean and variance use Bessel correction and tolerate short input', () => {
  assert.equal(mean([]), 0);
  assert.equal(variance([]), 0);
  assert.equal(variance([5]), 0);
  assert.equal(mean([1, 2, 3]), 2);
  assert.equal(variance([1, 2, 3]), 1);
});

test('pairedComparison with one replicate reports the difference but claims nothing', () => {
  const result = pairedComparison([12], [10]);
  assert.equal(result.samples, 1);
  assert.equal(result.deltaMean, 2);
  assert.equal(result.significant, false);
  assert.equal(result.marginOfError, null);
});

test('pairedComparison detects a constant offset as significant', () => {
  // Seed-only noise cancels exactly, so the differences are identical and the
  // standard error is zero. A real gain measured with no spread is real.
  const baseline = [10, 12, 9, 11, 13, 10];
  const candidate = baseline.map((value) => value + 2);
  const result = pairedComparison(candidate, baseline, { alpha: 0.05, familySize: 10 });
  assert.equal(result.samples, 6);
  assert.ok(Math.abs(result.deltaMean - 2) < 1e-12);
  assert.equal(result.deltaSd, 0);
  assert.equal(result.significant, true);
  assert.equal(result.significantFamilywise, true);
  assert.ok(result.pairingEfficiency > 0.99);
});

test('pairedComparison calls a zero-mean difference insignificant', () => {
  const baseline = [10, 12, 9, 11, 13, 10];
  // Differences +1, -1, +1, -1, -1, +1: spread without drift.
  const candidate = [11, 11, 10, 10, 12, 11];
  const result = pairedComparison(candidate, baseline, { alpha: 0.05, familySize: 1 });
  assert.ok(Math.abs(result.deltaMean) < 1e-9);
  assert.equal(result.significant, false);
});

test('pairedComparison holds the family-wise bar above the per-comparison one', () => {
  const baseline = [10, 12, 9, 11, 13, 10];
  const candidate = [11, 12.5, 10, 11.4, 13.9, 10.6];
  const single = pairedComparison(candidate, baseline, { alpha: 0.05, familySize: 1 });
  const family = pairedComparison(candidate, baseline, { alpha: 0.05, familySize: 14 });
  assert.equal(single.marginOfError, family.marginOfError);
  assert.ok(family.marginOfErrorFamilywise > single.marginOfError);
  // Same evidence, stricter claim: family-wise significance implies per-test.
  assert.ok(!family.significantFamilywise || family.significant);
});

test('pairedComparison drops a failed simulation pairwise, not unilaterally', () => {
  // A hole on either side must remove the PAIR. Keeping the partner would
  // compare a candidate seed against a baseline from a different seed, which is
  // exactly the correlation the paired design exists to exploit.
  const baseline = [10, 12, NaN, 11];
  const candidate = [12, 14, 13, NaN];
  const result = pairedComparison(candidate, baseline);
  assert.equal(result.samples, 2);
  assert.equal(result.deltaMean, 2);
});

test('pairedComparison reports the pairing efficiency it actually achieved', () => {
  // Independent noise on each side: sharing a seed bought nothing, and the
  // paired test degenerates to the unpaired one. Reported, not hidden.
  const baseline = [10, 14, 9, 13, 8, 12];
  const candidate = [13, 9, 14, 8, 13, 10];
  const result = pairedComparison(candidate, baseline);
  assert.ok(result.pairingEfficiency < 0.5);
  assert.ok(result.pairingEfficiency >= -1 && result.pairingEfficiency <= 1);
});

test('pairedComparison confidence interval brackets the mean symmetrically', () => {
  const baseline = [10, 12, 9, 11, 13, 10];
  const candidate = [11, 12.5, 10, 11.4, 13.9, 10.6];
  const result = pairedComparison(candidate, baseline);
  assert.ok(result.confidenceLow < result.deltaMean);
  assert.ok(result.confidenceHigh > result.deltaMean);
  const width = result.confidenceHigh - result.confidenceLow;
  assert.ok(Math.abs(width - 2 * result.marginOfError) < 1e-12);
  // Significance and the interval must agree: excluding zero IS the test.
  assert.equal(result.significant, result.confidenceLow > 0 || result.confidenceHigh < 0);
});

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

// ===========================================================================
// return on investment (shared/enhancementRoi.js)
// ===========================================================================

test('isUsableEnhancementCost is stricter than the consumable rule and rejects zero', () => {
  // consumableCost's isKnownCost admits 0, because a user can truthfully say a
  // food reaches them free. Here 0 is what the production-time walker returns for
  // anything it CANNOT resolve, so treating it as free would report an instant,
  // infinite return on exactly the items we understand least.
  assert.equal(isUsableEnhancementCost(0), false);
  assert.equal(isUsableEnhancementCost(204.8), true);
  assert.equal(isUsableEnhancementCost('204.8'), true);
  assert.equal(isUsableEnhancementCost(-1), false);
  for (const value of [null, undefined, '', [], false, {}, NaN, Infinity]) {
    assert.equal(isUsableEnhancementCost(value), false, `${String(value)} should not be a cost`);
  }
});

test('marginalCostFromTargets differences two whole programmes', () => {
  // Measured on a Gobo Slasher: +5 costs 301.0s, +6 costs 505.8s.
  assert.ok(Math.abs(marginalCostFromTargets(505.8, 301.0) - 204.8) < 1e-9);
});

test('marginalCostFromTargets refuses a non-positive or unavailable difference', () => {
  // Reaching a higher level cannot be cheaper than reaching a lower one under the
  // same configuration; a negative difference is a broken input, not a bargain.
  assert.equal(marginalCostFromTargets(300, 400), null);
  assert.equal(marginalCostFromTargets(300, 300), null);
  assert.equal(marginalCostFromTargets(null, 300), null);
  assert.equal(marginalCostFromTargets(300, undefined), null);
  // audit3-d: Number(null) and Number('') are 0, which is not a free +0.
  assert.equal(marginalCostFromTargets(300, null), null);
  assert.equal(marginalCostFromTargets(300, ''), null);
  assert.equal(marginalCostFromTargets('', 300), null);
});

test('breakEvenHours solves the amortisation identity', () => {
  // 3600 seconds of enhancing, a 100/h baseline and a 1/h gain: one hour of
  // enhancing must be repaid by 100 hours of fighting at 1% better.
  const hours = breakEvenHours({ costSeconds: 3600, baselineRate: 100, gainPerHour: 1 });
  assert.ok(Math.abs(hours - 100) < 1e-9);

  // The defining property: at exactly break-even the amortised rate (the rate
  // over a horizon that also pays for the enhancing hour) equals the old one.
  // Below it you are behind, above it ahead.
  const amortised = (horizon) => (101 * horizon) / (horizon + 3600 / 3600);
  assert.ok(Math.abs(amortised(hours) - 100) < 1e-9);
  assert.ok(amortised(hours / 2) < 100);
  assert.ok(amortised(hours * 2) > 100);
});

test('breakEvenHours ranks a cheap small gain above a dear large one', () => {
  // The whole reason the figure is worth computing: the biggest gain is often the
  // worst investment, because the items that gain most are already deep enough
  // into the enhancement curve to be ruinous to push further.
  const cheapSmall = breakEvenHours({ costSeconds: 240, baselineRate: 610, gainPerHour: 1.1 });
  const dearLarge = breakEvenHours({ costSeconds: 600_000, baselineRate: 610, gainPerHour: 8 });
  assert.ok(cheapSmall < dearLarge);
});

test('breakEvenHours returns null for a level that never repays', () => {
  // An enhanced Guzzling Pouch measured NEGATIVE on effective encounters per hour:
  // it drinks more and owes more production time than it returns.
  assert.equal(breakEvenHours({ costSeconds: 5000, baselineRate: 610, gainPerHour: -0.12 }), null);
  assert.equal(breakEvenHours({ costSeconds: 5000, baselineRate: 610, gainPerHour: 0 }), null);
  // null rather than Infinity: the caller must render "never", and Infinity
  // invites arithmetic that quietly produces NaN downstream.
  assert.equal(breakEvenHours({ costSeconds: 0, baselineRate: 610, gainPerHour: 1 }), null);
  assert.equal(breakEvenHours({ costSeconds: 5000, baselineRate: 0, gainPerHour: 1 }), null);
});

// ---------------------------------------------------------------------------
// protection selection
// ---------------------------------------------------------------------------

const MIRROR = { hrid: MIRROR_OF_PROTECTION, effective: 14000 };
const CHAIN = { hrid: '/items/chaotic_chain', effective: 25000 };
const UNPRICED_CHAIN = { hrid: '/items/chaotic_chain', effective: null };

test('chooseProtection takes the cheapest priced candidate by default', () => {
  assert.equal(chooseProtection([MIRROR, CHAIN]).hrid, MIRROR_OF_PROTECTION);
  assert.equal(
    chooseProtection([{ ...MIRROR, effective: 30000 }, CHAIN]).hrid,
    '/items/chaotic_chain'
  );
});

test('chooseProtection never lets an UNPRICED candidate win by default', () => {
  // This is the server's own bug, restated: `if pc and pc < cheapest` treats a
  // zero as falsy and skips it, so an unresolvable protection silently becomes
  // whatever the mirror costs. Here an unpriced candidate simply does not compete.
  assert.equal(chooseProtection([MIRROR, UNPRICED_CHAIN]).hrid, MIRROR_OF_PROTECTION);
});

test('chooseProtection returns something when nothing is priced at all', () => {
  const chosen = chooseProtection([{ hrid: '/items/a', effective: null }, UNPRICED_CHAIN]);
  assert.equal(chosen.hrid, '/items/a');
  assert.equal(chosen.effective, null);
});

test('mirror pricing picks the mirror even when it is dearer', () => {
  const chosen = chooseProtection([{ ...MIRROR, effective: 99999 }, CHAIN], {
    protectionPricing: PROTECTION_PRICING.MIRROR,
  });
  assert.equal(chosen.hrid, MIRROR_OF_PROTECTION);
  assert.equal(chosen.effective, 99999);
});

test('mirror pricing is honoured even when the mirror has no price', () => {
  // A mode labelled "always a mirror" that quietly did something else in the one
  // case a user is most likely to hit — an unpriced mirror on a fresh install —
  // would be worse than a cost of zero the caller is told about.
  const chosen = chooseProtection([{ hrid: MIRROR_OF_PROTECTION, effective: null }, CHAIN], {
    protectionPricing: PROTECTION_PRICING.MIRROR,
  });
  assert.equal(chosen.hrid, MIRROR_OF_PROTECTION);
  assert.equal(chosen.effective, null);
});

test('free pricing zeroes the mirror and says that it did so', () => {
  // The arithmetic is identical to an unpriced mirror; the DIFFERENCE is
  // `assumedFree`, which is what stops the caller from filing this under
  // "materials we could not price" and calling every figure a lower bound. A
  // claim the player made about their own stash is not a hole in the data.
  const chosen = chooseProtection([{ ...MIRROR, effective: 14000 }, CHAIN], {
    protectionPricing: PROTECTION_PRICING.FREE,
  });
  assert.equal(chosen.hrid, MIRROR_OF_PROTECTION);
  assert.equal(chosen.effective, 0);
  assert.equal(chosen.assumedFree, true);
});

test('chooseProtection tolerates an empty or holey candidate list', () => {
  assert.equal(chooseProtection([]), null);
  assert.equal(chooseProtection(null), null);
  assert.equal(chooseProtection([null, undefined]), null);
  // Either mirror mode with no mirror offered is null, not a silent substitution:
  // a caller that asked for free MIRRORS should not be handed a free Chaotic
  // Chain without being told.
  assert.equal(chooseProtection([CHAIN], { protectionPricing: PROTECTION_PRICING.MIRROR }), null);
  assert.equal(chooseProtection([CHAIN], { protectionPricing: PROTECTION_PRICING.FREE }), null);
});

// ---------------------------------------------------------------------------
// where protecting starts
// ---------------------------------------------------------------------------

test('only free protections force a protect level', () => {
  // The coupling rule. While a protect has a price the solver's minimum answers a
  // real question — cost and count trade off and it balances them. Once it is
  // free the minimum is always "protect from the earliest level allowed", which
  // spends 59 mirrors on one hood, so the player's own policy has to stand in.
  assert.equal(forcedProtectLevel({ protectionPricing: PROTECTION_PRICING.FREE, protectAt: 7 }), 7);
  assert.equal(
    forcedProtectLevel({ protectionPricing: PROTECTION_PRICING.MIRROR, protectAt: 7 }),
    null
  );
  assert.equal(
    forcedProtectLevel({ protectionPricing: PROTECTION_PRICING.CHEAPEST, protectAt: 7 }),
    null
  );
  assert.equal(forcedProtectLevel({}), null);
});

test('a forced protect level must be a usable integer', () => {
  const free = PROTECTION_PRICING.FREE;
  assert.equal(forcedProtectLevel({ protectionPricing: free, protectAt: 7.4 }), 7);
  assert.equal(forcedProtectLevel({ protectionPricing: free, protectAt: '9' }), 9);
  assert.equal(forcedProtectLevel({ protectionPricing: free, protectAt: 0 }), null);
  assert.equal(forcedProtectLevel({ protectionPricing: free, protectAt: -3 }), null);
  assert.equal(forcedProtectLevel({ protectionPricing: free, protectAt: null }), null);
  assert.equal(forcedProtectLevel({ protectionPricing: free, protectAt: 'soon' }), null);
});

// `/api/enhance/calculate` responses, server-shaped, MEASURED rather than
// invented: an Acrobatic Hood in iron-cow mode with protections free, at each
// target the marginal-cost machinery asks about. Slicing one target's rows to
// stand in for a shorter programme would have been wrong in the direction that
// matters — a whole-programme cost to +8 is not a cost to +7 — and inventing them
// would have let the monotonicity test below pass on numbers no server produces.
const HOOD_TO_3 = [
  { protect_at: 2, total_cost: 636.93, protects: 1.08 },
  { protect_at: 3, total_cost: 738.33, protects: 0.0 },
];
const HOOD_TO_4 = [
  { protect_at: 2, total_cost: 1200.2, protects: 3.85 },
  { protect_at: 3, total_cost: 1437.81, protects: 1.33 },
  { protect_at: 4, total_cost: 1837.14, protects: 0.0 },
];
const HOOD_TO_7 = [
  { protect_at: 2, total_cost: 5657.94, protects: 32.23 },
  { protect_at: 3, total_cost: 6734.69, protects: 20.81 },
  { protect_at: 4, total_cost: 9594.31, protects: 11.29 },
  { protect_at: 5, total_cost: 14022.58, protects: 5.2 },
  { protect_at: 6, total_cost: 20443.68, protects: 1.65 },
  { protect_at: 7, total_cost: 27601.84, protects: 0.0 },
];
const HOOD_TO_8 = [
  { protect_at: 2, total_cost: 9618.75, protects: 59.29 },
  { protect_at: 3, total_cost: 11380.92, protects: 40.59 },
  { protect_at: 4, total_cost: 16250.08, protects: 24.39 },
  { protect_at: 5, total_cost: 24295.35, protects: 13.32 },
  { protect_at: 6, total_cost: 37423.55, protects: 6.06 },
  { protect_at: 7, total_cost: 56536.14, protects: 1.65 },
  { protect_at: 8, total_cost: 73344.02, protects: 0.0 },
];

test('pickProtectionRow minimises when no level is forced', () => {
  for (const nothing of [undefined, null, '', 'later']) {
    // `Number(null)` and `Number('')` are both 0, so an absent policy that was
    // not screened before the conversion would arrive as "protect from +0" and
    // clamp to the earliest level the chain allows — the same row minimising
    // happens to pick here, and therefore a bug that would hide until the day a
    // dearer row won. Every falsy spelling is asserted for that reason.
    const chosen = pickProtectionRow(HOOD_TO_8, { protectAt: nothing });
    assert.equal(chosen.protectAt, 2);
    assert.equal(chosen.totalCost, 9618.75);
    assert.equal(chosen.clamped, false);
    assert.equal(chosen.requestedProtectAt, null);
  }
});

test('an absent policy minimises even when the cheapest is not the first row', () => {
  // The case that makes the guard above visible. With protects PRICED the cheapest
  // row is somewhere in the middle, so "no policy" and "clamped to the lowest
  // level" are different rows and only one of them is right.
  const priced = [
    { protect_at: 2, total_cost: 1_491_753, protects: 59.29 },
    { protect_at: 6, total_cost: 188_989, protects: 6.06 },
    { protect_at: 8, total_cost: 73_344, protects: 0 },
  ];
  assert.equal(pickProtectionRow(priced, { protectAt: null }).protectAt, 8);
  assert.equal(pickProtectionRow(priced, { protectAt: 2 }).protectAt, 2);
});

test('pickProtectionRow takes the forced level, dear though it is', () => {
  // Six times the cost of the minimum — and one and a half mirrors instead of
  // fifty-nine. That trade IS the feature: the cheap figure was never available
  // to anybody whose stack of mirrors is finite.
  const chosen = pickProtectionRow(HOOD_TO_8, { protectAt: 7 });
  assert.equal(chosen.protectAt, 7);
  assert.equal(chosen.totalCost, 56536.14);
  assert.equal(chosen.protects, 1.65);
  assert.equal(chosen.clamped, false);
  assert.ok(chosen.totalCost > pickProtectionRow(HOOD_TO_8).totalCost * 5);
});

test('a forced level above the target clamps to "never protect"', () => {
  // Not an approximation but an identity. Attempts run from states 0 … target-1
  // and the Markov step is `dest = i - 1 if i >= protect_at else 0`, so the top
  // row — protect_at equal to the target — has no state that protects. Forcing +7
  // on a programme that stops at +5 means precisely that: nothing in it ever
  // reaches the level where a mirror would be spent.
  const chosen = pickProtectionRow(HOOD_TO_4, { protectAt: 7 });
  assert.equal(chosen.protectAt, 4);
  assert.equal(chosen.requestedProtectAt, 7);
  assert.equal(chosen.clamped, true);
  // And the identity is visible in the data: the top row spends nothing.
  assert.equal(chosen.protects, 0);
});

test('a forced level below the first row clamps up to it', () => {
  const chosen = pickProtectionRow(HOOD_TO_8, { protectAt: 1 });
  assert.equal(chosen.protectAt, 2);
  assert.equal(chosen.clamped, true);
});

test('a forced level keeps the marginal cost of a level positive', () => {
  // The invariant the clamping buys. Both sides of the difference are held at the
  // same policy, so reaching +8 cannot be cheaper than reaching +7 — and where the
  // clamp bites, both sides are "never protect", which is still one policy.
  const hi = pickProtectionRow(HOOD_TO_8, { protectAt: 7 });
  const lo = pickProtectionRow(HOOD_TO_7, { protectAt: 7 });
  const marginal = marginalCostFromTargets(hi.totalCost, lo.totalCost);
  assert.ok(marginal > 0);
  // 8.04 hours for the eighth level, against 1.10 with the solver left to
  // minimise. Pinned, because the whole point of the mode is that this figure is
  // seven times the one it replaces.
  assert.ok(Math.abs(marginal / 3600 - 8.04) < 0.01);
  // Protects are a difference of the same two programmes: 1.65 - 0.
  assert.ok(Math.abs(hi.protects - lo.protects - 1.65) < 0.01);

  // Below the protect point neither side protects, and the level still costs
  // something — the clamp must not collapse the difference to nothing.
  assert.ok(
    marginalCostFromTargets(
      pickProtectionRow(HOOD_TO_4, { protectAt: 7 }).totalCost,
      pickProtectionRow(HOOD_TO_3, { protectAt: 7 }).totalCost
    ) > 0
  );
});

test('pickProtectionRow refuses rows it cannot read', () => {
  assert.equal(pickProtectionRow([]), null);
  assert.equal(pickProtectionRow(null), null);
  // The case that actually occurs: `target = 1`, where the server's protection
  // loop is empty and no rows come back at all.
  assert.equal(pickProtectionRow([{ protect_at: 2 }]), null);
  assert.equal(pickProtectionRow([{ protect_at: 'x', total_cost: 5 }]), null);
  // A row with no `protects` field is still a usable cost; the count is unknown.
  const chosen = pickProtectionRow([{ protect_at: 2, total_cost: 100 }]);
  assert.equal(chosen.totalCost, 100);
  assert.equal(chosen.protects, null);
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
