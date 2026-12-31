//! The maze around the labyrinth's fights: its twenty rooms, a floor's grid and level band, the exact odds of a
//! skilling room, and how deep a set of per-room level limits, torches and shrouds carries a run, and what it finds.
//! Public Rust for any native consumer (cowstuff's cow-server) as well as csim's page, which gets it through api.rs:
//! no game data, no JSON, no global state. Start at [`skilling_room`] and [`run_depth`]; the average loot per floor is
//! [`exit_loot`], [`treasure_loot`] and [`room_loot`].
//!
//! The room model is cowstuff's webapp-rs/server/src/labyrinth.rs; the walk is ours, read off the live websocket
//! captures of 2026-12-17..23 (labyrinth_updated frames); the loot is the game guide's. Levels are f64 where the page
//! may ask between two of them. A room that cannot be cleared takes `f64::INFINITY` seconds.

use crate::js::{max, min};
use crate::rng::Mulberry32;

pub const LAB_SKILLS: [&str; 10] = [
    "/skills/milking", "/skills/foraging", "/skills/woodcutting", "/skills/cheesesmithing", "/skills/crafting",
    "/skills/tailoring", "/skills/cooking", "/skills/brewing", "/skills/alchemy", "/skills/enhancing",
];
pub const LAB_MONSTERS: [&str; 10] = [
    "/monsters/shadow_archer", "/monsters/pyre_hunter", "/monsters/frost_sniper", "/monsters/siren", "/monsters/salamander",
    "/monsters/dryad", "/monsters/giant_scorpion", "/monsters/giant_mantis", "/monsters/cyclops", "/monsters/mimic",
];

/// The time limit of a room, in seconds.
pub const ROOM_SECONDS: f64 = 120.0;
const LEVELS_PER_FLOOR: u32 = 20;
/// The deepest floor whose levels all exist in the simulator (rust/src/optimizer/target.rs MAX_ROOM_LEVEL, 500).
pub const MAX_FLOOR: u32 = 24;
/// Experience for clearing a room, before any bonus: 361 captured clears fit it exactly.
pub const XP_PER_ROOM_LEVEL: f64 = 50.0;
/// Torches run out when they fall short in more than this share of runs ([`short_share`]).
pub const SHORT_RUNS: f64 = 0.05;

/// Cells along one side of a floor's square grid.
pub fn grid_size(floor: u32) -> u32 {
    3 + floor.min(5)
}

/// Room levels are drawn uniformly from low to high, both included.
pub fn floor_levels(floor: u32) -> (u32, u32) {
    (LEVELS_PER_FLOOR * floor, LEVELS_PER_FLOOR * floor + LEVELS_PER_FLOOR - 1)
}

/// The deepest floor whose every room is at or under `level` (0: none).
pub fn floor_cleared(level: f64) -> f64 {
    let floor = f64::from(LEVELS_PER_FLOOR);
    max(0.0, ((level - (floor - 1.0)) / floor).floor())
}

/// Seconds of attempts per clear, retrying until it clears: infinite when it never does.
pub fn seconds_per_clear(chance: f64, attempt_seconds: f64) -> f64 {
    if chance > 0.0 { attempt_seconds / chance } else { f64::INFINITY }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoomOdds {
    /// That one attempt clears the room.
    pub chance: f64,
    /// Average seconds per clear, failed attempts included.
    pub seconds: f64,
}

/// When a room counts as worth entering.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    /// At most this many seconds per clear on average.
    Time(f64),
    /// At least this many percent of attempts cleared.
    Chance(f64),
}

impl Target {
    pub fn met(&self, odds: &RoomOdds) -> bool {
        match *self {
            Target::Time(seconds) => odds.seconds <= seconds,
            Target::Chance(percent) => odds.chance * 100.0 >= percent,
        }
    }
}

/// Everything the room's loadout, houses, crates and lab upgrades add, already summed; all but `level` are ratios.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SkillStats {
    pub level: f64,
    pub efficiency: f64,
    pub speed: f64,
    pub success: f64,
    /// Chance that a success counts twice; nothing in enhancing.
    pub double: f64,
}

/// A skilling room, exact. Every action succeeds with p = 0.7 * (1 + 0.5% per level over or -1% per level under +
/// success), at least 5%. A success adds floor(level * (1 + efficiency)) work (twice on a double) towards 10 per room
/// level; in enhancing it adds one level towards 3 + floor(room_level / 50), and a failure takes one off.
pub fn skilling_room(skill_hrid: &str, room_level: f64, stats: &SkillStats) -> RoomOdds {
    let enhancing = skill_hrid == "/skills/enhancing";
    let effective = stats.level.trunc();
    let gap = effective - room_level;
    let p = max(0.05, min(1.0, 0.7 * (1.0 + gap * (if gap >= 0.0 { 0.005 } else { 0.01 }) + stats.success)));
    let d = if enhancing { 0.0 } else { max(0.0, min(1.0, stats.double)) };
    let action_seconds = (if enhancing { 8.0 } else { 10.0 }) / (1.0 + stats.speed);
    let actions = (ROOM_SECONDS / action_seconds).floor();
    let goal = if enhancing {
        3.0 + (room_level / 50.0).floor()
    } else {
        max(1.0, ((room_level * 10.0) / max(1.0, (effective * (1.0 + stats.efficiency)).trunc())).ceil())
    };
    // An action gains two at most: out of reach, and no table of that size is built.
    if goal > 2.0 * actions {
        return RoomOdds { chance: 0.0, seconds: f64::INFINITY };
    }
    if !(goal >= 0.0) || !actions.is_finite() {
        return RoomOdds { chance: f64::NAN, seconds: f64::INFINITY }; // no such level or speed
    }

    let goal = goal as usize;
    let mut mass = vec![0.0; goal + 1];
    mass[0] = 1.0;
    let mut clear_actions = 0.0;
    for action in 1..=actions as u64 {
        let mut next = vec![0.0; goal + 1];
        next[goal] = mass[goal];
        for u in 0..goal {
            next[if enhancing { u.saturating_sub(1) } else { u }] += mass[u] * (1.0 - p);
            next[u + 1] += mass[u] * p * (1.0 - d);
            next[goal.min(u + 2)] += mass[u] * p * d;
        }
        clear_actions += (next[goal] - mass[goal]) * action as f64;
        mass = next;
    }
    let chance = mass[goal];
    RoomOdds { chance, seconds: seconds_per_clear(chance, clear_actions * action_seconds + (1.0 - chance) * ROOM_SECONDS) }
}

/// The highest level in `low..=high` where `ok(level)` holds, for an `ok` that never turns true again; `low - 1` when
/// it fails at `low`.
pub fn highest_level(low: i64, high: i64, mut ok: impl FnMut(i64) -> bool) -> i64 {
    let (mut pass, mut fail) = (low - 1, high + 1);
    while fail - pass > 1 {
        let mid = pass + (fail - pass) / 2;
        if ok(mid) { pass = mid } else { fail = mid }
    }
    pass
}

/// Chance that entering a room keeps the torch.
pub const TORCH_PRESERVE: [(&str, f64); 3] = [("/items/basic_torch", 0.0), ("/items/advanced_torch", 0.1), ("/items/expert_torch", 0.2)];

/// [`TORCH_PRESERVE`] by hrid; None for anything else.
pub fn torch_preserve(torch_hrid: &str) -> Option<f64> {
    TORCH_PRESERVE.iter().find(|(hrid, _)| *hrid == torch_hrid).map(|(_, keep)| *keep)
}

/// Rooms entered from corner to corner by the shortest way, the exit included.
fn crossing(floor: u32) -> u32 {
    2 * (grid_size(floor) - 1)
}

fn treasure_rooms(floor: u32) -> u32 {
    floor.min(6)
}

/// About how many rooms a run clears on the floor of `level`: the way to the exit up to `rush_floor`, every room after
/// it. Rooms and levels are drawn evenly within a floor, so this is also how often a room of that level comes up.
/// shortcut: no room is closed and the torches last; take the counts from run_depth when builds should follow those limits.
pub fn rooms_at_level(level: f64, rush_floor: f64) -> f64 {
    let floor = (level / f64::from(LEVELS_PER_FLOOR)).floor() as u32;
    f64::from(if f64::from(floor) <= rush_floor { crossing(floor) - 1 } else { grid_size(floor).pow(2) - 2 - treasure_rooms(floor) })
}

/// Average openables and tokens of one place on a floor.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Loot {
    /// Refinement chests.
    pub chests: f64,
    /// Purdora's boxes. The exit and a treasure room give both kinds alike; a cleared room only its own, combat or skilling.
    pub boxes: f64,
    /// Labyrinth tokens, the ones inside boxes not counted.
    pub tokens: f64,
    /// Purity Runes.
    pub runes: f64,
}

/// The exit's average loot, from the game's own Labyrinth guide (2026-12-25), as the other two: 1 + (floor - 6) / 5
/// refinement chests from floor 6 and (floor - 3) / 2 of each of the two Purdora's boxes. Captures up to 2026-12-23 show
/// the exits before the loot changed ((floor - 4) / 2 chests, 5 tokens a floor): do not refit to them.
pub fn exit_loot(floor: u32) -> Loot {
    let f = f64::from(floor);
    Loot {
        chests: if f >= 6.0 { 1.0 + (f - 6.0) / 5.0 } else { 0.0 },
        boxes: max(0.0, f - 3.0),
        tokens: 5.0 * f + (if f >= 6.0 { (5.0 * (f - 5.0) * (f - 4.0)) / 2.0 } else { 0.0 }),
        runes: max(0.0, 0.02 * (f - 7.0)),
    }
}

/// A treasure room's average loot: each kind of box at 5% a floor up to 50%.
pub fn treasure_loot(floor: u32) -> Loot {
    let f = f64::from(floor);
    Loot { boxes: 2.0 * min(0.5, 0.05 * f), tokens: min(f, 10.0), ..Loot::default() }
}

/// A cleared room's average loot: its own kind's box at 1% a floor up to 10%. A shrouded room gives nothing.
pub fn room_loot(floor: u32) -> Loot {
    let f = f64::from(floor);
    Loot { boxes: min(0.1, 0.01 * f), tokens: min(0.5, 0.05 * f), ..Loot::default() }
}

/// The cells beside `at` in an `n` by `n` grid: up, down, left, right.
fn neighbours(at: usize, n: usize) -> impl Iterator<Item = usize> {
    [(at >= n).then(|| at - n), (at < n * (n - 1)).then_some(at + n), (at % n > 0).then(|| at - 1), (at % n < n - 1).then_some(at + 1)].into_iter().flatten()
}

// A way is judged by its shrouds, then its torches, then its seconds.
const SHROUD_WEIGHT: f64 = 1e9;
const TORCH_WEIGHT: f64 = 1e6;

/// The way from corner to corner that spends the fewest shrouds, then torches, then seconds: the cells after the entrance.
fn best_way(n: usize, seconds: &[f64]) -> Vec<usize> {
    let exit = n * n - 1;
    let mut best = vec![f64::INFINITY; n * n];
    let mut from = vec![0; n * n];
    let mut settled = vec![false; n * n];
    best[0] = 0.0;
    loop {
        let mut next = None;
        for i in 0..best.len() {
            if !settled[i] && best[i] < f64::INFINITY && next.is_none_or(|at: usize| best[i] < best[at]) {
                next = Some(i);
            }
        }
        let Some(at) = next.filter(|at| *at != exit) else { break };
        settled[at] = true;
        for to in neighbours(at, n) {
            let cost = best[at] + if seconds[to] < f64::INFINITY { TORCH_WEIGHT + seconds[to] } else { SHROUD_WEIGHT };
            if cost < best[to] {
                best[to] = cost;
                from[to] = at;
            }
        }
    }
    let mut way = Vec::new();
    let mut at = exit;
    while at != 0 {
        way.push(at);
        at = from[at];
    }
    way.reverse();
    way
}

/// A run's supplies and plan. The default is what a run has when the game does not say: full bags, and the exit first on
/// the easy floors.
#[derive(Clone, Debug, PartialEq)]
pub struct RunOptions {
    /// The rooms that can come up, each named once, of [`LAB_SKILLS`] and [`LAB_MONSTERS`].
    pub rooms: Vec<String>,
    /// Whole runs to play and average.
    pub runs: u32,
    pub max_floor: u32,
    /// The same seed gives the same runs.
    pub seed: u32,
    /// Up to this floor a run goes straight for the exit; after it, it clears what it can.
    pub rush_floor: u32,
    pub torches: f64,
    /// Item hrid, one of [`TORCH_PRESERVE`]; with any other no torch is ever spent and no floor is crossed.
    pub torch: String,
    pub shrouds: f64,
}

impl Default for RunOptions {
    fn default() -> Self {
        RunOptions {
            rooms: LAB_SKILLS.iter().chain(&LAB_MONSTERS).map(|r| r.to_string()).collect(),
            runs: 500, max_floor: MAX_FLOOR, seed: 1, rush_floor: 4, torches: 400.0, torch: "/items/expert_torch".into(), shrouds: 12.0,
        }
    }
}

/// What a run carries.
struct Bag<'r> {
    torches: f64,
    /// NaN for an unknown torch: every comparison with it fails, and the draw still happens.
    preserve: f64,
    shrouds: f64,
    random: &'r mut Mulberry32,
}

impl Bag<'_> {
    /// A whole number below `n`.
    fn draw(&mut self, n: usize) -> usize {
        (self.random.next_f64() * n as f64) as usize
    }

    fn entries_left(&self) -> f64 {
        self.torches / (1.0 - self.preserve)
    }
}

/// What one run did on one floor.
#[derive(Default)]
struct Tally {
    crossed: bool,
    short: bool,
    torches: f64,
    shrouds: f64,
    treasure: f64,
    loot: Loot,
    combat_boxes: f64,
    seconds: f64,
    /// By index into RunOptions::rooms: the levels of those cleared, summed.
    cleared: Vec<f64>,
}

/// One run, until a floor it cannot cross: what it did on each floor. Every floor it finds the way of best_way and
/// shrouds the closed rooms on it. Past `rush_floor` it also clears every open room it can reach, treasure first, for as
/// long as the torches left still cross every floor before `plan_floor`. On the floor that ends the run it clears what
/// it can.
fn play_run(seconds_at: &impl Fn(&str, u32) -> f64, options: &RunOptions, rush_floor: u32, plan_floor: u32, random: &mut Mulberry32) -> Vec<Tally> {
    let mut bag = Bag { torches: options.torches, preserve: torch_preserve(&options.torch).unwrap_or(f64::NAN), shrouds: options.shrouds, random };
    let mut visited = Vec::new();
    let mut short = false;
    for floor in 1..=options.max_floor {
        let n = grid_size(floor) as usize;
        let exit = n * n - 1;
        let mut drawn = Vec::with_capacity(n * n); // (index of the room, level)
        let mut seconds = Vec::with_capacity(n * n);
        for _ in 0..n * n {
            let room = bag.draw(options.rooms.len());
            let level = floor_levels(floor).0 + bag.draw(LEVELS_PER_FLOOR as usize) as u32;
            drawn.push((room, level));
            seconds.push(seconds_at(&options.rooms[room], level));
        }
        seconds[0] = 0.0;
        seconds[exit] = 0.0; // the entrance and the exit are not rooms to clear
        let mut treasure = vec![false; n * n];
        let mut left = treasure_rooms(floor);
        while left > 0 {
            let at = 1 + bag.draw(exit - 1);
            if !treasure[at] {
                treasure[at] = true;
                seconds[at] = 0.0;
                left -= 1;
            }
        }

        let mut tally = Tally { cleared: vec![0.0; options.rooms.len()], ..Tally::default() };
        let mut cleared = vec![0]; // in the order entered
        let enter = |at: usize, bag: &mut Bag, tally: &mut Tally, cleared: &mut Vec<usize>| {
            cleared.push(at);
            if bag.torches > 0.0 && bag.random.next_f64() >= bag.preserve {
                bag.torches -= 1.0;
                tally.torches += 1.0;
            }
            let (room, level) = drawn[at];
            let (found, combat_share) = if at == exit {
                (exit_loot(floor), 0.5)
            } else if treasure[at] {
                tally.treasure += 1.0;
                (treasure_loot(floor), 0.5)
            } else {
                tally.cleared[room] += f64::from(level);
                (room_loot(floor), if LAB_MONSTERS.contains(&options.rooms[room].as_str()) { 1.0 } else { 0.0 })
            };
            tally.seconds += seconds[at];
            tally.loot.chests += found.chests;
            tally.loot.boxes += found.boxes;
            tally.loot.tokens += found.tokens;
            tally.loot.runes += found.runes;
            tally.combat_boxes += found.boxes * combat_share;
        };

        let way = best_way(n, &seconds);
        let closed = way.iter().filter(|at| seconds[**at] == f64::INFINITY).count();
        let closed_rooms = closed as f64;
        tally.crossed = closed_rooms <= bag.shrouds && (way.len() - closed) as f64 <= bag.entries_left();
        // Only the first floor of a run is marked.
        if closed_rooms <= bag.shrouds && !tally.crossed {
            tally.short = !std::mem::replace(&mut short, true);
        }
        if tally.crossed {
            for at in way {
                if seconds[at] < f64::INFINITY { enter(at, &mut bag, &mut tally, &mut cleared) } else { cleared.push(at) } // a shroud costs no torch
            }
            bag.shrouds -= closed_rooms;
            tally.shrouds = closed_rooms;
        }
        if floor > rush_floor {
            let reserve: u32 = if tally.crossed { (floor + 1..plan_floor).map(crossing).sum() } else { 0 };
            loop {
                let mut next = None;
                for at in cleared.iter().flat_map(|from| neighbours(*from, n)) {
                    if at != exit && !cleared.contains(&at) && seconds[at] < f64::INFINITY && next.is_none_or(|best: usize| seconds[at] < seconds[best]) {
                        next = Some(at);
                    }
                }
                let Some(at) = next else { break };
                if bag.entries_left() < f64::from(reserve) + 1.0 {
                    tally.short = !std::mem::replace(&mut short, true);
                    break;
                }
                enter(at, &mut bag, &mut tally, &mut cleared);
            }
        }
        let crossed = tally.crossed;
        visited.push(tally);
        if !crossed {
            break;
        }
    }
    visited
}

/// One floor of [`run_depth`]. From `cross` on, averages over the runs that get to it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FloorReport {
    pub floor: u32,
    /// [`floor_levels`].
    pub levels: (u32, u32),
    /// Share of rooms, over every level of the band, that meet the target.
    pub open: f64,
    /// Share of runs that get to it.
    pub arrive: f64,
    /// Share of those that find its exit.
    pub cross: f64,
    /// Share of those whose torches first fall short here: an open room or the exit given up for want of them.
    pub short: f64,
    pub torches: f64,
    pub shrouds: f64,
    /// Treasure rooms entered.
    pub treasure: f64,
    /// Refinement chests.
    pub chests: f64,
    /// Purdora's boxes, both kinds.
    pub boxes: f64,
    /// Those of `boxes` that are the combat kind.
    pub combat_boxes: f64,
    /// Tokens outside boxes.
    pub tokens: f64,
    /// Purity Runes.
    pub runes: f64,
    pub minutes: f64,
    /// For each of RunOptions::rooms, the levels of those cleared, summed: times [`XP_PER_ROOM_LEVEL`], the experience.
    pub cleared: Vec<(String, f64)>,
}

/// How deep a run gets, and what it spends and finds: a report per floor, to the last one any run gets to.
/// `seconds_at(room_hrid, level)` is the average clear time (0 or more) of a room that meets the target, or infinite for
/// one to walk round or shroud. `options.runs` whole runs are played over random floors (any of `rooms`, any level of
/// the band, min(floor, 6) treasure rooms). The torches to keep back are settled first, by playing the same maze straight
/// to the exits: enough for the deepest floor a tenth of those runs get to. No rooms or no runs: no floors.
///
/// ```text
/// let open_to_200 = |_room: &str, level: u32| if level <= 200 { 60.0 } else { f64::INFINITY };
/// let floors = run_depth(open_to_200, &RunOptions { rush_floor: 6, ..Default::default() });
/// let tokens_a_run: f64 = floors.iter().map(|f| f.arrive * f.tokens).sum();
/// ```
/// shortcut: every floor is seen whole, as if beacons never ran out (15 of 9 rooms cover the way on three or four
/// floors), and shrouds never fail (expert only); model the fog and the lower tiers if runs are planned without them.
pub fn run_depth(seconds_at: impl Fn(&str, u32) -> f64, options: &RunOptions) -> Vec<FloorReport> {
    if options.rooms.is_empty() || options.runs == 0 {
        return Vec::new();
    }
    let play = |rush_floor, plan_floor| -> Vec<Vec<Tally>> {
        let mut random = Mulberry32::new(options.seed); // the same maze each time
        (0..options.runs).map(|_| play_run(&seconds_at, options, rush_floor, plan_floor, &mut random)).collect()
    };
    let mut depths: Vec<usize> = play(options.max_floor, options.max_floor).iter().map(Vec::len).collect();
    depths.sort_unstable_by(|a, b| b.cmp(a));
    let played = play(options.rush_floor, depths[options.runs as usize / 10] as u32);

    (0..played.iter().map(Vec::len).max().unwrap_or(0))
        .map(|i| {
            let floor = i as u32 + 1;
            let levels = floor_levels(floor);
            let there: Vec<&Tally> = played.iter().filter_map(|run| run.get(i)).collect();
            let mean = |of: &dyn Fn(&Tally) -> f64| there.iter().fold(0.0, |sum, tally| sum + of(tally)) / there.len() as f64;
            let open = options.rooms.iter().flat_map(|room| (levels.0..=levels.1).map(move |level| (room, level))).filter(|(room, level)| seconds_at(room, *level) < f64::INFINITY).count();
            FloorReport {
                floor,
                levels,
                open: open as f64 / (options.rooms.len() as f64 * f64::from(LEVELS_PER_FLOOR)),
                arrive: there.len() as f64 / f64::from(options.runs),
                cross: mean(&|t| f64::from(u8::from(t.crossed))),
                short: mean(&|t| f64::from(u8::from(t.short))),
                torches: mean(&|t| t.torches),
                shrouds: mean(&|t| t.shrouds),
                treasure: mean(&|t| t.treasure),
                chests: mean(&|t| t.loot.chests),
                boxes: mean(&|t| t.loot.boxes),
                combat_boxes: mean(&|t| t.combat_boxes),
                tokens: mean(&|t| t.loot.tokens),
                runes: mean(&|t| t.loot.runes),
                minutes: mean(&|t| t.seconds) / 60.0,
                cleared: options.rooms.iter().enumerate().map(|(room, hrid)| (hrid.clone(), mean(&|t| t.cleared[room]))).collect(),
            }
        })
        .collect()
}

/// Share of runs whose torches fall short on any floor of [`run_depth`]. Over [`SHORT_RUNS`], they run out.
pub fn short_share(floors: &[FloorReport]) -> f64 {
    floors.iter().fold(0.0, |sum, f| sum + f.arrive * f.short)
}

/// The lowest rush floor above `options.rush_floor` at which the torches of [`run_depth`] last, or None when none does.
pub fn rush_that_lasts(seconds_at: impl Fn(&str, u32) -> f64, options: &RunOptions) -> Option<u32> {
    let (mut low, mut high) = (options.rush_floor.saturating_add(1), MAX_FLOOR + 1);
    while low < high {
        // More rushing never costs more torches, so bisect.
        let rush_floor = (low + high) / 2;
        if short_share(&run_depth(&seconds_at, &RunOptions { rush_floor, ..options.clone() })) <= SHORT_RUNS { high = rush_floor } else { low = rush_floor + 1 }
    }
    (low <= MAX_FLOOR).then_some(low)
}

/// The labyrinth tests of the JavaScript (labyrinthTools.test.mjs at 9cfb93a), each under its old title; fixtures/golden/labyrinth.jsonl holds the exact numbers.
#[cfg(test)]
mod tests {
    use super::*;

    fn open_to(limit: u32) -> impl Fn(&str, u32) -> f64 {
        move |_, level| if level <= limit { 30.0 } else { f64::INFINITY }
    }
    fn total(floors: &[FloorReport], of: impl Fn(&FloorReport) -> f64) -> f64 {
        floors.iter().map(|f| f.arrive * of(f)).sum()
    }
    fn near(a: f64, b: f64, by: f64) {
        assert!((a - b).abs() < by, "{a}, want {b} within {by}");
    }

    // floors: bands of twenty, and a floor counts only when its last level is covered
    #[test]
    fn floor_bands() {
        assert_eq!(floor_levels(10), (200, 219));
        assert_eq!([38.0, 39.0, 218.0, 219.0].map(floor_cleared), [0.0, 1.0, 9.0, 10.0]);
    }

    // a skilling room matches the binomial, and enhancing is worse for losing a level
    #[test]
    fn skilling_room_is_binomial() {
        // Level 100 at level 100: p = 0.7, 100 work a success, 1000 wanted: 10 of the 12 actions that fit in 120 s.
        let RoomOdds { chance, seconds } = skilling_room("/skills/milking", 100.0, &SkillStats { level: 100.0, ..Default::default() });
        fn choose(n: i32, k: i32) -> f64 {
            if k == 0 { 1.0 } else { choose(n, k - 1) * f64::from(n - k + 1) / f64::from(k) }
        }
        near(chance, (10..=12).map(|k| choose(12, k) * 0.7f64.powi(k) * 0.3f64.powi(12 - k)).sum(), 1e-12);
        assert!(seconds > 100.0 / chance && seconds < 120.0 / chance);
        let at = |success| skilling_room("/skills/enhancing", 200.0, &SkillStats { level: 200.0, success, ..Default::default() }).chance;
        assert!(at(0.2) > at(0.0));
    }

    /// Not in the JavaScript suite: numbers no room has must neither panic nor allocate a table of their size.
    #[test]
    fn a_room_that_cannot_be() {
        let odds = |skill, room_level, level, speed| skilling_room(skill, room_level, &SkillStats { level, speed, ..Default::default() });
        for (skill, room_level, level, speed) in [("/skills/milking", 1e18, 100.0, 0.0), ("/skills/milking", 100.0, f64::NAN, 0.0), ("/skills/enhancing", f64::NAN, 100.0, 0.0),
            ("/skills/enhancing", -500.0, 100.0, 0.0), ("/skills/milking", 100.0, 100.0, -1.0), ("/skills/milking", 100.0, 100.0, -3.0), ("/skills/milking", f64::INFINITY, 100.0, f64::INFINITY)] {
            assert_eq!(odds(skill, room_level, level, speed).seconds, f64::INFINITY, "{skill} {room_level} {level} {speed}");
        }
        assert_eq!(run_depth(open_to(59), &RunOptions { rooms: vec![], ..Default::default() }), []);
        assert_eq!(run_depth(open_to(59), &RunOptions { runs: 0, ..Default::default() }), []);
    }

    // runDepth: rushing spends one torch a room on the shortest way; without shrouds a closed floor ends the run
    #[test]
    fn rushing_spends_one_torch_a_room() {
        let floors = run_depth(open_to(59), &RunOptions { runs: 50, rush_floor: 24, torch: "/items/basic_torch".into(), shrouds: 0.0, ..Default::default() });
        assert_eq!([0, 1].map(|i| &floors[i]).map(|f| [f.open, f.arrive, f.cross, f.torches, f.shrouds]), [[1.0, 1.0, 1.0, 6.0, 0.0], [1.0, 1.0, 1.0, 8.0, 0.0]]);
        assert_eq!(floors[2].arrive, 1.0);
        assert!(floors[2].cross < 0.2, "only treasure rooms are left on floor 3");
        // Corner to corner on the 4x4 grid is five rooms between; at most one is a free treasure room.
        assert!(floors[0].minutes <= 2.5 && floors[0].minutes >= 2.0);
    }

    // runDepth: shrouds cross closed floors, cost no torch and are never overspent
    #[test]
    fn shrouds_cross_closed_floors() {
        let run = |shrouds| run_depth(open_to(59), &RunOptions { runs: 100, rush_floor: 24, torch: "/items/basic_torch".into(), shrouds, ..Default::default() });
        let floors = run(24.0);
        assert!(floors.len() > run(0.0).len());
        assert!(total(&floors, |f| f.shrouds) <= 24.0);
        // Floor 3 is 6x6: ten rooms entered, shrouded or by torch.
        near(floors[2].torches + floors[2].shrouds, 10.0, 1e-9);
    }

    // runDepth: past the rush floor whole floors are cleared, but not at the cost of depth
    #[test]
    fn whole_floors_are_cleared_past_the_rush_floor() {
        let [rush, clear] = [24, 1].map(|rush_floor| run_depth(open_to(219), &RunOptions { runs: 100, rush_floor, ..Default::default() }));
        let last = |floors: &[FloorReport]| floors.iter().rfind(|f| f.arrive >= 0.5).unwrap().floor;
        assert_eq!(last(&clear), last(&rush));
        // Floor 2 is 5x5: 24 rooms, two of them treasure, at 80% of a torch each.
        near(clear[1].torches, 24.0 * 0.8, 1.0);
        assert_eq!(clear[1].treasure, 2.0);
        for (i, chests) in [(4, 0.0), (5, 1.0), (8, 1.6)] { near(clear[i].chests, chests, 1e-6) } // floors 5, 6 and 9
        assert!(total(&clear, |f| f.boxes) > total(&rush, |f| f.boxes));
        let torches = total(&clear, |f| f.torches);
        assert!(torches <= 400.0 && torches > 350.0);
    }

    // rushThatLasts: the lowest rush floor whose runs do not run out of torches
    #[test]
    fn the_lowest_rush_floor_that_lasts() {
        let options = |rush_floor, torches| RunOptions { runs: 100, rush_floor, torches, ..Default::default() };
        let short = |rush_floor, torches| short_share(&run_depth(open_to(219), &options(rush_floor, torches)));
        assert!(short(1, 400.0) > 0.5);
        assert_eq!(short(1, 5000.0), 0.0);
        let rush = rush_that_lasts(open_to(219), &options(1, 400.0)).unwrap();
        assert!(rush > 1 && rush < 12, "rush {rush}");
        assert!(short(rush, 400.0) <= SHORT_RUNS && short(rush - 1, 400.0) > SHORT_RUNS);
        assert_eq!(rush_that_lasts(open_to(219), &options(1, 10.0)), None, "too few even straight to the exits");
    }

    // rewards: exit and room tokens, boxes by kind, and what the boxes hold (the last part is the page's: it stays there)
    #[test]
    fn rewards() {
        let run = |rooms: [&str; 10]| run_depth(open_to(139), &RunOptions { rooms: rooms.map(String::from).into(), runs: 20, rush_floor: 0, torches: 5000.0, shrouds: 0.0, ..Default::default() });
        let (skills, monsters) = (run(LAB_SKILLS), run(LAB_MONSTERS));
        // Floor 6, 8x8: 56 rooms at 30% of a token, 6 treasure rooms of 6, the exit's 30 + 5; boxes 56 * 6% + 6 * 60% + 3.
        near(skills[5].tokens, 56.0 * 0.3 + 36.0 + 35.0, 1e-6);
        near(skills[5].boxes, 9.96, 1e-6);
        near(skills[5].combat_boxes, 3.3, 1e-6);
        near(monsters[5].combat_boxes, 6.66, 1e-6);
        assert_eq!(skills[5].cleared[0].0, "/skills/milking");
        near(skills[5].cleared[0].1 / 129.5, 5.6, 2.5); // about a tenth of 56 rooms, at level 120-139
    }

    // rooms a run clears: the way between the corners up to the rush floor, every room but the treasure after it
    #[test]
    fn rooms_a_run_clears() {
        assert_eq!([20.0, 39.0, 80.0, 100.0, 199.0].map(|level| rooms_at_level(level, 4.0)), [5.0, 5.0, 11.0, 57.0, 56.0]);
        assert_eq!(rooms_at_level(20.0, 0.0), 13.0);
    }
}
