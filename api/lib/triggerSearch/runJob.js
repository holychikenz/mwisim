// =============================================================================
// runJob — one optimiser pool job, the same in every pool: seed Math.random,
// simulate on the Rust twin backend, score in the worker. Run by
// api/lib/triggerSearch/poolWorker.js (worker_threads) and
// ui/src/workers/optimizerSim.js (browser Web Workers). Why the seed and the
// in-worker scoring: see poolWorker.js.
// =============================================================================

// Static, as in score.js: the bundler may put these in one chunk, and a chunk whose top-level await waits for itself hangs (tools/checkChunks.mjs).
import { installSeededRandom } from './rng.js';
import { scoreSimResult } from './score.js';
import { runTwin, twinRunRequest } from '../../../shared/twinEngine.js';

/**
 * Exactly one of `zoneConfig` / `labyrinthConfig` is set; the route guarantees
 * it (api/lib/target.js normaliseTarget). The request builders apply zone/crate
 * buffs and the per-player extraBuffs tail: the candidate DTOs are deep clones
 * of the baseline (triggerSearch/params.js applyValues), so each still carries
 * its own shrines and seals. The lab-shop upgrades arrive folded into
 * extraBuffs by the route (target.js targetExtraBuffs).
 */
function twinRun(twin, { playersData: players, zoneConfig: zone, labyrinthConfig, extraBuffs: partyBuffs, simulationTimeLimit }) {
  const labyrinth = labyrinthConfig && { ...labyrinthConfig, crates: labyrinthConfig.crates || [] };
  // 'summary': scoreSimResult only totals the damage, so the per-value histogram is not asked for.
  return runTwin(twin, twinRunRequest({ players, partyBuffs, zone, labyrinth, simulationTimeLimit, attackDetail: 'summary' }));
}

/** One pool job, seeded and scored, on the twin backend `twin` ({ run }); one with `call` too (twinWasm.js) also scores it. */
export async function runJob(job, twin) {
  // Reinstalled per run: a fresh generator from the same seed gives every
  // candidate in a sweep the identical random stream, which is the whole point.
  const restoreRandom = installSeededRandom(job.seed);
  try {
    const simResult = await twinRun(twin, job);
    return { metrics: scoreSimResult(simResult, { consumableCosts: job.consumableCosts, dropCreditCosts: job.dropCreditCosts }, twin.call ? twin : undefined) };
  } finally {
    restoreRandom();
  }
}
