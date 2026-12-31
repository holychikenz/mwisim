// =============================================================================
// labyrinth — the maze around the fights: its twenty rooms, a floor's grid and
// level band, the exact odds of a skilling room, and how deep a set of per-room
// level limits, torches and shrouds carries a run, and what it finds there.
// Pure and dependency-free (UI, tools and tests). The room model is cowstuff's
// webapp-rs/server/src/labyrinth.rs; the walk is ours, read off the
// live websocket captures of 2026-12-17..23 (labyrinth_updated frames); the loot is the game guide's.
// =============================================================================

export const LAB_SKILLS = ['milking', 'foraging', 'woodcutting', 'cheesesmithing', 'crafting', 'tailoring', 'cooking', 'brewing',
  'alchemy', 'enhancing'].map((s) => `/skills/${s}`);
export const LAB_MONSTERS = ['shadow_archer', 'pyre_hunter', 'frost_sniper', 'siren', 'salamander', 'dryad', 'giant_scorpion',
  'giant_mantis', 'cyclops', 'mimic'].map((m) => `/monsters/${m}`);
export const LAB_ROOMS = [...LAB_SKILLS, ...LAB_MONSTERS];

export const ROOM_SECONDS = 120;
const LEVELS_PER_FLOOR = 20;
/** The deepest floor whose levels all exist in the simulator (target.js MAX_ROOM_LEVEL, 500). */
export const MAX_FLOOR = 24;

export const gridSize = (floor) => Math.min(3 + floor, 8);
/** Room levels are drawn uniformly from [low, high]. */
export const floorLevels = (floor) => [LEVELS_PER_FLOOR * floor, LEVELS_PER_FLOOR * floor + LEVELS_PER_FLOOR - 1];
/** The deepest floor whose every room is at or under `level` (0: none). */
export const floorCleared = (level) => Math.max(0, Math.floor((level - (LEVELS_PER_FLOOR - 1)) / LEVELS_PER_FLOOR));

/** Seconds of attempts per clear, retrying until it clears: Infinity when it never does. */
export const secondsPerClear = (chance, attemptSeconds) => (chance > 0 ? attemptSeconds / chance : Infinity);

/** `{ mode: 'time' | 'clear', value }`: at most `value` seconds per clear on average, or at least `value` % of attempts cleared. */
export const meetsTarget = (target, { chance, seconds }) =>
  (target.mode === 'time' ? seconds <= target.value : chance * 100 >= target.value);

/**
 * A skilling room at `roomLevel`: { chance, seconds } (seconds per clear), exact. `stats`: { level, efficiency, speed,
 * success, double }, everything the room's loadout, houses, crates and lab upgrades add already summed (ratios).
 * Every action succeeds with p = 0.7 * (1 + 0.5%/level over or -1%/level under + success), at least 5%. A success adds
 * floor(level * (1 + efficiency)) work (twice on a double) towards 10 per room level; in enhancing it adds one level
 * towards 3 + floor(roomLevel / 50), and a failure takes one off.
 */
export function skillingRoom(skillHrid, roomLevel, { level, efficiency = 0, speed = 0, success = 0, double = 0 }) {
  const enhancing = skillHrid === '/skills/enhancing';
  const effective = Math.trunc(level);
  const gap = effective - roomLevel;
  const p = Math.max(0.05, Math.min(1, 0.7 * (1 + gap * (gap >= 0 ? 0.005 : 0.01) + success)));
  const d = enhancing ? 0 : Math.max(0, Math.min(1, double));
  const actionSeconds = (enhancing ? 8 : 10) / (1 + speed);
  const actions = Math.floor(ROOM_SECONDS / actionSeconds);
  const goal = enhancing ? 3 + Math.floor(roomLevel / 50)
    : Math.max(1, Math.ceil((roomLevel * 10) / Math.max(1, Math.trunc(effective * (1 + efficiency)))));

  let mass = new Float64Array(goal + 1);
  mass[0] = 1;
  let clearActions = 0;
  for (let action = 1; action <= actions; action += 1) {
    const next = new Float64Array(goal + 1);
    next[goal] = mass[goal];
    for (let u = 0; u < goal; u += 1) {
      next[enhancing ? Math.max(0, u - 1) : u] += mass[u] * (1 - p);
      next[u + 1] += mass[u] * p * (1 - d);
      next[Math.min(goal, u + 2)] += mass[u] * p * d;
    }
    clearActions += (next[goal] - mass[goal]) * action;
    mass = next;
  }
  const chance = mass[goal];
  return { chance, seconds: secondsPerClear(chance, clearActions * actionSeconds + (1 - chance) * ROOM_SECONDS) };
}

/** The highest level in [low, high] where `ok(level)` holds, for an `ok` that never turns true again; low - 1 when it fails at low. */
export function highestLevel(low, high, ok) {
  let [pass, fail] = [low - 1, high + 1];
  while (fail - pass > 1) {
    const mid = Math.floor((pass + fail) / 2);
    if (ok(mid)) pass = mid; else fail = mid;
  }
  return pass;
}

/** Mulberry32: the runs are the same every time for the same limits. */
function seeded(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** Chance that entering a room keeps the torch. */
export const TORCH_PRESERVE = { '/items/basic_torch': 0, '/items/advanced_torch': 0.1, '/items/expert_torch': 0.2 };
/** A run's supplies and plan when the game does not say: full bags, and the exit first on the easy floors. */
export const DEFAULT_SUPPLIES = { rushFloor: 4, torches: 400, torch: '/items/expert_torch', shrouds: 12 };

/** Rooms entered from corner to corner by the shortest way, the exit included. */
const crossing = (floor) => 2 * (gridSize(floor) - 1);
const treasureRooms = (floor) => Math.min(floor, 6);
/**
 * About how many rooms a run clears on the floor of `level`: the way to the exit up to `rushFloor`, every room after it.
 * Rooms and levels are drawn evenly within a floor, so this is also how often a room of that level comes up.
 * shortcut: no room is closed and the torches last; take the counts from playRun when builds should follow those limits.
 */
export function roomsAtLevel(level, rushFloor) {
  const floor = Math.floor(level / LEVELS_PER_FLOOR);
  return floor <= rushFloor ? crossing(floor) - 1 : gridSize(floor) ** 2 - 2 - treasureRooms(floor);
}

/**
 * Average openables, from the game's own Labyrinth guide (2026-12-25): the exit gives 1 + (floor - 6) / 5 refinement chests from
 * floor 6 and (floor - 3) / 2 of each of the two Purdora's boxes, a treasure room each box at 5% a floor up to 50%, a cleared room
 * its own kind's box at 1% a floor up to 10%. A shrouded room gives nothing. Captures up to 2026-12-23 show the exits before
 * the loot changed ((floor - 4) / 2 chests, 5 tokens a floor): do not refit to them.
 */
const EXIT_CHESTS = (floor) => (floor >= 6 ? 1 + (floor - 6) / 5 : 0);
const EXIT_BOXES = (floor) => Math.max(0, floor - 3);
const TREASURE_BOXES = (floor) => 2 * Math.min(0.5, 0.05 * floor);
const ROOM_BOXES = (floor) => Math.min(0.1, 0.01 * floor);
/** Average tokens, from the same guide, the ones inside boxes not counted. */
const EXIT_TOKENS = (floor) => 5 * floor + (floor >= 6 ? (5 * (floor - 5) * (floor - 4)) / 2 : 0);
const TREASURE_TOKENS = (floor) => Math.min(floor, 10);
const ROOM_TOKENS = (floor) => Math.min(0.5, 0.05 * floor);
/** Average Purity Runes at the exit, from the same guide. */
const EXIT_RUNES = (floor) => Math.max(0, 0.02 * (floor - 7));
/** Experience for clearing a room, before any bonus: 361 captured clears fit it exactly. */
export const XP_PER_ROOM_LEVEL = 50;

const neighbours = (at, n) => [at >= n && at - n, at < n * (n - 1) && at + n, at % n > 0 && at - 1, at % n < n - 1 && at + 1].filter((x) => x !== false);

// A way is judged by its shrouds, then its torches, then its seconds.
const SHROUD_WEIGHT = 1e9;
const TORCH_WEIGHT = 1e6;
/** The way from corner to corner that spends the fewest shrouds, then torches, then seconds: the cells after the entrance. */
function bestWay(n, seconds) {
  const best = new Float64Array(n * n).fill(Infinity);
  const from = new Int32Array(n * n);
  const settled = new Uint8Array(n * n);
  best[0] = 0;
  for (;;) {
    let at = -1;
    for (let i = 0; i < best.length; i += 1) if (!settled[i] && best[i] < Infinity && (at < 0 || best[i] < best[at])) at = i;
    if (at === n * n - 1) break;
    settled[at] = 1;
    for (const to of neighbours(at, n)) {
      const cost = best[at] + (seconds[to] < Infinity ? TORCH_WEIGHT + seconds[to] : SHROUD_WEIGHT);
      if (cost < best[to]) { best[to] = cost; from[to] = at; }
    }
  }
  const way = [];
  for (let at = n * n - 1; at !== 0; at = from[at]) way.push(at);
  return way.reverse();
}

/**
 * One run, until a floor it cannot cross: what it did on each floor. Every floor it finds the way of bestWay and shrouds
 * the closed rooms on it. Past `rushFloor` it also clears every open room it can reach, treasure first, for as long as
 * the torches left still cross every floor before `planFloor`. On the floor that ends the run it clears what it can.
 */
function playRun(secondsAt, { rooms, maxFloor, rushFloor, planFloor, torches, preserve, shrouds, random }) {
  const visited = [];
  let short = false;
  for (let floor = 1; floor <= maxFloor; floor += 1) {
    const n = gridSize(floor);
    const exit = n * n - 1;
    const low = floorLevels(floor)[0];
    const drawn = [];
    const levels = [];
    const seconds = Array.from({ length: n * n }, (_, at) => {
      drawn[at] = rooms[Math.floor(random() * rooms.length)];
      levels[at] = low + Math.floor(random() * LEVELS_PER_FLOOR);
      return secondsAt(drawn[at], levels[at]);
    });
    seconds[0] = 0;
    seconds[exit] = 0; // the entrance and the exit are not rooms to clear
    const treasure = new Set();
    while (treasure.size < treasureRooms(floor)) treasure.add(1 + Math.floor(random() * (exit - 1)));
    for (const at of treasure) seconds[at] = 0;

    const tally = { crossed: false, short: false, torches: 0, shrouds: 0, treasure: 0, chests: 0, boxes: 0, combatBoxes: 0, tokens: 0, runes: 0, seconds: 0, cleared: {} };
    visited.push(tally);
    const cleared = new Set([0]);
    const loot = (boxes, combatShare, tokens) => { tally.boxes += boxes; tally.combatBoxes += boxes * combatShare; tally.tokens += tokens; };
    const enter = (at) => {
      cleared.add(at);
      if (torches > 0 && random() >= preserve) { torches -= 1; tally.torches += 1; }
      if (at === exit) { tally.chests += EXIT_CHESTS(floor); tally.runes += EXIT_RUNES(floor); loot(EXIT_BOXES(floor), 0.5, EXIT_TOKENS(floor)); return; }
      tally.seconds += seconds[at];
      if (treasure.has(at)) { tally.treasure += 1; loot(TREASURE_BOXES(floor), 0.5, TREASURE_TOKENS(floor)); }
      else {
        loot(ROOM_BOXES(floor), LAB_MONSTERS.includes(drawn[at]) ? 1 : 0, ROOM_TOKENS(floor));
        tally.cleared[drawn[at]] = (tally.cleared[drawn[at]] ?? 0) + levels[at];
      }
    };
    const entriesLeft = () => torches / (1 - preserve);
    const runShort = () => { tally.short = !short; short = true; }; // only the first floor of a run is marked

    const way = bestWay(n, seconds);
    const closed = way.filter((at) => seconds[at] === Infinity).length;
    tally.crossed = closed <= shrouds && way.length - closed <= entriesLeft();
    if (closed <= shrouds && !tally.crossed) runShort();
    if (tally.crossed) {
      for (const at of way) if (seconds[at] < Infinity) enter(at); else cleared.add(at); // a shroud costs no torch
      shrouds -= closed;
      tally.shrouds = closed;
    }
    if (floor > rushFloor) {
      let reserve = 0;
      if (tally.crossed) for (let f = floor + 1; f < planFloor; f += 1) reserve += crossing(f);
      for (;;) {
        let next = -1;
        for (const from of cleared) for (const at of neighbours(from, n)) {
          if (at !== exit && !cleared.has(at) && seconds[at] < Infinity && (next < 0 || seconds[at] < seconds[next])) next = at;
        }
        if (next < 0) break;
        if (entriesLeft() < reserve + 1) { runShort(); break; }
        enter(next);
      }
    }
    if (!tally.crossed) break;
  }
  return visited;
}

/**
 * How deep a run gets, and what it spends and finds. `secondsAt(roomHrid, level)` is the average clear time of a room
 * that meets the target, or Infinity for one to walk round or shroud. `runs` whole runs are played over random floors
 * (any of `rooms`, any level of the band, min(floor, 6) treasure rooms). The torches to keep back are settled first, by
 * playing the same maze straight to the exits: enough for the deepest floor a tenth of those runs get to.
 * Returns per floor, to the last one any run gets to: { floor, levels, open: share of rooms meeting the target, arrive:
 * share of runs that get to it, cross: share of those that find its exit, short: share of those whose torches first fall
 * short there (an open room or the exit given up for want of them), and the averages of those that get to it:
 * torches, shrouds, treasure, chests, boxes (both kinds), combatBoxes, tokens (outside boxes), runes, minutes, and
 * cleared: { room: the levels of those cleared, summed } }.
 * shortcut: every floor is seen whole, as if beacons never ran out (15 of 9 rooms cover the way on three or four
 * floors), and shrouds never fail (expert only); model the fog and the lower tiers if runs are planned without them.
 */
export function runDepth(secondsAt, { rooms = LAB_ROOMS, runs = 500, maxFloor = MAX_FLOOR, seed = 1, rushFloor = DEFAULT_SUPPLIES.rushFloor,
  torches = DEFAULT_SUPPLIES.torches, torch = DEFAULT_SUPPLIES.torch, shrouds = DEFAULT_SUPPLIES.shrouds } = {}) {
  const play = (plan) => {
    const random = seeded(seed);
    return Array.from({ length: runs }, () => playRun(secondsAt, { rooms, maxFloor, torches, preserve: TORCH_PRESERVE[torch], shrouds, random, ...plan }));
  };
  const depths = play({ rushFloor: maxFloor, planFloor: maxFloor }).map((run) => run.length).sort((a, b) => b - a);
  const played = play({ rushFloor, planFloor: depths[Math.floor(runs / 10)] });

  return Array.from({ length: Math.max(...played.map((run) => run.length)) }, (_, i) => {
    const floor = i + 1;
    const levels = floorLevels(floor);
    const there = played.flatMap((run) => run[i] ?? []);
    const mean = (key) => there.reduce((sum, tally) => sum + Number(tally[key]), 0) / there.length;
    let open = 0;
    for (const room of rooms) for (let level = levels[0]; level <= levels[1]; level += 1) if (secondsAt(room, level) < Infinity) open += 1;
    return { floor, levels, open: open / (rooms.length * LEVELS_PER_FLOOR), arrive: there.length / runs, cross: mean('crossed'), short: mean('short'), torches: mean('torches'),
      shrouds: mean('shrouds'), treasure: mean('treasure'), chests: mean('chests'), boxes: mean('boxes'),
      combatBoxes: mean('combatBoxes'), tokens: mean('tokens'), runes: mean('runes'), minutes: mean('seconds') / 60,
      cleared: Object.fromEntries(rooms.map((room) => [room, there.reduce((sum, tally) => sum + (tally.cleared[room] ?? 0), 0) / there.length])) };
  });
}

/** Torches run out when they fall short in more than this share of runs. */
export const SHORT_RUNS = 0.05;
/** Share of runs whose torches fall short on any floor of runDepth. */
export const shortShare = (floors) => floors.reduce((sum, f) => sum + f.arrive * f.short, 0);
/** The lowest rush floor above `options.rushFloor` at which the torches of runDepth last, or null when none does. */
export function rushThatLasts(secondsAt, options) {
  let [low, high] = [options.rushFloor + 1, MAX_FLOOR + 1];
  while (low < high) { // more rushing never costs more torches, so bisect
    const rushFloor = Math.floor((low + high) / 2);
    if (shortShare(runDepth(secondsAt, { ...options, rushFloor })) <= SHORT_RUNS) high = rushFloor; else low = rushFloor + 1;
  }
  return low <= MAX_FLOOR ? low : null;
}
