// The optimiser: what each tool answers (plan.jsonl), its helpers on their own (optimizer.jsonl), and
// whole runs written down job by job (tool-*.json), which Rust replays without the engine.

import { calls, constants, jsModule, COSTS, CREDIT, HOUR, jobRunner, ODD, rule, zoneOf } from './cases.mjs';

const TOOLS = { triggers: 'triggers', equipment: 'equipment', loadout: 'loadout', abilities: 'abilities', progress: 'progress', swaps: 'swaps', 'lab-run': 'labRun', 'lab-build': 'labBuild' };
const range = (n, f) => Array.from({ length: n }, (_, i) => f(i));
const SIREN = '/monsters/siren';
const MAIN = '/equipment_types/main_hand';
const item = (name, enhancementLevel = 0) => ({ itemHrid: `/items/${name}`, enhancementLevel });
const wear = (dto, equipment) => ({ ...dto, equipment: { ...dto.equipment, ...equipment } });
const trigger = (dependency, condition, comparator, value) => ({ dependencyHrid: `/combat_trigger_dependencies/${dependency}`, conditionHrid: `/combat_trigger_conditions/${condition}`,
  comparatorHrid: `/combat_trigger_comparators/${comparator}`, value });
const lab = (roomLevel, more) => ({ labyrinthHrid: SIREN, roomLevel, crates: ['/items/expert_coffee_crate'], upgrades: { combatDamage: 10, criticalRate: 5 }, ...more });
const SKILLS = Object.fromEntries(['milking', 'foraging', 'cooking', 'enhancing'].map((s, i) => [`/skills/${s}`, { name: `Kit ${s}`, level: 150 + 20 * i, efficiency: 0.2 * i, speed: 0.8, success: 0.05 * i, double: 0.1, xp: i ? 1 + i / 10 : undefined }]));

/** Small players: the goldens carry them whole. */
function people(player) {
  const starter = player('starter', 60);
  const fighter = { ...starter, name: 'Alpha', abilities: [null, ...player('mid-melee', 60).abilities.slice(0, 2), starter.abilities[0], null] };
  const caster = { ...player('bare', 80, 2), name: ' ', equipment: { '/equipment_types/two_hand': { hrid: '/items/gobo_boomstick', enhancementLevel: 3 } }, abilities: [null, ...player('magic', 80).abilities.slice(0, 1)] };
  const odd = wear({ ...player('bare', 60), abilities: [] }, { // one piece per reason not to enhance
    [MAIN]: { hrid: '/items/cheese_sword', enhancementLevel: '5' }, '/equipment_types/head': { hrid: '/items/cheese_helmet', enhancementLevel: 20 }, '/equipment_types/body': { hrid: '/items/no_such_item', enhancementLevel: 1 },
    '/equipment_types/legs': { hrid: '/items/cupcake' }, '/equipment_types/charm': { hrid: '/items/basic_attack_charm', enhancementLevel: 0 }, '/equipment_types/trinket': { hrid: '/items/basic_task_badge', enhancementLevel: 2 },
    '/equipment_types/feet': null, '/equipment_types/hands': { hrid: '/items/cheese_gauntlets', enhancementLevel: 17 }, '/equipment_types/neck': { hrid: '' } });
  return { starter, fighter, caster, odd, bare: player('bare', 60) };
}

const quick = { hours: 0.1, replicates: 3 };
const OWNED = [item('azure_sword', 2), item('gobo_smasher', 1), item('azure_boots'), item('azure_buckler', '3'), item('regal_sword'), item('donut'), item('ring_of_armor', 25), item('azure_sword', 1), item('no_such_item'), { itemHrid: 7 }, null, item('melee_coffee'), item('milk')];
const ABILITIES = { '/abilities/cleave': 20, '/abilities/precision': '15', '/abilities/scratch': 12.9, '/abilities/insanity': 5, '/abilities/promote': 9, '/abilities/smack': 0, '/abilities/nope': 5, '/abilities/toughness': 'x' };

/** Every body plan.jsonl asks about, per tool. */
function bodies(p, js) {
  const zone = zoneOf('fly');
  const party = [p.fighter, p.caster];
  const one = { players: [p.fighter], zone, subjectIndex: 0 };
  const extra = { mooPass: true, comExp: 20, comDrop: 5 };
  const own = { loadout: { candidates: [{ name: 'other', player: p.starter }, { player: p.bare }] }, abilities: { ownedAbilities: ABILITIES }, swaps: { owned: OWNED }, progress: {}, equipment: {}, triggers: {} };
  const good = [one,
    { ...one, players: party, subjectIndex: 1, zone: { zoneHrid: '/actions/combat/rat', difficultyTier: '2' }, extra, guildBuffs: js.resolveSealBuffs(['/items/seal_of_damage']), consumableCosts: { ...COSTS, '/items/tea': null, '/items/free': 0, '/items/bad': -1 }, dropCreditCosts: CREDIT, scan: { hours: '3', replicates: 2.9, alpha: 'x', step: '3' } },
    { ...one, zone: zoneOf('chimerical_den', 99), scan: { hours: 0.01, replicates: 99, alpha: 0.9, step: 99 }, seedBase: '7' },
    { ...one, zone: zoneOf('chimerical_den', 'x'), consumableCosts: COSTS, scan: { hours: 5000, replicates: null, alpha: 0, step: 0 } },
    { ...one, zone: undefined, labyrinth: lab(120.7), consumableCosts: COSTS, dropCreditCosts: CREDIT, scan: null },
    { ...one, zone: null, labyrinth: lab('9999', { crates: 'x', upgrades: { attackSpeed: 99, castSpeed: -4 } }), objective: 'clearsPerHour' },
    { ...one, objective: 'experiencePerHour', dropCreditCosts: CREDIT, consumableCosts: 'x' }];
  const bare = [p.bare];
  const bad = [undefined, null, {}, { players: [] }, { players: 'x' }, { players: bare }, { players: bare, zone, labyrinth: lab(1) }, { players: bare, zone: { zoneHrid: 'nope' } }, { players: bare, zone: { zoneHrid: '/actions/milking/cow' } },
    { players: bare, labyrinth: { labyrinthHrid: '/monsters/nope' } }, { players: bare, labyrinth: { labyrinthHrid: '/monsters/fly' } },
    ...['nope', 'deathsPerHour', 'clearRatePercent', 'completionsPerHour', 7].map((objective) => ({ players: bare, zone, subjectIndex: 0, objective }))];
  const badSubject = [undefined, -1, 1, 0.5, '0'].map((subjectIndex) => ({ players: bare, zone, subjectIndex })).concat({ players: [null], zone, subjectIndex: 0 });
  const with_ = (tool) => [...good.map((b) => ({ ...b, ...own[tool] })), ...bad, ...(['equipment', 'triggers'].includes(tool) ? [] : badSubject)];
  const everything = Object.fromEntries(Object.keys(js.abilityData).map((hrid) => [hrid, 10]));
  const allItems = Object.keys(js.items).filter((h) => js.items[h].equipmentDetail && !h.includes('refined')).slice(0, 320).map((itemHrid) => ({ itemHrid, enhancementLevel: 1 }));
  const strong = (dto) => ({ ...dto, ...Object.fromEntries(Object.keys(dto).filter((k) => k.endsWith('Level')).map((k) => [k, 200])) });
  const twoHanded = { ...one, players: [p.caster] };
  const kits = { A: { player: p.fighter, triggerMemory: { '/abilities/poke': [] } }, B: { player: p.caster }, junk: { player: 'x' }, none: null };
  const rooms = { [SIREN]: ['A', 'B'], '/monsters/mimic': ['A', 'A'], '/monsters/dryad': ['gone', 'B'], '/monsters/cyclops': ['A', null], '/monsters/nope': ['A', 'A'] };
  const labs = [undefined, null, {}, { kits: [] }, { kits: { A: null } }, { kits }, { kits, rooms }, { kits, rooms, swapFloor: 10 }, { kits, rooms, swapFloor: 99, target: { mode: 'clear' }, attempts: 7 },
    { kits, rooms, swapFloor: 'x', target: { mode: 'clear', value: 150 }, attempts: '99999', supplies: { rushFloor: -3, torches: 1e9, shrouds: 2.9, torch: '/items/basic_torch' } },
    { kits, rooms, swapFloor: 0, target: { mode: 'odd', value: 1 }, supplies: { torch: 'x', torches: null, rushFloor: '6' }, crates: ['/items/expert_tea_crate', 'x'], upgrades: { combatDamage: 50 }, extra },
    { kits, skills: { ...SKILLS, '/skills/brewing': { level: 100, efficiency: 0, speed: -1, success: 0, double: 0 }, '/skills/tailoring': { level: 100 } }, combatXpBonus: 0.5 }];
  return {
    triggers: [...with_('triggers'), { ...one, selection: [] }, { ...one, players: [p.bare] }, { ...one, stableMode: true, stages: null },
      { ...one, stages: { calibration: { repeats: 50 }, initial: { hours: -1, keepPerParam: 99 }, coarse: { hours: 5000, beamWidth: 0 }, fine: { hours: '3', keep: 'x' }, verify: { hours: null } } },
      { ...one, players: party, selection: [[0, 'abilities', 1, 0], [0, 'abilities', 1, 0], [0, 'abilities', 1, 1], [0, 'food', 0, 0], [0, 'drinks', 0, 0], [0, 'nope', 0, 0], [9, 'food', 0, 0], [1, 'abilities', 1, 0]]
        .map(([playerIndex, slotKind, slotIndex, triggerIndex]) => ({ playerIndex, slotKind, slotIndex, triggerIndex })).concat(null, {}).filter(Boolean) }],
    equipment: [...with_('equipment'), { players: [p.odd], zone }, { players: [p.odd, p.caster], zone, selection: [`0:${MAIN}`, '1:/equipment_types/two_hand', 5] }, { players: [p.odd], zone, selection: ['x'] }, { players: bare, zone }],
    loadout: [...with_('loadout'), { ...one, candidates: [] }, { ...one, candidates: 'x' }, { ...one, candidates: [null, { name: 'junk' }, { name: 'text', player: 'x' }, { name: 5, player: p.bare }] }, { ...one, players: bare, candidates: range(43, (i) => ({ name: `b${i}`, player: p.bare })) },
      { ...one, consumableCosts: { '/items/cupcake': 5 }, candidates: [{ name: 'eats', player: p.starter }, { name: 'half', player: { ...p.bare, food: [{ hrid: '/items/cupcake', triggers: [] }] } }] },
      { ...one, players: bare, dropCreditCosts: CREDIT, candidates: [{ name: 'eats', player: p.starter }] }, { ...one, players: bare, dropCreditCosts: CREDIT, candidates: [{ name: 'fasts', player: p.bare }] }],
    abilities: [...with_('abilities'), { ...one }, { ...one, ownedAbilities: 'x', coordinates: ['order'] }, { ...one, ownedAbilities: ABILITIES, coordinates: ['s1', 's9'], exclude: ['s1:/abilities/scratch'], passes: 9 },
      { ...one, ownedAbilities: ABILITIES, search: 'best', passes: '3', triggerMemory: { '/abilities/scratch': [trigger('self', 'missing_hp', 'greater_than_equal', 99)], '/abilities/precision': 'x', '/abilities/insanity': [null], '/abilities/nope': [] } },
      { ...one, ownedAbilities: everything, search: 'best' }, { ...one, ownedAbilities: everything }, { ...one, ownedAbilities: everything, search: 'best', coordinates: ['s0', 's4'] }, { ...one, players: [{ ...p.fighter, intelligenceLevel: 19 }], ownedAbilities: ABILITIES },
      { ...one, players: [{ ...p.bare, abilities: undefined }], ownedAbilities: ABILITIES }, { ...one, players: [{ ...p.bare, abilities: [{ hrid: '/abilities/insanity', level: 'x' }, { hrid: '/abilities/unknown', level: 2 }] }], ownedAbilities: { '/abilities/cleave': 3 }, coordinates: ['order'], search: 'best' }],
    progress: [...with_('progress'), { ...one, levels: 5, stats: ['defense', 'stamina', 'melee', 'x'] }, { ...one, levels: '500', stats: ['intelligence'] }, { ...one, levels: 0, players: [p.caster] }, { ...one, players: [{ ...p.bare, equipment: { [MAIN]: { hrid: '/items/wooden_crossbow' } }, attackLevel: 195, rangedLevel: undefined }] },
      { ...one, players: [strong(p.bare)] }, { ...one, players: [{ ...strong(p.bare), abilities: [null, { hrid: '/abilities/poke', level: 200 }, { hrid: '/abilities/poke', level: 3 }, { hrid: '/abilities/nope', level: 3 }] }] },
      { ...one, players: [{ ...p.bare, abilities: [{ hrid: '/abilities/promote', level: 3 }] }] }],
    swaps: [...with_('swaps'), { ...one }, { ...one, owned: 'x', allowed: [] }, { ...one, owned: OWNED, allowed: OWNED.map((o) => o?.itemHrid) }, { ...one, owned: OWNED, allowed: [], search: 'best' }, { ...one, owned: OWNED, allowed: ['/items/azure_sword', '/items/gobo_smasher'], search: 'best', passes: 1 },
      { ...one, players: [strong(p.fighter)], owned: allItems, allowed: allItems.map((o) => o.itemHrid), search: 'best' }, { ...one, players: [strong(p.fighter)], owned: allItems.slice(0, 200), allowed: allItems.map((o) => o.itemHrid) },
      { ...twoHanded, owned: OWNED }, { ...one, players: [wear(p.bare, { [MAIN]: { hrid: '/items/unknown_sword' }, '/equipment_types/feet': { hrid: '/items/cheese_boots' }, '/equipment_types/back': null })], owned: OWNED },
      { ...twoHanded, players: [{ ...p.caster, equipment: { '/equipment_types/two_hand': { hrid: '/items/gobo_boomstick' } } }], owned: [item('azure_buckler')], allowed: ['/items/azure_buckler'], search: 'best' }, { ...twoHanded, owned: OWNED, allowed: OWNED.map((o) => o?.itemHrid), search: 'best' }, { ...one, owned: OWNED, consumableCosts: { '/items/cupcake': 5, '/items/stamina_coffee': 5 }, search: 'best' }],
    'lab-run': labs,
    'lab-build': [...labs, { kits, rooms, monsters: [] }, { kits, rooms, monsters: [SIREN, 'x'], starts: 9 }, { kits, rooms, monsters: 'x', starts: '1', owned: 'x', swapFloor: 5 }],
  };
}

async function loaded(js, data) {
  const old = await jsModule(js, 'api/lib/optimizerTool.js');
  await jsModule(js, 'ui/src/workers/optimizerData.js');
  const { runSearch } = (await jsModule(js, 'ui/src/workers/searchLoop.js')) ?? {};
  const { call } = (await jsModule(js, 'shared/wasm.js')) ?? {};
  const resolveSealBuffs = await rule(js, 'shared/personalBuffs.js', 'resolveSealBuffs', (call) => (hrids) => call('buffs.resolveSealBuffs', { hrids }));
  const tools = {};
  for (const [path, file] of Object.entries(TOOLS)) tools[path] = (await jsModule(js, `api/lib/tools/${file}.js`))?.default ?? { path: path.startsWith('lab-') ? path : `optimize-${path}`, rust: true };
  // A tool that is Rust, in the terms of one that is not.
  const planned = ({ path }, body) => {
    const { handle, start, ...refused } = call('search.start', { path, body });
    if (!handle) return refused;
    call('search.drop', { handle });
    return { planned: { start, rust: { path, body } } };
  };
  const previewTool = (tool, body, poolSize) => (tool.rust ? call('optimizer.preview', { path: tool.path, body, poolSize }) : old.previewTool(tool, body, poolSize));
  const planTool = (tool, body) => (tool.rust ? planned(tool, body) : old.planTool(tool, body));
  const runPlanned = (plan, io) => (plan.rust ? runSearch({ ...plan.rust, ...io }) : old.runPlanned(plan, io));
  return { previewTool, planTool, runPlanned, resolveSealBuffs, tools, items: data('itemDetailMap'), abilityData: data('abilityDetailMap') };
}

async function plan({ js, data, put, player }) {
  const lib = await loaded(js, data);
  for (const [path, list] of Object.entries(bodies(people(player), lib))) {
    for (const body of list) {
      await put('optimizer.plan', { path: lib.tools[path].path, body, poolSize: 4 }, () => { // both answers to one body
        const { planned, ...refused } = lib.planTool(lib.tools[path], structuredClone(body));
        return { preview: lib.previewTool(lib.tools[path], structuredClone(body), 4), plan: planned ? { start: planned.start } : refused };
      });
    }
  }
}

// -- transcripts -------------------------------------------------------------------------

/**
 * One run of a tool, written down:
 *   { name, body, start, common, batches: [{ after, jobs, results }], frames, result }
 * A job's `players` are indexes into the file's `dtos`: each different player once, in order of first use. `common`: the job
 * fields that are the same in every job, those inside `labyrinthConfig` too: a job's own is merged over it. `after`: how many frames had been sent when the batch was asked for.
 * `frames` leaves out the first (`start`) and the final one's payload (`result`). Batches are answered first in, first out.
 */
async function transcript({ name, tool, body, answer, lib, indexOf }) {
  const { planned } = lib.planTool(tool, structuredClone(body));
  if (!planned) throw new Error(`${name}: refused`);
  const [batches, frames] = [[], []];
  let [common, result, chain] = [null, null, Promise.resolve()];
  const pool = {
    run(jobs) {
      const batch = { after: frames.length, jobs: jobs.map(({ playersData, labyrinthConfig, simulationTimeLimit, seed, id, ...rest }) => {
        common ??= rest;
        if (JSON.stringify(rest) !== JSON.stringify(common)) throw new Error(`${name}: ${id} differs in a common field`);
        return { id, players: playersData.map(indexOf), labyrinthConfig: labyrinthConfig && { ...labyrinthConfig }, simulationTimeLimit, seed };
      }), results: [] };
      batches.push(batch);
      return (chain = chain.then(async () => { // one batch at a time: a job owns Math.random while it runs
        for (const job of jobs) batch.results.push(await answer(structuredClone(job), frames));
        return batch.results;
      }));
    },
    async destroy() {},
  };
  await lib.runPlanned(planned, { createPool: async () => pool, poolSize: 3, send: (frame) => { frames.push(structuredClone(frame)); } });
  // Most of a job's room is the same in all of them.
  const rooms = batches.flatMap((b) => b.jobs.map((j) => j.labyrinthConfig ?? {}));
  const same = Object.fromEntries(Object.entries(rooms[0] ?? {}).filter(([k, v]) => rooms.every((room) => JSON.stringify(room[k]) === JSON.stringify(v))));
  if (Object.keys(same).length) {
    common.labyrinthConfig = same;
    for (const room of new Set(rooms)) for (const k of Object.keys(same)) delete room[k];
  }
  const last = frames.at(-1);
  if (last.type === 'result') { result = last.result; delete last.result; }
  const { type: _TYPE, poolSize: _SIZE, ...start } = frames[0];
  return { name, body, start, common, batches, frames: frames.slice(1), result };
}

async function transcripts(ctx, path, list) {
  const { js, data, encode } = ctx;
  const lib = await loaded(js, data);
  const runJob = await jobRunner(js, data);
  const engine = async (job) => {
    try {
      const { metrics } = await runJob(job);
      return { id: job.id, metrics: path.startsWith('lab-') ? { clearRatePercent: metrics.clearRatePercent, clearsPerHour: metrics.clearsPerHour } : metrics }; // all these two read
    } catch (error) { return { id: job.id, error: error?.message || String(error) }; }
  };
  const [dtos, texts, runs] = [[], [], []];
  const indexOf = (dto) => {
    const text = JSON.stringify(encode(dto));
    if (!texts.includes(text)) { texts.push(text); dtos.push(dto); }
    return texts.indexOf(text);
  };
  for (const { answer = engine, ...one } of list) runs.push(await transcript({ ...one, answer, tool: lib.tools[path], lib, indexOf }));
  return { dtos, runs };
}

/** Scripted answers, for turns the engine would take only by luck. `f(job, frames so far)` gives metrics, or a string for a failed job. */
const scripted = (f) => async (job, frames) => { const r = f(job, frames); return typeof r === 'string' ? { id: job.id, error: r } : { id: job.id, metrics: r }; };
const eph = (value, more) => ({ encountersPerHour: value, effectiveEncountersPerHour: value * 0.9, deathsPerHour: 0, consumablesPerHour: 10, experiencePerHour: value * 50, consumableCostsKnown: false, ranOutOfMana: false, ...more });
const jitter = (job, by = 7) => (Math.abs(job.seed) % by) / 100;
const weapon = (job) => job.playersData[0].equipment[MAIN]?.hrid?.split('/').pop();

const files = {
  triggers(p) {
    const stages = { calibration: { repeats: 3 }, initial: { hours: 0.05, keepPerParam: 2 }, coarse: { hours: 0.05, beamWidth: 2 }, fine: { hours: 0.05, keep: 2 }, verify: { hours: 0.6 } };
    const pick = (...list) => list.map(([slotKind, slotIndex, triggerIndex]) => ({ playerIndex: 0, slotKind, slotIndex, triggerIndex }));
    const zone = { players: [p.starter], zone: zoneOf('rat', 1), stages, seedBase: 5 };
    const value = (job, i = 0) => job.playersData[0].food[i]?.triggers[0].value ?? 0;
    const food = { ...zone, players: [{ ...p.bare, food: p.starter.food }], selection: pick(['food', 0, 0]) };
    const healer = { ...p.starter, abilities: [null, { hrid: '/abilities/heal', level: 10, triggers: [trigger('all_allies', 'lowest_hp_percentage', 'less_than_equal', 60), trigger('all_enemies', 'number_of_active_units', 'greater_than_equal', 1)] }] };
    const den = { ...zone, players: [healer, p.caster], zone: zoneOf('chimerical_den'), consumableCosts: COSTS, stages: { ...stages, calibration: { repeats: 1 } }, selection: pick(['abilities', 1, 0], ['abilities', 1, 1]) };
    const slowFine = { ...food, stages: { ...stages, fine: { hours: 0.07, keep: 2 } } };
    return [
      { name: 'zone', body: { ...zone, players: [p.fighter], consumableCosts: COSTS, selection: pick(['food', 0, 0], ['abilities', 1, 0]) } },
      { name: 'dungeon', body: den },
      { name: 'labyrinth', body: { ...zone, zone: null, labyrinth: lab(60), players: [healer], stages: { ...stages, calibration: { repeats: 0 } }, selection: pick(['abilities', 1, 0]) } },
      { name: 'clear winner', body: food, answer: scripted((job) => eph(100 + (value(job) > 200 ? 20 : 0) + jitter(job))) },
      { name: 'nothing matters, epsilons posted', body: { ...food, epsilons: { rank: 0.5, insensitivity: -1 }, seedBase: 0 }, answer: scripted(() => eph(100)) },
      { name: 'some fail', body: food, answer: scripted((job) => (value(job) % 3 === 0 ? 'boom' : eph(100 + jitter(job, 90)))) },
      { name: 'the screening fails', body: food, answer: scripted((job) => (job.simulationTimeLimit < 0.06 * HOUR ? 'boom' : eph(100))) },
      { name: 'the fine stage fails', body: slowFine, answer: scripted((job) => (job.simulationTimeLimit === 0.07 * HOUR ? 'boom' : eph(100 + value(job)))) },
      { name: 'only the baseline runs', body: food, answer: scripted((job) => (value(job) === 50 ? eph(100 + jitter(job)) : 'boom')) },
      { name: 'all fail', body: food, answer: scripted(() => 'boom') },
      { name: 'the verification fails', body: food, answer: scripted((job) => (job.id.includes('#') ? 'late' : eph(100 + value(job)))) },
      { name: 'the verified baseline fails', body: food, answer: scripted((job) => (job.id.startsWith('baseline#') ? 'late' : eph(100 + value(job)))) },
      { name: 'dungeon at the floor', body: { ...den, consumableCosts: undefined }, answer: scripted((job) => ({ completionsPerHour: job.id.startsWith('verify:0') ? 0.5 : 0, deathsPerHour: jitter(job) })) },
      { name: 'dungeon never moves', body: { ...den, consumableCosts: undefined, stages }, answer: scripted((job) => ({ completionsPerHour: 0, deathsPerHour: job.playersData[0].abilities[1].triggers[0].value })) },
    ];
  },
  equipment(p) {
    const zone = { players: [p.starter], zone: zoneOf('gobo_planet'), scan: { ...quick, step: 5 }, seedBase: 3 };
    const pair = [`0:${MAIN}`, '0:/equipment_types/head', '0:/equipment_types/off_hand'];
    const small = { ...zone, selection: pair };
    const up = (job, slot) => job.playersData[0].equipment[`/equipment_types/${slot}`].enhancementLevel;
    return [
      { name: 'zone with costs', body: { ...zone, consumableCosts: COSTS, dropCreditCosts: CREDIT } },
      { name: 'dungeon', body: { ...small, players: [p.starter, p.caster], zone: zoneOf('chimerical_den'), scan: { ...quick, step: 5, hours: 0.3 } } },
      { name: 'labyrinth', body: { ...small, zone: undefined, labyrinth: lab(70) } },
      { name: 'one clear gain, one clear loss, one failure', body: small, answer: scripted((job) => (up(job, 'off_hand') ? 'boom' : eph(100 + up(job, 'main_hand') - up(job, 'head') + jitter(job)))) },
      { name: 'no noise at all', body: small, answer: scripted((job) => eph(100 + up(job, 'main_hand'), { dropCreditFloored: job.seed === 4, ranOutOfMana: job.seed === 5 })) },
      { name: 'equal gains, one of them steadier; the default seed', body: { ...small, seedBase: undefined }, answer: scripted((job) => eph(100 + up(job, 'main_hand') + (up(job, 'head') ? 4 + (job.seed - 20260812) : 0))) },
      { name: 'the baseline is zero', body: small, answer: scripted((job) => eph(up(job, 'main_hand') / 10)) },
      { name: 'one baseline survives', body: small, answer: scripted((job) => (job.id.startsWith('baseline') && job.seed !== 4 ? 'boom' : eph(100 + jitter(job)))) },
      { name: 'no baseline', body: small, answer: scripted((job) => (job.id.startsWith('baseline') ? 'boom' : eph(1))) },
      ...[0.2, 0].map((gain) => ({ name: `dungeon at the floor, gain ${gain}`, body: { ...small, zone: zoneOf('chimerical_den') }, answer: scripted((job) => ({ completionsPerHour: (up(job, 'main_hand') * gain) - up(job, 'head') * gain * 2 })) })),
      ...[0, 100].map((clears) => ({ name: `labyrinth at ${clears}%`, body: { ...small, zone: undefined, labyrinth: lab(70) }, answer: scripted((job) => ({ clearRatePercent: clears, clearsPerHour: jitter(job) })) })),
    ];
  },
  loadout(p) {
    const body = { players: [p.caster, p.fighter], zone: zoneOf('gobo_planet'), subjectIndex: 1, scan: quick, candidates: [{ name: 'same', player: p.fighter }, { name: 'starter', player: p.starter }, { name: 'bare', player: p.bare }] };
    const hungry = (job) => !job.playersData[1].food.some(Boolean);
    return [
      { name: 'zone', body: { ...body, consumableCosts: { '/items/cupcake': 5 } } },
      { name: 'labyrinth', body: { ...body, players: [p.fighter], subjectIndex: 0, zone: null, labyrinth: lab(90) } },
      { name: 'one never runs', body, answer: scripted((job) => (hungry(job) ? 'boom' : eph(100 + jitter(job)))) },
      { name: 'the baseline is zero', body, answer: scripted((job) => eph(hungry(job) ? 3 : 0)) },
      { name: 'no baseline', body, answer: scripted(() => 'boom') },
    ];
  },
  abilities(p) {
    const body = { players: [p.fighter], zone: zoneOf('rat'), subjectIndex: 0, scan: { ...quick, replicates: 2 }, ownedAbilities: { '/abilities/scratch': 12, '/abilities/insanity': 5 }, seedBase: 11 };
    const has = (job, name) => job.playersData[0].abilities.some((a) => a?.hrid === `/abilities/${name}`);
    const [first] = p.fighter.abilities.filter(Boolean);
    return [
      { name: 'one change', body },
      { name: 'best combination', body: { ...body, search: 'best', passes: 2 } },
      { name: 'best: a swap, then an order', body: { ...body, search: 'best', passes: 3, triggerMemory: { '/abilities/scratch': [trigger('self', 'current_mp', 'greater_than_equal', 50)] } },
        answer: scripted((job) => eph(100 + (has(job, 'scratch') ? 10 : 0) + (job.playersData[0].abilities[3]?.hrid === first.hrid ? 5 : 0) + jitter(job))) },
      { name: 'best: out and back in with other triggers', body: { ...body, search: 'best', coordinates: ['s1'], triggerMemory: { [first.hrid]: [] } },
        answer: scripted((job) => { const list = job.playersData[0].abilities; const back = list.find((a) => a?.hrid === first.hrid); return eph(100 + (!back ? 10 : back.triggers.length ? 0 : 20) + jitter(job)); }) },
      { name: 'best: nothing helps, in a party', body: { ...body, players: [p.fighter, p.caster], search: 'best' }, answer: scripted((job) => eph(100 - (has(job, 'scratch') ? 5 : 0) + jitter(job))) },
    ];
  },
  progress: (p) => [
    { name: 'zone', body: { players: [p.fighter], zone: zoneOf('gobo_planet'), subjectIndex: 0, scan: quick, levels: 15, stats: ['defense', 'stamina'] } },
    { name: 'labyrinth, one capped', body: { players: [{ ...p.fighter, attackLevel: 200 }], labyrinth: lab(100), subjectIndex: 0, scan: quick, levels: 5 } },
    { name: 'the baseline is zero, in a party', body: { players: [p.caster, p.fighter], zone: zoneOf('fly'), subjectIndex: 1, scan: quick }, answer: scripted((job) => eph(job.playersData[1].meleeLevel > 60 ? 1 : 0)) },
  ],
  swaps(p) {
    const body = { players: [p.fighter], zone: zoneOf('gobo_planet'), subjectIndex: 0, scan: { ...quick, replicates: 2 }, owned: OWNED, allowed: OWNED.map((o) => o?.itemHrid), consumableCosts: { '/items/cupcake': 5, '/items/stamina_coffee': 9 } };
    const two = (job) => job.playersData[0].equipment['/equipment_types/two_hand'];
    const eats = (job, name) => job.playersData[0].food.concat(job.playersData[0].drinks).some((c) => c?.hrid === `/items/${name}`);
    const best = { ...body, search: 'best', passes: 3 };
    return [
      { name: 'one change', body },
      { name: 'best combination', body: { ...best, passes: 2, allowed: ['/items/azure_sword', '/items/donut', '/items/gobo_smasher'] } },
      { name: 'best: two hands, then back to one', body: best, answer: scripted((job) => eph(100 + (two(job) ? 5 : weapon(job) === 'azure_sword' ? 3 : 0) + (eats(job, 'donut') ? 4 : 0) + (two(job) && eats(job, 'melee_coffee') ? -9 : eats(job, 'melee_coffee') ? 6 : 0) + jitter(job))) },
      { name: 'best: from two hands', body: { ...best, players: [p.caster] }, answer: scripted((job) => eph(100 + (weapon(job) === 'azure_sword' ? 8 : 0) + (job.playersData[0].equipment['/equipment_types/off_hand'] ? 6 : 0) + jitter(job))) },
    ];
  },
  'lab-run'(p) {
    const base = { kits: { A: { player: p.fighter }, B: { player: p.caster } }, rooms: { [SIREN]: ['A', 'B'], '/monsters/mimic': ['A', 'A'], '/monsters/cyclops': ['B', 'B'] }, skills: SKILLS, attempts: 50, target: { mode: 'time', value: 200 }, combatXpBonus: 0.4 };
    const all = Object.fromEntries(['shadow_archer', 'pyre_hunter', 'frost_sniper', 'siren', 'salamander', 'dryad', 'giant_scorpion', 'giant_mantis', 'cyclops', 'mimic'].map((m) => [`/monsters/${m}`, ['A', 'A']]));
    const strong = Object.fromEntries(Object.entries(SKILLS).map(([k, s]) => [k, { ...s, level: 400, speed: 3 }]));
    return [
      { name: 'one range each', body: { ...base, supplies: { rushFloor: 2, torches: 90, torch: '/items/advanced_torch', shrouds: 6 } } },
      { name: 'split at the swap floor', body: { ...base, swapFloor: 3, target: { mode: 'clear', value: 60 }, crates: ['/items/expert_coffee_crate'], upgrades: { combatDamage: 20 } } },
      { name: 'the torches run out', body: { ...base, rooms: all, skills: strong, supplies: { rushFloor: 1, torches: 250 }, combatXpBonus: undefined }, answer: labClears((job) => (job.labyrinthConfig.roomLevel <= 230 ? 60 + job.labyrinthConfig.roomLevel / 10 : 500)) },
      { name: 'too few torches at any rush floor', body: { ...base, rooms: all, skills: strong, supplies: { torches: 10 } }, answer: labClears(() => 60) },
      { name: 'a nameless skill too low for floor 1', body: { ...base, skills: { '/skills/milking': { level: 1, efficiency: 0, speed: 0, success: 0, double: 0 } }, rooms: { [SIREN]: ['A', null] } }, answer: labClears(() => 100) },
      { name: 'monsters only, none met', body: { ...base, skills: undefined, rooms: { [SIREN]: ['A', null] } }, answer: labClears(() => Infinity) },
      { name: 'a job fails', body: { ...base, skills: undefined }, answer: scripted((job) => (job.id.includes('mimic') ? 'boom' : { clearRatePercent: 100, clearsPerHour: 60 })) },
    ];
  },
  'lab-build'(p) {
    const base = { kits: { A: { player: p.fighter }, B: { player: p.caster, triggerMemory: { '/abilities/poke': [] } } }, rooms: { [SIREN]: ['A', 'A'] }, monsters: [SIREN], attempts: 50, starts: 1, target: { mode: 'time', value: 200 },
      owned: [item('azure_sword', 5)], ownedAbilities: { '/abilities/scratch': 40 } };
    // Turns the search takes only by luck, as api/tests/labyrinthTools.test.mjs stages them: a sword at `sword(level)` seconds against owned pieces.
    const swordsman = { ...p.bare, equipment: { [MAIN]: { hrid: '/items/cheese_sword', enhancementLevel: 0 } } };
    const duel = { kits: { A: { player: swordsman } }, rooms: { [SIREN]: ['A', 'A'] }, monsters: [SIREN], attempts: 100, swapFloor: 10, owned: [item('azure_sword')], target: { mode: 'time', value: 120 } };
    const saved = { ...duel, owned: [], kits: { ...duel.kits, B: { player: wear(swordsman, { [MAIN]: { hrid: '/items/azure_sword', enhancementLevel: 0 } }) } } };
    const at = (job) => job.labyrinthConfig.roomLevel;
    const seconds = (table) => labClears((job) => (table[weapon(job)]?.(at(job)) ?? 1000) * (1 + (job.seed % 7) / 1000));
    const boots = (job) => job.playersData[0].equipment['/equipment_types/feet']?.hrid === '/items/azure_boots';
    const looking = (job) => at(job) === 199 && job.id.includes(':0|') && !job.id.includes('#'); // of the range below the swap floor
    const counted = (f) => { const seen = {}; return labClears((job) => f(job, (key) => (seen[key] = (seen[key] ?? 0) + 1))); };
    const atTheEnd = (frames) => frames.some((f) => f.label === 'siren · confirming'); // not the range above the swap floor
    // The better sword holds the top for a round, then looks too slow there until the end; the burble one holds it throughout.
    const unlucky = () => {
      const looks = { sword: 0, boots: 0 };
      return labClears((job, frames) => {
        const [name, level, worn] = [weapon(job), at(job), boots(job)];
        if (name === 'cheese_sword') return worn ? 80 : 70;
        if (name === 'burble_sword') return worn ? 70 : 60;
        if (name !== 'azure_sword') return 1000;
        if (looking(job) && !atTheEnd(frames) && (looks[worn ? 'boots' : 'sword'] += 1) > (worn ? 1 : 2)) return 130;
        return level < 180 ? (worn ? 15 : 20) : worn ? 115 : 110;
      });
    };
    const swords = ['verdant', 'azure', 'burble', 'crimson', 'rainbow'].map((n) => `${n}_sword`);
    return [
      { name: 'one monster', body: base },
      { name: 'five monsters, four at a time', body: { ...base, kits: { A: base.kits.A }, monsters: [SIREN, '/monsters/cyclops', '/monsters/mimic', '/monsters/dryad', '/monsters/salamander'], rooms: { [SIREN]: ['A', null], '/monsters/mimic': ['A', 'A'] }, owned: [], target: { mode: 'clear', value: 80 } } },
      { name: 'a rush floor below the swap floor', body: { ...base, swapFloor: 3, supplies: { rushFloor: 1 }, target: { mode: 'time', value: 400 } } },
      { name: 'faster on average, slower at the top', body: duel, answer: seconds({ cheese_sword: () => 50, azure_sword: (l) => (l <= 180 ? 20 : 100) }) },
      { name: 'the same, saved', body: saved, answer: seconds({ cheese_sword: () => 50, azure_sword: (l) => (l <= 180 ? 20 : 100) }) },
      { name: 'faster but does not cover the range', body: saved, answer: seconds({ cheese_sword: () => 50, azure_sword: (l) => (l <= 190 ? 10 : 200) }) },
      { name: 'neither covers it', body: saved, answer: seconds({ cheese_sword: (l) => (l <= 100 ? 10 : 200), azure_sword: (l) => (l <= 150 ? 90 : 200) }) },
      { name: 'one reaches the top, one is far under it', body: saved, answer: seconds({ cheese_sword: () => 50, azure_sword: (l) => (l <= 100 ? 10 : 200) }) },
      { name: 'no weapon', body: { ...duel, kits: { A: { player: p.bare } }, owned: [] }, answer: labClears((job) => at(job)) },
      { name: 'a fast build lost to bad luck', body: { ...duel, owned: ['azure_sword', 'azure_boots', 'burble_sword'].map((n) => item(n)) }, answer: unlucky() },
      { name: 'the boots miss the target when looked at again', body: { ...duel, owned: [item('azure_sword'), item('azure_boots')] },
        answer: counted((job, count) => (boots(job) && looking(job) && count('boots') >= 2 ? 130 : ({ cheese_sword: 50, azure_sword: 30 }[weapon(job)] ?? 1000) - (boots(job) ? 5 : 0) + (job.seed % 7) / 1000)) },
      { name: 'the boots miss it only at the end', body: { ...duel, owned: [item('azure_sword'), item('azure_boots')] },
        answer: labClears((job, frames) => (boots(job) && looking(job) && atTheEnd(frames) ? 130 : ({ cheese_sword: 50, azure_sword: 30 }[weapon(job)] ?? 1000) - (boots(job) ? 5 : 0) + (job.seed % 7) / 1000)) },
      { name: 'the fastest four fail at the top', body: { ...duel, kits: { A: { player: { ...swordsman, attackLevel: 100, meleeLevel: 100 } } }, owned: swords.map((s) => item(s)) },
        answer: labClears((job) => { const i = swords.indexOf(weapon(job)); return i < 0 ? (weapon(job) === 'cheese_sword' ? 50 : 1000) : i === 4 ? 40 : at(job) === 199 ? 200 : 10 + i; }) },
      { name: 'every faster one fails at the top', body: duel, answer: labClears((job) => (weapon(job) === 'azure_sword' ? (at(job) === 199 ? 200 : 10) : 50)) },
      { name: 'a lucky first look', body: duel, answer: counted((job, count) => (weapon(job) === 'azure_sword' ? (at(job) < 150 ? 60 : 80) : weapon(job) !== 'cheese_sword' ? 1000 : at(job) < 150 ? 40 : at(job) === 199 && count('sword') === 1 ? 110 : 125 - 2 * (199 - at(job)))) },
      { name: 'an unlucky first look', body: duel, answer: counted((job, count) => (weapon(job) === 'cheese_sword' && looking(job) && count('sword') === 1 ? 125
        : { cheese_sword: at(job) < 180 ? 40 : 100, azure_sword: at(job) < 180 ? 20 : 119 }[weapon(job)] ?? 1000)) },
      { name: 'a failed job inside an average', body: duel, answer: scripted((job) => (weapon(job) === 'azure_sword' && at(job) > 100 && at(job) < 199 ? 'boom' : { clearRatePercent: 100, clearsPerHour: 72 })) },
      { name: 'no build is assigned', body: { ...duel, swapFloor: null, rooms: {}, target: { mode: 'clear', value: 90 } }, answer: seconds({ cheese_sword: (l) => l, azure_sword: (l) => l / 1.5 }) },
      { name: 'nothing clears', body: { ...duel, swapFloor: null }, answer: labClears(() => Infinity) },
    ];
  },
};
const round = (x) => Number(x.toPrecision(7));
/** A room cleared in `seconds(job)`, as the tests' fake pool answers. */
function labClears(seconds) {
  return scripted((job, frames) => { const s = seconds(job, frames); return { clearRatePercent: round(Math.min(100, 6000 / s)), clearsPerHour: round(3600 / s) }; });
}

// -- the helpers on their own --------------------------------------------------------------

async function optimizer({ js, data, put, player }) {
  const p = people(player);
  const lib = (file) => jsModule(js, `api/lib/${file}.js`);
  const { call, ensureCatalog, loadData } = (await jsModule(js, 'shared/wasm.js')) ?? {};
  loadData?.((await js('ui/src/workers/gameData.js')).default);
  ensureCatalog?.(Object.fromEntries(['abilityDetailMap', 'abilitySlotsLevelRequirementList', 'actionDetailMap', 'combatMonsterDetailMap', 'combatTriggerComparatorDetailMap', 'combatTriggerConditionDetailMap', 'combatTriggerDependencyDetailMap', 'enhancementLevelTotalBonusMultiplierTable', 'itemDetailMap', 'labyrinthCrateDetailMap', 'levelExperienceTable'].map((name) => [name, data(name)])));
  const grids = await lib('triggerSearch/grids');
  const g = calls(put, 'grids', grids, call);
  await constants(put, 'grids', grids, call);
  const sizes = [0, 1, 3, 7.9, 12, 60, 119.99, 1000, 4321, 123456, 5e6, 1e9, NaN, undefined, -5];
  await g('niceStep', ['raw'], [...ODD, 0.3, 1.01, 2, 5, 5.01, 10, 99.99999999999999, 100, 1000, 1e15].map((v) => [v]));
  await g('coarseAbsoluteGrid', ['maxValue', 'targetPoints'], [...sizes.filter((v) => v > 0).map((v) => [v]), [1000, 0], [1000, 40]]);
  await g('coarseAbsoluteStep', ['maxValue', 'targetPoints'], [...sizes.map((v) => [v]), [500, 5]]);
  await g('fineAbsoluteGrid', ['current', 'maxValue', 'step'], [[0, 1000], [500, 1000], [1000, 1000], [2000, 1000], [7.5, 60], [NaN, 60], [3, 1], [50, 1000, 3], [50, 1000, 400]]);
  await g('coarsePercentGrid', ['step'], [[], [30], [0], [2.5], [200]]);
  await g('finePercentGrid', ['current', 'window', 'step'], [[50], [0], [100], [97.5], [-4], [NaN], [50, 7, 3], [50, 10, 0]]);
  await g('countGrid', ['maxValue', 'current'], [[3], [3, 5], [0, 0], [100, 80], [3, 2.7], [3, -1], [2, NaN]]);
  const kinds = ['percentage', 'count', 'absolute', 'other'].map((kind) => ({ kind, maxValue: 50 }));
  for (const param of kinds) await g('gridFor', ['param', 'options'], [[param], [param, { fine: true, current: 12 }], [param, { fine: false, current: 70 }]]);
  await g('coarseGridSize', ['params'], [[[]], [kinds]]);

  const params = await lib('triggerSearch/params');
  const par = calls(put, 'params', params, call);
  await constants(put, 'params', params, call);
  const shapes = [trigger('self', 'missing_hp', 'greater_than_equal', 5), trigger('nope', 'missing_hp', 'greater_than_equal'), trigger('self', 'nope', 'greater_than_equal'), trigger('self', 'missing_hp', 'nope'), trigger('self', 'number_of_active_units', 'greater_than_equal', 1),
    trigger('self', 'missing_hp', 'is_active'), trigger('self', 'berserk', 'is_active'), trigger('all_allies', 'lowest_hp_percentage', 'less_than_equal', '60'), trigger('all_enemies', 'number_of_active_units', 'greater_than_equal', 99), trigger('targeted_enemy', 'current_hp', 'greater_than_equal', 1e9), trigger('all_enemies', 'current_hp', 'less_than_equal', null),
    trigger('targeted_enemy', 'current_mp', 'greater_than_equal', 1), trigger('all_allies', 'missing_mp', 'greater_than_equal', 1), trigger('all_enemies', 'missing_mp', 'greater_than_equal', 1), trigger('all_allies', 'missing_hp', 'greater_than_equal', 1), trigger('all_allies', 'number_of_dead_units', 'greater_than_equal', 1), trigger('self', 'current_mp', 'greater_than_equal', 20), trigger('self', 'current_hp', 'greater_than_equal', null)];
  await par('validateTriggerShape', ['dependencyHrid', 'conditionHrid', 'comparatorHrid'], shapes.map((t) => [t.dependencyHrid, t.conditionHrid, t.comparatorHrid]));
  await par('classifySearchableCondition', ['conditionHrid'], [['/combat_trigger_conditions/current_hp'], ['nope']]);
  for (const t of shapes) await par('describeSearchability', ['trigger', 'options'], [[t], [t, { slotKind: 'food', labyrinth: true }], [t, { slotKind: 'abilities', labyrinth: true }]]);
  const party = [{ ...p.fighter, abilities: [null, { hrid: '/abilities/poke', triggers: shapes }, { hrid: '/abilities/heal' }] }, p.caster, null, { hrid: 'player4', name: 7, food: [{ hrid: '/items/cupcake', triggers: [structuredClone(shapes[0])] }] }];
  const bounds = { players: [{ maxHitpoints: 900, maxManapoints: 400 }, { maxHitpoints: 700 }], party: { maxHitpoints: 1600, maxManapoints: 0, size: 2 }, enemies: { totalHitpoints: 9000, targetHitpoints: Infinity, targetManapoints: 80, maxSpawnCount: 3 } };
  const selection = shapes.map((_, triggerIndex) => ({ playerIndex: 0, slotKind: 'abilities', slotIndex: 1, triggerIndex })).concat([{ playerIndex: 3, slotKind: 'food', slotIndex: 0, triggerIndex: 0 }, { playerIndex: 0, slotKind: 'food', slotIndex: 0, triggerIndex: 0 }, { playerIndex: 0, slotKind: 'equipment', slotIndex: 0, triggerIndex: 0 }]);
  await par('collectSearchParams', ['playerDTOs', 'selection', 'bounds', 'options'], [[party, selection, bounds], [party, selection, bounds, { labyrinth: true }], [party, null, bounds], [party, selection.slice(0, 1), {}]]);
  await par('enumerateTriggers', ['playerDTOs', 'options'], [[party], [party, { labyrinth: true }], [null]]);
  const found = (params?.collectSearchParams(party, selection, bounds) ?? call('params.collectSearchParams', { playerDTOs: party, selection, bounds })).params;
  await par('applyValues', ['playerDTOs', 'params', 'values'], [[party, found, found.map((_, i) => (i === 1 ? NaN : i * 10))], [[], found.slice(0, 1), [5]]]);
  await par('readValues', ['playerDTOs', 'params'], [[party, found], [[], found.slice(0, 1)]]);
  await par('countConditions', ['playerDTOs'], [[party], [undefined]]);
  await par('resolveMaxValue', ['dependencyHrid', 'boundKey', 'bounds', 'playerIndex'], [['/combat_trigger_dependencies/nope', 'hp', bounds], ['/combat_trigger_dependencies/self', 'mp', bounds, 9], ['/combat_trigger_dependencies/self', 'percent', {}], ['/combat_trigger_dependencies/all_allies', 'hp', {}]]);

  const bound = calls(put, 'bounds', await lib('triggerSearch/bounds'), call);
  const spawn = (name, strength, difficultyTier) => ({ combatMonsterHrid: `/monsters/${name}`, strength, difficultyTier });
  await bound('boundsFromSpawnInfo', ['spawnInfo', 'difficultyTier'], [[null], [{}], [{ spawns: [] }], [{ maxSpawnCount: 3, maxTotalStrength: 4, spawns: [spawn('fly', 1), spawn('rat', 3)] }, 1], [{ maxSpawnCount: '2', spawns: [spawn('fly', 'x', 2), spawn('nope', 1)] }], [{ maxSpawnCount: 0, maxTotalStrength: -5, spawns: [spawn('fly', 1)] }], [{ maxSpawnCount: 40, spawns: [spawn('fly', 1), spawn('rat', 1)] }]]); // the last stops at its node limit
  await bound('deriveEnemyBounds', ['zoneHrid', 'difficultyTier'], [['nope'], ['/actions/combat/fly', 2], ['/actions/combat/gobo_planet'], ['/actions/combat/chimerical_den', 1]]);
  await bound('deriveLabyrinthEnemyBounds', ['monsterHrid', 'roomLevel'], [[null, 5], [SIREN, 100], [SIREN, 'x'], ['/monsters/nope', 5]]);
  const zoneBuffs = [{ uniqueHrid: '/buff_uniques/x', typeHrid: '/buff_types/stamina_level', ratioBoost: 0.1, flatBoost: 5, ratioBoostLevelBonus: 0, flatBoostLevelBonus: 0, startTime: '0001-01-01T00:00:00Z', duration: 0 }];
  await bound('derivePlayerBounds', ['playerDTOs', 'options'], [[null], [[p.fighter, p.caster]], [[p.fighter, { hrid: 'player2' }, null]], [[p.fighter], { zoneBuffs, extraBuffs: zoneBuffs }], [[p.fighter], { zoneBuffs: 'x' }]]);
  await bound('deriveBounds', ['options'], [[{ playerDTOs: [p.fighter], target: { kind: 'labyrinth', labyrinth: lab(150) } }], [{ playerDTOs: [p.fighter], target: { kind: 'labyrinth' } }], [{ playerDTOs: [p.fighter], target: null }], [{ playerDTOs: [p.fighter], target: { kind: 'zone', zone: zoneOf('rat', '3') }, extraBuffs: zoneBuffs }]]);

  const target = await lib('target');
  const tar = calls(put, 'target', target, call);
  await constants(put, 'target', target, call);
  await tar('buildCrateBuffs', ['crates'], [[], [null], [['/items/expert_food_crate', 'x', '/items/basic_tea_crate']]]);
  await tar('knownCrates', [], [[]]);
  await tar('stripConsumables', ['playerDTOs'], [[null], [[p.starter, null]]]);
  await tar('normaliseTarget', ['body'], [[], [{}], [{ zone: {} }], [{ zone: zoneOf('fly', 2.9) }], [{ labyrinth: lab(0) }], [{ labyrinth: lab(-7, { crates: [5, '/items/basic_tea_crate'] }) }]]);
  await tar('markDungeon', ['target'], [[null], [{ kind: 'labyrinth', zone: zoneOf('chimerical_den') }], [{ kind: 'zone', zone: zoneOf('chimerical_den') }], [{ kind: 'zone', zone: zoneOf('fly') }]]);
  await tar('targetExtraBuffs', ['target'], [[null], [{ kind: 'labyrinth' }], [{ kind: 'labyrinth', labyrinth: lab(1) }]]);

  const candidates = await lib('equipmentScan/candidates');
  const can = calls(put, 'candidates', candidates, call);
  await constants(put, 'candidates', candidates, call);
  await can('multiplierRatio', ['from', 'to'], [[0, 6], [10, 20], [19, 20], [20, 21], [5, 5], [7, 3], [undefined, 3]]);
  await can('enumerateEquipment', ['playerDTOs', 'options'], [[null], [[p.odd, null, {}]], [[{ equipment: p.starter.equipment }], { step: 'x' }], [[p.odd], { step: 2.7 }]]);
  await can('applyEnhancement', ['playerDTOs', 'candidate'], [[[p.odd], { playerIndex: 0, slotKey: MAIN, targetLevel: 99 }], [[p.odd], { playerIndex: 0, slotKey: MAIN, targetLevel: -1 }], [[p.odd], { playerIndex: 1, slotKey: MAIN, targetLevel: 5 }]]);
  await can('liveEnhancementStats', ['gameItem'], [[null], [{ equipmentDetail: { type: 'x', combatStats: { a: 1, b: 0, taskDamage: 1 }, combatEnhancementBonuses: { a: 1, b: 1, c: 1, taskDamage: 1 } } }], [{ equipmentDetail: { type: 'x' } }]]);
  await can('hasLiveEnhancementBonus', ['gameItem'], [[null], [{ equipmentDetail: { type: 'x', combatStats: { a: 1 }, combatEnhancementBonuses: { a: 1 } } }]]);

  const scan = await lib('equipmentScan/scan');
  const sc = calls(put, 'scan', scan, call);
  await constants(put, 'scan', scan, call);
  await sc('scanEquipment', ['options'], [[{ candidates: [{ scannable: false }] }]]);
  await sc('rankCandidates', ['options'], [[{ candidates: [] }]]);
  await sc('estimateWorkload', ['candidateCount', 'options'], [[5], ...ODD.map((v) => [v, { hours: v, replicates: v }]), [3, { hours: 2, replicates: 2.9 }]]);
  const search = calls(put, 'search', await lib('triggerSearch/search'), call);
  await search('estimateWorkload', ['params', 'stageOverrides'], [[[]], [[], { calibration: { repeats: 1 } }], [[{ kind: 'percentage', initialValue: 50 }, { kind: 'absolute', maxValue: 900, initialValue: 10 }], { initial: { keepPerParam: 0 }, coarse: null }]]);

  const tool = calls(put, 'tool', await lib('optimizerTool'), call);
  await tool('sanitiseConsumableCosts', ['input'], [[null], ['x'], [[1, '2']], [{}], [{ a: 1, b: '2', c: -1, d: null }], [{ c: -1 }]]);
  await tool('sanitiseFidelity', ['input'], ODD.map((v) => [{ hours: v, replicates: v, alpha: v }]).concat([[undefined], [null], [{ hours: 0.1, replicates: 40.5, alpha: 0.0001 }]]));
  const eats = { food: [{ hrid: '/items/donut' }], drinks: null };
  const none = { food: [null], drinks: [] };
  for (const costs of [null, { '/items/donut': 1 }]) for (const simPlayers of [null, [none], [eats]]) for (const labyrinth of [false, true]) {
    await tool('costTables', ['body', 'options'], [[{ consumableCosts: costs, dropCreditCosts: CREDIT, candidates: [{ player: none }] }, { labyrinth, simPlayers }], [{ consumableCosts: costs, dropCreditCosts: CREDIT, candidates: [...range(40, () => ({ player: none })), { player: eats }] }, { labyrinth, simPlayers }], [{ consumableCosts: costs, dropCreditCosts: CREDIT, candidates: [null, { player: eats }] }, { labyrinth, simPlayers }]]);
  }
  await tool('costTables', ['body', 'options'], [[undefined, {}]]);

  const pool = (await lib('triggerSearch/poolCore')) ?? (await js('ui/src/workers/poolCore.js'));
  await calls(put, 'pool', pool)('clampPoolSize', ['workers', 'fallback'], ODD.map((v) => [v, 3]));

  const progress = calls(put, 'progress', await lib('progressSearch'), call);
  await constants(put, 'progress', await lib('progressSearch'), call);
  await progress('xpBetween', ['from', 'to'], [[1, 2], [100, 200], [50, 50]]);
  await progress('mainStatOf', ['dto'], [[null], [p.caster], [p.starter], [{ equipment: { [MAIN]: { hrid: '/items/wooden_bow' } } }], [{ equipment: { [MAIN]: { hrid: 'x' } } }]]);
  await progress('withCosts', ['row'], [[{ kind: 'stat', xp: 5e6, step: 5, probeDeltaPct: 0.1 }], [{ kind: 'stat', xp: 0, step: 1, probeDeltaPct: 0.1 }], [{ kind: 'ability', books: null, step: 5, probeDeltaPct: 0.1 }], [{ kind: 'ability', books: 40, step: 5, probeDeltaPct: null }], [{ kind: 'ability', books: 40, step: 5, probeDeltaPct: -0.2 }]]);
  const bookFor = (await lib('progressSearch'))?.bookFor ?? ((abilityHrid) => ({ hrid: call('progress.bookFor', { abilityHrid }) }));
  for (const hrid of ['/abilities/poke', '/abilities/promote', undefined]) await put('progress.bookFor', { abilityHrid: hrid }, () => bookFor(hrid)?.hrid);

  const abilities = calls(put, 'abilities', await lib('abilitySearch'), call);
  await abilities('labelOf', ['coordinate'], [['s0'], ['s4'], ['order']]);
  await abilities('triggersText', ['ability'], [[null], [{ hrid: '/abilities/heal' }], [{ hrid: 'x', triggers: [] }], [{ triggers: shapes.slice(0, 6).concat(shapes[10]) }]]);
  const swaps = await lib('swapSearch');
  await constants(put, 'swaps', swaps, call);
  await calls(put, 'swaps', swaps, call)('labelOf', ['coordinate'], (swaps ?? call('constants', { module: 'swaps' })).COORDINATES.map((c) => [c]));

  const labSearch = calls(put, 'labSearch', await lib('labSearch'), call);
  await labSearch('clamp', ['value', 'fallback', 'min', 'max'], ODD.map((v) => [v, 7, 1, 4]));
  await labSearch('depthRanges', ['swapFloor'], [[null], [undefined], [2], [10], [24]]);
  const samples = [[20, 10], [60, Infinity], [100, 50.5], [140, 90], [180, Infinity]].map(([level, seconds]) => ({ level, seconds }));
  for (const limit of [19, 20, 100, 150, 180]) {
    await labSearch('secondsAtLevel', ['found', 'level'], [19, 20, 57, 100, 111, 150, 181].map((level) => [{ limit, samples }, level]));
    await labSearch('averageSeconds', ['found', 'low', 'rushFloor'], [[{ limit, samples }, 20, 4], [{ limit, samples: [] }, 20, 0]]);
  }
  await labSearch('levelsToAverage', ['low', 'high', 'rushFloor'], [[20, 39, 4], [20, 199, 0], [20, 199, 4], [20, 199, 24], [20, 479, 4], [20, 20, 4], [20, 23, 4]]);
  const cast = (...names) => ({ equipment: {}, abilities: names.map((n) => n && { hrid: `/abilities/${n}`, level: 1, triggers: [] }) });
  const a = cast('insanity', 'berserk', 'precision', 'puncture', 'frenzy');
  const other = structuredClone(a);
  other.abilities[1].triggers = [shapes[0], shapes[6]];
  const sword = { ...a, equipment: { [MAIN]: { hrid: '/items/cheese_sword' }, '/equipment_types/off_hand': { hrid: 'odd_thing', enhancementLevel: 3 } } };
  await labSearch('changesFrom', ['a', 'b'], [[a, a], [a, cast('invincible', 'berserk', 'toughness', 'puncture', 'frenzy')], [a, cast('insanity', 'precision', 'berserk', 'puncture', 'frenzy')], [a, cast('insanity', 'berserk', 'precision', 'puncture')], [a, cast(null, 'precision', 'odd', 'berserk')], [a, other], [other, a],
    [a, sword], [sword, a], [sword, { ...sword, equipment: { [MAIN]: { hrid: '/items/cheese_sword', enhancementLevel: 2 } } }], [{}, a], [a, { ...a, talismans: [1] }]]);
  // A target met up to `limit`, from any hint: which levels are looked at, and what is found.
  const findLimits = (await lib('labSearch'))?.findLimits;
  for (const [limit, range_, options] of [[20, {}, {}], [19, {}, {}], [87, { hint: 480 }, { fill: true }], [333, { hint: 20 }, { fill: [20, 60, 330, 333, 400] }], [500, { hint: 480 }, { fill: true }], [499, {}, {}], [21, { low: 21, high: 21 }, {}], [0, { hint: 200 }, {}], [230, { high: 300, hint: 999 }, {}]]) {
    const asked = [];
    const spec = { id: 'a', monster: SIREN, dto: {}, low: 20, high: 500, ...range_ };
    const evaluate = async (jobs) => jobs.map((job) => { const level = job.labyrinthConfig.roomLevel; asked.push([job.id, job.simulationTimeLimit]); return { id: job.id, metrics: { clearRatePercent: 50, clearsPerHour: level <= limit ? 60 : 10 } }; });
    await put('labSearch.findLimits', { limit, range: spec, options }, async () => (!findLimits ? call('labSearch.findLimits', { limit, range: spec, options }) : { found: await findLimits([spec], { target: { mode: 'time', value: 120 }, attempts: 100, crates: [], seed: 1, evaluate, ...options }), asked }));
  }

  await calls(put, 'unitDetails', await lib('unitDetails'))('checkPlayerDto', ['dto'], [[p.fighter], [{ ...p.bare, hrid: 5 }], [{ hrid: 'player1' }], [null], ['x'], [p.odd], [{ ...p.bare, houseRooms: { nope: 1 } }], [{ ...p.bare, meleeLevel: '60' }]]);

  const stats = await js('api/lib/labStats.js');
  const ls = calls(put, 'labStats', stats);
  await ls('computeLabMonsterStats', ['monsterHrid', 'roomLevel'], [[SIREN, 150], ['/monsters/mimic', 33], ['/monsters/nope', 5]]);
  await ls('computeLabPlayerStats', ['dto', 'options'], [[p.fighter], [player('magic', 137), { crates: ['/items/expert_coffee_crate'], labUpgrades: { castSpeed: 7 } }], [{ hrid: 'player1' }]]);
  const combatXp = await rule(js, 'api/lib/tools/labRun.js', 'combatXp', (call) => (dto, bonus) => call('labRun.combatXp', { dto, bonus }));
  for (const [name, dto] of Object.entries({ fighter: p.fighter, caster: p.caster, focused: player('mid-melee', 60), tank: player('tank', 200), broken: { hrid: 'player1' } })) await put('labRun.combatXp', { name, dto, bonus: 0.35 }, () => combatXp(dto, 0.35));
}

export default { 'optimizer.jsonl': optimizer, 'plan.jsonl': plan, ...Object.fromEntries(Object.keys(files).map((path) => [`tool-${path}.json`, (ctx) => transcripts(ctx, path, files[path](people(ctx.player)))])) };
