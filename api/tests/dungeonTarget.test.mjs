// =============================================================================
// dungeonTarget tests
//
// Run from api/:  npm test
//
// A dungeon is a zone whose unit of progress is the whole run, not the wave. The
// engine counts every cleared wave in `encounters`, so a dungeon's
// "encounters per hour" is waves per hour — a figure no player asks for, and one
// the trigger optimiser would happily maximise at the expense of finishing. These
// tests pin that the search ranks a dungeon on completions (how one is scored:
// rust/src/optimizer/score.rs), and that every trigger row carries the name of
// the player who owns it.
// =============================================================================

import test from 'node:test';
import assert from 'node:assert/strict';

import { markDungeon, normaliseTarget } from '../lib/target.js';
import { defaultObjective } from '../lib/optimizerRules.js';
import { collectSearchParams, enumerateTriggers } from '../lib/triggerSearch/params.js';
import { optimizeTriggers } from '../lib/triggerSearch/search.js';

const D = '/combat_trigger_dependencies';
const C = '/combat_trigger_conditions';
const M = '/combat_trigger_comparators';

test('markDungeon flags a dungeon zone and leaves planets alone', () => {
  const dungeon = markDungeon(normaliseTarget({ zone: { zoneHrid: '/actions/combat/chimerical_den', difficultyTier: 0 } }));
  assert.equal(dungeon.dungeon, true);
  assert.equal(dungeon.kind, 'zone');

  const planet = markDungeon(normaliseTarget({ zone: { zoneHrid: '/actions/combat/fly', difficultyTier: 0 } }));
  assert.equal(planet.dungeon, false);

  const unknown = markDungeon(normaliseTarget({ zone: { zoneHrid: '/actions/combat/no_such_zone' } }));
  assert.equal(unknown.dungeon, false, 'an unknown zone is not guessed to be a dungeon');
});

// -----------------------------------------------------------------------------
// player name on every trigger row
// -----------------------------------------------------------------------------

function namedParty() {
  const heal = (value) => ({
    hrid: '/abilities/heal',
    level: 1,
    triggers: [
      { dependencyHrid: `${D}/all_allies`, conditionHrid: `${C}/lowest_hp_percentage`, comparatorHrid: `${M}/less_than_equal`, value },
    ],
  });
  return [
    { hrid: 'player1', name: 'Alice', abilities: [heal(50)], food: [], drinks: [] },
    // No name at all: an older client, or a character nobody named.
    { hrid: 'player2', abilities: [heal(40)], food: [], drinks: [] },
  ];
}

test('enumerateTriggers names the player who owns each trigger', () => {
  const rows = enumerateTriggers(namedParty());
  assert.equal(rows.length, 2);
  assert.equal(rows[0].playerName, 'Alice');
  assert.equal(rows[0].playerHrid, 'player1');
  assert.equal(rows[1].playerName, null, 'absent, not invented');
  assert.equal(rows[1].playerHrid, 'player2');
});

test('collectSearchParams and the finished rows carry the player name through', async () => {
  const playerDTOs = namedParty();
  const selection = enumerateTriggers(playerDTOs).map(({ playerIndex, slotKind, slotIndex, triggerIndex }) => ({
    playerIndex,
    slotKind,
    slotIndex,
    triggerIndex,
  }));
  const bounds = { players: [{ maxHp: 1000, maxMp: 1000 }, { maxHp: 1000, maxMp: 1000 }], partyMissingHp: 2000 };
  const { params } = collectSearchParams(playerDTOs, selection, bounds);
  assert.deepEqual(params.map((param) => param.playerName), ['Alice', null]);

  const evaluate = async (jobs) =>
    jobs.map((job) => ({ id: job.id, metrics: { completionsPerHour: 3, deathsPerHour: 0 } }));
  const result = await optimizeTriggers({
    playerDTOs,
    params,
    evaluate,
    objective: 'completionsPerHour',
    stages: {
      calibration: { repeats: 0 },
      initial: { hours: 1, keepPerParam: 2 },
      coarse: { hours: 1, beamWidth: 2 },
      fine: { hours: 1, keep: 2 },
      verify: { hours: 1 },
    },
    seedBase: 7,
  });
  assert.deepEqual(result.rows[0].triggers.map((trigger) => trigger.playerName), ['Alice', null]);
});

test('the search ranks a dungeon on completions even when encounters disagree', async () => {
  // Waves per hour peak at 20; finished runs peak at 70. A dungeon must follow
  // the runs — the bug being fixed is exactly the optimiser chasing the waves.
  const playerDTOs = [namedParty()[0]];
  const bounds = { players: [{ maxHp: 1000, maxMp: 1000 }], partyMissingHp: 1000 };
  const { params } = collectSearchParams(
    playerDTOs,
    [{ playerIndex: 0, slotKind: 'abilities', slotIndex: 0, triggerIndex: 0 }],
    bounds
  );
  const evaluate = async (jobs) =>
    jobs.map((job) => {
      const value = job.playerDTOs[0].abilities[0].triggers[0].value;
      return {
        id: job.id,
        metrics: {
          encountersPerHour: 1000 - Math.abs(value - 20),
          completionsPerHour: 1000 - Math.abs(value - 70),
          deathsPerHour: 0,
        },
      };
    });
  const result = await optimizeTriggers({
    playerDTOs,
    params,
    evaluate,
    objective: defaultObjective({ dungeon: true }),
    stages: {
      calibration: { repeats: 0 },
      initial: { hours: 1, keepPerParam: 3 },
      coarse: { hours: 2, beamWidth: 4 },
      fine: { hours: 3, keep: 3 },
      verify: { hours: 4 },
    },
    seedBase: 7,
  });
  assert.equal(result.objective, 'completionsPerHour');
  assert.equal(result.rows[0].triggers[0].value, 70);
});

test('the floor is not claimed when some candidate did finish a run', async () => {
  const playerDTOs = [namedParty()[0]];
  const bounds = { players: [{ maxHp: 1000, maxMp: 1000 }], partyMissingHp: 1000 };
  const { params } = collectSearchParams(
    playerDTOs,
    [{ playerIndex: 0, slotKind: 'abilities', slotIndex: 0, triggerIndex: 0 }],
    bounds
  );
  const stages = {
    calibration: { repeats: 0 },
    initial: { hours: 1, keepPerParam: 3 },
    coarse: { hours: 2, beamWidth: 4 },
    fine: { hours: 3, keep: 3 },
    verify: { hours: 4 },
  };
  const run = (rate) =>
    optimizeTriggers({
      playerDTOs,
      params,
      objective: 'completionsPerHour',
      stages,
      seedBase: 7,
      evaluate: async (jobs) =>
        jobs.map((job) => ({
          id: job.id,
          metrics: { completionsPerHour: rate(job.playerDTOs[0].abilities[0].triggers[0].value), deathsPerHour: 0 },
        })),
    });

  const never = await run(() => 0);
  assert.equal(never.saturated, 'floor', 'nothing ever completes: say so');

  // The incumbent (50) finishes nothing; a lower threshold does.
  const rescued = await run((value) => (value <= 20 ? 0.5 : 0));
  assert.equal(rescued.saturated, null);
  assert.equal(rescued.inconclusive, false);
});

test('an unmeasured baseline is not a zero to be rescued from', async () => {
  // The baseline's simulation fails (the evaluator reports an error for it), so
  // there is no measured starting point to pair with, and a candidate that
  // completes runs must not be declared a rescue "from zero": the search refuses.
  const playerDTOs = [namedParty()[0]];
  const bounds = { players: [{ maxHp: 1000, maxMp: 1000 }], partyMissingHp: 1000 };
  const { params } = collectSearchParams(
    playerDTOs,
    [{ playerIndex: 0, slotKind: 'abilities', slotIndex: 0, triggerIndex: 0 }],
    bounds
  );
  await assert.rejects(optimizeTriggers({
    playerDTOs,
    params,
    objective: 'completionsPerHour',
    stages: {
      calibration: { repeats: 0 },
      initial: { hours: 1, keepPerParam: 3 },
      coarse: { hours: 2, beamWidth: 4 },
      fine: { hours: 3, keep: 3 },
      verify: { hours: 4 },
    },
    seedBase: 7,
    evaluate: async (jobs) =>
      jobs.map((job) => {
        const value = job.playerDTOs[0].abilities[0].triggers[0].value;
        return value === 50
          ? { id: job.id, error: 'simulated worker failure' }
          : { id: job.id, metrics: { completionsPerHour: 0.5, deathsPerHour: 0 } };
      }),
  }), /Every baseline simulation failed/);
});

test('a rescue needs the baseline measured at verification, not an earlier stage', async () => {
  // The incumbent finishes nothing in the short early stages, then its
  // verification run fails. The fallback baseline is that earlier zero — over a
  // different window and seed — and must not license a "from zero" gain, so
  // with no verified baseline to pair with, the search refuses.
  const playerDTOs = [namedParty()[0]];
  const bounds = { players: [{ maxHp: 1000, maxMp: 1000 }], partyMissingHp: 1000 };
  const { params } = collectSearchParams(
    playerDTOs,
    [{ playerIndex: 0, slotKind: 'abilities', slotIndex: 0, triggerIndex: 0 }],
    bounds
  );
  await assert.rejects(optimizeTriggers({
    playerDTOs,
    params,
    objective: 'completionsPerHour',
    stages: {
      calibration: { repeats: 0 },
      initial: { hours: 1, keepPerParam: 3 },
      coarse: { hours: 2, beamWidth: 4 },
      fine: { hours: 3, keep: 3 },
      verify: { hours: 4 },
    },
    seedBase: 7,
    evaluate: async (jobs, meta) =>
      jobs.map((job) => {
        const value = job.playerDTOs[0].abilities[0].triggers[0].value;
        if (value === 50) {
          return meta?.stage === 'verify'
            ? { id: job.id, error: 'simulated worker failure' }
            : { id: job.id, metrics: { completionsPerHour: 0, deathsPerHour: 0 } };
        }
        return { id: job.id, metrics: { completionsPerHour: value <= 20 ? 0.5 : 0, deathsPerHour: 0 } };
      }),
  }), /Every baseline simulation failed/);
});

test('a failed verification does not claim that no run ever completes', async () => {
  const playerDTOs = [namedParty()[0]];
  const bounds = { players: [{ maxHp: 1000, maxMp: 1000 }], partyMissingHp: 1000 };
  const { params } = collectSearchParams(
    playerDTOs,
    [{ playerIndex: 0, slotKind: 'abilities', slotIndex: 0, triggerIndex: 0 }],
    bounds
  );
  // audit3-5: with nothing verified the search now throws rather than returning
  // any result at all, which is the strongest form of "claims nothing".
  await assert.rejects(optimizeTriggers({
    playerDTOs,
    params,
    objective: 'completionsPerHour',
    stages: {
      calibration: { repeats: 0 },
      initial: { hours: 1, keepPerParam: 3 },
      coarse: { hours: 2, beamWidth: 4 },
      fine: { hours: 3, keep: 3 },
      verify: { hours: 4 },
    },
    seedBase: 7,
    // Zero completions everywhere early; every verification run fails.
    evaluate: async (jobs, meta) =>
      jobs.map((job) =>
        meta?.stage === 'verify'
          ? { id: job.id, error: 'simulated worker failure' }
          : { id: job.id, metrics: { completionsPerHour: 0, deathsPerHour: 0 } }
      ),
  }), /Every simulation failed: simulated worker failure/);
});
