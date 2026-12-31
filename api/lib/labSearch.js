// =============================================================================
// labSearch — what the two labyrinth tools share: how high a room level each
// loadout still meets the target at (a dynamic step: gallop until it fails,
// then bisect), and the best build one character's own gear and abilities make
// for a monster. The maze itself is rust/src/labyrinth.rs; a run is any
// `evaluate(jobs)` whose jobs may carry their own labyrinthConfig (poolCore.js).
// =============================================================================
import { Refusal } from './optimizerTool.js';
import { buildExtraBuffs, buildLabUpgradeBuffs, MAX_ROOM_LEVEL, normaliseTarget, rankCandidates, stripConsumables } from './optimizerRules.js';
import { call } from '../../shared/wasm.js';
import { drop } from '../../ui/src/workers/searchLoop.js';

const { DEFAULT_SUPPLIES, LAB_MONSTERS, MAX_FLOOR, ROOM_SECONDS, TORCH_PRESERVE } = call('constants', { module: 'labyrinth' });
const floorLevels = (floor) => call('lab.floorLevels', { floor });
const meetsTarget = (target, options) => call('lab.meetsTarget', { target, options });
const roomsAtLevel = (level, rushFloor) => call('lab.roomsAtLevel', { level, rushFloor });
const { abilityDetailMap, itemDetailMap } = await import('./data.js');

export const clamp = (value, fallback, min, max) => {
  const n = Number(value);
  return value != null && Number.isFinite(n) ? Math.min(max, Math.max(min, n)) : fallback;
};
const hoursFor = (attempts) => (attempts * ROOM_SECONDS) / 3600; // at least this many: a quick clear leaves room for more
const isObject = (v) => !!v && typeof v === 'object' && !Array.isArray(v);

/** The request's supplies, checked; anything missing is DEFAULT_SUPPLIES. */
function readSupplies(raw) {
  const whole = (key, max) => Math.floor(clamp(raw?.[key], DEFAULT_SUPPLIES[key], 0, max));
  return { rushFloor: whole('rushFloor', MAX_FLOOR), torches: whole('torches', 5000), shrouds: whole('shrouds', 1000),
    torch: Object.hasOwn(TORCH_PRESERVE, raw?.torch) ? raw.torch : DEFAULT_SUPPLIES.torch };
}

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
    supplies: readSupplies(body.supplies),
    evaluator: { extraBuffs: buildExtraBuffs(body.extra || {}).concat(buildLabUpgradeBuffs(room.upgrades)) },
  };
}

/** The level ranges a monster is fought over: one, or two split at the swap floor (`belowSwap`: the first of the two). */
export function depthRanges(swapFloor) {
  const [low, high] = [floorLevels(1)[0], MAX_ROOM_LEVEL];
  if (swapFloor == null) return [{ depth: 0, low, high }];
  const split = floorLevels(swapFloor)[0];
  return [{ depth: 0, low, high: split - 1, belowSwap: true }, { depth: 1, low: split, high }];
}

const outcome = (metrics) => ({ chance: metrics.clearRatePercent / 100, seconds: metrics.clearsPerHour > 0 ? 3600 / metrics.clearsPerHour : Infinity });

/**
 * The highest room level each range still meets the target at. `ranges`: { id, monster, dto, low, high, hint? }; the
 * answer adds `limit` (low - 1 when even `low` fails) and `samples` ([{ level, chance, seconds, ok }] by level).
 * Every round asks one level of every unfinished range, so the pool stays busy: up from the hint in doubling steps
 * until one fails (or down until one passes), then halving the gap to PRECISION levels. `fill` also samples below the
 * limit, for the clear times on the way there: every FILL_STEP levels, or at the levels it lists.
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
      const levels = Array.isArray(fill) ? fill : [];
      if (fill === true) for (let level = state.low; level < state.pass; level += FILL_STEP) levels.push(level);
      return levels.filter((level) => level >= state.low && level < state.pass && !state.samples.has(level)).map((level) => ({ state, level }));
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

/** Average seconds a clear over the rooms a run clears from `low` to the build's limit (roomsAtLevel); Infinity when it clears none. */
export function averageSeconds(found, low, rushFloor) {
  let [time, rooms] = [0, 0];
  for (let level = low; level <= found.limit; level += 1) {
    const count = roomsAtLevel(level, rushFloor);
    time += count * secondsAtLevel(found, level);
    rooms += count;
  }
  return rooms ? time / rooms : Infinity;
}

const AVERAGE_LEVELS = 5;
/** AVERAGE_LEVELS levels, each in the middle of an equal share of the rooms cleared from `low` to `high`: their plain mean stands for the average. */
export function levelsToAverage(low, high, rushFloor) {
  const levels = Array.from({ length: high - low + 1 }, (_, i) => low + i);
  const total = levels.reduce((sum, level) => sum + roomsAtLevel(level, rushFloor), 0);
  const picked = [];
  let rooms = 0;
  for (const level of levels) {
    rooms += roomsAtLevel(level, rushFloor);
    if (rooms / total >= (picked.length + 0.5) / AVERAGE_LEVELS) picked.push(level);
  }
  return picked;
}

/**
 * `evaluate` for rankCandidates over several levels: a job's time is split evenly between `levels`, and its one metric is
 * `minusSeconds`, minus their mean seconds a clear (rankCandidates wants more to be better). One figure a seed, so the
 * seeds stay the independent pairs its t-test counts.
 */
const overLevels = (evaluate, levels, room) => async (jobs) => {
  const results = await evaluate(jobs.flatMap((job) => levels.map((level) => ({ ...job, id: `${job.id}@${level}`,
    simulationTimeLimit: job.simulationTimeLimit / levels.length, labyrinthConfig: { ...room, roomLevel: level } }))));
  return jobs.map((job, i) => {
    const own = results.slice(i * levels.length, (i + 1) * levels.length);
    const error = own.find((result) => result.error)?.error;
    if (error) return { id: job.id, error };
    // No clear counts as one when the time ran out: an endless time would drop the pair, and with it the failure.
    const longest = job.simulationTimeLimit / levels.length / 1e9;
    return { id: job.id, metrics: { minusSeconds: -own.reduce((sum, { metrics }) => sum + Math.min(longest, outcome(metrics).seconds), 0) / levels.length } };
  });
};

/**
 * One pass of rust/src/optimizer/descent.rs over what a build can change (`changes`: 'gear' or 'abilities'), from `dto`. `rank(dto, candidates)` ranks
 * a slot's candidates ({ id, dto }) and answers { rows }, best first; `say` gets each slot's label first. Answers the steps taken, each with the build it made.
 */
async function descend(options, dto, { rank, say }) {
  const { handle } = call('search.start', { descend: { ...options, player: dto } });
  const builds = [];
  try {
    // One await a ranking and no more: builds searched side by side keep the order fixtures/golden/tool-lab-build.json recorded.
    for (let done = []; ;) {
      const { events } = call('search.step', { handle, done });
      for (const { frame } of events) if (frame?.type === 'progress') say(frame.label);
      const { frame: last, batch, jobs } = events.at(-1);
      if (last?.type === 'error') throw new Error(last.error);
      if (last) return last.result.steps.map((step, i) => ({ ...step, dto: builds[i] })).filter((step) => step.taken);
      const [baseline, ...others] = jobs;
      const { rows: [best] } = await rank(baseline.playersData[0], others.map(({ id, playersData }) => ({ id, dto: playersData[0] })));
      builds.push(best.dto);
      done = [{ batch, results: [{ id: best.id, metrics: { delta: best.delta, deltaPct: best.deltaPct, significant: best.significant } }] }];
    }
  } finally {
    drop(handle); // when a ranking threw
  }
}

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

const triggersText = (ability) => call('abilities.triggersText', { ability });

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
      if (old && triggersText(old) !== triggersText(x)) labels.push(`${kind}: ${call('abilities.otherTriggers', { was: old, is: x })}`);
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
const NEAR_TOP = 20; // levels: a limit this close under the top may be one unlucky look

/**
 * The best build for one monster over one level range, from what the character owns. Every saved loadout is tried as it
 * is; the deepest of each weapon style (at most `starts` styles) is then improved: at the level where it stops meeting
 * the target — where a change shows most — every owned piece in each gear slot, then every owned ability in each slot
 * and every cast order, keeping what helps; then the new limit, and again until a round changes nothing. A search per
 * style, because one slot at a time never walks from a bow to a staff.
 * Every loadout is tried in the assigned one's charm, which the build keeps.
 * A change is screened on few attempts, and the best few confirmed on many with fresh seeds.
 * `belowSwap` (another build takes over above `high`): builds that meet the target up to `high` are told apart by their
 * average clear time over the rooms a run clears there, not the time at `high`. Once the best one does, changes are scored
 * on that average too, and kept only if the target is still met at `high`. That is measured again on fresh seeds after
 * each round and at the end, and where it fails the search steps back to the last build that meets it. A limit just under
 * `high` is measured again on more attempts before it counts.
 * shortcut: a weapon and its off hand change one at a time, so a pair good only together is found only if a saved
 * loadout wears it; try pairs if that ever hides a build.
 * @returns {{ kit, from, unchanged, steps, before, after, low, high }} `before`: the assigned loadout's limit (null: none assigned), with `average` when `belowSwap`;
 *   `steps`: the changes from `from`, the assigned loadout (none assigned: the saved loadout the search started at)
 */
export async function bestBuild({ id, monster, low, high, kits: saved, assigned, owned, ownedAbilities, starts = 2, belowSwap = false,
  supplies = DEFAULT_SUPPLIES, target, attempts, crates, evaluate, seed, signal, onStep }) {
  const kits = !assigned ? saved
    : Object.fromEntries(Object.entries(saved).map(([name, kit]) => [name, { ...kit, dto: withCharmOf(kit.dto, saved[assigned].dto) }]));
  let salt = 0;
  const fresh = () => { salt += 1000; return seed + salt; };
  // The search may look under the range's own levels: a build that cannot yet hold floor 10 is improved where it can stand.
  const averaged = belowSwap ? levelsToAverage(low, high, supplies.rushFloor) : [];
  const limitsOf = (list, times, hint, from = 1) => findLimits(list.map((kit, i) => ({ id: `${id}:${i}`, monster, low: from, high, hint, kit, dto: kit.dto })),
    { target, attempts: attempts * times, crates, evaluate, seed: fresh(), fill: belowSwap && [low, ...averaged] });
  const average = (found) => averageSeconds(found, low, supplies.rushFloor);
  const better = (a, b) => (belowSwap && a.limit === high && b.limit === high ? average(a) - average(b) || 0 : deeperFirst(a, b));

  const nearMiss = ({ limit }) => limit < high && limit >= high - NEAR_TOP;
  /** `found` with those that `doubtful` picks measured again on more attempts, below the swap floor only. */
  const lookAgain = async (found, times, doubtful) => {
    const picked = belowSwap ? found.filter(doubtful) : [];
    if (!picked.length) return found;
    const looks = await limitsOf(picked.map((f) => f.kit), times, high);
    return found.map((f) => looks[picked.indexOf(f)] ?? f);
  };

  onStep?.('trying every saved loadout');
  // On the first, few attempts a pass at the top may be luck and a near miss bad luck; either would mislead the search.
  const tried = (await lookAgain(await limitsOf(Object.values(kits), 1, Math.min(high, 200)), 4, (f) => f.limit === high || nearMiss(f))).sort(better);
  const styles = new Set();
  const begin = tried.filter(({ dto }) => !styles.has(styleOf(dto)) && styles.add(styleOf(dto))).slice(0, starts);

  const everyTrigger = Object.assign({}, ...Object.values(kits).map((kit) => kit.triggerMemory));
  const finals = [];
  for (const [s, start] of begin.entries()) {
    let best = start;
    let steps = [];
    const held = belowSwap && best.limit === high ? [{ dto: best.dto, steps }] : []; // every build that met the target up to `high`, in turn
    const lost = []; // those of them that a later look put under `high`: the final look decides
    const look = async (dto, hint) => (await lookAgain(await limitsOf([{ ...start.kit, dto }], 4, hint), 8, nearMiss))[0];
    const gear = { changes: 'gear', subject: start.dto, owned };
    const cast = { changes: 'abilities', subject: start.dto, owned: ownedAbilities, triggerMemory: { ...everyTrigger, ...start.kit.triggerMemory } };
    for (let round = 1; round <= MAX_ROUNDS; round += 1) {
      const level = Math.min(high, Math.max(1, best.limit));
      // A build that clears the whole range on odds alone still has time to win.
      const objective = target.mode === 'clear' && best.limit < high ? 'clearRatePercent' : 'clearsPerHour';
      const speed = belowSwap && best.limit === high;
      const room = { labyrinthHrid: monster, roomLevel: level, crates };
      const say = (label) => onStep?.(`start ${s + 1}/${begin.length} · round ${round} · ${speed ? 'average' : `level ${level}`} · ${label}`);
      const shared = { objective: speed ? 'minusSeconds' : objective, signal, applyCandidate: (_dtos, row) => [row.dto],
        evaluate: speed ? overLevels(evaluate, averaged, room) : (jobs) => evaluate(jobs.map((job) => ({ ...job, labyrinthConfig: room }))) };
      const rank = async (dto, candidates) => {
        const screened = await rankCandidates({ ...shared, playerDTOs: [dto], candidates, hours: hoursFor(attempts), replicates: SCREEN_REPLICATES, seedBase: fresh() });
        const promising = screened.rows.filter((row) => row.delta > 0);
        if (!promising.length) return screened;
        for (;;) {
          const ranked = await rankCandidates({ ...shared, playerDTOs: [dto], candidates: promising.splice(0, FINALISTS), hours: hoursFor(attempts * CONFIRM_ATTEMPTS), replicates: CONFIRM_REPLICATES, seedBase: fresh() });
          const faster = speed ? ranked.rows.filter((row) => row.significant && row.delta > 0) : [];
          if (!faster.length) return ranked;
          const tops = await limitsOf(faster, 4, high, high);
          const holding = faster.filter((_, i) => tops[i].limit === high);
          if (holding.length) return { rows: holding };
          // All faster, none meets the target at the top: the next few may. With none left the build stays as it is.
          if (!promising.length) return { rows: [{ ...faster[0], significant: false }] };
        }
      };
      const trail = [{ dto: best.dto, steps }]; // the round's builds, one more change each
      for (const changes of [gear, cast]) {
        for (const { dto, best: label, deltaPct } of await descend(changes, trail.at(-1).dto, { rank, say })) {
          trail.push({ dto, steps: [...trail.at(-1).steps, { round, level: speed ? null : level, label, deltaPct }] });
        }
      }
      if (trail.length === 1) break;
      say('how deep now');
      best = await look(trail.at(-1).dto, level);
      while (speed && best.limit < high && trail.length > 1) {
        trail.pop();
        best = await look(trail.at(-1).dto, level);
      }
      if (speed && best.limit < high) lost.push(trail[0]);
      steps = trail.at(-1).steps;
      if (belowSwap && best.limit === high) held.push(...(speed ? trail.slice(1) : trail.slice(-1)));
    }
    finals.push({ ...best, steps, from: start.kit.name, held, lost });
  }

  // On seeds nothing was chosen on, beside the loadout the monster has now: the search must beat it here, or it stays.
  onStep?.('confirming');
  const now = assigned ? kits[assigned] : null;
  const field = [...finals.map((f) => ({ name: f.from, dto: f.dto, steps: f.steps })), ...(now ? [{ name: assigned, dto: now.dto, steps: [], now: true }] : []),
    ...finals.flatMap((f) => f.lost.map(({ dto, steps }) => ({ name: f.from, dto, steps })))];
  const confirmed = await limitsOf(field, 8, Math.max(...finals.map((f) => f.limit), 1));
  for (const [i, { from, held }] of finals.entries()) {
    let found = confirmed[i];
    while (found.limit < high && held.length) {
      const { dto, steps } = held.pop();
      if (dto === found.dto) continue;
      [found] = await limitsOf([{ name: from, dto, steps }], 8, high);
      confirmed.push(found);
    }
  }
  const before = confirmed.find((c) => c.kit.now) ?? null;
  const winner = confirmed.toSorted(better)[0];
  const brief = (found) => found && { limit: found.limit, seconds: limitSeconds(found), capped: found.limit === found.high, ...(belowSwap && { average: average(found) }) };
  // A search that began at another loadout has steps from there, not from the assigned one.
  const steps = now && winner.kit.name !== assigned ? changesFrom(now.dto, winner.dto) : winner.kit.steps;
  return { kit: { equipment: winner.dto.equipment, abilities: winner.dto.abilities, talismans: winner.dto.talismans }, from: now ? assigned : winner.kit.name,
    // Also when the search ended where it began, or at the same loadout under another name.
    unchanged: !!now && !steps.length, steps, before: brief(before), after: brief(winner), low, high };
}
