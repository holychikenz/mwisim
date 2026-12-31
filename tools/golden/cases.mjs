// The pure functions: one line per call. `args` is keyed by the JS parameter names, and a
// destructured parameter is called `options`. An argument left out is absent, so its default applies.

/** A module of the JS under test, or null in a checkout where Rust has taken it over. */
const jsModule = (js, file) => js(file).catch((e) => { if (e.code === 'ERR_MODULE_NOT_FOUND') return null; throw e; });
/** `calls(prefix, module)(name, params, [[arg, …], …])` records module[name](...args) per argument list; what the module no longer has is asked of Rust's `call`. */
const calls = (put, prefix, mod, call) => async (name, params, lists) => {
  for (const list of lists) {
    const args = Object.fromEntries(list.map((v, i) => [params[i], v]));
    await put(`${prefix}.${name}`, args, () => (mod?.[name] ? mod[name](...structuredClone(list)) : call(`${prefix}.${name}`, args)));
  }
};
/** Every export that is not a function; with no module, Rust's. */
const constants = (put, module, mod, call) => put('constants', { module }, () => (mod ? Object.fromEntries(Object.entries(mod).filter(([, v]) => typeof v !== 'function')) : call('constants', { module })));
/** A small rule the inputs are built with: its JS in a checkout that still has it, else Rust. */
const rule = async (js, file, name, ported) => (await js(file).catch(() => null))?.[name] ?? ported((await js('shared/wasm.js')).call);
const one = (list) => list.map((v) => [v]);
const range = (n, f) => Array.from({ length: n }, (_, i) => f(i));
const HOUR = 3600e9;

/** Inputs that Number(), ?? and || each read differently. */
const ODD = [undefined, null, '', ' ', '5', ' 5 ', '1e3', 'x', 0, -0, 1, 2.5, -3, 1e21, NaN, Infinity, -Infinity, true, false];

// -- js, math ------------------------------------------------------------------------

/** Doubles of every kind: any bits, ties, integers around 2^53, decimals people write, powers of ten. */
function numbers(random) {
  const view = new DataView(new ArrayBuffer(8));
  const bits = () => { view.setUint32(0, random() * 2 ** 32); view.setUint32(4, random() * 2 ** 32); return view.getFloat64(0); };
  return [0, -0, 1, -1, 0.1, 0.5, 1.5, 2.5, 5e-324, Number.MAX_VALUE, Number.MIN_VALUE, Number.EPSILON, NaN, Infinity, -Infinity, 2 ** 53, 2 ** 53 + 2, 123456789012345680000,
    1e21, 1e-7, 1e-6, 999999999999999900000, ...range(43, (i) => 10 ** (i - 21)),
    ...range(600, bits).filter(Number.isFinite), ...range(400, () => Math.round(random() * 1e6) / 1000), ...range(300, () => (random() - 0.5) * 10 ** Math.floor(random() * 30 - 8)),
    ...range(300, () => (Math.floor(random() * 2 ** 53) * 2 + 1) / 2 ** Math.floor(random() * 6)), ...range(200, () => Math.floor(random() * 2000) / 8 + 1 / 16)];
}

async function jsHelpers({ put, random }) {
  const xs = numbers(random);
  await put('js.numStr', { xs }, () => xs.map(String));
  const some = xs.filter((_, i) => i < 65 || i % 4 === 0);
  for (let d = 0; d <= 6; d += 1) await put('js.toFixed', { xs: some, d }, () => some.map((x) => x.toFixed(d)));

  const ascii = range(95, (i) => String.fromCharCode(32 + i));
  const compare = (a, b) => Math.sign(a.localeCompare(b));
  for (const a of ascii) await put('js.localeCompare', { a, bs: ascii }, () => ascii.map((b) => compare(a, b)));
  const word = () => ['Aqua', 'azure', 'sword', 'Sword', 'verify', 'p', '10', '2', 'refined', 'S0', 's0'][Math.floor(random() * 11)];
  const id = () => range(1 + Math.floor(random() * 4), word).join(['_', ':', '#', '/', ' ', '-', '|', '@'][Math.floor(random() * 8)]);
  const ids = range(2000, id);
  for (let i = 0; i < 2000; i += 100) await put('js.localeCompare', { a: ids[i], bs: ids.slice(i, i + 100) }, () => ids.slice(i, i + 100).map((b) => compare(ids[i], b)));

  // The order the comparators of the scan, score, drops and lab search give, as indexes. Null and NaN make some of them inconsistent.
  const by = {
    locale: (a, b) => String(a).localeCompare(String(b)),
    utf16: undefined,
    ascending: (a, b) => a - b,
    descending: (a, b) => b - a,
    descendingOrZero: (a, b) => b - a || 0,
  };
  const order = (list, compareFn) => (compareFn ? list.map((v, i) => [v, i]).sort((a, b) => compareFn(a[0], b[0])).map(([, i]) => i) : [...list].sort());
  await put('js.sort', { by: 'locale', items: ids.slice(0, 300) }, () => order(ids.slice(0, 300), by.locale));
  await put('js.sort', { by: 'utf16', items: ids.slice(0, 300) }, () => order(ids.slice(0, 300)));
  for (const n of [0, 1, 2, 5, 30, 33, 60, 64, 65, 200, 700]) {
    const plain = range(n, () => Math.floor(random() * n) / 2); // ties, to show stability
    const runs = range(n, (i) => (i % 40 < 30 ? i % 40 : -i)); // presorted stretches, for the merges
    const holed = (odd) => plain.map((v) => (random() < 0.15 ? odd[Math.floor(random() * odd.length)] : v));
    for (const [items, name] of [[plain, 'ascending'], [plain, 'descending'], [runs, 'ascending'], [runs, 'descending'], [holed([null]), 'descending'], [holed([NaN]), 'descending'],
      [holed([null, NaN, Infinity]), 'descendingOrZero'], [holed([Infinity, -Infinity]), 'ascending']]) await put('js.sort', { by: name, items }, () => order(items, by[name]));
  }
}

async function math({ put, random }) {
  const next = (x, step) => { const v = new DataView(new ArrayBuffer(8)); v.setFloat64(0, x); v.setBigInt64(0, v.getBigInt64(0) + BigInt(step)); return v.getFloat64(0); };
  const short = (x) => Number(x.toPrecision(7)); // half the file
  const magnitude = () => short(10 ** (random() * 40 - 20));
  const [exp, sin, positive] = [range(2000, (i) => (i < 200 ? i - 100 : short(random() * 1400 - 700))), range(2000, (i) => short(i < 1000 ? random() * Math.PI : random() * 2000 - 1000)),
    [...range(1000, () => short(1 + (random() - 0.5) / 5)), ...range(1000, magnitude)]];
  const tens = range(601, (i) => i - 300).flatMap((e) => [-1, 0, 1].map((step) => next(10 ** e, step))); // floor(log10(x)) turns on the last bit here
  for (const [name, xs] of [['exp', exp], ['log', positive], ['log10', [...tens, ...range(400, magnitude)]], ['sin', sin]]) await put(`math.${name}`, { xs }, () => xs.map((x) => Math[name](x)));
  const pow = range(2000, (i) => (i < 500 ? [short(1 - random() * 0.5), 1 / (1 + Math.floor(random() * 40))] : i < 1000 ? [10, Math.floor(random() * 40) - 20] : [short(random() * 1000), short(random() * 6 - 2)]));
  await put('math.pow', { xs: pow.map((p) => p[0]), ys: pow.map((p) => p[1]) }, () => pow.map(([x, y]) => x ** y));
}

// -- shared/labyrinth.js -------------------------------------------------------------

async function labyrinth({ js, put }) {
  const lab = await js('shared/labyrinth.js');
  const on = calls(put, 'lab', lab);
  await constants(put, 'labyrinth', lab);
  await on('gridSize', ['floor'], one([0, 1, 4, 5, 6, 24]));
  await on('floorLevels', ['floor'], one([0, 1, 10, 24]));
  await on('floorCleared', ['level'], one([undefined, NaN, -5, 0, 38, 39, 40, 59, 199, 219.5, 500]));
  await on('secondsPerClear', ['chance', 'attemptSeconds'], [[0, 100], [0.25, 60], [1, 12.5], [NaN, 5], [-1, 5]]);
  for (const target of [{ mode: 'time', value: 120 }, { mode: 'clear', value: 70 }]) {
    await on('meetsTarget', ['target', 'options'], [[target, { chance: 0.7, seconds: 120 }], [target, { chance: 0.69, seconds: 120.5 }], [target, { chance: 0, seconds: Infinity }], [target, { chance: NaN, seconds: NaN }]]);
  }
  const stats = [{ level: 100 }, { level: 120.7, efficiency: 0.35, speed: 1.2, success: 0.1, double: 0.05 }, { level: 1, efficiency: -0.2, speed: -0.5, success: -0.3, double: -0.1 },
    { level: 400, efficiency: 2, speed: 4, success: 1, double: 1.5 }, { level: 99.99, efficiency: 0.333, speed: 0.777, success: 0.0123, double: 0.4321 }, { level: 210, efficiency: 0.8, speed: 1.05, success: 0.15, double: 0.12 }];
  for (const skill of lab.LAB_SKILLS) for (const level of [1, 20, 99, 100, 101, 250, 500]) for (const s of stats) await on('skillingRoom', ['skillHrid', 'roomLevel', 'options'], [[skill, level, s]]);
  for (const [low, high, limit] of [[20, 500, 19], [20, 500, 20], [20, 500, 333], [20, 500, 500], [20, 20, 25], [5, 4, 9]]) {
    await put('lab.highestLevel', { low, high, limit }, () => lab.highestLevel(low, high, (level) => level <= limit));
  }
  for (const level of [0, 19, 20, 39.5, 80, 99, 100, 199, 220, 480]) await on('roomsAtLevel', ['level', 'rushFloor'], [[level, 0], [level, 4], [level, 24]]);

  // secondsAt(room, level) = level <= limit ? base + slope * level : Infinity
  const linear = (f) => Object.fromEntries(lab.LAB_ROOMS.map((room, i) => [room, f(i, room)]));
  const to = (limit) => linear(() => ({ limit, base: 60, slope: 0 }));
  const mixed = linear((i) => ({ limit: 90 + ((i * 53) % 170), base: 5 + (i % 7) * 3.3, slope: 0.1 + (i % 5) * 0.07 }));
  const cases = {
    mixed: [mixed, {}],
    seed0: [mixed, { runs: 40, seed: 0 }],
    seedMax: [mixed, { runs: 40, seed: 4294967295 }],
    unknownTorch: [mixed, { runs: 40, torch: '/items/no_such_torch' }],
    basicTorch: [to(219), { runs: 40, torch: '/items/basic_torch', torches: 250 }],
    noShrouds: [mixed, { runs: 40, shrouds: 0 }],
    noTorches: [to(219), { runs: 40, torches: 0 }],
    skillsOnly: [to(159), { runs: 40, rooms: lab.LAB_SKILLS, rushFloor: 0, torches: 5000, shrouds: 0 }],
    monstersOnly: [to(139), { runs: 25, rooms: lab.LAB_MONSTERS, rushFloor: 2, torch: '/items/advanced_torch' }],
    shallow: [to(10), { runs: 10 }],
    whole: [to(500), { runs: 10, torches: 5000, shrouds: 1000, maxFloor: 9 }],
    short: [to(219), { runs: 100, rushFloor: 1, seed: 7 }],
    hopeless: [to(219), { runs: 40, rushFloor: 1, torches: 10 }],
  };
  for (const [name, [table, options]] of Object.entries(cases)) {
    const secondsAt = (room, level) => { const { limit, base, slope } = table[room]; return level <= limit ? base + slope * level : Infinity; };
    await put('lab.runDepth', { case: name, table, options }, () => lab.runDepth(secondsAt, options));
    const floors = lab.runDepth(secondsAt, options).map(({ arrive, short }) => ({ arrive, short })); // all it reads
    await put('lab.shortShare', { floors }, () => lab.shortShare(floors));
    const from = { rushFloor: 4, ...options, runs: Math.min(options.runs ?? 60, 60) };
    await put('lab.rushThatLasts', { case: name, table, options: from }, () => lab.rushThatLasts(secondsAt, from));
  }
}

// -- the small shared rules ----------------------------------------------------------

/** Two monsters that exist nowhere: every branch of the drop rules, integer-like item keys among them. */
const MONSTERS = {
  '/monsters/a': { dropTable: [{ itemHrid: '/items/coin', dropRate: 0.8, minCount: 8, maxCount: 40 }, { itemHrid: '7', dropRate: 0.1, minCount: 1, maxCount: 1 },
    { itemHrid: '/items/sugar', dropRate: -0.01, dropRatePerDifficultyTier: 0.02, minCount: 1, maxCount: 6 }, { itemHrid: '/items/wheat', dropRate: 1, minCount: 1, maxCount: 3, minDifficultyTier: 2 }, { itemHrid: '/items/nothing', dropRate: 1, minCount: 0, maxCount: 0 }],
  rareDropTable: [{ itemHrid: '3', dropRate: 0.01, minCount: 1, maxCount: 1 }, { itemHrid: '/items/coin', dropRate: 0.05, minCount: 10, maxCount: 20 }, { itemHrid: '/items/gem', dropRate: 0.5, minCount: 1, maxCount: 2, minDifficultyTier: 3 }] },
  '/monsters/b': { dropTable: null, rareDropTable: [{ itemHrid: '3', dropRate: 0.2, minCount: 1, maxCount: 2 }, { itemHrid: '/items/none', dropRate: 0, minCount: 1, maxCount: 1 }] },
};
const ITEMS = { '/items/coin': { name: 'Coin', sellPrice: 1 }, '7': { name: 'Seven', sellPrice: 90 }, '3': { sellPrice: 5000 }, '/items/sugar': { name: 'Sugar', sellPrice: NaN } };

async function shared({ js, put, data }) {
  for (const name of ['communityBuffs', 'labUpgrades', 'personalBuffs', 'consumableCost', 'drops', 'monsterAbilities', 'trialLadder']) await constants(put, name, await js(`shared/${name}.js`));
  const buffs = calls(put, 'buffs', { ...await js('shared/communityBuffs.js'), ...await js('shared/labUpgrades.js'), ...await js('shared/personalBuffs.js'), ...await js('shared/monsterAbilities.js') });
  await buffs('buildCommunityBuffs', ['extra'], [[], [null], [{}], [{ mooPass: true, comExp: 20, comDrop: 20 }], [{ mooPass: 1, comExp: 1, comDrop: 0 }], ...ODD.map((v) => [{ mooPass: v, comExp: v, comDrop: v }])]);
  await buffs('buildLabUpgradeBuffs', ['labUpgrades'], [[], [null], [{}], [{ combatDamage: 10, attackSpeed: 3, castSpeed: 40, criticalRate: 41 }], [{ combatDamage: 2.9, unknown: 5 }], ...ODD.map((v) => [{ combatDamage: v, criticalRate: v }])]);
  await buffs('resolveSealBuffs', ['hrids'], [[], [null], [[]], [['/items/seal_of_damage', '/items/none', '/items/seal_of_wisdom', '/items/seal_of_damage', null]], [['constructor']]]);
  await buffs('isPlayerAbility', ['hrid'], one(['/abilities/promote', '/abilities/dragonbreath', '/abilities/meteor_shower', '/abilities/poke', undefined, null, '']));

  const costs = calls(put, 'costs', await js('shared/consumableCost.js'));
  await costs('isKnownCost', ['value'], one([...ODD, [], [5], {}, '-1', '0', '0x10', 'Infinity', '\n7\t']));
  const used = { player1: { '/items/donut': 12, '/items/cake': '3', '9': 1.1 }, player2: { '9': 0.2, '2': 0.3, '/items/donut': 7.7, '/items/tea': null }, player3: null };
  const prices = { '/items/donut': 30, '/items/cake': '45.5', '9': 0, '2': -1, '/items/tea': null };
  await costs('sumConsumablesUsed', ['consumablesUsed'], one([undefined, null, {}, used, { player1: { '/items/x': 'junk', '/items/y': NaN } }]));
  await costs('consumableSecondsUsed', ['byItem', 'costs'], [[undefined, undefined], [null, prices], [used.player1, prices], [used.player2, prices], [used.player1, null], [{ constructor: 2 }, prices], [{ '9': 'x' }, prices]]);
  for (const name of ['partyConsumableSeconds', 'partyNetConsumableSeconds']) {
    const net = name === 'partyNetConsumableSeconds';
    const params = net ? ['consumablesUsed', 'costs', 'creditByPlayer', 'options'] : ['consumablesUsed', 'costs', 'options'];
    const credits = net ? [undefined, { player1: 100, player2: '250', player4: 9 }, { player1: 1e6 }] : [0];
    for (const credit of credits) {
      const mid = net ? [credit] : [];
      await costs(name, params, [[undefined, undefined, ...mid], [used, prices, ...mid], [used, prices, ...mid, {}], [used, prices, ...mid, { players: ['player1'], hours: 0.5 }],
        [used, prices, ...mid, { players: ['player1', 'player2', 'player4'], hours: 3 }], [used, prices, ...mid, { players: [], hours: 0 }], [used, null, ...mid, { hours: -1 }], [{}, prices, ...mid, { hours: '2' }]]);
    }
  }
  for (const name of ['effectiveRatePerHour', 'effectiveNetRatePerHour']) {
    const second = name === 'effectiveRatePerHour' ? 'consumableSecondsPerHour' : 'netSecondsPerHour';
    await costs(name, ['ratePerHour', second], [...ODD.map((v) => [100, v]), ...ODD.map((v) => [v, 600]), [80, -3500], [80, -1800.5]]);
  }
  await costs('consumableTimeShare', ['consumableSecondsPerHour'], one([...ODD, 2828.57]));

  const [itemMap, actionMap, monsterMap] = [data('itemDetailMap'), data('actionDetailMap'), data('combatMonsterDetailMap')];
  const { consumableClassHrids, dropCreditSeconds } = await js('shared/consumableCost.js');
  const own = [{ '/items/a': { consumableDetail: {} }, '/items/b': {}, '/items/c': null },
    { '/actions/cooking/x': { inputItems: [{ itemHrid: '/items/b' }, null, {}] }, '/actions/brewing/y': null, '/actions/crafting/z': { inputItems: [{ itemHrid: '/items/z' }] } }];
  await costs('consumableClassHrids', ['itemDetailMap', 'actionDetailMap'], [[null, null], own]);
  await put('costs.consumableClassHrids', { catalog: true }, () => consumableClassHrids(itemMap, actionMap)); // the maps are the catalog's

  const drops = calls(put, 'drops', await js('shared/drops.js'));
  const deaths = { '/monsters/a': 100, player1: 3, '/monsters/b': 7, '/monsters/unknown': 5 };
  const sims = [{ deaths }, { deaths, difficultyTier: 2, numberOfPlayers: 3, dropRateMultiplier: { player1: 1.4, player2: 2 }, rareFindMultiplier: { player1: 1.6 }, combatDropQuantity: { player1: 0.35 }, debuffOnLevelGap: { player1: -0.3 } },
    { deaths, difficultyTier: 5, combatDropQuantity: { player1: -1 } }, { deaths, isDungeon: true }, {}, null];
  for (const sim of sims) await drops('calculateExpectedDrops', ['simResult', 'monsters', 'items', 'playerHrid'], [[sim, MONSTERS, ITEMS], [sim, MONSTERS, null, 'player2']]);
  await drops('calculateExpectedDrops', ['simResult', 'monsters', 'items'], [[sims[0], null, ITEMS], [sims[0], MONSTERS, {}]]);
  await drops('calculateDropsPerHour', ['drops', 'simulatedTimeNs'], [[[], HOUR], [[{ itemHrid: '7', amount: 30, x: null }], 2.5 * HOUR], [[{ itemHrid: '7', amount: 30 }], 0]]);
  for (const sim of sims.slice(0, 3)) {
    await costs('dropCreditSeconds', ['simResult', 'monsters', 'creditCosts', 'players'], [[sim, MONSTERS, { '7': 60, '3': '900', '/items/coin': null, '/items/sugar': 2 }, ['player1', 'player2']], [sim, MONSTERS, null, ['player1']], [sim, MONSTERS, {}, null]]);
  }
  const planet = { deaths: { '/monsters/rat': 1200, '/monsters/fly': 333 }, numberOfPlayers: 1, difficultyTier: 1, dropRateMultiplier: { player1: 1.1 } };
  await put('costs.dropCreditSeconds', { catalog: true, simResult: planet, creditCosts: { '/items/sugar': 7.5, '/items/wheat': 3 }, players: ['player1'] }, () => dropCreditSeconds(planet, monsterMap, { '/items/sugar': 7.5, '/items/wheat': 3 }, ['player1']));
  const { calculateExpectedDrops } = await js('shared/drops.js');
  await put('drops.calculateExpectedDrops', { catalog: true, simResult: planet }, () => calculateExpectedDrops(planet, monsterMap, itemMap));
}

// -- enhancementRoi, dungeonRuns, guildTrialStats --------------------------------------

async function roi({ js, put }) {
  const mod = await js('shared/enhancementRoi.js');
  const on = calls(put, 'roi', mod);
  await constants(put, 'enhancementRoi', mod);
  const MIRROR = mod.MIRROR_OF_PROTECTION;
  const lists = [undefined, [], [null], [{ hrid: '/items/a', effective: 5 }, { hrid: MIRROR, effective: 900 }, { hrid: '/items/b', effective: 5 }], [{ hrid: '/items/a', effective: null }, { hrid: '/items/b' }], [null, { hrid: '/items/a', effective: 8 }, { hrid: '/items/b', effective: 3.5 }]];
  for (const list of lists) {
    await on('chooseProtection', ['candidates', 'options'], [[list], ...['cheapest', 'mirror', 'free', 'other'].map((protectionPricing) => [list, { protectionPricing }])]);
  }
  await on('forcedProtectLevel', ['options'], [[], [{}], ...ODD.flatMap((protectAt) => [[{ protectionPricing: 'free', protectAt }]]), [{ protectionPricing: 'mirror', protectAt: 5 }], [{ protectionPricing: 'free', protectAt: 7.5 }]]);
  const rows = [{ protect_at: 2, total_cost: 900, protects: 3 }, null, { protect_at: '5', total_cost: '400.5', protects: 'x' }, { protect_at: 8, total_cost: 400.5, protects: null }, { protect_at: 'x', total_cost: 1 }, { protect_at: 10, total_cost: NaN }];
  await on('pickProtectionRow', ['rows', 'options'], [[undefined], [[]], [{}], [rows], [rows, {}], ...[...ODD, 5, 6.5, 7, 99].map((protectAt) => [rows, { protectAt }])]);
  await on('isUsableEnhancementCost', ['value'], one([...ODD, [], [5], {}]));
  await on('breakEvenHours', ['options'], [...ODD.map((costSeconds) => [{ costSeconds, baselineRate: 100, gainPerHour: 2 }]), ...ODD.map((v) => [{ costSeconds: 7200, baselineRate: v, gainPerHour: 2 }]), ...ODD.map((v) => [{ costSeconds: '7200', baselineRate: '100', gainPerHour: v }])]);
  await on('enhancingHoursPerUnit', ['options'], [...ODD.map((costSeconds) => [{ costSeconds, gainPerLevel: 0.3 }]), ...ODD.map((gainPerLevel) => [{ costSeconds: 5000, gainPerLevel }])]);
  await on('marginalCostFromTargets', ['costToTarget', 'costToCurrent'], [[5000, 1200.5], ['5000', '0'], [100, 100], [100, 200], ...ODD.map((v) => [v, 0]), ...ODD.map((v) => [100, v])]);
}

const zoneOf = (hrid, difficultyTier = 0) => ({ zoneHrid: `/actions/combat/${hrid}`, difficultyTier });

/** runTwin on a seeded stream, as every caller runs it. */
async function engine(js) {
  const { getTwinBackend, runTwin, twinRunRequest, twinTrialRequest } = await js('shared/twinEngine.js');
  const { withSeed } = await jsModule(js, 'api/lib/determinism.mjs') ?? await js('api/tests/determinism.mjs');
  return {
    withSeed,
    run: (seed, args) => withSeed(seed, () => runTwin(getTwinBackend(), twinRunRequest(args))),
    trial: (seed, args) => withSeed(seed, () => runTwin(getTwinBackend(), twinTrialRequest(args))),
  };
}
const bareTable = (dto) => ({ ...dto, food: [null, null, null], drinks: [null, null, null] }); // the maze takes them at the door

async function dungeon({ js, put, player }) {
  const mod = await js('shared/dungeonRuns.js');
  const on = calls(put, 'dungeon', mod);
  const { withSeed, run } = await engine(js);
  await constants(put, 'dungeonRuns', mod);
  await on('planShards', ['totalRuns', 'concurrency'], [[100, 4], [101, 4], [5, 8], [10000, 64], [35, 0], [35, undefined], [1, 1], [0, 4], [2.5, 4], [undefined, 4], ['5', 4], [null, 1]]);
  await on('planBatches', ['totalRuns', 'maxRunDurationNs'], [[100, 3 * HOUR], [101, 3 * HOUR], [12, 10 * HOUR], [3, 200 * HOUR], [7, HOUR], [-1, HOUR], [NaN, HOUR]]);
  for (const name of ['clampRunHours', 'clampDuration', 'clampZoneWorkers', 'clampRunCount']) await on(name, ['value'], one([...ODD, 0.4, 3.5, 7.49, 63.5, 1e9, '12.5']));

  const [melee, bare] = [player('melee', 100), player('bare', 20)];
  const seeds = [1, 2];
  const of = async (args) => { // in turn: a run started beside a seeded one is unseeded
    const all = [];
    for (const seed of seeds) all.push(await run(seed, { attackDetail: 'summary', ...args }));
    return all;
  };
  const runMode = { runLimits: { maxRuns: 2, maxRunDurationNs: HOUR } };
  const zone = await of({ players: [player('starter', 20)], zone: zoneOf('gobo_planet'), simulationTimeLimit: 0.3 * HOUR });
  const lab = await of({ players: [bareTable(melee)], labyrinth: { labyrinthHrid: '/monsters/cyclops', roomLevel: 100, crates: [] }, simulationTimeLimit: 0.15 * HOUR });
  const den = await of({ players: ['tank', 'healer', 'melee'].map((b, i) => player(b, 150, i + 1)), zone: zoneOf('chimerical_den'), ...runMode });
  const wipes = await of({ players: [bare], zone: zoneOf('chimerical_den'), ...runMode });
  const detailed = [await run(9, { players: [bare], zone: zoneOf('fly'), simulationTimeLimit: 0.05 * HOUR }), await run(8, { players: [bare], zone: zoneOf('fly'), simulationTimeLimit: 0.05 * HOUR })];
  for (const results of [zone, lab, den, [den[0], wipes[0]], detailed, [zone[0]]]) await on('mergeSimResults', ['results'], [[results]]);
  // Hand-made shards for what no short run shows: integer-like keys, missing keys, an open mana gap, a fight that never ended.
  const shard = (simulatedTime, more) => ({ simulatedTime, ...more });
  await on('mergeSimResults', ['results'], [[undefined], [[]], [[{ dungeonIdleTime: 0, simulatedTime: 1 }]],
    [[shard(100, { attacks: { a: { 10: 1, 2: 3, miss: 1 } }, zoneName: 'x', unknownKey: [1], minDungenonTime: 0, maxDungenonTime: null, lastEncounterFinishTime: 0, firstEncounterFinishTime: 0,
      playerRanOutOfMana: { p1: false }, playerRanOutOfManaTime: { p1: { isOutOfMana: true, startTimeForOutOfMana: 90, totalTimeForOutOfMana: 5 } }, trialEndReason: 'wipe', timeSpentAlive: [{ name: 'n', timeSpentAlive: 5, spawnedAt: 1, alive: true, count: 1 }] }),
    shard(200, { attacks: { a: { 2: 0.1, 1: 0.2 }, b: { 5: null } }, zoneName: 'y', minDungenonTime: 7, maxDungenonTime: 9, lastEncounterFinishTime: 20, firstEncounterFinishTime: 11, labRoomOutcomes: [{ time: 5, startTime: 1, outcome: 'win' }],
      playerRanOutOfMana: { p1: 1, p2: 0 }, playerRanOutOfManaTime: { p1: { isOutOfMana: false, startTimeForOutOfMana: 0, totalTimeForOutOfMana: 3 }, p2: { isOutOfMana: true, startTimeForOutOfMana: 150, totalTimeForOutOfMana: 0 } } }),
    { timeSpentAlive: [{ name: 'n', timeSpentAlive: 2, spawnedAt: 3, alive: false, count: 2 }], labRoomOutcomes: null, playerRanOutOfManaTime: null, minDungenonTime: 4 }]],
    [[shard(1, { minDungenonTime: 0 }), shard(1, { minDungenonTime: -1 })]]]);
  await on('addRunIdleTime', ['result'], [[wipes[1]], [{ simulatedTime: 10, dungeonRunGapNs: { completed: 3, failed: 5 } }], [{ simulatedTime: 10, dungeonsCompleted: 2, dungeonsFailed: 1, dungeonRunGapNs: { completed: 3, failed: 5 } }],
    [{ dungeonIdleTime: 0 }], [{ simulatedTime: 1 }], [{ simulatedTime: 1, dungeonRunGapNs: { completed: 'x', failed: 1 } }]]);

  // The headless entry point: batches of runs on one random stream, merged, idle time added.
  const { runSimulation } = await js('api/lib/simulator.js');
  const request = { players: [bare], zone: zoneOf('chimerical_den') };
  for (const [seed, options] of [[5, { maxRuns: 12, maxRunDurationNs: 10 * HOUR }], [6, { maxRuns: 3 }], [6, { maxRuns: 0 }], [6, { maxRuns: 1.5 }], [6, { maxRuns: 2, maxRunDurationNs: 0 }], [6, {}], [6, { simulationTimeLimit: -1 }],
    [7, { zone: zoneOf('fly'), simulationTimeLimit: 0.05 * HOUR, extra: { mooPass: true, comExp: 5, comDrop: 5 }, guildBuffs: [] }]]) {
    await put('dungeon.runSimulation', { seed, options: { ...request, ...options } }, () => withSeed(seed, () => runSimulation(structuredClone({ ...request, ...options }))));
  }
}

async function trial({ js, put, player }) {
  const stats = await js('shared/guildTrialStats.js');
  const on = calls(put, 'trial', stats);
  const { trial: play, withSeed } = await engine(js);
  await constants(put, 'guildTrialStats', 'SELF_UPKEEP_SOURCES' in stats ? stats : (await js('shared/wasm.js')).call('constants', { module: 'guildTrialStats' }));
  const five = ['tank', 'healer', 'melee', 'ranged', 'magic'].map((b, i) => player(b, 200, i + 1));
  const badger = (seed, more) => play(seed, { players: five, trialHrid: '/guild_combat/badger', startTier: 100, trialOptions: {}, attackDetail: 'summary', ...more });
  const results = [await badger(1), await badger(2), await badger(3, { trialHrid: '/guild_combat/swarm', startTier: 110 }), await badger(4, { players: [player('bare', 1)], attackDetail: undefined })];
  await on('extractTrialSummary', ['simResult'], [...results.map((r) => [r]), [{}], [{ manaUsed: { player1: {} }, simulatedTime: 7, trialEndTime: null }]]);
  const summaries = results.map((r) => stats.extractTrialSummary(r));
  const made = (more) => ({ maxTierCleared: 0, tiersCleared: 0, endReason: 'wipe', endTime: 0, finalTier: 100, finalTierHpRemovedFrac: 0.25, playerDamageDone: {}, playerHealingDone: {}, tierTimes: {}, playerDeaths: {}, ...more });
  const whole = [made({ maxTierCleared: 300, tiersCleared: 21, endReason: 'completed', endTime: 3000e9, finalTier: 300, finalTierHpRemovedFrac: 1, tierTimes: { 100: 5e9, 300: 7e9 }, playerDamageDone: { player1: 1e9, player2: null }, playerDeaths: { player1: [100, 120], player2: [120] } }),
    made({ maxTierCleared: 120, tierTimes: { 130: 9e9, 100: 1e9 }, finalTier: 130, endReason: 'timeout', endTime: 3600e9, playerDamageDone: { player1: 5 }, playerHealingDone: { player2: 3 } }), made({}), { endReason: 'unknown', finalTierHpRemovedFrac: null }];
  const bonus = { startTier: 100, buildersHallBonus: 0.2, treasuryBonus: 0.1 };
  await on('aggregateTrialResults', ['summaries', 'opts'], [[[]], [[], bonus], [summaries.slice(0, 2)], [summaries, bonus], [summaries.slice(2, 3), { startTier: 110 }], [JSON.parse(JSON.stringify(summaries)), bonus], [whole, bonus], [whole], [[made({ finalTierHpRemovedFrac: NaN })]]]);
  await on('computeTrialRewards', ['tiersCleared', 'options'], [...ODD.map((v) => [v]), [1], [3, bonus], [21, { ...bonus, finalTierHpRemovedFrac: 0.5 }], [0, { finalTierHpRemovedFrac: 0.5 }], [2, { finalTierHpRemovedFrac: 7 }], [2, { finalTierHpRemovedFrac: -1 }], [2, { finalTierHpRemovedFrac: null }], [2, { finalTierHpRemovedFrac: '0.5' }]]);
  const attacks = { player1: { '/monsters/a': { autoAttack: { 12: 3, 7: 1, miss: 9, x: 4 }, '/abilities/poke': { damage: 55.5, hits: 2, misses: 1 }, thorns: { damage: null, hits: 1, misses: 0 } }, player2: { heal: { 9: 1 } } } };
  const players = new Set(['player1', 'player2']);
  for (const [a, source] of [[attacks, 'player1'], [attacks, 'player2'], [undefined, 'player1']]) await put('trial.sumDamageToEnemies', { attacks: a, sourceHrid: source, playerHridSet: players }, () => stats.sumDamageToEnemies(a, source, players));
  const healing = { player1: { regen: 5, lifesteal: 6, '/items/donut': 7, '/abilities/heal': 100.5, '/abilities/x': '3', '/abilities/y': 'z' } };
  await on('sumHealingDone', ['healingDone', 'healerHrid'], [[healing, 'player1'], [healing, 'player2'], [null, 'player1']]);

  const { runGuildTrialSimulation } = await js('api/lib/simulator.js');
  const request = { players: [player('starter', 60)], trialHrid: '/guild_combat/badger' };
  for (const [seed, options] of [[11, { iterations: 34, extra: { mooPass: true }, aggregateOptions: { buildersHallBonus: 0.1 } }], [12, { iterations: 2, startTier: 120, participantCount: 40, trialOptions: {} }], [12, { iterations: 0 }], [12, { iterations: 1, startTier: 105 }]]) {
    await put('trial.runGuildTrialSimulation', { seed, options: { ...request, ...options } }, () => withSeed(seed, () => runGuildTrialSimulation(structuredClone({ ...request, ...options }))));
  }
}

// -- scoring, statistics, one job --------------------------------------------------------

const COSTS = Object.fromEntries(['cupcake', 'stamina_coffee', 'spaceberry_cake', 'star_fruit_gummy', 'spaceberry_donut', 'ultra_melee_coffee', 'ultra_attack_coffee', 'critical_coffee', 'ultra_defense_coffee', 'ultra_stamina_coffee',
  'super_defense_coffee', 'ultra_intelligence_coffee', 'channeling_coffee', 'wisdom_coffee', 'marsberry_cake', 'dragon_fruit_gummy', 'super_melee_coffee'].map((n, i) => [`/items/${n}`, 11.5 + i * 7]));
const CREDIT = { '/items/sugar': 4.5, '/items/wheat': 2, '/items/milk': '3', '/items/coin': 0.01 };

async function score({ js, data, put, player, random }) {
  const mod = await jsModule(js, 'api/lib/triggerSearch/score.js');
  const { call, ensureCatalog } = mod ? {} : await js('shared/wasm.js');
  ensureCatalog?.({ combatMonsterDetailMap: data('combatMonsterDetailMap') });
  const on = calls(put, 'score', mod, call);
  await constants(put, 'score', mod ?? call('constants', { module: 'score' }));
  const { run } = await engine(js);
  const party = (...names) => names.map((b, i) => player(b, 200, i + 1));
  const summary = { attackDetail: 'summary' };
  const lab = (build, level, monster, roomLevel, crates = []) => ({ players: [bareTable(player(build, level))], labyrinth: { labyrinthHrid: monster, roomLevel, crates }, simulationTimeLimit: 0.2 * HOUR, ...summary });
  const runs = [
    await run(1, { players: party('starter'), zone: zoneOf('fly'), simulationTimeLimit: 0.05 * HOUR }),
    await run(2, { players: party('melee'), zone: zoneOf('infernal_abyss', 1), simulationTimeLimit: 0.2 * HOUR, ...summary }),
    await run(3, { players: party('tank', 'healer', 'magic'), zone: zoneOf('aqua_planet'), simulationTimeLimit: 0.2 * HOUR, ...summary }),
    await run(4, { players: party('starter', 'bare'), zone: zoneOf('rat'), simulationTimeLimit: 0.3 * HOUR, ...summary }),
    await run(5, { players: party('tank', 'healer', 'melee', 'ranged', 'magic'), zone: zoneOf('chimerical_den'), simulationTimeLimit: 1.2 * HOUR, ...summary }),
    await run(6, { players: party('bare'), zone: zoneOf('sinister_circus'), simulationTimeLimit: 0.3 * HOUR, ...summary }),
    await run(7, lab('melee', 200, '/monsters/cyclops', 150)), await run(8, lab('melee', 100, '/monsters/cyclops', 130, ['/items/expert_food_crate', '/items/expert_coffee_crate'])),
    await run(9, lab('bare', 100, '/monsters/mimic', 80)), await run(10, lab('magic', 200, '/monsters/siren', 250)),
  ];
  const odd = [undefined, null, {}, { simulatedTime: 0, encounters: 5 }, { simulatedTime: '3600000000000', encounters: '7', manaUsed: { player1: {} }, deaths: { player1: 2, '/monsters/fly': 'x' }, experienceGained: { player1: null }, playerRanOutOfMana: { player1: 1 } }, { simulatedTime: HOUR, manaUsed: { player1: {} }, deaths: { player1: null }, playerRanOutOfManaTime: { player1: {} } },
    { isLabyrinth: true, simulatedTime: HOUR, encounters: 3, labyAttemptCount: 5, labRoomOutcomes: [{ outcome: 'other' }, null] }, { isLabyrinth: true, simulatedTime: HOUR }, { isDungeon: true, simulatedTime: HOUR, dungeonsCompleted: 2, dungeonsFailed: null, manaUsed: { player1: {} } },
    { simulatedTime: HOUR, manaUsed: { player1: {} }, encounters: 10, deaths: { '/monsters/rat': 5000 }, consumablesUsed: { player1: { '/items/cupcake': 1 } }, dropRateMultiplier: { player1: 1 } }];
  const priced = [{ consumableCosts: COSTS, dropCreditCosts: CREDIT }, { consumableCosts: COSTS }, { dropCreditCosts: { ...CREDIT, '/items/sugar': 60 } }];
  for (const [i, sim] of [...odd, ...runs].entries()) { // the small ones every way, the others with everything priced or one way
    await on('scoreSimResult', ['simResult', 'options'], i < odd.length ? [[sim], ...priced.map((o) => [sim, o])] : [[sim, priced[0]], i % 3 ? [sim, priced[i % 3]] : [sim]]);
  }

  await on('coefficientOfVariation', ['values'], one([undefined, [], [5], [1, 2, 4], [NaN, 3, null, '4', 9], [1e-10, -1e-10], [0.1, 0.2, 0.3, 0.7]]));
  await on('scaleCoefficientOfVariation', ['cv', 'fromHours', 'toHours'], [[0.1, 6, 24], [0, 6, 24], [NaN, 6, 24], [0.1, 0, 24], [0.1, 6, undefined]]);
  await on('noiseAwareEpsilons', ['options'], [[{ cv: 0.02, fromHours: 6, toHours: 72 }], [{ cv: 0.0001, fromHours: 6, toHours: 6 }], [{ cv: 5, fromHours: 6, toHours: 6 }], [{ cv: 0.02, fromHours: 6, toHours: 12, rankFloor: 0.1, insensitivityFloor: 0.2 }], [{}]]);
  await on('costsKnown', ['consumableCosts', 'dropCreditCosts'], [[null, null], [{}, null], [null, {}]]);
  await on('reportedMetricsFor', ['target'], one([undefined, null, { kind: 'zone' }, { kind: 'zone', dungeon: true }, { kind: 'labyrinth', dungeon: true }]));
  await on('defaultObjective', ['options'], [[], ...[false, true].flatMap((consumableCostsKnown) => [{}, { labyrinth: true }, { dungeon: true }].map((t) => [{ ...t, consumableCostsKnown }]))]);
  for (const objective of ['clearRatePercent', 'completionsPerHour', 'effectiveCompletionsPerHour', 'encountersPerHour']) await on('objectiveSaturation', ['objective', 'baselineValue'], [0, 1e-10, 50, 100, 99.9999999999, null, undefined, NaN, '100'].map((v) => [objective, v]));

  const entry = (id, objective, deaths, consumables, conditionCount, changedFromBaseline) => ({ id, metrics: { encountersPerHour: objective, completionsPerHour: objective, deathsPerHour: deaths, consumablesPerHour: consumables }, conditionCount, changedFromBaseline });
  const many = (n) => range(n, (i) => entry(`p${Math.floor(random() * 50)}:${i}`, 100 + Math.floor(random() * 8) / 4, Math.floor(random() * 3), Math.floor(random() * 3) * 10, 1 + Math.floor(random() * 2), Math.floor(random() * 3)));
  const few = [entry('b', 100, 1, 5, 3, 1), entry('a', 100.05, 1, 5, 3, 0), entry('c', 100, 0, 9, 3, 1), entry('d', 100, 1, 5, 2, 1), entry('B', 100, 1, 5, 3, 1), { id: 'e' }, entry('f', NaN, 0, 0), entry('g', '101', null, '3')];
  await on('rankResults', ['results', 'options'], [[undefined], [[]], [[null, null]], [few], [few, { objective: 'completionsPerHour', epsilon: 0.01 }], [few, { epsilon: 0 }], [few, { objective: 'missing' }], [many(12), { epsilon: 0.005 }], [many(80), { epsilon: 0.01 }]]);
  const sweep = [1, 5, 10, 20].map((value) => ({ value, metrics: { encountersPerHour: 100 + value / 10 } }));
  await on('insensitiveValues', ['sweep', 'best', 'options'], [[undefined, undefined], [sweep, sweep[1]], [sweep, sweep[3], { epsilon: 0.02 }], [[...sweep, { value: 'x', metrics: { encountersPerHour: 100.5 } }, null], sweep[1]], [[{ value: 3, metrics: {} }, { value: 2, metrics: { encountersPerHour: 1 } }], { value: 9, metrics: { encountersPerHour: 0 } }], [sweep, { metrics: sweep[0].metrics }, { objective: 'none' }]]);
  await on('computeDeltas', ['metrics', 'baseline', 'keys'], [[undefined, undefined], [{ encountersPerHour: 110, deathsPerHour: 1 }, { encountersPerHour: 100, deathsPerHour: 0, damagePerSecond: 5 }], [{ x: '5', y: null }, { x: -2, y: 4 }, ['x', 'y', 'z']], [{ clearRatePercent: 0 }, { clearRatePercent: 1e-12 }]]);

  const st = calls(put, 'stats', await jsModule(js, 'api/lib/equipmentScan/stats.js'), call);
  await st('incompleteBeta', ['a', 'b', 'x'], [[2, 3, 0], [2, 3, 1], [2, 3, NaN], [2, 3, 0.4], [0.5, 0.5, 0.01], [50, 0.5, 0.99], [0.2, 7, 0.9], [1, 1, 0.25], ...range(60, () => [0.1 + random() * 20, 0.1 + random() * 5, random()])]);
  await st('studentTTwoSidedP', ['t', 'df'], [[0, 5], [2.5, 5], [-2.5, 5], [1e8, 1], [NaN, 3], [Infinity, 3], [2, 0], [2, -1], ...range(60, () => [random() * 8 - 4, 1 + Math.floor(random() * 40)])]);
  await st('studentTCritical', ['alpha', 'df'], [[0.05, 5], [0.05, 1], [1e-6, 1], [1e-15, 2], [0, 5], [1, 5], [1e-17, 5], [0.05, 0], [NaN, 5], ...range(30, () => [random() * 0.3 + 1e-5, 1 + Math.floor(random() * 40)])]);
  await st('sidakAlpha', ['alpha', 'count'], [[0.05, 1], [0.05, 2], [0.05, 40], [0.05, 0], [0.05, NaN], [0.05, 3.9], [0.01, 151]]);
  for (const name of ['mean', 'variance']) await st(name, ['values'], one([undefined, [], [3], [1, 2, 4.5], [NaN, 1, '2', 3, Infinity], [5, 5, 5]]));
  const pair = (n, spread) => { const tidy = (v) => Number(v.toFixed(3)); const base = range(n, () => tidy(100 + random() * 10)); return [base.map((v) => tidy(v + (random() - 0.4) * spread)), base]; };
  await st('pairedComparison', ['candidateSamples', 'baselineSamples', 'options'], [[undefined, undefined], [[], []], [[5], [3]], [[5, 6], [3, 4]], [[3, 3], [3, 3]], [[NaN, 4, 6, '7'], [1, 2, NaN, 3]], [[1, 2, 3], [2, 4]], [[0, 0, 0], [0, 0, 0]], [[1, 2, 3], [5, 5, 5]],
    ...range(200, (i) => { const [a, b] = pair(2 + Math.floor(random() * 39), i % 3 === 0 ? 0.5 : 12); if (i % 10 === 0) a[1] = NaN; return [a, b, { alpha: [0.05, 0.01, 0.2][i % 3], familySize: 1 + (i % 25) }]; })]);
}

/** `(job) => { metrics }` on the backend: runJob.js, or since S5 Rust's own. */
async function jobRunner(js, data) {
  const twin = (await js('shared/twinEngine.js')).getTwinBackend();
  const old = await jsModule(js, 'api/lib/triggerSearch/runJob.js');
  if (old) return (job) => old.runJob(job, twin);
  await twin.ensureCatalog({ combatMonsterDetailMap: data('combatMonsterDetailMap') });
  return (job) => twin.call('optimizer.job', { job });
}

async function jobs({ js, data, put, player }) {
  const runJob = await jobRunner(js, data);
  const buildCommunityBuffs = await rule(js, 'shared/communityBuffs.js', 'buildCommunityBuffs', (call) => (extra) => call('buffs.buildCommunityBuffs', { extra }));
  const base = { extraBuffs: [], consumableCosts: null, dropCreditCosts: null, labyrinthConfig: null, zoneConfig: null, simulationTimeLimit: 0.1 * HOUR };
  const lab = (roomLevel, more) => ({ labyrinthHrid: '/monsters/siren', roomLevel, crates: ['/items/basic_coffee_crate'], ...more });
  const [starter, melee] = [player('starter', 40), player('melee', 200)];
  for (const job of [
    { seed: 1, playersData: [starter], zoneConfig: zoneOf('fly') },
    { seed: 0, playersData: [starter], zoneConfig: zoneOf('fly') },
    { seed: 4294967296 + 5, playersData: [starter], zoneConfig: zoneOf('rat', 2), consumableCosts: COSTS, dropCreditCosts: CREDIT },
    { seed: -3, playersData: [melee, player('healer', 200, 2)], zoneConfig: zoneOf('planet_of_the_eyes', 1), extraBuffs: buildCommunityBuffs({ mooPass: true, comExp: 20, comDrop: 20 }), consumableCosts: COSTS },
    { seed: 20260812, playersData: ['tank', 'healer', 'melee'].map((b, i) => player(b, 200, i + 1)), zoneConfig: zoneOf('chimerical_den'), simulationTimeLimit: 0.6 * HOUR },
    { seed: 7, playersData: [player('bare', 5)], zoneConfig: zoneOf('chimerical_den'), dropCreditCosts: CREDIT },
    { seed: 8, playersData: [bareTable(melee)], labyrinthConfig: lab(120) },
    { seed: 9, playersData: [bareTable(melee)], labyrinthConfig: lab(320, { crates: undefined }) },
    { seed: 10, playersData: [bareTable(starter)], labyrinthConfig: lab(30, { upgrades: { combatDamage: 5 } }) },
    { seed: 11, playersData: [melee], zoneConfig: zoneOf('no_such_zone') },
    { seed: 12, playersData: [{ ...melee, abilities: [{ hrid: '/abilities/nope', level: 1, triggers: [] }] }], zoneConfig: zoneOf('fly') },
    { seed: 13, playersData: [melee], labyrinthConfig: { ...lab(10), labyrinthHrid: '/monsters/nope' } },
    { seed: undefined, playersData: [starter], zoneConfig: zoneOf('fly'), simulationTimeLimit: 0.02 * HOUR },
  ]) await put('optimizer.job', { job: { ...base, ...job } }, () => runJob(structuredClone({ ...base, ...job })));
}

// -- the command line --------------------------------------------------------------------

async function cli({ root, put }) {
  const { spawnSync } = await import('node:child_process');
  const { pathToFileURL } = await import('node:url');
  const at = (path) => pathToFileURL(`${root}/${path}`).href;
  const seed = `data:text/javascript,import {installSeededRandom} from ${JSON.stringify(at('api/lib/triggerSearch/rng.js'))}; installSeededRandom(12345);`;
  const fly = '/actions/combat/fly';
  for (const argv of [['--help'], ['-h'], ['--list-zones'], ['--zone', '/actions/combat/swamp_planet', '--level', '200', '--time', '200'], ['--time', '0.5'], ['--zone', fly, '--tier', '1', '--time', '2', '--level', '80'], ['-z', '/actions/combat/rat', '-t', '0', '--time', '1.5', '-l', '30'],
    ['--zone', '/actions/combat/chimerical_den', '--level', '200', '--time', '3'], ['--zone', '/actions/combat/infernal_abyss', '--level', '1', '--time', '1'], ['--level', '80.9', '--time', '1'], ['--tier', '2x', '--time', '0.5'],
    ['--unknown', '--time', '0.1'], ['--zone', 'nope'], ['--zone'], ['--tier', '6'], ['--tier', '-1'], ['--tier', 'x'], ['--level', '0'], ['--level', '201'], ['--time', '0'], ['--time', ''], ['--time', 'abc'], ['--zone', '/actions/combat/chimerical_den', '--tier', '3']]) {
    await put('cli', { argv, seed: 12345 }, () => {
      const r = spawnSync(process.execPath, ['--import', at('api/register-loader.js'), '--import', seed, `${root}/api/cli.js`, ...argv], { encoding: 'utf8', env: { ...process.env, CSIM_ENGINE: 'wasm', CSIM_RNG_STATE: '12345', NODE_NO_WARNINGS: '1' } }); // a Node warning carries the process id
      return { exitCode: r.status, stdout: r.stdout.replace(/completed in \d+\.\d\ds/, 'completed in 0.00s'), stderr: r.stderr }; // the clock's own seconds
    });
  }
}

/** Every build at level 1, player 1. A test sets the levels and the hrid it needs: the table must allow that. */
function builds({ BUILDS, player }) {
  const at = (name, level, index) => JSON.stringify(player(name, level, index));
  for (const name of Object.keys(BUILDS)) {
    const raised = JSON.parse(at(name, 1, 1));
    for (const key of Object.keys(raised)) if (key.endsWith('Level')) raised[key] = 200;
    raised.hrid = 'player3';
    if (JSON.stringify(raised) !== at(name, 200, 3)) throw new Error(`build ${name} depends on its level`);
  }
  return Object.fromEntries(Object.keys(BUILDS).map((name) => [name, player(name, 1, 1)]));
}

export default { 'builds.json': builds, 'js.jsonl': jsHelpers, 'math.jsonl': math, 'labyrinth.jsonl': labyrinth, 'shared.jsonl': shared, 'roi.jsonl': roi,
  'dungeon.jsonl': dungeon, 'trial.jsonl': trial, 'score.jsonl': score, 'jobs.jsonl': jobs, 'cli.jsonl': cli };
export { COSTS, CREDIT, calls, constants, HOUR, jobRunner, jsModule, ODD, rule, zoneOf };
