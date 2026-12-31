// =============================================================================
// lab-run — "Full Run" of the labyrinth (optimizerTool.js): for every room, the
// highest level its loadout still meets the target at (average clear time, or
// share of attempts cleared), and how deep those limits carry a run on its
// torches and shrouds, what it finds, and the experience. Monsters are simulated (labSearch.js findLimits); skilling rooms are exact
// (rust/src/labyrinth.rs), from the stats the page resolved for each skill.
// =============================================================================
import { depthRanges, findLimits, labSetup, secondsAtLevel } from '../labSearch.js';
import { playerDetails } from '../unitDetails.js';
import { Refusal } from '../optimizerTool.js';
import { MAX_ROOM_LEVEL } from '../target.js';
import { DEFAULT_SEED_BASE } from '../equipmentScan/scan.js';
import { call } from '../../../shared/wasm.js';

const { LAB_MONSTERS, LAB_SKILLS, SHORT_RUNS, XP_PER_ROOM_LEVEL } = call('constants', { module: 'labyrinth' });
const floorLevels = (floor) => call('lab.floorLevels', { floor });
const { combatStyleDetailMap } = await import('../../../shared/dataProvider.js');

const CANCELLED = 'Full run cancelled';
const LOWEST = floorLevels(1)[0];
const STATS = ['level', 'efficiency', 'speed', 'success', 'double'];

function prepare(body) {
  const setup = labSetup(body);
  const ranges = LAB_MONSTERS.flatMap((monster) => {
    const [shallow, deep] = setup.rooms[monster];
    // One loadout for both depths is one range: nothing changes at the swap floor.
    const split = depthRanges(setup.swapFloor != null && deep && shallow !== deep ? setup.swapFloor : null);
    return split.map((range) => ({ ...range, id: `${monster}:${range.depth}`, monster, kit: range.depth ? deep : shallow, hint: Math.min(range.high, 200) }))
      .filter((range) => range.kit).map((range) => ({ ...range, dto: setup.kits[range.kit].dto }));
  });
  const skills = LAB_SKILLS.filter((s) => STATS.every((key) => Number.isFinite(body.skills?.[s]?.[key])) && body.skills[s].speed > -1)
    .map((hrid) => ({ hrid, name: body.skills[hrid].name, stats: body.skills[hrid] }));
  const missing = [...LAB_SKILLS.filter((s) => !skills.some((k) => k.hrid === s)), ...LAB_MONSTERS.filter((m) => !setup.rooms[m][0])];
  return { setup, ranges, skills, xpBonus: body.combatXpBonus, echo: { target: setup.target, swapFloor: setup.swapFloor, attempts: setup.attempts, missing, supplies: setup.supplies, rooms: ranges.length + skills.length,
    workload: { total: ranges.length * 9 } } }; // about nine levels a range
}

/**
 * { skill: experience for each 1 a combat room gives } in a loadout: 30% to the weapon's skill and 70% to the charm's, or
 * spread over the style's. `bonus` is everything but gear (the page's labPayload). Fits the captured clears.
 */
export function combatXp(dto, bonus) {
  const [unit] = playerDetails([{ ...dto, extraBuffs: [], houseRooms: {}, achievements: {} }]);
  if (!unit.ok) throw new Error(unit.error);
  const stats = unit.combatDetails.combatStats;
  const trained = Object.keys(combatStyleDetailMap[stats.combatStyleHrid]?.skillExpMap ?? {});
  const focus = trained.includes(stats.focusTraining) ? [stats.focusTraining] : trained;
  const shares = {};
  for (const [skill, share] of [[stats.primaryTraining, 0.3], ...focus.map((s) => [s, 0.7 / focus.length])]) shares[skill] = (shares[skill] ?? 0) + share;
  return Object.fromEntries(Object.entries(shares).map(([skill, share]) =>
    [skill, share * (1 + bonus + stats.combatExperience) * (1 + (stats[`${skill.split('/').pop()}Experience`] || 0))]));
}

/** Average experience a run, by skill; null when the page knows no game snapshot to take the bonuses from. */
function runXp(floors, ranges, skills, bonus) {
  if (!Number.isFinite(bonus)) return null;
  const perKit = {};
  const xp = {};
  const add = (skill, amount) => { if (amount > 0) xp[skill] = (xp[skill] ?? 0) + amount; };
  for (const { floor, arrive, cleared } of floors) {
    for (const [room, levels] of Object.entries(cleared)) {
      const base = XP_PER_ROOM_LEVEL * arrive * levels;
      const skill = skills.find((s) => s.hrid === room);
      if (skill) { add(room, base * (Number(skill.stats.xp) || 1)); continue; }
      const range = ranges.find((r) => r.monster === room && r.low <= floorLevels(floor)[0] && floorLevels(floor)[0] <= r.high);
      if (!range || !base) continue;
      perKit[range.kit] ??= combatXp(range.dto, bonus);
      for (const [trained, share] of Object.entries(perKit[range.kit])) add(trained, base * share);
    }
  }
  return xp;
}

function skillRow({ hrid, name, stats }, target) {
  const at = (roomLevel) => call('lab.skillingRoom', { skillHrid: hrid, roomLevel, options: stats });
  const limit = call('lab.skillingLimit', { skillHrid: hrid, low: LOWEST, high: MAX_ROOM_LEVEL, options: stats, target });
  return { hrid, kind: 'skilling', depth: 0, low: LOWEST, high: MAX_ROOM_LEVEL, kit: name ?? null, limit,
    at: limit >= LOWEST ? { level: limit, ...at(limit) } : { level: LOWEST, ...at(LOWEST) }, secondsAt: (level) => (level > limit ? Infinity : at(level).seconds) };
}

async function run({ setup, ranges, skills, xpBonus, echo }, { evaluate, seedBase, onProgress }) {
  const found = await findLimits(ranges, { ...setup, attempts: setup.attempts * 5, evaluate, seed: seedBase, fill: true,
    onRound: (round, done, total) => onProgress({ stage: 'levels', label: `round ${round} · ${done}/${total} loadouts settled`, progress: Math.min(0.95, Math.max(round / 12, done / total)) }) });
  const rows = [
    ...skills.map((skill) => skillRow(skill, setup.target)),
    ...found.map((range) => ({ hrid: range.monster, kind: 'combat', depth: range.depth, low: range.low, high: range.high, kit: range.kit, limit: range.limit,
      at: range.samples.findLast((s) => s.level <= Math.max(range.low, range.limit)), samples: range.samples, secondsAt: (level) => secondsAtLevel(range, level) })),
  ];
  // Every room at every level once: the runs ask for millions.
  const tables = {};
  for (const row of rows) {
    const cells = (tables[row.hrid] ??= Array(MAX_ROOM_LEVEL + 1).fill(Infinity));
    for (let level = row.low; level <= row.high; level += 1) cells[level] = row.secondsAt(level);
  }
  // Rooms with nothing assigned are left out of the draw (and named in `missing`), not counted as closed.
  const maze = { tables, options: { rooms: Object.keys(tables), ...echo.supplies } };
  const floors = call('lab.runDepth', maze);
  const short = call('lab.shortShare', { floors });
  return { rows: rows.map(({ secondsAt: _SECONDS_AT, ...row }) => row), floors,
    torchesShort: short > SHORT_RUNS ? { share: short, rushFloor: call('lab.rushThatLasts', maze) } : null,
    xp: runXp(floors, ranges, skills, xpBonus),
    // The last floor any run gets to, as the game counts its highest floor: arriving is enough.
    deepest: floors.at(-1).floor, ...echo };
}

export { prepare as prepareLabRun, run as runLab };
export default {
  path: 'lab-run',
  preview: (body) => prepare(body).echo,
  plan(body) {
    const prepared = prepare(body);
    if (!prepared.echo.rooms) throw new Refusal('Assign a loadout to at least one room');
    return { start: prepared.echo, evaluator: { ...prepared.setup.evaluator, cancelMessage: CANCELLED },
      run: ({ evaluate, onProgress }) => run(prepared, { evaluate, onProgress, seedBase: Number(body.seedBase) || DEFAULT_SEED_BASE }) };
  },
};
