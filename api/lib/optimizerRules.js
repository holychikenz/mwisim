// The optimiser's rules are Rust (rust/src/optimizer/). These hand them to the tools that are still JavaScript, under the names those
// use; each goes with its last caller.

import { call, ensureCatalog } from '../../shared/wasm.js';
import { actionDetailMap, combatMonsterDetailMap, enhancementLevelTotalMultiplierTable, itemDetailMap, labyrinthCrateDetailMap } from './data.js';

// What rust/src/optimizer/{target,candidates}.rs read.
ensureCatalog({ actionDetailMap, combatMonsterDetailMap, enhancementLevelTotalBonusMultiplierTable: enhancementLevelTotalMultiplierTable, itemDetailMap, labyrinthCrateDetailMap });

const constants = call('constants', { module: 'score' });
export const { ALL_REPORTED_METRICS, DEFAULT_INSENSITIVITY_EPSILON, DEFAULT_RANK_EPSILON, MAX_DERIVED_EPSILON, ONE_HOUR_NS } = constants;
export const COMPLETION_OBJECTIVES = new Set(constants.COMPLETION_OBJECTIVES);
export const { MAX_ROOM_LEVEL } = call('constants', { module: 'target' });
export const { DEFAULT_STEP, MAX_ENHANCEMENT_LEVEL } = call('constants', { module: 'candidates' });

export const coefficientOfVariation = (values) => call('score.coefficientOfVariation', { values });
export const noiseAwareEpsilons = (options) => call('score.noiseAwareEpsilons', { options });
export const objectiveSaturation = (objective, baselineValue) => call('score.objectiveSaturation', { objective, baselineValue });
export const computeDeltas = (metrics, baseline) => call('score.computeDeltas', { metrics, baseline });
export const pairedComparison = (candidateSamples, baselineSamples, options) => call('stats.pairedComparison', { candidateSamples, baselineSamples, options });

/** The caller's own entries, best first; only what the ranking reads goes over. */
export const rankResults = (results, options) => call('score.rankResults', {
  results: results.map(({ id, metrics, conditionCount, changedFromBaseline }, index) => ({ id, metrics, conditionCount, changedFromBaseline, index })),
  options,
}).map(({ index }) => results[index]);

export const insensitiveValues = (sweep, best, options) => {
  const entry = ({ value, metrics }) => ({ value, metrics });
  return call('score.insensitiveValues', { sweep: sweep.map(entry), best: entry(best), options });
};

export const buildCrateBuffs = (crates) => call('target.buildCrateBuffs', { crates });
export const buildLabUpgradeBuffs = (labUpgrades) => call('buffs.buildLabUpgradeBuffs', { labUpgrades });
export const buildExtraBuffs = (extra) => call('buffs.buildCommunityBuffs', { extra });
export const stripConsumables = (playerDTOs) => call('target.stripConsumables', { playerDTOs });
export const normaliseTarget = (body) => call('target.normaliseTarget', { body });
export const enumerateEquipment = (playerDTOs, options) => call('candidates.enumerateEquipment', { playerDTOs, options });
export const applyEnhancement = (playerDTOs, candidate) => call('candidates.applyEnhancement', { playerDTOs, candidate });

/** A request body, checked and read: who fights what, the buffs, costs, objective and fidelity. Throws a refusal (`status`, `extra`) for a bad one. */
export const setup = (body, subject = false) => call('tool.setup', { body, subject });
/** Whether a ranking by a `setup` counts a consumable as free only because it has no price; null when none can be. */
export const unpricedUnder = ({ objective, consumableCosts, consumableCostsKnown }) =>
  (consumableCostsKnown ? (hrid) => call('tool.countsAsFree', { options: { objective, consumableCosts, consumableCostsKnown }, hrid }) : null);
