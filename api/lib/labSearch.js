// =============================================================================
// labSearch — what the two labyrinth tools share: how high a room level each
// loadout still meets the target at (a dynamic step: gallop until it fails,
// then bisect), and the best build one character's own gear and abilities make
// for a monster. The maze itself is shared/labyrinth.js; a run is any
// `evaluate(jobs)` whose jobs may carry their own labyrinthConfig (poolCore.js).
// =============================================================================
import { Refusal } from './optimizerTool.js';
import { buildLabUpgradeBuffs, MAX_ROOM_LEVEL, normaliseTarget, stripConsumables } from './target.js';
import { buildCommunityBuffs } from '../../shared/communityBuffs.js';
import { floorLevels, LAB_MONSTERS, meetsTarget, ROOM_SECONDS } from '../../shared/labyrinth.js';
import { rankCandidates } from './equipmentScan/scan.js';
import { descend } from './descent.js';
import * as swaps from './swapSearch.js';
import * as skills from './abilitySearch.js';

const { abilityDetailMap, itemDetailMap } = await import('../../shared/dataProvider.js');

export const clamp = (value, fallback, min, max) => {
  const n = Number(value);
  return value != null && Number.isFinite(n) ? Math.min(max, Math.max(min, n)) : fallback;
};
const hoursFor = (attempts) => (attempts * ROOM_SECONDS) / 3600; // at least this many: a quick clear leaves room for more
const isObject = (v) => !!v && typeof v === 'object' && !Array.isArray(v);

/** Both tools' request, checked: `kits` { loadout name: { player, triggerMemory } }, `rooms` { monster: [name, name from swapFloor on] }. */
export function labSetup(body) {
  const kits = {};
  for (const [name, kit] of Object.entries(isObject(body.kits) ? body.kits : {})) {
    if (isObject(kit?.player)) kits[name] = { name, dto: stripConsumables([kit.player])[0], triggerMemory: kit.triggerMemory };
  }
  if (!Object.keys(kits).length) throw new Refusal('This character has no combat loadout');
  const mode = body.target?.mode === 'clear' ? 'clear' : 'time';
  const room = normaliseTarget({ labyrinth: { labyrinthHrid: LAB_MONSTERS[0], roomLevel: 1, crates: body.crates, upgrades: body.upgrades } }).labyrinth;
  const swapFloor = body.swapFloor == null ? null : Math.floor(clamp(body.swapFloor, 10, 2, 24));
  return {
    kits, swapFloor, crates: room.crates, upgrades: room.upgrades,
    rooms: Object.fromEntries(LAB_MONSTERS.map((m) => [m, [0, 1].map((i) => (Object.hasOwn(kits, body.rooms?.[m]?.[i]) ? body.rooms[m][i] : null))])),
    target: { mode, value: mode === 'clear' ? clamp(body.target?.value, 70, 1, 100) : clamp(body.target?.value, 120, 5, 3600) },
    attempts: Math.floor(clamp(body.attempts, 300, 50, 5000)),
    evaluator: { extraBuffs: buildCommunityBuffs(body.extra || {}).concat(buildLabUpgradeBuffs(room.upgrades)) },
  };
}

/** The level ranges a monster is fought over: one, or two split at the swap floor. */
export function depthRanges(swapFloor) {
  const [low, high] = [floorLevels(1)[0], MAX_ROOM_LEVEL];
  if (swapFloor == null) return [{ depth: 0, low, high }];
  const split = floorLevels(swapFloor)[0];
  return [{ depth: 0, low, high: split - 1 }, { depth: 1, low: split, high }];
}

const outcome = (metrics) => ({ chance: metrics.clearRatePercent / 100, seconds: metrics.clearsPerHour > 0 ? 3600 / metrics.clearsPerHour : Infinity });

/**
 * The highest room level each range still meets the target at. `ranges`: { id, monster, dto, low, high, hint? }; the
 * answer adds `limit` (low - 1 when even `low` fails) and `samples` ([{ level, chance, seconds, ok }] by level).
 * Every round asks one level of every unfinished range, so the pool stays busy: up from the hint in doubling steps
 * until one fails (or down until one passes), then halving the gap to PRECISION levels. `fill` also samples below the
 * limit, for the clear times on the way there.
 */
const PRECISION = 2;
const FIRST_STEP = 16;
const FILL_STEP = 40;
export async function findLimits(ranges, { target, attempts, crates, evaluate, seed, fill = false, onRound }) {
  const states = ranges.map((r) => ({ ...r, pass: r.low - 1, fail: r.high + 1, step: FIRST_STEP, samples: new Map() }));
  const measure = async (asked) => {
    const results = await evaluate(asked.map(({ state, level }) => ({
      id: `${state.id}@${level}`, playerDTOs: [state.dto], simulationTimeLimit: attempts * ROOM_SECONDS * 1e9, seed,
      labyrinthConfig: { labyrinthHrid: state.monster, roomLevel: level, crates },
    })));
    results.forEach((result, i) => {
      if (result.error) throw new Error(`${asked[i].state.monster.split('/').pop()} at level ${asked[i].level}: ${result.error}`);
      const measured = outcome(result.metrics);
      asked[i].state.samples.set(asked[i].level, { level: asked[i].level, ...measured, ok: meetsTarget(target, measured) });
    });
  };
  const next = (s) => {
    if (!s.samples.size) return Math.min(s.high, Math.max(s.low, Math.round(s.hint ?? (s.low + s.high) / 2)));
    if (s.pass === s.high || s.fail === s.low) return null;
    if (s.fail > s.high) { const at = Math.min(s.high, s.pass + s.step); s.step *= 2; return at; }
    if (s.pass < s.low) { const at = Math.max(s.low, s.fail - s.step); s.step *= 2; return at; }
    return s.fail - s.pass <= PRECISION ? null : Math.floor((s.pass + s.fail) / 2);
  };
  for (let round = 1; ; round += 1) {
    const asked = states.map((state) => ({ state, level: next(state) })).filter((a) => a.level != null);
    if (!asked.length) break;
    await measure(asked);
    for (const { state, level } of asked) {
      if (state.samples.get(level).ok) state.pass = level; else state.fail = level;
    }
    onRound?.(round, states.length - asked.length, states.length);
  }
  if (fill) {
    await measure(states.flatMap((state) => {
      const levels = [];
      for (let level = state.low; level < state.pass; level += FILL_STEP) if (!state.samples.has(level)) levels.push(level);
      return levels.map((level) => ({ state, level }));
    }));
  }
  return states.map(({ step: _STEP, fail: _FAIL, pass, samples, ...range }) =>
    ({ ...range, limit: pass, samples: [...samples.values()].sort((a, b) => a.level - b.level) }));
}

/** Average clear time at `level` from a findLimits answer: Infinity above its limit, else between the samples either side. */
export function secondsAtLevel({ limit, samples }, level) {
  if (level > limit) return Infinity;
  const usable = samples.filter((s) => s.level <= limit && s.seconds < Infinity);
  const above = usable.find((s) => s.level >= level);
  const below = usable.findLast((s) => s.level <= level);
  if (!above || !below) return (above ?? below)?.seconds ?? Infinity;
  return above === below ? above.seconds : below.seconds + ((above.seconds - below.seconds) * (level - below.level)) / (above.level - below.level);
}

/** Seconds at the limit itself (Infinity when there is none): the tie-break between builds with the same limit. */
const limitSeconds = (found) => secondsAtLevel(found, found.limit);
/** Deeper first; at the same depth (two builds that both reach the end of the range, say) the quicker. */
const deeperFirst = (a, b) => b.limit - a.limit || limitSeconds(a) - limitSeconds(b) || 0;

const GEAR = swaps.COORDINATES.filter((key) => key.startsWith('/equipment_types/'));
const CHARM = '/equipment_types/charm';
/** `dto` in another loadout's charm (or none): a charm only moves experience, so it is never part of a build's answer. */
const withCharmOf = (dto, { equipment } = {}) => {
  const { [CHARM]: _own, ...rest } = dto.equipment || {};
  return { ...dto, equipment: equipment?.[CHARM] ? { ...rest, [CHARM]: equipment[CHARM] } : rest };
};
const WEAPONS = ['two_hand', 'main_hand'].map((slot) => `/equipment_types/${slot}`);
const styleOf = (dto) => {
  const weapon = WEAPONS.map((slot) => dto.equipment?.[slot]?.hrid).find(Boolean);
  return itemDetailMap[weapon]?.equipmentDetail?.combatStats?.combatStyleHrids?.[0] ?? 'none';
};

/** What to change in loadout `a` to get `b`, one step ({ label }) per gear slot, ability, cast order and talisman set. */
export function changesFrom(a, b) {
  const piece = (p) => (p?.hrid ? `${itemDetailMap[p.hrid]?.name ?? p.hrid} +${p.enhancementLevel ?? 0}` : 'empty');
  const spell = (x) => (x?.hrid ? abilityDetailMap[x.hrid]?.name ?? x.hrid : 'empty');
  const slotName = (slot) => slot.split('/').pop().split('_').map((w) => w[0].toUpperCase() + w.slice(1)).join(' ');
  const labels = [...new Set([...Object.keys(a.equipment || {}), ...Object.keys(b.equipment || {})])]
    .map((slot) => [slot, piece(a.equipment?.[slot]), piece(b.equipment?.[slot])])
    .filter(([, was, is]) => was !== is).map(([slot, was, is]) => `${slotName(slot)}: ${was} → ${is}`);
  // The aura apart: it only ever swaps with another aura.
  for (const [kind, from, to] of [['Aura', 0, 1], ['Ability', 1, 5]]) {
    const [was, is] = [a, b].map((dto) => (dto.abilities || []).slice(from, to).filter((x) => x?.hrid));
    const lost = was.filter((x) => !is.some((y) => y.hrid === x.hrid));
    const gained = is.filter((x) => !was.some((y) => y.hrid === x.hrid));
    for (let i = 0; i < Math.max(lost.length, gained.length); i += 1) labels.push(`${kind}: ${spell(lost[i])} → ${spell(gained[i])}`);
    for (const x of is) {
      const old = was.find((y) => y.hrid === x.hrid);
      if (old && skills.triggersText(old) !== skills.triggersText(x)) labels.push(`${kind}: ${skills.otherTriggers(old, x)}`);
    }
    // The old order with each lost ability's place taken by the one listed against it.
    const swapped = was.map((x) => (lost.includes(x) ? gained[lost.indexOf(x)] : x)).filter(Boolean).concat(gained.slice(lost.length));
    if (swapped.some((x, i) => x.hrid !== is[i].hrid)) labels.push(`Cast order: ${is.map(spell).join(' → ')}`);
  }
  if (JSON.stringify(a.talismans || []) !== JSON.stringify(b.talismans || [])) labels.push('Talismans: another set');
  return labels.map((label) => ({ label }));
}

export const MAX_ROUNDS = 5;
const FINALISTS = 4;
const SCREEN_REPLICATES = 2;
const CONFIRM_REPLICATES = 6;
const CONFIRM_ATTEMPTS = 3; // times the screening attempts, per replicate

/**
 * The best build for one monster over one level range, from what the character owns. Every saved loadout is tried as it
 * is; the deepest of each weapon style (at most `starts` styles) is then improved: at the level where it stops meeting
 * the target — where a change shows most — every owned piece in each gear slot, then every owned ability in each slot
 * and every cast order, keeping what helps; then the new limit, and again until a round changes nothing. A search per
 * style, because one slot at a time never walks from a bow to a staff.
 * Every loadout is tried in the assigned one's charm, which the build keeps.
 * A change is screened on few attempts, and the best few confirmed on many with fresh seeds.
 * shortcut: a weapon and its off hand change one at a time, so a pair good only together is found only if a saved
 * loadout wears it; try pairs if that ever hides a build.
 * @returns {{ kit, from, unchanged, steps, before, after, low, high }} `before`: the assigned loadout's limit (null: none assigned);
 *   `steps`: the changes from `from`, the assigned loadout (none assigned: the saved loadout the search started at)
 */
export async function bestBuild({ id, monster, low, high, kits: saved, assigned, owned, ownedAbilities, starts = 2,
  target, attempts, crates, evaluate, seed, signal, onStep }) {
  const kits = !assigned ? saved
    : Object.fromEntries(Object.entries(saved).map(([name, kit]) => [name, { ...kit, dto: withCharmOf(kit.dto, saved[assigned].dto) }]));
  let salt = 0;
  const fresh = () => { salt += 1000; return seed + salt; };
  // The search may look under the range's own levels: a build that cannot yet hold floor 10 is improved where it can stand.
  const limitsOf = (list, times, hint) => findLimits(list.map((kit, i) => ({ id: `${id}:${i}`, monster, low: 1, high, hint, kit, dto: kit.dto })),
    { target, attempts: attempts * times, crates, evaluate, seed: fresh() });

  onStep?.('trying every saved loadout');
  const tried = (await limitsOf(Object.values(kits), 1, Math.min(high, 200))).sort(deeperFirst);
  const styles = new Set();
  const begin = tried.filter(({ dto }) => !styles.has(styleOf(dto)) && styles.add(styleOf(dto))).slice(0, starts);

  const everyTrigger = Object.assign({}, ...Object.values(kits).map((kit) => kit.triggerMemory));
  const finals = [];
  for (const [s, start] of begin.entries()) {
    let best = start;
    const gear = swaps.swapContext(start.dto, owned, { allowed: new Set((owned || []).map((o) => o?.itemHrid)), consumables: false });
    const cast = skills.abilityContext(start.dto, ownedAbilities, { ...everyTrigger, ...start.kit.triggerMemory });
    const steps = [];
    for (let round = 1; round <= MAX_ROUNDS; round += 1) {
      const level = Math.min(high, Math.max(1, best.limit));
      // A build that clears the whole range on odds alone still has time to win.
      const objective = target.mode === 'clear' && best.limit < high ? 'clearRatePercent' : 'clearsPerHour';
      const room = { labyrinthHrid: monster, roomLevel: level, crates };
      const say = (label) => onStep?.(`start ${s + 1}/${begin.length} · round ${round} · level ${level} · ${label}`);
      const shared = { objective, signal, applyCandidate: (_dtos, row) => [row.dto],
        evaluate: (jobs) => evaluate(jobs.map((job) => ({ ...job, labyrinthConfig: room }))) };
      const rank = async (dto, candidates, label) => {
        say(label);
        const screened = await rankCandidates({ ...shared, playerDTOs: [dto], candidates, hours: hoursFor(attempts), replicates: SCREEN_REPLICATES, seedBase: fresh() });
        const finalists = screened.rows.filter((row) => row.delta > 0).slice(0, FINALISTS);
        if (!finalists.length) return screened;
        return rankCandidates({ ...shared, playerDTOs: [dto], candidates: finalists, hours: hoursFor(attempts * CONFIRM_ATTEMPTS), replicates: CONFIRM_REPLICATES, seedBase: fresh() });
      };
      const common = { passes: 1, rank, stateOf: (row) => row.dto, accept: (row) => row.significant };
      const geared = await descend({ ...common, start: best.dto, coordinates: GEAR, labelOf: swaps.labelOf,
        candidatesAt: (dto, key) => swaps.candidatesAt({ equipment: dto.equipment, food: gear.start.food, drinks: gear.start.drinks }, key, gear)
          .map((c) => ({ id: c.id, label: c.label, dto: { ...dto, equipment: c.state.equipment } })) });
      const cast5 = (dto) => [0, 1, 2, 3, 4].map((i) => dto.abilities?.[i] ?? null);
      const both = await descend({ ...common, start: geared.state, coordinates: skills.COORDINATES, labelOf: skills.labelOf,
        candidatesAt: (dto, key) => skills.candidatesAt(cast5(dto), key, cast).map((c) => ({ id: c.id, label: c.label, dto: { ...dto, abilities: c.abilities } })) });
      const taken = [...geared.steps, ...both.steps].filter((step) => step.taken);
      if (!taken.length) break;
      say('how deep now');
      const [found] = await limitsOf([{ ...start.kit, dto: both.state }], 4, level);
      steps.push(...taken.map((step) => ({ round, level, label: step.best, deltaPct: step.deltaPct })));
      best = found;
    }
    finals.push({ ...best, steps, from: start.kit.name });
  }

  // On seeds nothing was chosen on, beside the loadout the monster has now: the search must beat it here, or it stays.
  onStep?.('confirming');
  const now = assigned ? kits[assigned] : null;
  const field = [...finals.map((f) => ({ name: f.from, dto: f.dto, steps: f.steps })), ...(now ? [{ name: assigned, dto: now.dto, steps: [], now: true }] : [])];
  const confirmed = await limitsOf(field, 8, Math.max(...finals.map((f) => f.limit), 1));
  const before = confirmed.find((c) => c.kit.now) ?? null;
  const winner = confirmed.toSorted(deeperFirst)[0];
  const brief = (found) => found && { limit: found.limit, seconds: limitSeconds(found), capped: found.limit === found.high };
  // A search that began at another loadout has steps from there, not from the assigned one.
  const steps = now && winner.kit.name !== assigned ? changesFrom(now.dto, winner.dto) : winner.kit.steps;
  return { kit: { equipment: winner.dto.equipment, abilities: winner.dto.abilities, talismans: winner.dto.talismans }, from: now ? assigned : winner.kit.name,
    // Also when the search ended where it began, or at the same loadout under another name.
    unchanged: !!now && !steps.length, steps, before: brief(before), after: brief(winner), low, high };
}
