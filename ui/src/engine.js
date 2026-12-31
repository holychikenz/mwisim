// csim's rules in Rust (rust/src/api.rs), for the page. main.jsx awaits the wasm before anything that imports this.
import { dropInputs } from '../../shared/twinEngine.js';
import { call, ensureCatalog } from '../../shared/wasm.js';
// The bundled snapshot useGameData reads too: what drops what, and what drop credit counts.
import actionDetailMap from '../../src/combatsimulator/data/actionDetailMap.json';
import combatMonsterDetailMap from '../../src/combatsimulator/data/combatMonsterDetailMap.json';
import itemDetailMap from '../../src/combatsimulator/data/itemDetailMap.json';

ensureCatalog({ actionDetailMap, combatMonsterDetailMap, itemDetailMap });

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

// What food and drink cost, and what that does to a rate (rust/src/costs.rs).
export const { MIN_CLOCK_DIVISOR } = call('constants', { module: 'consumableCost' });
/** Every item drop credit may count: food, drink, and what cooking and brewing take. */
export const CONSUMABLE_CLASS = new Set(call('costs.consumableClassHrids', { catalog: true }));
/** What each run's eating costs per hour of its `hours`, and its `rates` on the real clock; with `drops` and `creditCosts`, also `net` of each member's own drops. */
export const partyBills = (runs, costs, creditCosts) =>
  call('costs.partyBills', { costs, creditCosts, runs: runs.map(({ drops, ...run }) => ({ ...run, ...(drops && { drops: dropInputs(drops) }) })) });
export const effectiveRatePerHour = (ratePerHour, consumableSecondsPerHour) => call('costs.effectiveRatePerHour', { ratePerHour, consumableSecondsPerHour });
export const effectiveNetRatePerHour = (ratePerHour, netSecondsPerHour) => call('costs.effectiveNetRatePerHour', { ratePerHour, netSecondsPerHour });
export const consumableTimeShare = (consumableSecondsPerHour) => call('costs.consumableTimeShare', { consumableSecondsPerHour });

/** What one player is expected to receive from a run (a SimResult or a sweep's row), most valuable to a vendor first: `[{ itemHrid, name, amount, sellPrice }]`. */
export const expectedDrops = (run, playerHrid) => call('drops.calculateExpectedDrops', { simResult: dropInputs(run), playerHrid, catalog: true });
/** The same with `perHour`. */
export const dropsPerHour = (run, playerHrid) => call('drops.calculateDropsPerHour', { drops: expectedDrops(run, playerHrid), simulatedTimeNs: run.simulatedTime });
