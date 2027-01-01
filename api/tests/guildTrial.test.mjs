// =============================================================================
// The headless guild-trial path SCLIRoster calls (runGuildTrialSimulation and
// aggregateTrialResults), on the twin. Run: cd api && npm test
//
// What a trial's summary, rewards and statistics are is tested in
// rust/src/trial_stats.rs; the trial engine itself (participant scaling, ladder,
// parry model, enemyScale, timeouts, wipes, per-tier resets) lives in
// rust/src/guild_trial.rs and simulator.rs, and twin:check holds it bit for bit
// to goldens frozen on the retired JS engine (badger x3, swarm, jellyfish cases).
// =============================================================================
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const __dirname = dirname(fileURLToPath(import.meta.url));

const { aggregateTrialResults } = await import('../../shared/guildTrialStats.js');
const { runGuildTrialSimulation } = await import('../lib/simulator.js');
const { getTwinBackend, setTwinBackend } = await import('../../shared/twinEngine.js');
const { playerDetails } = await import('../lib/unitDetails.js');

// A real captured player DTO (no abilities / weapon — a deliberately weak melee
// auto-attacker, ideal for forcing quick outcomes in integration tests).
const CYCLOPS = JSON.parse(
  readFileSync(join(__dirname, '../../fixtures/lab/cyclops.holychikenz.game.json'), 'utf8')
);
const BASE_DTO = CYCLOPS.player.dto;

const dto = (hrid) => ({ ...structuredClone(BASE_DTO), hrid });

// Run body with Math.random pinned to a constant.
async function withRandom(value, fn) {
  const orig = Math.random;
  Math.random = () => value;
  try {
    return await fn();
  } finally {
    Math.random = orig;
  }
}

test('audit3-14: a start tier off the 100..300 ladder is a RangeError', async () => {
  await assert.rejects(
    runGuildTrialSimulation({ players: [], trialHrid: '/guild_combat/jellyfish', startTier: '100', iterations: 1 }),
    RangeError
  );
  for (const startTier of [105, 90, 310]) {
    await assert.rejects(runGuildTrialSimulation({ players: [dto('p1')], trialHrid: '/guild_combat/jellyfish', startTier, iterations: 1 }), RangeError, String(startTier));
  }
});

test('headless trial keeps personal buffs separate and applies shared buffs once', async () => {
  const hpBuff = (name, flatBoost) => ({ uniqueHrid: `/test/${name}`,
    typeHrid: '/buff_types/max_hitpoints', flatBoost, ratioBoost: 0, duration: 0 });
  const bare = { ...structuredClone(BASE_DTO), equipment: {}, houseRooms: {}, achievements: {} };
  const dtos = [100, 300].map((amount, i) => ({ ...structuredClone(bare),
    hrid: `personal${i}`, extraBuffs: [hpBuff(`personal${i}`, amount)] }));
  const shared = hpBuff('shared', 50);
  // The request the twin gets: the shared buff once as a party buff, each member's own on its DTO.
  const twin = getTwinBackend();
  let request;
  const spy = { run: (json, onProgress) => { request = JSON.parse(json); return twin.run(json, onProgress); } };
  setTwinBackend(spy);
  try {
    await runGuildTrialSimulation({ players: dtos, trialHrid: '/guild_combat/badger',
      guildBuffs: [shared], iterations: 1 });
  } finally { setTwinBackend(twin); }
  assert.deepEqual(request.partyBuffs, [shared]);
  assert.deepEqual(request.players.map((p) => p.extraBuffs), dtos.map((d) => d.extraBuffs));
  // And what that composes to: the party buff once, each member's own on top.
  const [plain] = playerDetails([bare], { zoneBuffs: [], partyBuffs: [] });
  const got = playerDetails(dtos, { zoneBuffs: [], partyBuffs: [shared] }).map((d) => d.combatDetails.maxHitpoints);
  assert.deepEqual(got, [plain.combatDetails.maxHitpoints + 150, plain.combatDetails.maxHitpoints + 350]);
  assert.deepEqual(dtos.map(d => d.extraBuffs.length), [1, 1], 'caller DTOs are not mutated');
});

test('runGuildTrialSimulation aggregates multiple iterations', async () => {
  const result = await withRandom(0, () =>
    runGuildTrialSimulation({
      players: [{ ...structuredClone(BASE_DTO), hrid: 'p1' }, { ...structuredClone(BASE_DTO), hrid: 'p2' }],
      trialHrid: '/guild_combat/chameleon',
      startTier: 300,
      participantCount: 100000, // unkillable monster ⇒ fast, deterministic wipes
      iterations: 3,
    })
  );

  assert.equal(result.summaries.length, 3);
  assert.equal(result.aggregate.iterations, 3);
  assert.equal(result.aggregate.wipeRate, 1.0);
  assert.equal(result.aggregate.expectedMaxTierCleared, 0);
});

test('audit2-14: runGuildTrialSimulation refuses a non-positive or fractional iteration count', async () => {
  for (const iterations of [0, -1, 1.5, NaN]) {
    await assert.rejects(
      runGuildTrialSimulation({ players: [structuredClone(BASE_DTO)], trialHrid: '/guild_combat/chameleon', iterations }),
      RangeError,
      String(iterations)
    );
  }
});

test('aggregateTrialResults is synchronous, and reads summaries that were stored as JSON the same', async () => {
  const { summaries, aggregate } = await withRandom(0.25, () =>
    runGuildTrialSimulation({ players: [dto('p1'), dto('p2')], trialHrid: '/guild_combat/jellyfish', iterations: 2, aggregateOptions: { treasuryBonus: 0.1 } }));
  assert.deepEqual(Object.keys(summaries[0]), ['maxTierCleared', 'tiersCleared', 'endReason', 'endTime', 'finalTier', 'finalTierHpRemovedFrac', 'playerDamageDone', 'playerHealingDone', 'tierTimes', 'playerDeaths']);
  assert.ok(summaries[0].playerDamageDone.p1 > 0);
  assert.deepEqual(aggregateTrialResults(JSON.parse(JSON.stringify(summaries)), { treasuryBonus: 0.1 }), aggregate);
});

test('an engine built before trial summaries existed is refused, not averaged as runs that cleared nothing', async () => {
  const twin = getTwinBackend();
  setTwinBackend({ run: (json, onProgress) => twin.run(JSON.stringify({ ...JSON.parse(json), reply: undefined }), onProgress) });
  try {
    await assert.rejects(runGuildTrialSimulation({ players: [dto('p1')], trialHrid: '/guild_combat/badger', iterations: 1 }), /older than its source/);
  } finally { setTwinBackend(twin); }
});
