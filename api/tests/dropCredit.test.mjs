// =============================================================================
// Drop credit — the consumables a run drops offset its consumable bill in every
// effective rate: the optimiser's in rust/src/optimizer/score.rs; here the
// equipment route's gating, and the UI's pricing layer, breakdown and bear preset.
//
// Run from api/:  npm test
// =============================================================================
import test from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';

import { MIN_CLOCK_DIVISOR, consumableClass, effectiveRatePerHour } from '../../ui/src/engine.js';
import { prepareEquipmentRun } from '../lib/tools/equipment.js';
import {
  BEAR_ZONE_ZEROED,
  buildDropCreditCosts,
  describeDropCredit,
  effectiveHint,
  revertPatch,
  summariseConsumableCost,
} from '../../ui/src/utils/consumableCosts.js';
import { formatNetSeconds } from '../../ui/src/utils/triggerOptimizer.js';

const { itemDetailMap } = await import('../lib/data.js');

/** One player, one hour, `kills` gummy bears (sugar 1 × 20-100, five gummies 0.5 × 1), 120 donuts eaten. */
const bear = (encounters, kills) => ({
  simulatedTime: 3600e9, encounters, manaUsed: { player1: 0 }, deaths: { '/monsters/gummy_bear': kills },
  numberOfPlayers: 1, difficultyTier: 0, dropRateMultiplier: { player1: 1 }, rareFindMultiplier: { player1: 1 },
  combatDropQuantity: { player1: 0 }, debuffOnLevelGap: { player1: 0 }, consumablesUsed: { player1: { '/items/donut': 120 } },
});
const COSTS = { '/items/donut': 30 }; // 120 donuts an hour: a 3600 s bill

test('the credit table rides beside a known bill — a cost table, or a party that slots nothing — never into a labyrinth', () => {
  const player = { hrid: 'player1', equipment: {}, abilities: [], food: [], drinks: [] };
  const eats = { ...player, drinks: [{ hrid: '/items/stamina_coffee', triggers: [] }] };
  const zone = { zoneHrid: '/actions/combat/gummy_bear', difficultyTier: 0 };
  const dropCreditCosts = { '/items/sugar': 2, '/items/wheat': -1, '/items/egg': null };
  const run = (players, extra) => prepareEquipmentRun({ players, zone, ...extra });
  assert.deepEqual(run([eats], { consumableCosts: COSTS, dropCreditCosts }).dropCreditCosts, { '/items/sugar': 2 });
  assert.equal(run([eats], { consumableCosts: COSTS }).dropCreditCosts, null);
  // Nothing to eat is a bill of zero, as the zone tab's "nothing consumed": credited, and the objective is costed.
  const alone = run([player], { dropCreditCosts });
  assert.deepEqual(alone.dropCreditCosts, { '/items/sugar': 2 });
  assert.equal(alone.objective, 'effectiveEncountersPerHour');
  // A slotted coffee with no price leaves the bill unknown: no credit, and raw throughput, as before.
  const unpriced = run([eats], { dropCreditCosts });
  assert.equal(unpriced.dropCreditCosts, null);
  assert.equal(unpriced.objective, 'encountersPerHour');
  assert.equal(run([player]).objective, 'encountersPerHour');
  assert.equal(prepareEquipmentRun({ players: [player], labyrinth: { labyrinthHrid: '/monsters/cyclops', roomLevel: 100 },
    consumableCosts: COSTS, dropCreditCosts }).dropCreditCosts, null);
});

// -----------------------------------------------------------------------------
// the UI's layer: the table, the zone results, the Costs page
// -----------------------------------------------------------------------------

/** Iron times for sugar, an apple gummy and a sword; the credit on unless `extra` says otherwise. */
const pricing = (itemCostOverrides = {}, extra = {}) => ({
  unit: 'seconds', expenseMode: 'ask', dropCredit: true, itemCostOverrides,
  fetchedPrices: {
    '/items/sugar': { ask: 2, bid: 2, vendor: 0 },
    '/items/apple_gummy': { ask: 60, bid: 60, vendor: 0 },
    '/items/cheese_sword': { ask: 900, bid: 900, vendor: 0 },
  },
  ...extra,
});
/** What summariseConsumableCost reads for drop credit: one hour, ten gummy bears, nothing eaten. */
const DROPS = bear(0, 10);
const summary = (p, drops = DROPS, creditCosts) =>
  summariseConsumableCost({ consumablesUsed: {}, hours: 1, pricing: p, players: ['player1'], drops, creditCosts });

test('the posted table: the consumable class at its times; nothing with the credit off or a coin source', () => {
  assert.deepEqual(buildDropCreditCosts(pricing()), { '/items/sugar': 2, '/items/apple_gummy': 60 }, 'a sword is no consumable');
  assert.equal(buildDropCreditCosts(pricing({}, { dropCredit: false })), null);
  assert.equal(buildDropCreditCosts(pricing({}, { unit: 'coins' })), null);
});

test('a zero override removes an item\'s credit, and the credit off leaves the summary exactly as before', () => {
  // 10 bears: 600 sugar × 2 s + 5 apple gummies × 60 s.
  assert.equal(summary(pricing()).creditSecondsPerHour, 1500);
  assert.equal(summary(pricing()).netSecondsPerHour, -1500);
  assert.equal(summary(pricing({ '/items/sugar': 0 })).creditSecondsPerHour, 300);
  const before = summary(pricing(), null);
  assert.deepEqual(summary(pricing({}, { dropCredit: false })), before);
  assert.equal('netSecondsPerHour' in before, false);
});

test('the zone results report the credit itself too, say when the floor binds, and take a table built once', () => {
  // 600 sugar at 20 s + 5 apple gummies at 60 s = 12300 s of credit; nothing eaten, so the net stops at the floor.
  const floored = summary(pricing({ '/items/sugar': 20 }));
  assert.equal(floored.creditSecondsPerHour, 12300);
  assert.equal(floored.netSecondsPerHour, (MIN_CLOCK_DIVISOR - 1) * 3600);
  assert.equal(floored.creditFloored, true);
  assert.equal('creditFloored' in summary(pricing()), false);
  // All Zones builds the table once per pricing and passes it in: the table given is the one used.
  assert.deepEqual(summary(pricing(), DROPS, buildDropCreditCosts(pricing())), summary(pricing()));
  assert.equal(summary(pricing(), DROPS, { '/items/sugar': 1 }).creditSecondsPerHour, 600);
  assert.deepEqual(summary(pricing(), DROPS, null), summary(pricing(), null));
});

test('the breakdown says when the floor binds, and the hint under an effective rate follows the net', () => {
  assert.equal(formatNetSeconds(1200, 900, 300), '20 min eaten − 15 min of drops = 5 min net');
  assert.equal(formatNetSeconds(0, 12300, -3240, true), '0s eaten − 3.4 h of drops = −54 min net (capped: effective ≤ 10× raw)');
  // Without credit the hint is what it always was; with it, the net's.
  assert.equal(effectiveHint({ nothingConsumed: true, timeShare: 0 }), 'nothing consumed');
  assert.equal(effectiveHint({ nothingConsumed: false, timeShare: 0.44 }), '44% of time cooking');
  assert.equal(effectiveHint(summary(pricing())), 'drops outweigh the cooking');
  assert.equal(effectiveHint(summary(pricing({ '/items/sugar': 0, '/items/apple_gummy': 0 }))), 'nothing consumed');
  assert.equal(effectiveHint({ nothingConsumed: false, timeShare: 0.5, netSecondsPerHour: 1800 }), '33% of time cooking, net of drops');
  assert.equal(effectiveHint({ nothingConsumed: false, timeShare: 0.5, netSecondsPerHour: 0 }), '0% of time cooking, net of drops', 'credit exactly cancels the bill');
  assert.equal(effectiveHint(summary(pricing({ '/items/sugar': 20 }))), 'capped: effective ≤ 10× raw');
});

test('the Costs page lists what one character is expected to receive, consumables only, most credit first', () => {
  const rows = describeDropCredit(DROPS, pricing(), 'player1');
  assert.ok(rows.every((row) => consumableClass().has(row.hrid)));
  assert.equal(rows[0].hrid, '/items/sugar');
  assert.equal(rows[0].creditPerHour, 1200);
  assert.equal(rows.find((row) => row.hrid === '/items/apple_gummy').creditPerHour, 300);
});

test('Revert puts back only what is still the preset\'s 0: a later edit wins, then nothing is left to revert', () => {
  const undo = { '/items/sugar': null, '/items/gummy': 12, '/items/apple_gummy': null, '/items/orange_gummy': 5 };
  // Since the preset: gummy edited to 7, orange's override removed.
  assert.deepEqual(revertPatch(undo, { '/items/sugar': 0, '/items/gummy': 7, '/items/apple_gummy': 0 }),
    { '/items/sugar': null, '/items/apple_gummy': null });
  assert.deepEqual(revertPatch(undo, {}), {});
  assert.deepEqual(revertPatch(null, { '/items/sugar': 0 }), {});
});

test('the bear preset zeroes sugar and the low gummies, real consumables all, and keeps the useful ones', () => {
  assert.deepEqual(BEAR_ZONE_ZEROED, ['/items/sugar', '/items/gummy', '/items/apple_gummy', '/items/orange_gummy']);
  for (const hrid of BEAR_ZONE_ZEROED) assert.ok(consumableClass().has(hrid), hrid);
  for (const kept of ['plum', 'peach', 'dragon_fruit', 'star_fruit']) {
    assert.ok(itemDetailMap[`/items/${kept}_gummy`], kept);
    assert.equal(BEAR_ZONE_ZEROED.includes(`/items/${kept}_gummy`), false);
  }
});

// The game's own dump lives in the sibling cowstuff repo (found from any ancestor,
// so a worktree works too); skipped where that is not checked out.
let DUMP = null;
for (let dir = dirname(new URL(import.meta.url).pathname); dir !== dirname(dir) && !DUMP; dir = dirname(dir)) {
  const candidate = join(dir, 'cowstuff', 'milkyway_client_info.json');
  if (existsSync(candidate)) DUMP = candidate;
}

test('the bear preset names items the game dump has', { skip: DUMP ? false : 'cowstuff/milkyway_client_info.json not found' }, () => {
  const items = JSON.parse(readFileSync(DUMP, 'utf8')).itemDetailMap;
  for (const hrid of BEAR_ZONE_ZEROED) assert.ok(items[hrid], `${hrid} missing from the dump`);
});
