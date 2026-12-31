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

export const { MAX_ROOM_LEVEL } = call('constants', { module: 'target' });
const { DEFAULT_SCAN, DEFAULT_SEED_BASE } = call('constants', { module: 'scan' });
export { DEFAULT_SEED_BASE };

export const buildCrateBuffs = (crates) => call('target.buildCrateBuffs', { crates });
export const buildLabUpgradeBuffs = (labUpgrades) => call('buffs.buildLabUpgradeBuffs', { labUpgrades });
export const buildExtraBuffs = (extra) => call('buffs.buildCommunityBuffs', { extra });
export const stripConsumables = (playerDTOs) => call('target.stripConsumables', { playerDTOs });
export const normaliseTarget = (body) => call('target.normaliseTarget', { body });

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
