// The optimiser's rules are Rust (rust/src/optimizer/). These hand them to the tools that are still JavaScript, under the names those
// use; each goes with its last caller.

import { call, ensureCatalog, loadData } from '../../shared/wasm.js';
import levelExperienceTable from '../../src/combatsimulator/data/levelExperienceTable.json';
import gameData from '../../ui/src/workers/gameData.js';
import { stepSearch } from '../../ui/src/workers/searchLoop.js';
import { abilityDetailMap, abilitySlotsLevelRequirementList, actionDetailMap, combatMonsterDetailMap, combatTriggerComparatorDetailMap, combatTriggerConditionDetailMap,
  combatTriggerDependencyDetailMap, enhancementLevelTotalMultiplierTable, itemDetailMap, labyrinthCrateDetailMap } from './data.js';
import { AbortError } from './triggerSearch/poolCore.js';

// What rust/src/optimizer reads, its own tools too (ui/src/workers/optimizerHost.js loads this module before any runs).
ensureCatalog({ abilityDetailMap, abilitySlotsLevelRequirementList, actionDetailMap, combatMonsterDetailMap, combatTriggerComparatorDetailMap, combatTriggerConditionDetailMap,
  combatTriggerDependencyDetailMap, enhancementLevelTotalBonusMultiplierTable: enhancementLevelTotalMultiplierTable, itemDetailMap, labyrinthCrateDetailMap, levelExperienceTable });

loadData(gameData); // trigger bounds build the players and monsters

const constants = call('constants', { module: 'score' });
export const { DEFAULT_INSENSITIVITY_EPSILON, DEFAULT_RANK_EPSILON, MAX_DERIVED_EPSILON, ONE_HOUR_NS } = constants;
export const COMPLETION_OBJECTIVES = new Set(constants.COMPLETION_OBJECTIVES);
export const { MAX_ROOM_LEVEL } = call('constants', { module: 'target' });
export const { DEFAULT_SCAN, DEFAULT_SEED_BASE } = call('constants', { module: 'scan' });

export const coefficientOfVariation = (values) => call('score.coefficientOfVariation', { values });
export const noiseAwareEpsilons = (options) => call('score.noiseAwareEpsilons', { options });
export const objectiveSaturation = (objective, baselineValue) => call('score.objectiveSaturation', { objective, baselineValue });
export const computeDeltas = (metrics, baseline) => call('score.computeDeltas', { metrics, baseline });

/** The caller's own entries, best first; only what the ranking reads goes over. */
export const rankResults = (results, options) => call('score.rankResults', {
  results: results.map(({ id, metrics, conditionCount, changedFromBaseline }, index) => ({ id, metrics, conditionCount, changedFromBaseline, index })),
  options,
}).map(({ index }) => results[index]);

export const insensitiveValues = (sweep, best, options) => {
  const entry = ({ value, metrics }) => ({ value, metrics });
  return call('score.insensitiveValues', { sweep: sweep.map(entry), best: entry(best), options });
};

export const gridFor = (param, options) => call('grids.gridFor', { param, options });
export const coarseGridSize = (params) => call('grids.coarseGridSize', { params });
export const enumerateTriggers = (playerDTOs, options) => call('params.enumerateTriggers', { playerDTOs, options });
export const collectSearchParams = (playerDTOs, selection, bounds, options) => call('params.collectSearchParams', { playerDTOs, selection, bounds, options });
export const applyValues = (playerDTOs, params, values) => call('params.applyValues', { playerDTOs, params, values });
export const countConditions = (playerDTOs) => call('params.countConditions', { playerDTOs });
export const readValues = (playerDTOs, params) => call('params.readValues', { playerDTOs, params });
export const deriveBounds = (options) => call('bounds.deriveBounds', { options });

export const buildCrateBuffs = (crates) => call('target.buildCrateBuffs', { crates });
export const buildLabUpgradeBuffs = (labUpgrades) => call('buffs.buildLabUpgradeBuffs', { labUpgrades });
export const buildExtraBuffs = (extra) => call('buffs.buildCommunityBuffs', { extra });
export const stripConsumables = (playerDTOs) => call('target.stripConsumables', { playerDTOs });
export const normaliseTarget = (body) => call('target.normaliseTarget', { body });

/** A request body, checked and read: who fights what, the buffs, costs, objective and fidelity. Throws a refusal (`status`, `extra`) for a bad one. */
export const setup = (body) => call('tool.setup', { body });

/**
 * Whole alternatives ranked against one baseline on shared seeds (rust/src/optimizer/scan.rs rank): the rows are `candidates`, best
 * first, with what each gained. Their ids must not contain '#'. The players stay here, and `applyCandidate(playerDTOs, row)` makes a
 * row's; Rust says only which row to run on which seed.
 */
export async function rankCandidates({ playerDTOs, candidates, evaluate, applyCandidate, objective, hours = DEFAULT_SCAN.hours, replicates = DEFAULT_SCAN.replicates,
  alpha = DEFAULT_SCAN.alpha, seedBase = DEFAULT_SEED_BASE, signal, onProgress, cancelMessage = '' }) {
  const rows = new Map(candidates.map((row) => [row.id, row]));
  const parties = new Map([['baseline', playerDTOs], ...candidates.map((row) => [row.id, applyCandidate(playerDTOs, row)])]);
  const { handle } = call('search.start', { rank: { ids: [...rows.keys()], objective, hours, replicates, alpha, seedBase, cancelled: cancelMessage } });
  let last;
  await stepSearch(handle, {
    signal,
    evaluate: (jobs) => evaluate(jobs.map(({ id, simulationTimeLimit, seed }) => ({ id, playerDTOs: parties.get(id.split('#')[0]), simulationTimeLimit, seed })), { stage: 'scan' }),
    send: ({ type, ...frame }) => (type === 'progress' ? onProgress?.(frame) : (last = { type, ...frame })),
  });
  if (last.type === 'cancelled') throw new AbortError(last.error);
  if (last.type === 'error') throw new Error(last.error);
  return { ...last.result, rows: last.result.rows.map((row) => ({ ...rows.get(row.id), ...row })) };
}
