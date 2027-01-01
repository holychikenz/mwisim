// The labyrinth page's half (ui/src/utils/labPlan.js): the loadout of each room, the stats, supplies and buffs a run is asked for, and what
// its boxes hold. The tools: rust/src/optimizer/{lab,tools/lab_run,tools/lab_build}.rs; the maze: rust/src/labyrinth.rs.

import test from 'node:test';
import assert from 'node:assert/strict';

import { call } from '../../shared/wasm.js';
import * as plan from '../src/utils/labPlan.js';
import crateBuffs from '../../src/combatsimulator/data/labyrinthCrateDetailMap.json';
import items from '../../src/combatsimulator/data/itemDetailMap.json';
import loot from '../../src/combatsimulator/data/openableLootDropMap.json';
import multipliers from '../../src/combatsimulator/data/enhancementLevelTotalBonusMultiplierTable.json';

const lab = call('constants', { module: 'labyrinth' });
const [SWORD, BETTER] = ['/items/cheese_sword', '/items/azure_sword'];

test('rewards: what the boxes hold', () => {
  const got = plan.runDrops({ tokens: 1000, runes: 0.1, chests: 10, boxes: 100, combatBoxes: 40 }, loot);
  const want = { '/items/labyrinth_token': 1175, '/items/pathbreaker_lodestone': 0.4, '/items/explorers_compass': 1.2, '/items/seal_of_efficiency': 9, '/items/seal_of_damage': 6,
    '/items/seal_of_wisdom': 7.5, '/items/labyrinth_refinement_shard': 18.75, '/items/purity_rune': 0.1 };
  for (const key of Object.keys(want)) assert.ok(Math.abs(got[key] - want[key]) < 1e-9, `${key}: ${got[key]}`);
  // The same number for every kind, as the page says.
  const rate = (box, hrid) => loot[box].filter((d) => d.itemHrid.includes(hrid) && !/wisdom|rare_find/.test(d.itemHrid)).map((d) => d.dropRate);
  assert.deepEqual(rate('/items/purdoras_box_combat', 'lodestone'), [0.01, 0.01, 0.01]);
  for (const box of ['skilling', 'combat']) assert.deepEqual(rate(`/items/purdoras_box_${box}`, 'seal_of'), Array(5).fill(0.1));
});

const snapshot = {
  characterSkills: [{ skillHrid: '/skills/milking', level: 100 }],
  characterSetting: { labyrinthLoadoutGiantScorpion: 7, labyrinthLoadoutMilking: 9, labyrinthTeaCrateHrid: '/items/expert_tea_crate' },
  characterInfo: { labyrinthCombatDamageLevel: 12, labyrinthSkillingEfficiencyLevel: 10 },
  characterItems: [
    { itemHrid: '/items/celestial_brush', enhancementLevel: 5, itemLocationHrid: '/item_locations/inventory', count: 1 },
    { itemHrid: '/items/celestial_brush', enhancementLevel: 2, itemLocationHrid: '/item_locations/inventory', count: 1 },
    { itemHrid: '/items/cheese_brush', enhancementLevel: 0, itemLocationHrid: '/item_locations/milking_tool' }
  ],
  characterLoadoutMap: {
    7: { id: 7, name: 'L10-Water', actionTypeHrid: '/action_types/combat' },
    9: { id: 9, name: 'Milk', actionTypeHrid: '/action_types/milking', wearableMap: { '/item_locations/milking_tool': '1::/item_locations/inventory::/items/celestial_brush::2' } }
  }
};

test('room loadouts: the game\'s choice, its L-/L10- pair, and a pick over both', () => {
  const character = { loadouts: { 'L-Water': {}, 'L10-Water': {}, Other: {} } };
  assert.deepEqual(plan.monsterKits(character, snapshot, {})['/monsters/giant_scorpion'], ['L-Water', 'L10-Water']);
  assert.deepEqual(plan.monsterKits(character, snapshot, { '/monsters/giant_scorpion': [null, 'Other'] })['/monsters/giant_scorpion'], ['L-Water', 'Other']);
  assert.deepEqual(plan.monsterKits(character, snapshot, { '/monsters/giant_scorpion': [null, 'deleted'] })['/monsters/giant_scorpion'], ['L-Water', 'L10-Water']);
  assert.deepEqual(plan.monsterKits(character, undefined, undefined)['/monsters/siren'], [null, null]);
});

test('skilling stats: the best held copy unless the loadout is exact, plus crates and lab upgrades', () => {
  const data = { crates: ['/items/expert_tea_crate'], items, crateBuffs, multipliers };
  const stats = plan.skillStats(snapshot, '/skills/milking', '9', data);
  assert.ok(Math.abs(stats.speed - (1.05 + 0.021 * multipliers[5])) < 1e-9);
  assert.ok(Math.abs(stats.efficiency - (0.1 + 0.15)) < 1e-9);
  assert.equal(stats.level, 115);
  const exact = structuredClone(snapshot);
  exact.characterLoadoutMap[9].useExactEnhancement = true;
  assert.ok(Math.abs(plan.skillStats(exact, '/skills/milking', '9', data).speed - (1.05 + 0.021 * multipliers[2])) < 1e-9);
  assert.equal(plan.skillStats(snapshot, '/skills/foraging', null, data), null);
  assert.equal(plan.gameLabConfig(snapshot).upgrades.combatDamage, 12);
});

test('skilling gear changed here: unowned pieces count, a slot can be emptied, and hands displace each other', () => {
  const [tool, main, off, two] = ['milking_tool', 'main_hand', 'off_hand', 'two_hand'].map((s) => `/item_locations/${s}`);
  const game = plan.skillGear(snapshot, '9');
  const [brush, level] = game[tool];
  const better = plan.editGear(game, undefined, tool, ['/items/celestial_brush', 20]);
  assert.deepEqual(plan.skillGear(snapshot, '9', better), { ...game, [tool]: ['/items/celestial_brush', 20] });
  assert.equal(plan.skillGear(snapshot, '9', plan.editGear(game, {}, tool, null))[tool], undefined);
  assert.deepEqual(plan.editGear(game, better, tool, [brush, level]), {}, 'the game\'s own piece is no change');

  const oneHanded = { ...snapshot, characterItems: [{ itemHrid: SWORD, enhancementLevel: 0, itemLocationHrid: main }, { itemHrid: '/items/eye_watch', enhancementLevel: 0, itemLocationHrid: off }] };
  const worn = plan.skillGear(oneHanded, null);
  const bow = plan.editGear(worn, {}, two, ['/items/cursed_bow', 0]);
  assert.deepEqual(plan.skillGear(oneHanded, null, bow), { [two]: ['/items/cursed_bow', 0] });
  assert.deepEqual(plan.editGear(worn, bow, main, [BETTER, 3]), { [main]: [BETTER, 3] });
  assert.deepEqual(plan.skillGear(oneHanded, null, plan.editGear(worn, bow, two, null)), worn, 'taken off again, the game\'s are back');

  const run = (gearEdits) => plan.labPayload({ character: { loadouts: {} }, snapshot, picks: { '/skills/milking': ['9'] }, gearEdits, plan: plan.DEFAULT_LAB_PLAN, labConfig: {}, buffsOf: () => [],
    gameData: { items, labCrates: crateBuffs, enhancementMultipliers: multipliers } }).skills['/skills/milking'];
  assert.ok(run({ '/skills/milking': better }).speed > run().speed, 'the run gets it');
  assert.deepEqual(run({ '/skills/foraging': better }), run(), 'only that skill');

  assert.ok(plan.isLabGear({ me: { '/skills/milking': { ...better, [off]: null } } }));
  for (const bad of [[], { me: null }, { me: { s: { slot: 'x' } } }, { me: { s: { slot: ['x'] } } }]) assert.ok(!plan.isLabGear(bad));
});

// The 30/70 split of a combat room's: rust/src/optimizer/tools/lab_run.rs.
test('experience: standing buffs, and the right crate for each kind of room', () => {
  // 0.38 standing, 0.12 lab shop, 0.15 crate.
  const wisdom = [{ typeHrid: '/buff_types/wisdom', flatBoost: 0.38 }];
  const worn = { ...snapshot, characterInfo: { labyrinthExperienceLevel: 12 }, communityActionTypeBuffsMap: { '/action_types/milking': wisdom, '/action_types/combat': wisdom } };
  const data = { crates: ['/items/expert_tea_crate', '/items/expert_coffee_crate'], items, crateBuffs, multipliers };
  assert.ok(Math.abs(plan.skillStats(worn, '/skills/milking', null, data).xp - 1.65) < 1e-9, 'the coffee crate is not for skilling');
  // A gear bonus adds to wisdom in a skilling room (captured: 1.7025 and 0.0980 gave 1.8005), but multiplies it in combat.
  const charmed = (slot, hrid) => ({ ...worn, characterItems: [{ itemHrid: hrid, enhancementLevel: 0, itemLocationHrid: slot }] });
  assert.ok(Math.abs(plan.skillStats(charmed('/item_locations/charm', '/items/advanced_milking_charm'), '/skills/milking', null, data).xp - 1.685) < 1e-9);
});

test('community buffs: the game\'s levels until set here, then in the run\'s stats and experience', () => {
  const buff = (typeHrid, flatBoost) => ({ typeHrid, flatBoost });
  const game = { ...snapshot, characterSkills: ['milking', 'cheesesmithing', 'enhancing'].map((s) => ({ skillHrid: `/skills/${s}`, level: 100 })), communityActionTypeBuffsMap: {
    '/action_types/milking': [buff('/buff_types/gathering', 0.29500000000000004), buff('/buff_types/wisdom', 0.2)], '/action_types/combat': [buff('/buff_types/wisdom', 0.2)],
    '/action_types/cheesesmithing': [buff('/buff_types/efficiency', 0.17), buff('/buff_types/wisdom', 0.2)] } };
  assert.deepEqual(plan.communityLevels(game, {}), { gathering: 20, production: 11, enhancing: 0, experience: 1 });
  assert.deepEqual(plan.communityLevels(game, { community: { gathering: 0 } }), { gathering: 0, production: 11, enhancing: 0, experience: 1 });
  const run = (community) => plan.labPayload({ character: { loadouts: {} }, snapshot: game, plan: { ...plan.DEFAULT_LAB_PLAN, community }, labConfig: {}, buffsOf: () => [],
    gameData: { items, labCrates: crateBuffs, enhancementMultipliers: multipliers } });
  const [before, after] = [run(), run({ gathering: 0, production: 20, enhancing: 20, experience: 20 })];
  const gain = (skill, key) => Number((after.skills[`/skills/${skill}`][key] - before.skills[`/skills/${skill}`][key]).toFixed(9));
  assert.deepEqual([gain('milking', 'double'), gain('cheesesmithing', 'efficiency'), gain('enhancing', 'speed'), gain('milking', 'xp')], [-0.295, 0.027, 0.295, 0.095]);
  assert.ok(Math.abs(after.combatXpBonus - before.combatXpBonus - 0.095) < 1e-9);
  assert.deepEqual(run({ gathering: 20 }), before, 'set to the game\'s level, nothing changes');
});

test('supplies: set here, else the game\'s, else the defaults', () => {
  const game = { characterSetting: { labyrinthRushForExitFloor: 0, labyrinthTorchHrid: '/items/basic_torch' }, characterInfo: { labyrinthTorchCap: 300 } };
  assert.deepEqual(plan.labSupplies(game, { supplies: { shrouds: 3 } }), { rushFloor: 0, torches: 300, torch: '/items/basic_torch', shrouds: 3 });
  assert.deepEqual(plan.labSupplies(undefined, {}), lab.DEFAULT_SUPPLIES);
});

test('a build is stored in the loadout format, under one name per monster and depth', () => {
  const saved = plan.buildLoadout({ equipment: { '/equipment_types/main_hand': { hrid: SWORD, enhancementLevel: 0 } }, abilities: [null, { hrid: '/abilities/cleave', level: 50, triggers: [] }] });
  assert.deepEqual(saved.equipment['/equipment_types/main_hand'], { itemHrid: SWORD, enhancementLevel: 0 });
  assert.equal(saved.abilities.length, 5);
  assert.equal(plan.buildName({ depth: 1 }, 'Siren', 10), 'Lab Siren F10+');
});
