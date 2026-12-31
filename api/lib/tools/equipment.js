// =============================================================================
// equipment — the equipment enhancement scan tool (optimizerTool.js)
//
// Sibling of triggers.js and deliberately shaped like it: a cheap
// synchronous preview so the user sees the bill first, and an SSE run so a job
// measured in thousands of simulated hours can report progress and be cancelled
// by closing the socket. The worker pool, the seeded RNG, the scoring and the
// consumable-cost handling are all the trigger optimiser's, imported rather than
// copied — none of that machinery ever knew what a trigger was.
//
// The one thing that differs in kind: this route does not narrow. A search
// returns a winner; this returns the whole table, because "which slot is worth
// the next level" is a question about every slot at once.
// =============================================================================

import { Refusal, evaluatorArgs } from '../optimizerTool.js';
import { applyEnhancement, DEFAULT_STEP, enumerateEquipment, MAX_ENHANCEMENT_LEVEL, setup } from '../optimizerRules.js';
import { DEFAULT_SEED_BASE, estimateWorkload, scanEquipment } from '../equipmentScan/scan.js';

/** Guard rail on user-supplied configuration. */
const MAX_CANDIDATES = 40;

/** The step is the scan's own: at least one, and never past the cap, where the engine's stats are NaN. */
function sanitiseStep(value) {
  const parsed = Math.floor(Number(value));
  return Number.isFinite(parsed) && parsed >= 1 ? Math.min(MAX_ENHANCEMENT_LEVEL, parsed) : DEFAULT_STEP;
}

/**
 * Shared setup for both routes. Exported for the tests only, as
 * prepareEquipmentRun: the objective chosen here is the decision under test,
 * and the router offers no way to observe it short of running a scan.
 */
function prepare(body) {
  const base = setup(body);
  const scan = { ...base.scan, step: sanitiseStep(body.scan?.step) };
  // Of the players as simulated: a pouch in a labyrinth, where there are no drinks, is measured at zero, not skipped.
  const equipment = enumerateEquipment(base.simPlayers, { step: scan.step });
  // An explicit selection is a list of row ids ("0:/equipment_types/head"). Absent, everything scannable is scanned.
  const requested = Array.isArray(body.selection) ? new Set(body.selection.map(String)) : null;
  const candidates = equipment.filter((row) => row.scannable && (!requested || requested.has(row.id))).slice(0, MAX_CANDIDATES);
  return { ...base, scan, equipment, candidates, skipped: equipment.filter((row) => !row.scannable) };
}

export default {
  path: 'optimize-equipment',

  /** Which slots can be probed, which cannot and why, and what it will cost. */
  preview(body) {
    const { scan, target, reportedMetrics, equipment, candidates, skipped, consumableCosts, consumableCostsKnown, objective } = prepare(body);
    return {
      objective,
      // Echoed back clamped and validated: the panel shows the room level and
      // crates actually in force, not the ones it hoped it sent.
      target,
      reportedMetrics,
      consumableCostsKnown,
      pricedConsumables: consumableCosts ? Object.keys(consumableCosts) : [],
      maxEnhancementLevel: MAX_ENHANCEMENT_LEVEL,
      equipment,
      candidates,
      skipped,
      scan,
      workload: estimateWorkload(candidates.length, scan),
    };
  },

  /** The scan, streaming progress. */
  plan(body) {
    const prepared = prepare(body);
    if (prepared.candidates.length === 0) {
      throw new Refusal('No equipment in the selection can be enhanced further', { skipped: prepared.skipped });
    }
    const echo = {
      target: prepared.target,
      reportedMetrics: prepared.reportedMetrics,
      consumableCostsKnown: prepared.consumableCostsKnown,
    };
    return {
      start: { scan: prepared.scan, objective: prepared.objective, ...echo, candidates: prepared.candidates,
        skipped: prepared.skipped, workload: estimateWorkload(prepared.candidates.length, prepared.scan) },
      evaluator: evaluatorArgs(prepared, 'Equipment scan cancelled'),
      async run({ evaluate, signal, onProgress }) {
        const result = await scanEquipment({
          // Stripped for a labyrinth target, so the baseline is the build the game
          // would actually let the player walk in with.
          playerDTOs: prepared.simPlayers,
          candidates: prepared.candidates,
          evaluate,
          applyCandidate: applyEnhancement,
          objective: prepared.objective,
          hours: prepared.scan.hours,
          replicates: prepared.scan.replicates,
          alpha: prepared.scan.alpha,
          seedBase: Number(body.seedBase) || DEFAULT_SEED_BASE,
          signal,
          onProgress,
        });
        return { ...result, skipped: prepared.skipped, ...echo,
          pricedConsumables: prepared.consumableCosts ? Object.keys(prepared.consumableCosts) : [] };
      },
    };
  },
};

export { prepare as prepareEquipmentRun };
