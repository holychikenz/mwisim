// =============================================================================
// labyrinth — the maze around the fights: its twenty rooms, a floor's grid and
// level band, the exact odds of a skilling room, and how deep a set of per-room
// level limits carries a run. Pure and dependency-free (UI, tools and tests).
// The model is cowstuff's webapp-rs/server/src/labyrinth.rs, whose sources are
// the live websocket captures; the depth walk is the one part that is ours.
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

/** Mulberry32: the walk is the same every time for the same limits. */
function seeded(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** The quickest way through one drawn floor, corner to corner, in seconds: Infinity when the closed rooms cut it off. */
function quickestPath(n, cost) {
  const best = new Float64Array(n * n).fill(Infinity);
  const settled = new Uint8Array(n * n);
  best[0] = 0;
  for (;;) {
    let at = -1;
    for (let i = 0; i < best.length; i += 1) if (!settled[i] && best[i] < Infinity && (at < 0 || best[i] < best[at])) at = i;
    if (at < 0 || at === best.length - 1) return best[n * n - 1];
    settled[at] = 1;
    const [row, col] = [Math.floor(at / n), at % n];
    for (const [r, c] of [[row - 1, col], [row + 1, col], [row, col - 1], [row, col + 1]]) {
      if (r < 0 || c < 0 || r >= n || c >= n) continue;
      const to = r * n + c;
      best[to] = Math.min(best[to], best[at] + cost[to]);
    }
  }
}

/**
 * How deep a run gets when every room over its limit is walked round. `secondsAt(roomHrid, level)` is the average clear
 * time of a room that meets the target, or Infinity for one to avoid. Each floor is drawn `grids` times (any of
 * `rooms`, any level of the band, min(floor, 6) free treasure rooms) and crossed from corner to corner.
 * Returns per floor, until no drawn floor can be crossed: { floor, levels, open: share of rooms meeting the target,
 * cross: chance of a way through, reach: chance the run gets past it, minutes: quickest way through on average }.
 * shortcut: the quickest way is taken as if the whole floor were visible and no torch or shroud ran out, so minutes is
 * a lower bound and shrouds only help; model the fog if the times are ever planned against.
 */
export function runDepth(secondsAt, { rooms = LAB_ROOMS, grids = 500, maxFloor = MAX_FLOOR, seed = 1 } = {}) {
  const random = seeded(seed);
  const floors = [];
  let reach = 1;
  for (let floor = 1; floor <= maxFloor; floor += 1) {
    const n = gridSize(floor);
    const [low, high] = floorLevels(floor);
    let open = 0;
    for (const room of rooms) for (let level = low; level <= high; level += 1) if (secondsAt(room, level) < Infinity) open += 1;
    let crossed = 0;
    let seconds = 0;
    for (let g = 0; g < grids; g += 1) {
      const cost = Array.from({ length: n * n }, () =>
        secondsAt(rooms[Math.floor(random() * rooms.length)], low + Math.floor(random() * LEVELS_PER_FLOOR)));
      cost[0] = 0;
      cost[n * n - 1] = 0; // the entrance and the exit are not rooms to clear
      for (let t = Math.min(floor, 6); t > 0;) {
        const at = 1 + Math.floor(random() * (n * n - 2));
        if (cost[at] !== 0) { cost[at] = 0; t -= 1; }
      }
      const path = quickestPath(n, cost);
      if (path < Infinity) { crossed += 1; seconds += path; }
    }
    if (!crossed) break;
    const cross = crossed / grids;
    reach *= cross;
    floors.push({ floor, levels: [low, high], open: open / (rooms.length * LEVELS_PER_FLOOR), cross, reach, minutes: seconds / crossed / 60 });
  }
  return floors;
}
