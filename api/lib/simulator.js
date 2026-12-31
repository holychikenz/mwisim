// =============================================================================
// simulator — csim's simulations and data files for a Node caller.
//
// Kept at this path for SCLIRoster: optimizer/src/csim.js names it, and its
// sim/engine.js and sim/worker.js import runGuildTrialSimulation and loadGameData.
// Those two can go once SCLIRoster calls csim's Rust itself (rust/src/lib.rs `run`
// with `reply: "summaries"`) and reads the data folder. runSimulation and getZones
// are for api/cli.js, and go when that is Rust.
// =============================================================================

import { fileURLToPath } from 'url';
import { dirname, join } from 'path';
import { readFileSync } from 'fs';

const __filename = fileURLToPath(import.meta.url);
const __dirname = dirname(__filename);

// Path to the simulation source files
const SRC_PATH = join(__dirname, '../../src/combatsimulator');

const { aggregateTrialResults } = await import('../../shared/guildTrialStats.js');
const { call } = await import('../../shared/wasm.js');
const { runTrialIterations } = await import('../../shared/guildTrialRuns.js');
const { getTwinBackend, runTwin, twinZoneRequest } = await import('../../shared/twinEngine.js');
// CSIM_ENGINE (native|wasm; unset: native if built, else wasm) picks the Rust twin backend,
// on the first simulation, not at import: importing this module spawns and loads nothing.
const { selectTwinFromEnv } = await import('./twin/index.mjs');

/**
 * Build extra buffs based on options
 *
 * Exported so the trigger optimiser (api/lib/triggerSearch/) resolves `extra`
 * to buffs exactly once, up front, and hands the resulting array to every
 * candidate simulation — rather than re-deriving it per run, or worse, deriving
 * it differently and scoring candidates against a subtly different build.
 */
export const buildExtraBuffs = (extra) => call('buffs.buildCommunityBuffs', { extra });

/**
 * Run a combat simulation (main thread)
 *
 * With `maxRuns` (a dungeon only), the dungeon is simulated as that many runs,
 * each failed if still going after `maxRunDurationNs` (default 3 h), in
 * batches merged by the twin (rust/src/dungeon_runs.rs), and the idle between
 * runs is added once, to the merged total. Progress, if asked for (runs mode
 * only), is reported after each batch as { type: 'progress', progress }.
 */
export async function runSimulation({ players, zone, simulationTimeLimit, extra = {}, guildBuffs = [], maxRuns, maxRunDurationNs }, onProgress = null) {
  const limits = call('dungeon.runLimits', { maxRuns, maxRunDurationNs, simulationTimeLimit });
  // Guild SHRINE buffs are permanent character buffs and apply to every fight,
  // not just guild trials — mirrors the same concat in ui/src/workers/simWorker.js. Guild
  // BUILDING buffs are excluded here: those are trial-only.
  const partyBuffs = buildExtraBuffs(extra).concat(guildBuffs);

  await selectTwinFromEnv();
  return runTwin(getTwinBackend(), twinZoneRequest({ players, partyBuffs, zone, ...limits }),
    limits.totalRuns && onProgress ? (progress) => onProgress({ type: 'progress', progress }) : undefined);
}

/**
 * Run a guild-trial simulation headlessly (main thread, no worker).
 *
 * @param {object} args
 *   players[]        - player DTOs
 *   trialHrid        - e.g. "/guild_combat/badger"
 *   startTier        - default 100
 *   participantCount - default players.length; drives monster HP/speed/haste scaling
 *   iterations       - default 100
 *   trialOptions     - { bonusHpRegenRatio?, bonusMpRegenRatio?, enemyScale? }
 *                      enemyScale (default 1, clamped 0.05..5): debug knob that
 *                      scales the monsters' effective level (tier × scale);
 *                      ladder/rewards/reporting still use the true tier.
 *   guildBuffs[]     - guild shrine buff objects (applied as player extraBuffs)
 *   extra            - community/seal buff flags (see buildExtraBuffs)
 *   aggregateOptions - { buildersHallBonus?, treasuryBonus? } for reward calc
 * @returns { aggregate, summaries }
 */
export async function runGuildTrialSimulation({
  players: playersData,
  trialHrid,
  startTier,
  participantCount,
  iterations = 100,
  trialOptions = {},
  guildBuffs = [],
  extra = {},
  aggregateOptions = {},
} = {}) {
  // 0 used to return an all-zero aggregate here while the browser ran 1000.
  if (!Number.isInteger(iterations) || iterations <= 0) {
    throw new RangeError(`iterations must be a positive integer, got ${iterations}`);
  }
  await selectTwinFromEnv(); // runTrialIterations reads the registered backend
  const summaries = await runTrialIterations({
    players: playersData,
    // Same contract as the browser worker: party-wide buffs plus each member's
    // own shrine/seal buffs, which callers keep on the DTOs.
    partyBuffs: buildExtraBuffs(extra).concat(guildBuffs),
    trialHrid,
    startTier,
    participantCount,
    trialOptions,
    iterations,
  });

  const aggregate = aggregateTrialResults(summaries, { startTier, ...aggregateOptions });
  return { aggregate, summaries };
}

/**
 * Load game data from JSON files
 */
export function loadGameData(dataName) {
  const validDataFiles = [
    'abilityDetailMap',
    'abilitySlotsLevelRequirementList',
    'achievementDetailMap',
    'achievementTierDetailMap',
    'actionDetailMap',
    'combatMonsterDetailMap',
    'combatStyleDetailMap',
    'combatTriggerComparatorDetailMap',
    'combatTriggerConditionDetailMap',
    'combatTriggerDependencyDetailMap',
    'damageTypeDetailMap',
    'enhancementLevelTotalBonusMultiplierTable',
    'guildTrialDetailMap',
    'houseRoomDetailMap',
    'itemDetailMap',
    'openableLootDropMap'
  ];

  if (!validDataFiles.includes(dataName)) {
    throw new Error(`Invalid data file: ${dataName}`);
  }

  const filePath = join(SRC_PATH, 'data', `${dataName}.json`);
  const data = JSON.parse(readFileSync(filePath, 'utf-8'));
  return data;
}

/**
 * Get list of available zones from actionDetailMap
 */
export function getZones() {
  const actionDetailMap = loadGameData('actionDetailMap');
  const zones = [];

  for (const [hrid, action] of Object.entries(actionDetailMap)) {
    if (action.type === '/action_types/combat' && action.combatZoneInfo) {
      zones.push({
        hrid: hrid,
        name: action.name,
        isDungeon: action.combatZoneInfo.isDungeon || false,
        maxDifficulty: action.maxDifficulty ?? 5,
        combatLevel: action.levelRequirement?.level || 1
      });
    }
  }

  return zones.sort((a, b) => a.combatLevel - b.combatLevel);
}
