import test from 'node:test';
import assert from 'node:assert/strict';

const lab = await import('../../shared/labyrinth.js');
const { averageSeconds, depthRanges, findLimits, levelsToAverage, secondsAtLevel, bestBuild, changesFrom } = await import('../lib/labSearch.js');
const { combatXp, prepareLabRun, runLab } = await import('../lib/tools/labRun.js');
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

test('rushThatLasts: the lowest rush floor whose runs do not run out of torches', () => {
  const options = { runs: 100, rushFloor: 1 };
  const short = (rushFloor, more) => lab.shortShare(lab.runDepth(openTo(219), { ...options, rushFloor, ...more }));
  assert.ok(short(1) > 0.5);
  assert.equal(short(1, { torches: 5000 }), 0);
  const rush = lab.rushThatLasts(openTo(219), options);
  assert.ok(rush > 1 && rush < 12, `rush ${rush}`);
  assert.ok(short(rush) <= lab.SHORT_RUNS && short(rush - 1) > lab.SHORT_RUNS);
  assert.equal(lab.rushThatLasts(openTo(219), { ...options, torches: 10 }), null, 'too few even straight to the exits');
});

test('rewards: exit and room tokens, boxes by kind, and what the boxes hold', async () => {
  const { default: loot } = await import('../../src/combatsimulator/data/openableLootDropMap.json', { with: { type: 'json' } });
  const run = (rooms) => lab.runDepth(openTo(139), { rooms, runs: 20, rushFloor: 0, torches: 5000, shrouds: 0 });
  const [skills, monsters] = [run(lab.LAB_SKILLS), run(lab.LAB_MONSTERS)];
  // Floor 6, 8x8: 56 rooms at 30% of a token, 6 treasure rooms of 6, the exit's 30 + 5; boxes 56 * 6% + 6 * 60% + 3.
  assert.ok(Math.abs(skills[5].tokens - (56 * 0.3 + 36 + 35)) < 1e-6);
  assert.ok(Math.abs(skills[5].boxes - 9.96) < 1e-6);
  assert.ok(Math.abs(skills[5].combatBoxes - 3.3) < 1e-6);
  assert.ok(Math.abs(monsters[5].combatBoxes - 6.66) < 1e-6);
  assert.ok(Math.abs(skills[5].cleared['/skills/milking'] / 129.5 - 5.6) < 2.5, 'about a tenth of 56 rooms, at level 120-139');
  const got = plan.runDrops({ tokens: 1000, runes: 0.1, chests: 10, boxes: 100, combatBoxes: 40 }, loot);
  const want = { '/items/labyrinth_token': 1175, '/items/pathbreaker_lodestone': 0.4, '/items/explorers_compass': 1.2, '/items/seal_of_efficiency': 9, '/items/seal_of_damage': 6,
    '/items/seal_of_wisdom': 7.5, '/items/labyrinth_refinement_shard': 18.75, '/items/purity_rune': 0.1 };
  for (const key of Object.keys(want)) assert.ok(Math.abs(got[key] - want[key]) < 1e-9, `${key}: ${got[key]}`);
  // The same number for every kind, as the page says.
  const rate = (box, hrid) => loot[box].filter((d) => d.itemHrid.includes(hrid) && !/wisdom|rare_find/.test(d.itemHrid)).map((d) => d.dropRate);
  assert.deepEqual(rate('/items/purdoras_box_combat', 'lodestone'), [0.01, 0.01, 0.01]);
  for (const box of ['skilling', 'combat']) assert.deepEqual(rate(`/items/purdoras_box_${box}`, 'seal_of'), Array(5).fill(0.1));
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
  // No snapshot, no experience; with one, milking to its limit and the sword's style, bonuses applied to every room.
  assert.equal(result.xp, null);
  const xpAt = async (combatXpBonus) => (await runLab(prepareLabRun({ ...body, combatXpBonus }), { evaluate: fakePool(() => 60), seedBase: 1, onProgress() {} })).xp;
  const [plain, half] = [await xpAt(0), await xpAt(0.5)];
  assert.ok(Math.abs(half['/skills/melee'] / plain['/skills/melee'] - 1.5) < 1e-9);
  assert.equal(half['/skills/milking'], plain['/skills/milking']);
  assert.ok(result.deepest >= 12, 'every room to 230 and twelve shrouds: past floor 11');
  assert.equal(result.torchesShort, null);
  const few = await runLab(prepareLabRun({ ...body, supplies: { torches: 250 } }), { evaluate: fakePool((job) => (job.labyrinthConfig.roomLevel <= 230 ? 60 : 500)), seedBase: 1, onProgress() {} });
  assert.ok(few.torchesShort.share > lab.SHORT_RUNS && few.torchesShort.rushFloor > few.supplies.rushFloor);
  assert.equal(result.deepest, Math.max(...result.floors.filter((f) => f.arrive > 0).map((f) => f.floor)), 'the last floor any run gets to');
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

test('Lab Builds: the changes are from the assigned loadout, also when the search began at another', async () => {
  const kits = { A: { name: 'A', dto: playerDTO(SWORD), triggerMemory: {} }, B: { name: 'B', dto: playerDTO(BETTER), triggerMemory: {} } };
  const evaluate = fakePool((job) => job.labyrinthConfig.roomLevel / (job.playerDTOs[0].equipment['/equipment_types/main_hand']?.hrid === BETTER ? 2 : 1));
  const build = await bestBuild({ id: 'x', monster: '/monsters/siren', low: 20, high: 500, kits, assigned: 'A', owned: [], ownedAbilities: {}, ...search, evaluate });
  assert.equal(build.from, 'A');
  assert.equal(build.unchanged, false);
  assert.deepEqual(build.steps, [{ label: `Main Hand: ${items[SWORD].name} +0 → ${items[BETTER].name} +0` }]);
});

test('Lab Builds: a build keeps the assigned loadout\'s charm and never lists one as a change', async () => {
  const CHARM = '/equipment_types/charm';
  const kit = (name, weapon, charm) => {
    const dto = playerDTO(weapon);
    return { name, triggerMemory: {}, dto: { ...dto, equipment: { ...dto.equipment, ...(charm && { [CHARM]: { hrid: `/items/expert_${charm}_charm`, enhancementLevel: 3 } }) } } };
  };
  const evaluate = fakePool((job) => job.labyrinthConfig.roomLevel / (job.playerDTOs[0].equipment['/equipment_types/main_hand']?.hrid === BETTER ? 2 : 1));
  for (const mine of ['defense', null]) {
    const kits = { A: kit('A', SWORD, mine), B: kit('B', BETTER, 'attack') };
    const build = await bestBuild({ id: 'x', monster: '/monsters/siren', low: 20, high: 500, kits, assigned: 'A', owned: [], ownedAbilities: {}, ...search, evaluate });
    assert.deepEqual(build.kit.equipment[CHARM], kits.A.dto.equipment[CHARM]);
    assert.deepEqual(build.steps, [{ label: `Main Hand: ${items[SWORD].name} +0 → ${items[BETTER].name} +0` }]);
  }
});

test('rooms a run clears: the way between the corners up to the rush floor, every room but the treasure after it', () => {
  assert.deepEqual([20, 39, 80, 100, 199].map((level) => lab.roomsAtLevel(level, 4)), [5, 5, 11, 57, 56]);
  assert.equal(lab.roomsAtLevel(20, 0), 13);
  // Two bands of 20 levels, 5 and 7 rooms: the average of the level itself, up to the limit.
  const itself = (limit) => ({ limit, samples: [20, limit].map((level) => ({ level, seconds: level })) });
  assert.ok(Math.abs(averageSeconds(itself(59), 20, 4) - (5 * 29.5 + 7 * 49.5) / 12) < 1e-9);
  assert.ok(Math.abs(averageSeconds(itself(39), 20, 4) - 29.5) < 1e-9);
  assert.equal(averageSeconds({ limit: 19, samples: [] }, 20, 4), Infinity);
  for (const [high, rushFloor] of [[39, 4], [199, 0], [199, 4], [199, 24], [479, 4]]) {
    const levels = levelsToAverage(20, high, rushFloor);
    assert.equal(levels.length, 5);
    const mean = levels.reduce((a, b) => a + b) / 5;
    assert.ok(Math.abs(mean - averageSeconds(itself(high), 20, rushFloor)) < 1 + (high - 20) / 40, `${levels} to ${high}, rushing to ${rushFloor}`);
  }
});

const weaponOf = (job) => job.playerDTOs[0].equipment['/equipment_types/main_hand']?.hrid;
/** The best build when the sword takes `sword(level)` seconds and the owned (or saved) better one `other(level)`. */
const swordOr = (sword, other, { saved = false, log = [], ...rest } = {}) => bestBuild({ id: 'x', monster: '/monsters/siren', low: 20, high: 199, belowSwap: true,
  kits: { A: { name: 'A', dto: playerDTO(SWORD), triggerMemory: {} }, ...(saved && { B: { name: 'B', dto: playerDTO(BETTER), triggerMemory: {} } }) },
  assigned: 'A', owned: saved ? [] : [{ itemHrid: BETTER, enhancementLevel: 0 }], ownedAbilities: {}, ...search,
  evaluate: fakePool((job) => ({ [SWORD]: sword, [BETTER]: other }[weaponOf(job)]?.(job.labyrinthConfig.roomLevel) ?? 1000) * (1 + (job.seed % 7) / 1000), log), ...rest });

test('Lab Builds below the swap floor: faster on average wins though slower at the top level', async () => {
  for (const saved of [false, true]) {
    const build = await swordOr(() => 50, (level) => (level <= 180 ? 20 : 100), { saved });
    assert.equal(build.kit.equipment['/equipment_types/main_hand'].hrid, BETTER);
    assert.deepEqual([build.before.limit, build.after.limit], [199, 199]);
    assert.ok(Math.abs(build.before.average - 50) < 0.5);
    assert.ok(build.after.average < 40 && build.after.seconds > 99);
    if (!saved) assert.ok(build.steps[0].level === null && build.steps[0].deltaPct > 0.2);
  }
});

test('Lab Builds below the swap floor: a faster build that does not cover the range loses', async () => {
  for (const saved of [false, true]) {
    const build = await swordOr(() => 50, (level) => (level <= 190 ? 10 : 200), { saved });
    assert.equal(build.unchanged, true);
    assert.equal(build.kit.equipment['/equipment_types/main_hand'].hrid, SWORD);
  }
  // When neither covers it, the deeper, however slow.
  const build = await swordOr((level) => (level <= 100 ? 10 : 200), (level) => (level <= 150 ? 90 : 200), { saved: true });
  assert.equal(build.kit.equipment['/equipment_types/main_hand'].hrid, BETTER);
  assert.ok(Math.abs(build.before.average - 10) < 0.5, 'averaged up to its own limit');
});

test('Lab Builds below the swap floor: a build that never clears a room loses to one that does', async () => {
  const build = await swordOr(() => 50, (level) => (level > 90 && level < 199 ? Infinity : 1));
  assert.equal(build.kit.equipment['/equipment_types/main_hand'].hrid, SWORD);
});

test('Lab Builds below the swap floor: one swap that proves too slow at the top does not take the others with it', async () => {
  const [FEET, BOOTS] = ['/equipment_types/feet', '/items/azure_boots'];
  const owned = [BETTER, BOOTS].map((itemHrid) => ({ itemHrid, enhancementLevel: 0 }));
  // The boots are a little faster, but miss the target at the top when looked at again: after the round, or only at the end.
  for (const missesAt of [2, 3]) {
    let looks = 0;
    const evaluate = fakePool((job) => {
      const boots = job.playerDTOs[0].equipment[FEET]?.hrid === BOOTS;
      const level = job.labyrinthConfig.roomLevel;
      if (boots && level === 199 && !job.id.includes('#') && (looks += 1) >= missesAt) return 130;
      return ({ [SWORD]: 50, [BETTER]: 30 }[weaponOf(job)] ?? 1000) - (boots ? 5 : 0) + (job.seed % 7) / 1000;
    });
    const build = await swordOr(null, null, { owned, evaluate });
    assert.equal(build.kit.equipment['/equipment_types/main_hand'].hrid, BETTER);
    assert.equal(build.kit.equipment[FEET]?.hrid, undefined);
    assert.equal(build.after.limit, 199);
    assert.equal(build.steps.length, 1);
  }
});

test('Lab Builds below the swap floor: when the fastest few all fail at the top, the next few are tried', async () => {
  const swords = ['verdant', 'azure', 'burble', 'crimson', 'rainbow'].map((n) => `/items/${n}_sword`);
  // The first four are faster still, but too slow at the top.
  const evaluate = fakePool((job) => {
    const at = swords.indexOf(weaponOf(job));
    if (at < 0) return weaponOf(job) === SWORD ? 50 : 1000;
    return at === 4 ? 40 : job.labyrinthConfig.roomLevel === 199 ? 200 : 10 + at;
  });
  const build = await swordOr(null, null, { owned: swords.map((itemHrid) => ({ itemHrid, enhancementLevel: 0 })), evaluate });
  assert.equal(build.kit.equipment['/equipment_types/main_hand'].hrid, swords[4]);
});

test('Lab Builds below the swap floor: a loadout that reached the top by luck is still improved there', async () => {
  // The sword really takes 125 s at the top, and only its first look says less; the better one is slower lower down.
  let looks = 0;
  const evaluate = fakePool((job) => {
    const level = job.labyrinthConfig.roomLevel;
    if (weaponOf(job) === BETTER) return level < 150 ? 60 : 80;
    return weaponOf(job) !== SWORD ? 1000 : level < 150 ? 40 : level === 199 && (looks += 1) === 1 ? 110 : 125 - 2 * (199 - level);
  });
  const build = await swordOr(null, null, { evaluate });
  assert.equal(build.kit.equipment['/equipment_types/main_hand'].hrid, BETTER);
  assert.deepEqual([build.before.capped, build.after.capped], [false, true]);
});

test('Lab Builds below the swap floor: one unlucky first look at the top does not decide the measure or the start', async () => {
  // `unlucky` meets the target at the top, but not on its first look there.
  const pool = (unlucky, seconds) => {
    let looks = 0;
    return fakePool((job) => {
      const [weapon, level] = [weaponOf(job), job.labyrinthConfig.roomLevel];
      return weapon === unlucky && level === 199 && !job.id.includes('#') && (looks += 1) === 1 ? 125 : seconds[weapon]?.(level) ?? 1000;
    });
  };
  // The assigned one: the owned sword is quicker on average, slower near the top.
  const measure = await swordOr(null, null, { evaluate: pool(SWORD, { [SWORD]: (level) => (level < 180 ? 40 : 100), [BETTER]: (level) => (level < 180 ? 20 : 119) }) });
  // Another saved one of the same style.
  const start = await swordOr(null, null, { saved: true, evaluate: pool(BETTER, { [SWORD]: () => 60, [BETTER]: (level) => (level < 180 ? 20 : 110) }) });
  for (const build of [measure, start]) assert.equal(build.kit.equipment['/equipment_types/main_hand'].hrid, BETTER);
});

test('Lab Builds below the swap floor: a fast build lost to bad luck is still in the final comparison', async () => {
  const [FEET, BOOTS, SLOW] = ['/equipment_types/feet', '/items/azure_boots', '/items/burble_sword'];
  const looks = { [BETTER]: 0, [BOOTS]: 0 };
  let [confirming, sawSlow] = [false, false];
  // The better sword holds the top for a round, then looks too slow there until the end; the slow one holds it throughout.
  const evaluate = fakePool((job) => {
    const [weapon, level] = [weaponOf(job), job.labyrinthConfig.roomLevel];
    const boots = job.playerDTOs[0].equipment[FEET]?.hrid === BOOTS;
    if (confirming && weapon === SLOW) sawSlow = true;
    if (weapon === SWORD) return boots ? 80 : 70;
    if (weapon === SLOW) return boots ? 70 : 60;
    if (weapon !== BETTER) return 1000;
    if (level === 199 && !job.id.includes('#') && !confirming && (looks[boots ? BOOTS : BETTER] += 1) > (boots ? 1 : 2)) return 130;
    return level < 180 ? (boots ? 15 : 20) : boots ? 115 : 110;
  });
  const build = await swordOr(null, null, { owned: [BETTER, BOOTS, SLOW].map((itemHrid) => ({ itemHrid, enhancementLevel: 0 })), evaluate,
    onStep: (label) => { confirming ||= label === 'confirming'; } });
  assert.ok(sawSlow, 'the search ended at the slow one');
  assert.equal(build.kit.equipment['/equipment_types/main_hand'].hrid, BETTER);
  assert.equal(build.after.limit, 199);
});

test('Lab Builds from the swap floor on, or without one: the time at the top level decides, as before', async () => {
  for (const range of [{ low: 200, high: 500 }, { low: 20, high: 500 }]) {
    const log = [];
    const build = await swordOr(() => 50, (level) => (level <= 480 ? 20 : 100), { ...range, belowSwap: undefined, log });
    assert.equal(build.unchanged, true);
    assert.deepEqual(build.after, { limit: 500, seconds: build.after.seconds, capped: true });
    assert.ok(log.filter((job) => job.id.includes('#')).every((job) => job.labyrinthConfig.roomLevel === 500), 'changes are scored at one level');
  }
});

test('Lab Builds: the request\'s rush floor weighs the floors, and only below the swap floor', async () => {
  // Quicker up to floor 5, slower after it: worth it only when the later floors are rushed too.
  const seconds = { [SWORD]: () => 48, [BETTER]: (level) => (level < 120 ? 10 : 70) };
  const rows = async (rushFloor) => {
    const { run } = labBuild.plan({ kits: { A: { player: playerDTO(SWORD) } }, rooms: allRooms('A', 'A'), monsters: ['/monsters/siren'], swapFloor: 10,
      owned: [{ itemHrid: BETTER, enhancementLevel: 0 }], supplies: { rushFloor } });
    return (await run({ evaluate: fakePool((job) => seconds[weaponOf(job)]?.(job.labyrinthConfig.roomLevel) ?? 1000), onProgress() {} })).rows;
  };
  const weapons = async (rushFloor) => (await rows(rushFloor)).map((row) => row.kit.equipment['/equipment_types/main_hand'].hrid);
  assert.deepEqual(await weapons(4), [SWORD, SWORD]);
  assert.deepEqual(await weapons(9), [BETTER, SWORD]);
  assert.deepEqual((await rows(4)).map((row) => 'average' in row.after), [true, false]);
});

test('changesFrom: swaps, a new cast order and triggers, and nothing between equals', () => {
  const dto = (...names) => ({ equipment: {}, abilities: names.map((n) => n && { hrid: `/abilities/${n}`, level: 1, triggers: [] }) });
  const labels = (a, b) => changesFrom(a, b).map((s) => s.label);
  const a = dto('insanity', 'berserk', 'precision', 'puncture', 'frenzy');
  assert.deepEqual(labels(a, a), []);
  assert.deepEqual(labels(a, dto('invincible', 'berserk', 'toughness', 'puncture', 'frenzy')), ['Aura: Insanity → Invincible', 'Ability: Precision → Toughness']);
  assert.deepEqual(labels(a, dto('insanity', 'precision', 'berserk', 'puncture', 'frenzy')), ['Cast order: Precision → Berserk → Puncture → Frenzy']);
  assert.deepEqual(labels(a, dto('insanity', 'berserk', 'precision', 'puncture')), ['Ability: Frenzy → empty']);
  const other = structuredClone(a);
  const trigger = (condition, comparator, value) => ({ dependencyHrid: '/combat_trigger_dependencies/self', conditionHrid: `/combat_trigger_conditions/${condition}`,
    comparatorHrid: `/combat_trigger_comparators/${comparator}`, value });
  other.abilities[1].triggers = [trigger('missing_hp', 'greater_than_equal', 500), trigger('berserk', 'is_inactive', 0)];
  assert.deepEqual(labels(a, other), ['Ability: Berserk, other triggers: whenever ready → My Missing Hp >= 500 and My Berserk Is Inactive']);
  const same = structuredClone(other);
  delete same.abilities[1].triggers[1].value; // not read by Is Inactive
  assert.deepEqual(labels(other, same), []);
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

test('experience: standing buffs, the right crate for each kind of room, and the 30/70 split', () => {
  // 0.38 standing, 0.12 lab shop, 0.15 crate.
  const wisdom = [{ typeHrid: '/buff_types/wisdom', flatBoost: 0.38 }];
  const worn = { ...snapshot, characterInfo: { labyrinthExperienceLevel: 12 }, communityActionTypeBuffsMap: { '/action_types/milking': wisdom, '/action_types/combat': wisdom } };
  const data = { crates: ['/items/expert_tea_crate', '/items/expert_coffee_crate'], items, crateBuffs, multipliers };
  assert.ok(Math.abs(plan.skillStats(worn, '/skills/milking', null, data).xp - 1.65) < 1e-9, 'the coffee crate is not for skilling');
  // A gear bonus adds to wisdom in a skilling room (captured: 1.7025 and 0.0980 gave 1.8005), but multiplies it in combat.
  const charmed = (slot, hrid) => ({ ...worn, characterItems: [{ itemHrid: hrid, enhancementLevel: 0, itemLocationHrid: slot }] });
  assert.ok(Math.abs(plan.skillStats(charmed('/item_locations/charm', '/items/advanced_milking_charm'), '/skills/milking', null, data).xp - 1.685) < 1e-9);
  const ranged = combatXp({ ...playerDTO(SWORD), equipment: { '/equipment_types/two_hand': { hrid: '/items/cursed_bow', enhancementLevel: 0 }, '/equipment_types/charm': { hrid: '/items/expert_ranged_charm', enhancementLevel: 0 } } }, 0.65);
  assert.deepEqual(Object.keys(ranged), ['/skills/ranged']);
  assert.ok(Math.abs(ranged['/skills/ranged'] - 1.65 * 1.05) < 1e-9);
  const xp = combatXp(playerDTO(SWORD), 0.65);
  assert.ok(Math.abs(Object.values(xp).reduce((a, b) => a + b) - 1.65) < 1e-9);
  assert.ok(Math.abs(xp['/skills/melee'] / 1.65 - (0.3 + 0.14)) < 1e-9 || Math.abs(xp['/skills/attack'] / 1.65 - (0.3 + 0.14)) < 1e-9, 'no charm: the rest is spread over five skills');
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
  const saved = plan.buildLoadout({ equipment: playerDTO(SWORD).equipment, abilities: [null, { hrid: '/abilities/cleave', level: 50, triggers: [] }] });
  assert.deepEqual(saved.equipment['/equipment_types/main_hand'], { itemHrid: SWORD, enhancementLevel: 0 });
  assert.equal(saved.abilities.length, 5);
  assert.equal(plan.buildName({ depth: 1 }, 'Siren', 10), 'Lab Siren F10+');
});
