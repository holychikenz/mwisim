// =============================================================================
// labyrinth-target tests
//
// Run from api/:  npm test
//
// The optimisers gained a second kind of fight. Most of the machinery did not
// need to know — the pool, the funnel, the paired statistics and the ranking are
// all indifferent to what is being simulated — so these tests concentrate on the
// places where the two kinds genuinely differ, and on the one place where
// getting it wrong would be invisible:
//
//   * target      — rust/src/optimizer/target.rs
//   * scoring     — rust/src/optimizer/score.rs
//   * saturation  — clear rate is bounded at BOTH ends, and a run pinned against
//                   either can only report ties. This is the invisible one: a
//                   saturated table looks exactly like a measured table of
//                   indistinguishable slots, and the two want opposite advice.
//   * bounds      — one room-scaled monster, not a spawn enumeration
//
// No worker threads and no simulations here: everything below is either a pure
// function or driven by a synthetic evaluator, as the sibling suites are.
// =============================================================================

import test from 'node:test';
import assert from 'node:assert/strict';

import { normaliseTarget } from '../lib/optimizerRules.js';
import { deriveBounds, deriveLabyrinthEnemyBounds } from '../lib/triggerSearch/bounds.js';
import {
  LABYRINTH_CONSUMABLE_REASON,
  collectSearchParams,
  enumerateTriggers,
} from '../lib/triggerSearch/params.js';
import { scanEquipment } from '../lib/equipmentScan/scan.js';

const CYCLOPS = '/monsters/cyclops';

// -- saturation --------------------------------------------------------------

test('a scan that clears every attempt reports saturation, not inconclusiveness', async () => {
  // The distinction is the point. Both tables are ties, but "we could not tell"
  // asks for more replicates, while "everything already clears" asks for a
  // harder room — and the second advice is useless if the first is given.
  const candidates = [
    { id: '0:/equipment_types/head', scannable: true, step: 6, requestedStep: 6 },
    { id: '0:/equipment_types/body', scannable: true, step: 6, requestedStep: 6 },
  ];
  const evaluate = async (jobs) =>
    jobs.map((job) => ({
      id: job.id,
      metrics: { clearRatePercent: 100, clearsPerHour: 420, labyrinthAttempts: 100 },
    }));

  const result = await scanEquipment({
    playerDTOs: [{ hrid: 'player1' }],
    candidates,
    evaluate,
    applyCandidate: (dtos) => dtos,
    objective: 'clearRatePercent',
    hours: 1,
    replicates: 3,
  });

  assert.equal(result.saturated, 'ceiling');
  assert.equal(result.inconclusive, true);
  assert.ok(result.rows.every((row) => row.perLevel === 0));
});

test('a scan in the measurable band is neither saturated nor inconclusive', async () => {
  const candidates = [
    { id: '0:/equipment_types/head', scannable: true, step: 6, requestedStep: 6 },
    { id: '0:/equipment_types/body', scannable: true, step: 6, requestedStep: 6 },
  ];
  // Deterministic and separable: head is worth six points over the probe, body
  // nothing. With no variance the paired test's degenerate branch calls a
  // non-zero mean significant, which is the honest reading of "every replicate
  // agreed exactly".
  const evaluate = async (jobs) =>
    jobs.map((job) => {
      const [id] = String(job.id).split('#');
      const clearRatePercent = id === '0:/equipment_types/head' ? 76 : 70;
      return { id: job.id, metrics: { clearRatePercent, clearsPerHour: clearRatePercent } };
    });

  const result = await scanEquipment({
    playerDTOs: [{ hrid: 'player1' }],
    candidates,
    evaluate,
    applyCandidate: (dtos) => dtos,
    objective: 'clearRatePercent',
    hours: 1,
    replicates: 3,
  });

  assert.equal(result.saturated, null);
  assert.equal(result.inconclusive, false);
  assert.equal(result.rows[0].id, '0:/equipment_types/head');
  // Six points over a probe of six levels: one point per level, in percentage
  // points of clear rate.
  assert.equal(result.rows[0].perLevel, 1);
  assert.equal(result.rows[1].perLevel, 0);
});

// -- bounds ------------------------------------------------------------------

test('labyrinth enemy bounds come from one room-scaled monster', () => {
  const low = deriveLabyrinthEnemyBounds(CYCLOPS, 50);
  const high = deriveLabyrinthEnemyBounds(CYCLOPS, 200);

  assert.equal(low.resolved, true);
  // A room spawns exactly one monster, so the total and the single-target
  // ceilings are the same number — and every "2+ units" threshold is dead.
  assert.equal(low.maxSpawnCount, 1);
  assert.equal(low.totalHitpoints, low.targetHitpoints);
  // Every stat scales by roomLevel / 100, so the same hrid at two room levels is
  // two different creatures. If the monster cache ignored the room level, these
  // would be equal — which is the bug this test exists to catch.
  assert.ok(high.targetHitpoints > low.targetHitpoints);

  const unresolved = deriveLabyrinthEnemyBounds(null, 100);
  assert.equal(unresolved.resolved, false);
});

test('deriveBounds routes on the target kind', () => {
  const playerDTOs = [{ hrid: 'player1', staminaLevel: 50, equipment: {}, abilities: [] }];

  const lab = deriveBounds({
    playerDTOs,
    target: normaliseTarget({ labyrinth: { labyrinthHrid: CYCLOPS, roomLevel: 100 } }),
  });
  assert.equal(lab.enemies.maxSpawnCount, 1);
  assert.ok(lab.players[0].maxHitpoints > 0);

  const zone = deriveBounds({
    playerDTOs,
    target: normaliseTarget({ zone: { zoneHrid: '/actions/combat/fly', difficultyTier: 0 } }),
  });
  assert.equal(zone.enemies.resolved, true);
});

test('crate buffs reach the player bounds', () => {
  // zoneBuffs is the engine's name for "the buffs this location grants", and in
  // a labyrinth that is the supply crates. They lift max HP, so a `self` +
  // current_hp ceiling derived without them would be too low.
  const playerDTOs = [{ hrid: 'player1', staminaLevel: 50, equipment: {}, abilities: [] }];
  const bare = deriveBounds({
    playerDTOs,
    target: normaliseTarget({ labyrinth: { labyrinthHrid: CYCLOPS, roomLevel: 100 } }),
  });
  const supplied = deriveBounds({
    playerDTOs,
    target: normaliseTarget({
      labyrinth: { labyrinthHrid: CYCLOPS, roomLevel: 100, crates: ['/items/expert_food_crate'] },
    }),
  });
  assert.ok(supplied.players[0].maxHitpoints >= bare.players[0].maxHitpoints);
});

// -- trigger enumeration -----------------------------------------------------

const TRIGGER = {
  dependencyHrid: '/combat_trigger_dependencies/self',
  conditionHrid: '/combat_trigger_conditions/missing_hp',
  comparatorHrid: '/combat_trigger_comparators/greater_than_equal',
  value: 400,
};

function playerWithTriggers() {
  return [
    {
      hrid: 'player1',
      abilities: [{ hrid: '/abilities/fireball', level: 1, triggers: [{ ...TRIGGER }] }],
      food: [{ hrid: '/items/donut', triggers: [{ ...TRIGGER }] }, null, null],
      drinks: [{ hrid: '/items/swiftness_coffee', triggers: [{ ...TRIGGER }] }, null, null],
    },
  ];
}

test('food and drink triggers are listed with a reason, not hidden, in a labyrinth', () => {
  // Hiding a row invites the reader to assume it was searched and found wanting.
  // The user set those thresholds; they are owed the explanation.
  const rows = enumerateTriggers(playerWithTriggers(), { labyrinth: true });
  const bySlot = Object.fromEntries(rows.map((row) => [row.slotKind, row]));

  assert.equal(bySlot.abilities.searchable, true);
  assert.equal(bySlot.food.searchable, false);
  assert.equal(bySlot.food.reason, LABYRINTH_CONSUMABLE_REASON);
  assert.equal(bySlot.drinks.searchable, false);
  assert.equal(rows.length, 3, 'every trigger is still reported');

  // …and are perfectly searchable against a zone.
  const zoneRows = enumerateTriggers(playerWithTriggers());
  assert.ok(zoneRows.every((row) => row.searchable));
});

test('a consumable address is rejected by collectSearchParams in a labyrinth', () => {
  // Belt and braces over the enumeration: a stale selection posted from a
  // previous zone run must not sweep a value the engine will never read.
  const players = playerWithTriggers();
  const bounds = deriveBounds({
    playerDTOs: players,
    target: normaliseTarget({ labyrinth: { labyrinthHrid: CYCLOPS, roomLevel: 100 } }),
  });
  const selection = [
    { playerIndex: 0, slotKind: 'abilities', slotIndex: 0, triggerIndex: 0 },
    { playerIndex: 0, slotKind: 'food', slotIndex: 0, triggerIndex: 0 },
  ];

  const { params, rejected } = collectSearchParams(players, selection, bounds, { labyrinth: true });
  assert.equal(params.length, 1);
  assert.equal(params[0].slotKind, 'abilities');
  assert.equal(rejected.length, 1);
  assert.equal(rejected[0].reason, LABYRINTH_CONSUMABLE_REASON);

  const zone = collectSearchParams(players, selection, bounds);
  assert.equal(zone.params.length, 2);
});
