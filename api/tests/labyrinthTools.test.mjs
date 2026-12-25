import test from 'node:test';
import assert from 'node:assert/strict';

const lab = await import('../../shared/labyrinth.js');
const { depthRanges, findLimits, secondsAtLevel, bestBuild } = await import('../lib/labSearch.js');
const { prepareLabRun, runLab } = await import('../lib/tools/labRun.js');
const { default: labBuild } = await import('../lib/tools/labBuild.js');
const plan = await import('../../ui/src/utils/labPlan.js');
const { default: items } = await import('../../src/combatsimulator/data/itemDetailMap.json', { with: { type: 'json' } });
const { default: crateBuffs } = await import('../../src/combatsimulator/data/labyrinthCrateDetailMap.json', { with: { type: 'json' } });
const { default: multipliers } = await import('../../src/combatsimulator/data/enhancementLevelTotalBonusMultiplierTable.json', { with: { type: 'json' } });

// -- the maze --------------------------------------------------------------------

test('floors: bands of twenty, and a floor counts only when its last level is covered', () => {
  assert.deepEqual(lab.floorLevels(10), [200, 219]);
  assert.deepEqual([38, 39, 218, 219].map(lab.floorCleared), [0, 1, 9, 10]);
});

test('a skilling room matches the binomial, and enhancing is worse for losing a level', () => {
  // Level 100 at level 100: p = 0.7, 100 work a success, 1000 wanted: 10 of the 12 actions that fit in 120 s.
  const { chance, seconds } = lab.skillingRoom('/skills/milking', 100, { level: 100 });
  const choose = (n, k) => (k ? (choose(n, k - 1) * (n - k + 1)) / k : 1);
  const exact = [10, 11, 12].reduce((sum, k) => sum + choose(12, k) * 0.7 ** k * 0.3 ** (12 - k), 0);
  assert.ok(Math.abs(chance - exact) < 1e-12);
  assert.ok(seconds > 100 / chance && seconds < 120 / chance);
  const at = (stats) => lab.skillingRoom('/skills/enhancing', 200, { level: 200, ...stats }).chance;
  assert.ok(at({ success: 0.2 }) > at({}));
});

const openTo = (limit) => (_room, level) => (level <= limit ? 30 : Infinity);
const total = (floors, key) => floors.reduce((sum, f) => sum + f.arrive * f[key], 0);

test('runDepth: rushing spends one torch a room on the shortest way; without shrouds a closed floor ends the run', () => {
  const floors = lab.runDepth(openTo(59), { runs: 50, rushFloor: 24, torch: '/items/basic_torch', shrouds: 0 });
  assert.deepEqual(floors.slice(0, 2).map((f) => [f.open, f.arrive, f.cross, f.torches, f.shrouds]), [[1, 1, 1, 6, 0], [1, 1, 1, 8, 0]]);
  assert.equal(floors[2].arrive, 1);
  assert.ok(floors[2].cross < 0.2, 'only treasure rooms are left on floor 3');
  // Corner to corner on the 4x4 grid is five rooms between; at most one is a free treasure room.
  assert.ok(floors[0].minutes <= 2.5 && floors[0].minutes >= 2);
});

test('runDepth: shrouds cross closed floors, cost no torch and are never overspent', () => {
  const run = (shrouds) => lab.runDepth(openTo(59), { runs: 100, rushFloor: 24, torch: '/items/basic_torch', shrouds });
  assert.ok(run(24).length > run(0).length);
  const floors = run(24);
  assert.ok(total(floors, 'shrouds') <= 24);
  // Floor 3 is 6x6: ten rooms entered, shrouded or by torch.
  assert.ok(Math.abs(floors[2].torches + floors[2].shrouds - 10) < 1e-9);
});

test('runDepth: past the rush floor whole floors are cleared, but not at the cost of depth', () => {
  const [rush, clear] = [24, 1].map((rushFloor) => lab.runDepth(openTo(219), { runs: 100, rushFloor }));
  const last = (floors) => floors.findLast((f) => f.arrive >= 0.5).floor;
  assert.equal(last(clear), last(rush));
  // Floor 2 is 5x5: 24 rooms, two of them treasure, at 80% of a torch each.
  assert.ok(Math.abs(clear[1].torches - 24 * 0.8) < 1);
  assert.equal(clear[1].treasure, 2);
  assert.deepEqual([4, 5, 8].map((i) => clear[i].chests.toFixed(6)), ['0.000000', '1.000000', '1.600000']); // floors 5, 6 and 9
  assert.ok(total(clear, 'boxes') > total(rush, 'boxes'));
  assert.ok(total(clear, 'torches') <= 400 && total(clear, 'torches') > 350);
});

// -- the search for a limit --------------------------------------------------------

/** A pool whose clear time is `seconds(job)`. */
const fakePool = (seconds, log = []) => async (jobs) => jobs.map((job) => {
  log.push(job);
  const s = seconds(job);
  return { id: job.id, metrics: { clearRatePercent: Math.min(100, 6000 / s), clearsPerHour: 3600 / s, labyrinthAttempts: 100 } };
});
const search = { target: { mode: 'time', value: 120 }, attempts: 100, crates: [], seed: 1 };

test('findLimits: finds the last level that meets the target, from any hint, in few tries', async () => {
  for (const limit of [20, 21, 87, 200, 333, 499, 500]) {
    for (const hint of [20, 200, 480]) {
      const log = [];
      const [found] = await findLimits([{ id: 'a', monster: '/monsters/siren', dto: {}, low: 20, high: 500, hint }],
        { ...search, evaluate: fakePool((job) => (job.labyrinthConfig.roomLevel <= limit ? 60 : 200), log) });
      assert.ok(found.limit <= limit && found.limit >= limit - 1, `${limit} from ${hint}: ${found.limit}`);
      assert.ok(log.length <= 14, `${log.length} tries for ${limit} from ${hint}`);
    }
  }
});

test('findLimits: a range failed at its lowest level says so; secondsAtLevel interpolates and stops at the limit', async () => {
  const evaluate = fakePool((job) => job.labyrinthConfig.roomLevel / 2);
  const range = { monster: '/monsters/siren', dto: {}, low: 20, high: 500 };
  const [none] = await findLimits([{ ...range, id: 'a', low: 300 }], { ...search, evaluate });
  assert.equal(none.limit, 299);
  const [found] = await findLimits([{ ...range, id: 'a' }], { ...search, evaluate, fill: true });
  assert.ok(Math.abs(secondsAtLevel(found, 71) - 35.5) < 1e-9);
  assert.equal(secondsAtLevel(found, found.limit + 1), Infinity);
});

test('depthRanges: the swap floor belongs to the second loadout', () => {
  assert.deepEqual(depthRanges(null), [{ depth: 0, low: 20, high: 500 }]);
  assert.deepEqual(depthRanges(10).map((r) => [r.low, r.high]), [[20, 199], [200, 500]]);
});

// -- the tools ---------------------------------------------------------------------

const SWORD = '/items/cheese_sword';
const BETTER = '/items/azure_sword';
const playerDTO = (weapon) => ({ hrid: 'player1', attackLevel: 100, meleeLevel: 100, defenseLevel: 100, staminaLevel: 100, intelligenceLevel: 100, rangedLevel: 100, magicLevel: 100,
  equipment: { '/equipment_types/main_hand': { hrid: weapon, enhancementLevel: 0 } }, abilities: [null, null, null, null, null], food: [], drinks: [], houseRooms: {}, achievements: {} });
const allRooms = (a, b) => Object.fromEntries(lab.LAB_MONSTERS.map((m) => [m, [a, b]]));

test('Full Run: one range per loadout, split only where the two differ, and unknown rooms are named', async () => {
  const body = { kits: { A: { player: playerDTO(SWORD) }, B: { player: playerDTO(BETTER) } }, rooms: { ...allRooms('A', 'B'), '/monsters/mimic': ['A', 'A'], '/monsters/siren': ['gone', null] },
    swapFloor: 10, skills: { '/skills/milking': { name: 'M', level: 300, efficiency: 0.5, speed: 1, success: 0.2, double: 0 } } };
  const prepared = prepareLabRun(body);
  assert.equal(prepared.ranges.length, 8 * 2 + 1);
  assert.equal(prepared.echo.missing.length, 9 + 1);
  assert.ok(prepared.echo.missing.includes('/monsters/siren'));
  const result = await runLab(prepared, { evaluate: fakePool((job) => (job.labyrinthConfig.roomLevel <= 230 ? 60 : 500)), seedBase: 1, onProgress() {} });
  const cyclops = result.rows.filter((r) => r.hrid === '/monsters/cyclops');
  assert.deepEqual(cyclops.map((r) => [r.kit, r.low, r.high]), [['A', 20, 199], ['B', 200, 500]]);
  assert.equal(cyclops[0].limit, 199);
  assert.ok(cyclops[1].limit >= 229 && cyclops[1].limit <= 230);
  assert.equal(result.everyRoom, 10);
  assert.ok(result.deepest >= 12, 'every room to 230 and twelve shrouds: past floor 11');
  assert.deepEqual(result.supplies, lab.DEFAULT_SUPPLIES);
  assert.equal(prepareLabRun({ ...body, supplies: { rushFloor: 6, torch: 'x' } }).echo.supplies.rushFloor, 6);
  assert.throws(() => prepareLabRun({ kits: {} }), /no combat loadout/);
});

test('Lab Builds: owned gear that helps is worn, and a build no better than the assigned loadout is not offered', async () => {
  const kits = { A: { name: 'A', dto: playerDTO(SWORD), triggerMemory: {} } };
  const setup = { id: 'x', monster: '/monsters/siren', low: 20, high: 500, kits, assigned: 'A', ownedAbilities: {}, ...search, signal: undefined };
  const weapon = (job) => job.playerDTOs[0].equipment['/equipment_types/main_hand']?.hrid;
  const evaluate = fakePool((job) => (job.labyrinthConfig.roomLevel / (weapon(job) === BETTER ? 2 : weapon(job) === SWORD ? 1 : 0.5)) * (1 + (job.seed % 7) / 1000));
  const owned = [SWORD, BETTER].map((itemHrid) => ({ itemHrid, enhancementLevel: 0 }));
  const build = await bestBuild({ ...setup, owned, evaluate });
  assert.equal(build.kit.equipment['/equipment_types/main_hand'].hrid, BETTER);
  assert.equal(build.unchanged, false);
  assert.ok(build.after.limit > build.before.limit + 80);
  const same = await bestBuild({ ...setup, owned: owned.slice(0, 1), evaluate });
  assert.equal(same.unchanged, true);
  assert.equal(same.after.limit, same.before.limit);
  assert.equal(same.kit.equipment['/equipment_types/main_hand'].hrid, SWORD);
});

test('Lab Builds refuses with no monster ticked, and previews that as nothing to build', () => {
  const body = { kits: { A: { player: playerDTO(SWORD) } }, monsters: [] };
  assert.equal(labBuild.preview(body).builds, 0);
  assert.throws(() => labBuild.plan(body), /Tick at least one monster/);
  assert.equal(labBuild.preview({ ...body, monsters: ['/monsters/siren'], swapFloor: 10 }).builds, 2);
});

test('both tools run end to end on the real engine', async () => {
  const { planTool, runPlanned } = await import('../lib/optimizerTool.js');
  const { createSimulationPool } = await import('../lib/triggerSearch/pool.js');
  const { default: labRun } = await import('../lib/tools/labRun.js');
  const { BUILDS, toCsimPlayer } = await import('../bench/builds.mjs');
  const { default: abilityData } = await import('../../src/combatsimulator/data/abilityDetailMap.json', { with: { type: 'json' } });
  const player = toCsimPlayer(BUILDS.melee, { level: 100, index: 1, items, abilityData });
  const body = { kits: { A: { player } }, rooms: { '/monsters/siren': ['A', null] }, monsters: ['/monsters/siren'], starts: 1, attempts: 50,
    owned: [{ itemHrid: BETTER, enhancementLevel: 0 }], ownedAbilities: { '/abilities/cleave': 50 }, target: { mode: 'time', value: 300 } };
  const last = {};
  for (const tool of [labRun, labBuild]) {
    await runPlanned(planTool(tool, body).planned, { poolSize: 1, createPool: (size) => createSimulationPool({ size }), send: (frame) => { last[tool.path] = frame; } });
    assert.equal(last[tool.path].type, 'result', JSON.stringify(last[tool.path]).slice(0, 300));
  }
  const [row] = last['lab-run'].result.rows;
  assert.ok(row.limit >= 20 && row.limit < 500, `limit ${row.limit}`);
  const [build] = last['lab-build'].result.rows;
  assert.ok(build.after.limit >= build.before.limit);
});

// -- the page's half ---------------------------------------------------------------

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

test('supplies: set here, else the game\'s, else the defaults', () => {
  const game = { characterSetting: { labyrinthRushForExitFloor: 0, labyrinthTorchHrid: '/items/basic_torch' }, characterInfo: { labyrinthTorchCap: 300 } };
  assert.deepEqual(plan.labSupplies(game, { supplies: { shrouds: 3 } }), { rushFloor: 0, torches: 300, torch: '/items/basic_torch', shrouds: 3 });
  assert.deepEqual(plan.labSupplies(undefined, {}), lab.DEFAULT_SUPPLIES);
});

test('a build is stored in the loadout format, under one name per monster and depth', () => {
  const saved = plan.buildLoadout({ equipment: playerDTO(SWORD).equipment, abilities: [null, { hrid: '/abilities/cleave', level: 50, triggers: [] }] });
  assert.deepEqual(saved.equipment['/equipment_types/main_hand'], { itemHrid: SWORD, enhancementLevel: 0 });
  assert.equal(saved.abilities.length, 5);
  assert.equal(plan.buildName({ depth: 1 }, 'Siren', 10), 'Lab Siren F10+');
});
