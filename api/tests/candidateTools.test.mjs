// =============================================================================
// The one-player and labyrinth tools: the UI's pure helpers (whose slot, which
// loadouts), and a tiny seeded end-to-end run of
// the tools on the real engine (fly T0, 0.1 h, 2 replicates).
// =============================================================================
import test from 'node:test';
import assert from 'node:assert/strict';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';

import { loadEngine } from '../eval/engine.mjs';
import { BUILDS, toCsimPlayer } from '../bench/builds.mjs';
import '../../ui/src/workers/optimizerData.js'; // hands Rust the game data, as in the host
import { call } from '../../shared/wasm.js';
import { runSearch } from '../../ui/src/workers/searchLoop.js';

// By path (rust/src/optimizer/tools).
const [loadoutTool, progressTool, abilityTool, swapTool] = ['optimize-loadout', 'optimize-progress', 'optimize-abilities', 'optimize-swaps'];
const preview = (path, body) => call('optimizer.preview', { path, body, poolSize: 1 }).json;

const { pickSubjectSlot, loadoutCandidates, progressColumns, applySwapChanges, applyAbilityChanges, headlineRow, samePayload, nextPartyStep, prunedAfterTurn } =
  await import('../../ui/src/utils/candidateOptimizer.js');
const { verdictOf } = await import('../../ui/src/utils/equipmentOptimizer.js');
const { resolvePlayer } = await import('../../ui/src/utils/characterStore.js');
const { toPlayerDTO } = await import('../../ui/src/utils/playerDTO.js');

// ---------------------------------------------------------------------------
// pure helpers
// ---------------------------------------------------------------------------

test('pickSubjectSlot: main by default, a selected pick wins, falls back when the pick leaves', () => {
  const party = { 1: { characterId: 'x' }, 2: { characterId: 'main' }, 3: { characterId: 'y' } };
  assert.deepEqual(pickSubjectSlot({ selectedParty: [1, 2, 3], party, mainId: 'main', picked: null }), { slot: 2, index: 1, mainSlot: 2 });
  assert.deepEqual(pickSubjectSlot({ selectedParty: [1, 2, 3], party, mainId: 'main', picked: 3 }), { slot: 3, index: 2, mainSlot: 2 });
  assert.deepEqual(pickSubjectSlot({ selectedParty: [1, 2], party, mainId: 'main', picked: 3 }), { slot: 2, index: 1, mainSlot: 2 });
  assert.deepEqual(pickSubjectSlot({ selectedParty: [3, 1], party, mainId: 'absent', picked: null }), { slot: 3, index: 0, mainSlot: null });
  assert.deepEqual(pickSubjectSlot({ selectedParty: [], party, mainId: 'main', picked: 2 }), { slot: null, index: -1, mainSlot: null });
});

test('headlineRow: "Best" needs a significant GAIN; a delta of exactly 0, or a null one, is not one', () => {
  const sig = (id, gain) => ({ id, significantFamilywise: true, significant: true, ...gain });
  assert.equal(headlineRow([sig('zero', { delta: 0 }), sig('none', { delta: null }), sig('up', { delta: 0.5 })])?.id, 'up');
  assert.equal(headlineRow([sig('flat', { perLevel: 0 }), sig('level', { perLevel: 0.01 })])?.id, 'level');
  assert.equal(headlineRow([sig('zero', { delta: 0 }), { id: 'noise', significantFamilywise: false, delta: 3 }]), undefined);
});

test('nextPartyStep: each member in turn, then the next pass; a pass with no gain, or the last pass, ends it', () => {
  const start = { passes: 2, pass: 1, order: [1, 3], i: 0, phase: 'run', applied: 0, changed: false };
  const a = nextPartyStep(start, true);
  assert.deepEqual([a.i, a.pass, a.phase, a.applied], [1, 1, 'pick', 1]);
  const b = nextPartyStep(a, false);
  assert.deepEqual([b.i, b.pass, b.phase, b.changed], [0, 2, 'pick', false]);
  assert.equal(nextPartyStep(nextPartyStep(b, false), false).phase, 'done');
  assert.equal(nextPartyStep({ ...b, i: 1, changed: true }, false).phase, 'done');
});

test('prunedAfterTurn: adds what was clearly worse, keeps what was skipped before, and starts again after a change', () => {
  const rows = [{ id: 'bad', deltaPct: -0.1, marginPct: 0.03 }, { id: 'close', deltaPct: -0.03, marginPct: 0.02 },
    { id: 'up', deltaPct: 0.05, marginPct: 0.01 }, { id: 'lost', unmeasured: true, deltaPct: null, marginPct: null }];
  assert.deepEqual(prunedAfterTurn(['old'], rows, false), ['old', 'bad']);
  assert.deepEqual(prunedAfterTurn(['bad'], rows, false), ['bad']);
  assert.deepEqual(prunedAfterTurn(['old'], rows, true), []);
});

test('verdictOf: a gain is > 0; a zero or missing change is no clear change, never a gain or a loss', () => {
  const sig = { significant: true, significantFamilywise: true };
  for (const row of [{ ...sig, delta: 0 }, { ...sig, delta: null }, { ...sig, perLevel: 0 }, { significant: true, delta: 0 }, {}]) {
    assert.equal(verdictOf(row), 'noise', JSON.stringify(row));
  }
  assert.equal(verdictOf({ ...sig, delta: 0.5 }), 'strong-gain');
  assert.equal(verdictOf({ significant: true, perLevel: 0.01 }), 'gain');
  assert.equal(verdictOf({ ...sig, perLevel: -0.01, delta: 9 }), 'strong-loss', 'perLevel before delta');
  assert.equal(verdictOf({ significant: true, delta: -0.5 }), 'loss');
  assert.equal(verdictOf({ delta: 3 }), 'noise');
  assert.equal(verdictOf(null), 'unknown');
});

test('loadoutCandidates: every OTHER saved loadout as a plain DTO', () => {
  const loadout = (food) => ({ equipment: {}, food: [food, null, null], drinks: [null, null, null],
    abilities: [null, { hrid: '/abilities/poke', triggers: [] }, null, null, null], triggerMemory: {} });
  const character = { id: 'c', name: 'c', intelligenceLevel: 10, abilityLevels: { '/abilities/poke': 4 },
    loadouts: { a: loadout(null), b: loadout({ itemHrid: '/items/donut', triggers: [] }), 'c#1': loadout(null) } };
  const out = loadoutCandidates(character, 'a');
  assert.deepEqual(out.map((c) => c.name), ['b', 'c#1']);
  for (const c of out) {
    assert.deepEqual(c.player, toPlayerDTO(resolvePlayer(character, character.loadouts[c.name])));
    assert.equal('abilityMemory' in c.player, false);
  }
});

// ---------------------------------------------------------------------------
// end to end, real engine
// ---------------------------------------------------------------------------

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..', '..');
const engine = await loadEngine(ROOT);
const { itemDetailMap: items, abilityDetailMap: abilityData } = engine.gameData;
const melee = toCsimPlayer(BUILDS.melee, { level: 100, index: 1, items, abilityData });
const bare = toCsimPlayer(BUILDS.bare, { level: 100, index: 1, items, abilityData });
const ranged = toCsimPlayer(BUILDS.ranged, { level: 100, index: 1, items, abilityData });
const BASE_BODY = { zone: { zoneHrid: '/actions/combat/fly', difficultyTier: 0 }, scan: { hours: 0.1, replicates: 2 }, workers: 1 };

/** The real engine in place of the page's workers. */
const createPool = async () => ({ run: async (jobs) => jobs.map((job) => ({ id: job.id, ...call('optimizer.job', { job }) })), async destroy() {} });

/** Plan and run a tool as the UI's host does, and return its frames, in order. */
async function frames(path, body) {
  const sent = [];
  assert.equal(await runSearch({ path, body, poolSize: 1, send: (f) => sent.push(f), createPool }), undefined);
  return sent;
}

function assertRunShape(list) {
  assert.equal(list[0].type, 'start');
  assert.equal(list.at(-1).type, 'result', JSON.stringify(list.at(-1)).slice(0, 300));
  assert.ok(list.slice(1, -1).every((f) => f.type === 'progress'));
  assert.ok(list.slice(1, -1).length > 0);
  return list.at(-1).result;
}

test('Loadout route end to end: preview, ranked rows on paired seeds, deterministic', async (t) => {
  const body = { ...BASE_BODY, players: [melee], subjectIndex: 0,
    candidates: [{ name: 'same', player: melee }, { name: 'bare #1', player: bare }] };
  const shown = preview(loadoutTool, body);
  assert.equal(shown.success, true);
  assert.equal(shown.candidates, 2);
  assert.equal(shown.workload.total, 6);

  const result = assertRunShape(await frames(loadoutTool, body));
  assert.deepEqual(result.rows.map((r) => r.label), ['same', 'bare #1']);
  const [same, bareRow] = result.rows;
  assert.equal(same.delta, 0);
  assert.equal(same.significant, false);
  assert.ok(bareRow.delta < 0, `bare delta ${bareRow.delta}`);
  for (const row of result.rows) {
    for (const key of ['encountersPerHour', 'effectiveEncountersPerHour', 'deathsPerHour']) {
      assert.ok(Number.isFinite(row.metrics[key]), `${row.label} ${key}`);
    }
    assert.ok('pValue' in row.statistics);
  }
  const again = assertRunShape(await frames(loadoutTool, body));
  assert.deepEqual(again.rows, result.rows);
});

test('drop credit rides the run: rows carry the breakdown only when the table is posted beside a cost table', async (t) => {
  // Rats drop sugar and wheat; the build's coffee is all that is priced, at a second each.
  const body = { ...BASE_BODY, zone: { zoneHrid: '/actions/combat/rat', difficultyTier: 0 }, players: [melee], subjectIndex: 0,
    candidates: [{ name: 'same', player: melee }], consumableCosts: { '/items/ultra_melee_coffee': 1 } };
  const dropCreditCosts = { '/items/sugar': 1, '/items/wheat': 1 };
  const on = assertRunShape(await frames(loadoutTool, { ...body, dropCreditCosts })).baseline.metrics;
  assert.ok(on.dropCreditSecondsPerHour > 0, JSON.stringify(on));
  assert.ok(Math.abs(on.netConsumableSecondsPerHour - (on.consumableSecondsPerHour - on.dropCreditSecondsPerHour)) < 1e-6);
  assert.ok(on.effectiveEncountersPerHour > on.encountersPerHour, 'the drops are worth more than the coffee');
  const off = assertRunShape(await frames(loadoutTool, body)).baseline.metrics;
  assert.equal('dropCreditSecondsPerHour' in off, false);
  const uncosted = assertRunShape(await frames(loadoutTool, { ...body, consumableCosts: undefined, dropCreditCosts })).baseline.metrics;
  assert.equal('dropCreditSecondsPerHour' in uncosted, false);
});

test('drop credit makes a run costed where the bill is known — nothing slotted — but not beside an unpriced plate', async (t) => {
  const shown = (player, extra) => preview(loadoutTool, { ...BASE_BODY, players: [player], subjectIndex: 0, candidates: [{ name: 'same', player }], ...extra });
  const credit = { dropCreditCosts: { '/items/sugar': 1 } };
  const alone = shown(bare, credit); // eats nothing: a bill of zero
  assert.equal(alone.consumableCostsKnown, true);
  assert.equal(alone.objective, 'effectiveEncountersPerHour');
  const unpriced = shown(melee, credit); // food and coffee slotted, none priced: the bill is unknown
  assert.equal(unpriced.consumableCostsKnown, false);
  assert.equal(unpriced.objective, 'encountersPerHour');
  assert.equal((shown(bare, {})).consumableCostsKnown, false);
  // A Loadout candidate that eats, with nothing priced, leaves the bill as unknown as the party's own plate would.
  const mixed = preview(loadoutTool, { ...BASE_BODY, players: [bare], subjectIndex: 0, candidates: [{ name: 'eats', player: melee }], ...credit });
  assert.equal(mixed.consumableCostsKnown, false);
  assert.equal(mixed.objective, 'encountersPerHour');
});

test('Abilities route end to end: one swap and one cast order, default triggers, deterministic', async (t) => {
  const slot = (hrid) => ({ hrid, level: 10, triggers: abilityData[hrid].defaultCombatTriggers });
  const subject = { ...melee, abilities: [slot('/abilities/critical_aura'), slot('/abilities/berserk'), slot('/abilities/cleave'), null, null] };
  const body = { ...BASE_BODY, players: [subject], subjectIndex: 0, coordinates: ['s0', 'order'],
    ownedAbilities: { '/abilities/critical_aura': 10, '/abilities/fierce_aura': 5, '/abilities/berserk': 10,
      '/abilities/cleave': 10, '/abilities/precision': 10, '/abilities/not_a_thing': 3 } };
  const shown = preview(abilityTool, body);
  assert.equal(shown.success, true);
  assert.equal(shown.candidates, 2);
  assert.equal(shown.slots.length, 6);
  assert.equal(shown.workload.total, 6);
  // The party loop's prune list drops candidates by id.
  assert.equal(preview(abilityTool, { ...body, exclude: ['order:2-1'] }).candidates, 1);

  const result = assertRunShape(await frames(abilityTool, body));
  const byId = Object.fromEntries(result.rows.map((r) => [r.id, r]));
  assert.deepEqual(Object.keys(byId).sort(), ['order:2-1', 's0:/abilities/fierce_aura']);
  assert.deepEqual(byId['s0:/abilities/fierce_aura'].abilities[0],
    { hrid: '/abilities/fierce_aura', level: 5, triggers: abilityData['/abilities/fierce_aura'].defaultCombatTriggers });
  const order = byId['order:2-1'].abilities;
  assert.equal(order[1].hrid, '/abilities/cleave');
  assert.equal(order[2].hrid, '/abilities/berserk');
  assert.deepEqual(order[1].triggers, subject.abilities[2].triggers);
  assert.deepEqual(order[2].triggers, subject.abilities[1].triggers);
  const again = assertRunShape(await frames(abilityTool, body));
  assert.deepEqual(again.rows, result.rows);
});

test('Abilities route: a best-combination pass bigger than one change at a time is refused, with the reason in the preview', async (t) => {
  const everything = Object.fromEntries(Object.keys(abilityData).map((hrid) => [hrid, 1]));
  const body = { ...BASE_BODY, players: [{ ...melee, intelligenceLevel: 100 }], subjectIndex: 0, search: 'best', ownedAbilities: everything };
  const shown = preview(abilityTool, body);
  assert.equal(shown.success, true); // a 200, so the panel keeps its slot checkboxes
  assert.ok(shown.workload.candidates > 151, `${shown.workload.candidates} per pass`);
  assert.match(shown.refusal, /Untick a slot/);
  const run = call('search.start', { path: abilityTool, body });
  assert.equal(run.status, 400);
  assert.equal(run.json.error, shown.refusal);
  assert.equal(preview(abilityTool, { ...body, coordinates: ['s0', 'order'] }).refusal, null);
  const swaps = preview(abilityTool, { ...body, search: 'swaps' });
  assert.equal(swaps.refusal, null);
  assert.ok(swaps.skipped > 0);
});

test('Progress route end to end: the probes, per-level rows with costs, deterministic', async (t) => {
  const subject = { ...ranged, abilities: [null, ranged.abilities[1], null, null, null] };
  const body = { ...BASE_BODY, players: [subject], subjectIndex: 0, levels: 10 };
  const shown = preview(progressTool, body);
  assert.equal(shown.success, true);
  assert.deepEqual(shown.probes.map((p) => p.label), ['Ranged +10', 'Attack +10', 'Rain Of Arrows +10 lvls']);
  assert.equal(shown.workload.total, 8);

  const result = assertRunShape(await frames(progressTool, body));
  assert.equal(result.rows.length, 3);
  for (const row of result.rows) {
    assert.ok('perLevel' in row, row.id);
    assert.ok(Number.isFinite(row.metrics.encountersPerHour), row.id);
  }
  assert.ok(Number.isFinite(result.rows.find((r) => r.id === 'stat:ranged').xpPerLevel));
  const again = assertRunShape(await frames(progressTool, body));
  assert.deepEqual(again.rows, result.rows);
});

test('progressColumns: cost and yield always; a book-price column only when the source prices books', () => {
  assert.deepEqual(progressColumns(null).map((c) => c.key), ['cost', 'yield']);
  const columns = progressColumns({ prices: { '/items/poke': { ask: 2e6, bid: -1, vendor: 0 } }, unit: 'coins', expenseMode: 'ask' });
  const price = columns.find((c) => c.key === 'price');
  assert.equal(price.cell({ kind: 'ability', bookHrid: '/items/poke', pctPerBook: 0.001 }), '+0.050%');
  assert.equal(price.cell({ kind: 'stat', xpPerLevel: 1, pctPerMillionXp: 0.1 }), '—');
});

test('Swaps route end to end: owned consumables and gear, default ticks, deterministic', async (t) => {
  const owned = [{ itemHrid: '/items/ultra_defense_coffee', enhancementLevel: 0, count: 2 },
    { itemHrid: '/items/anchorbound_plate_body', enhancementLevel: 5, count: 1 }, { itemHrid: '/items/cursed_bow', enhancementLevel: 0, count: 1 }];
  const body = { ...BASE_BODY, players: [melee], subjectIndex: 0, owned };
  const shown = preview(swapTool, body);
  assert.equal(shown.success, true);
  assert.equal(shown.candidates, 4); // the coffee into each of 3 drink slots, and the unrefined body (defense, as worn)
  assert.equal(shown.workload.total, 10);
  const twoHand = shown.groups.find((g) => g.key === '/equipment_types/two_hand');
  assert.equal(twoHand.items.find((i) => i.hrid === '/items/cursed_bow').default, false);

  const result = assertRunShape(await frames(swapTool, body));
  assert.equal(result.rows.length, 4);
  for (const row of result.rows) assert.ok(row.changes?.length, row.id);
  const again = assertRunShape(await frames(swapTool, body));
  assert.deepEqual(again.rows, result.rows);
});

test('both labyrinth tools run end to end on the real engine', async () => {
  const BETTER = '/items/azure_sword';
  const body = { kits: { A: { player: melee } }, rooms: { '/monsters/siren': ['A', null] }, monsters: ['/monsters/siren'], starts: 1, attempts: 50,
    owned: [{ itemHrid: BETTER, enhancementLevel: 0 }], ownedAbilities: { '/abilities/cleave': 50 }, target: { mode: 'time', value: 300 } };
  const [row] = assertRunShape(await frames('lab-run', body)).rows;
  assert.ok(row.limit >= 20 && row.limit < 500, `limit ${row.limit}`);
  const [build] = assertRunShape(await frames('lab-build', body)).rows;
  assert.ok(build.after.limit >= build.before.limit);
});

test('applySwapChanges writes only the changed slots, in the store\'s shape, without mutating the player', () => {
  const sword = { itemHrid: '/items/regal_sword', enhancementLevel: 3 };
  const body = { itemHrid: '/items/anchorbound_plate_body', enhancementLevel: 5 };
  const player = { equipment: { '/equipment_types/two_hand': { itemHrid: '/items/cursed_bow', enhancementLevel: 0 }, '/equipment_types/body': body },
    food: [{ itemHrid: '/items/donut', triggers: [] }, null, null], drinks: [null, null, null], abilities: [] };
  const frozen = JSON.stringify(player);
  const next = applySwapChanges(player, [
    { kind: 'gear', slot: '/equipment_types/main_hand', from: null, item: { hrid: sword.itemHrid, enhancementLevel: 3 } },
    { kind: 'gear', slot: '/equipment_types/two_hand', from: '/items/cursed_bow', item: null },
    { kind: 'drinks', index: 1, from: null, item: { hrid: '/items/defense_coffee', triggers: [{ x: 1 }] } },
  ]);
  assert.deepEqual(next.equipment['/equipment_types/main_hand'], sword);
  assert.equal(next.equipment['/equipment_types/two_hand'], null);
  assert.deepEqual(next.drinks[1], { itemHrid: '/items/defense_coffee', triggers: [{ x: 1 }] });
  assert.equal(next.equipment['/equipment_types/body'], body);
  assert.equal(next.food[0], player.food[0]);
  assert.equal(next.abilities, player.abilities);
  assert.equal(JSON.stringify(player), frozen);
});

test('applyAbilityChanges writes only the slots a row changed from the run\'s start; an edit made since stands', () => {
  const a = (name, v = 1) => ({ hrid: `/abilities/${name}`, level: 1, triggers: [{ value: v }] });
  const start = [a('fierce_aura'), a('poke'), a('cleave'), null, null];
  const row = [a('fierce_aura'), a('maim'), a('cleave'), null, null]; // slot 1: poke → maim
  const player = { abilities: [a('fierce_aura'), a('poke'), a('precision'), null, null], abilityMemory: { '/abilities/maim': { level: 7 } } };
  const out = applyAbilityChanges(player, row, start);
  assert.deepEqual(out.map((s) => s?.hrid ?? null), ['/abilities/fierce_aura', '/abilities/maim', '/abilities/precision', null, null]);
  assert.equal(out[1].level, 7, 'at the level the character has now');
  assert.equal(out[2], player.abilities[2], 'slot 2 was edited since the run and is kept');
  // The row's ability, put elsewhere since the run, is not slotted twice.
  const moved = { ...player, abilities: [a('fierce_aura'), a('poke'), a('cleave'), a('maim'), null] };
  assert.deepEqual(applyAbilityChanges(moved, row, start).map((s) => s?.hrid ?? null), ['/abilities/fierce_aura', '/abilities/maim', '/abilities/cleave', null, null]);
  // The same ability with other triggers is a change.
  assert.deepEqual(applyAbilityChanges(player, [a('fierce_aura'), a('poke', 2), a('cleave'), null, null], start)[1].triggers, [{ value: 2 }]);
});

test('samePayload: the same payload or an equal rebuild; never a missing preview', () => {
  const p = { players: [{ hrid: 'player1' }], subjectIndex: 0 };
  assert.ok(samePayload(p, p));
  assert.ok(samePayload(p, JSON.parse(JSON.stringify(p))));
  assert.ok(!samePayload(p, { ...p, subjectIndex: 1 }));
  assert.ok(!samePayload(null, p));
  assert.ok(!samePayload(null, null));
});
