// csim's rules in Rust (rust/src/api.rs), for the page. main.jsx awaits the wasm before anything that imports this.
import { dropInputs } from '../../shared/twinEngine.js';
import { call, ensureCatalog } from '../../shared/wasm.js';
// The bundled snapshot useGameData reads too: what drops what, and what drop credit counts.
import actionDetailMap from '../../src/combatsimulator/data/actionDetailMap.json';
import combatMonsterDetailMap from '../../src/combatsimulator/data/combatMonsterDetailMap.json';
import itemDetailMap from '../../src/combatsimulator/data/itemDetailMap.json';

/** A call that reads game data in Rust. Handing it over takes some 30 ms, so not before something asks. */
const callWithData = (fn, args) => {
  ensureCatalog({ actionDetailMap, combatMonsterDetailMap, itemDetailMap });
  return call(fn, { ...args, catalog: true });
};

export const { DEFAULT_SUPPLIES, LAB_MONSTERS, LAB_SKILLS, MAX_FLOOR, TORCH_PRESERVE } = call('constants', { module: 'labyrinth' });
/** The deepest floor whose every room is at or under `level` (0: none). */
export const floorCleared = (level) => call('lab.floorCleared', { level });

/** The seals on offer, `{ value: item hrid, label }`, in display order. */
export const { SEAL_OPTIONS } = call('constants', { module: 'personalBuffs' });
/** Finished buffs for a list of seal hrids; one it does not know is skipped. */
export const resolveSealBuffs = (hrids) => call('buffs.resolveSealBuffs', { hrids });
const { MONSTER_ABILITIES } = call('constants', { module: 'abilities' });
/** Monster-only abilities have no book. */
export const isPlayerAbility = (hrid) => !MONSTER_ABILITIES.includes(hrid);

// A dungeon as runs, a zone as repeats (rust/src/dungeon_runs.rs): the header fields' limits, and what a typed value becomes.
export const { MAX_DUNGEON_RUNS, MAX_DURATION_HOURS, MAX_RUN_HOURS, MAX_ZONE_WORKERS, MIN_DURATION_HOURS, MIN_RUN_HOURS, ONE_HOUR_NS } = call('constants', { module: 'dungeonRuns' });
export const clampDuration = (value) => call('dungeon.clampDuration', { value });
export const clampRunCount = (value) => call('dungeon.clampRunCount', { value });
export const clampRunHours = (value) => call('dungeon.clampRunHours', { value });
export const clampZoneWorkers = (value) => call('dungeon.clampZoneWorkers', { value });

// When an enhancement level pays for itself (rust/src/roi.rs).
export const { MIRROR_OF_PROTECTION, PROTECTION_PRICING } = call('constants', { module: 'enhancementRoi' });
/** The protection to cost against, of `[{ hrid, effective }]`, under `{ protectionPricing }`; null when there is none. */
export const chooseProtection = (candidates, options) => call('roi.chooseProtection', { candidates, options });
/** The level `{ protectionPricing, protectAt }` forces protecting from, or null: the solver minimises. */
export const forcedProtectLevel = (options) => call('roi.forcedProtectLevel', { options });
/** The row of an enhance answer to believe under `{ protectAt }`: `{ protectAt, totalCost, protects, requestedProtectAt, clamped }` or null. */
export const pickProtectionRow = (rows, options) => call('roi.pickProtectionRow', { rows, options });
/** Combat hours before `{ costSeconds, baselineRate, gainPerHour }` repays itself; null for never. */
export const breakEvenHours = (options) => call('roi.breakEvenHours', { options });
/** Enhancing hours per unit of an objective that is no rate, of `{ costSeconds, gainPerLevel }`; null for never. */
export const enhancingHoursPerUnit = (options) => call('roi.enhancingHoursPerUnit', { options });
/** Seconds for one more level, from the costs of two whole programmes; null when either is unknown. */
export const marginalCostFromTargets = (costToTarget, costToCurrent) => call('roi.marginalCostFromTargets', { costToTarget, costToCurrent });

// What food and drink cost, and what that does to a rate (rust/src/costs.rs).
export const { MIN_CLOCK_DIVISOR } = call('constants', { module: 'consumableCost' });
let classHrids;
/** Every item drop credit may count: food, drink, and what cooking and brewing take. */
export const consumableClass = () => (classHrids ??= new Set(callWithData('costs.consumableClassHrids')));
/** What each run's eating costs per hour of its `hours`, and its `rates` on the real clock; with `drops` and `creditCosts`, also `net` of each member's own drops. */
export const partyBills = (runs, costs, creditCosts) =>
  (creditCosts ? callWithData : call)('costs.partyBills', { costs, creditCosts, runs: runs.map(({ drops, ...run }) => ({ ...run, ...(drops && { drops: dropInputs(drops) }) })) });
export const effectiveRatePerHour = (ratePerHour, consumableSecondsPerHour) => call('costs.effectiveRatePerHour', { ratePerHour, consumableSecondsPerHour });
export const effectiveNetRatePerHour = (ratePerHour, netSecondsPerHour) => call('costs.effectiveNetRatePerHour', { ratePerHour, netSecondsPerHour });
export const consumableTimeShare = (consumableSecondsPerHour) => call('costs.consumableTimeShare', { consumableSecondsPerHour });

/** What one player is expected to receive from a run (a SimResult or a sweep's row), most valuable to a vendor first: `[{ itemHrid, name, amount, sellPrice }]`. */
export const expectedDrops = (run, playerHrid) => callWithData('drops.calculateExpectedDrops', { simResult: dropInputs(run), playerHrid });
/** For each run, how many of each of `itemHrids` the player is expected to receive: one call for a whole sweep. */
export const expectedAmounts = (runs, playerHrid, itemHrids) => callWithData('drops.expectedAmounts', { runs: runs.map(dropInputs), playerHrid, itemHrids });
/** The same with `perHour`. */
export const dropsPerHour = (run, playerHrid) => call('drops.calculateDropsPerHour', { drops: expectedDrops(run, playerHrid), simulatedTimeNs: run.simulatedTime });
