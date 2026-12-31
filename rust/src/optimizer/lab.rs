//! What the two labyrinth tools share: how high a room level each loadout still meets the target at (a dynamic step: gallop until it
//! fails, then bisect), and the best build one character's own gear and abilities make for a monster. The maze itself is labyrinth.rs.
//! Here every batch names each job's room.

use super::ability::{named, Abilities, Words, COORDINATES};
use super::descent::{descend, with_fields, Changes};
use super::exec::{Evaluator, Io, Job, JobResult};
use super::scan::{rank, Run};
use super::swap::{gear, Swaps};
use super::target::{normalise, strip_consumables, MAX_ROOM_LEVEL};
use super::tool::{refusal, Fidelity, DEFAULT_FIDELITY};
use crate::api::{entries, given, num, obj, put, to_number, truthy, Failure};
use crate::buffs_config::{community_buffs, lab_upgrade_buffs};
use crate::catalog::Catalog;
use crate::labyrinth::{floor_levels, rooms_at_level, torch_preserve, RoomOdds, RunOptions, Target, LAB_MONSTERS, MAX_FLOOR, ROOM_SECONDS};
use crate::js;
use serde_json::{json, Map, Value};
use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

/// `value` between `min` and `max`, or `fallback` when it is missing or no number.
pub fn clamp(value: Option<&Value>, fallback: f64, min: f64, max: f64) -> f64 {
    let n = to_number(given(value));
    if n.is_finite() { js::min(max, js::max(min, n)) } else { fallback }
}

type Party = Rc<Vec<Value>>;

/// A saved combat loadout, as the player who fights in it.
#[derive(Clone)]
pub struct Kit {
    pub name: String,
    pub party: Party,
    memory: Value,
}

/// Both tools' request, checked.
pub struct Setup {
    /// `body.kits`: `{ loadout name: { player, triggerMemory } }`.
    pub kits: Vec<Kit>,
    /// `body.rooms`: for each of [`LAB_MONSTERS`] its loadout, and the one from the swap floor on, as indexes in `kits`.
    pub rooms: Vec<[Option<usize>; 2]>,
    pub swap_floor: Option<u32>,
    pub crates: Value,
    pub target: Target,
    pub attempts: f64,
    /// Its rush floor, torches and shrouds; the rest is the default.
    pub supplies: RunOptions,
    pub extra_buffs: Vec<Value>,
}

impl Setup {
    pub fn of(catalog: &Catalog, body: &Value) -> Result<Setup, Failure> {
        let kit = |(name, kit): (&String, &Value)| {
            let player = kit.get("player").filter(|p| p.is_object())?;
            Some(Kit { name: name.clone(), party: Rc::new(strip_consumables(std::slice::from_ref(player))), memory: kit.get("triggerMemory").cloned().unwrap_or_default() })
        };
        let kits: Vec<Kit> = entries(body.get("kits")).into_iter().filter_map(kit).collect();
        if kits.is_empty() {
            return Err(refusal("This character has no combat loadout", Map::new()));
        }
        let of = |key: &str| body.get(key).cloned().unwrap_or_default();
        let mut room = normalise(catalog, &obj!({ "labyrinth": obj!({ "labyrinthHrid": LAB_MONSTERS[0], "roomLevel": 1, "crates": of("crates"), "upgrades": of("upgrades") }) }))?["labyrinth"].take();
        let target = body.get("target");
        let value = target.and_then(|t| t.get("value"));
        let mut extra_buffs = community_buffs(body.get("extra").filter(|e| truthy(Some(e))))?;
        extra_buffs.extend(lab_upgrade_buffs(room.get("upgrades")));
        let assigned = |monster: &str, i: usize| {
            let name = body.get("rooms")?.get(monster)?.get(i)?.as_str().filter(|name| !name.is_empty())?;
            kits.iter().position(|kit| kit.name == name)
        };
        let (d, supplies) = (RunOptions::default(), body.get("supplies"));
        let whole = |key: &str, default: f64, max: f64| clamp(supplies.and_then(|s| s.get(key)), default, 0.0, max).floor();
        Ok(Setup {
            rooms: LAB_MONSTERS.iter().map(|m| [assigned(m, 0), assigned(m, 1)]).collect(),
            swap_floor: given(body.get("swapFloor")).map(|floor| clamp(Some(floor), 10.0, 2.0, f64::from(MAX_FLOOR)) as u32),
            crates: room["crates"].take(),
            target: if target.and_then(|t| t.get("mode")).is_some_and(|mode| mode == "clear") { Target::Chance(clamp(value, 70.0, 1.0, 100.0)) } else { Target::Time(clamp(value, 120.0, 5.0, 3600.0)) },
            attempts: clamp(body.get("attempts"), 300.0, 50.0, 5000.0).floor(),
            supplies: RunOptions {
                rush_floor: whole("rushFloor", d.rush_floor.into(), MAX_FLOOR.into()) as u32,
                torches: whole("torches", d.torches, 5000.0),
                shrouds: whole("shrouds", d.shrouds, 1000.0),
                torch: supplies.and_then(|s| s.get("torch")?.as_str()).filter(|t| torch_preserve(t).is_some()).map_or(d.torch, String::from),
                ..RunOptions::default()
            },
            extra_buffs,
            kits,
        })
    }

    /// Every job names its own room.
    pub fn evaluator(&self, cancelled: &str) -> Evaluator {
        Evaluator { zone: Value::Null, labyrinth: Value::Null, extra_buffs: self.extra_buffs.clone(), consumable_costs: Value::Null, drop_credit_costs: Value::Null, cancelled: cancelled.into() }
    }

    /// The three fields either tool's echo begins with.
    pub fn echo(&self) -> Map<String, Value> {
        let (mode, value) = match self.target {
            Target::Time(seconds) => ("time", seconds),
            Target::Chance(percent) => ("clear", percent),
        };
        let mut echo = Map::new();
        put(&mut echo, "target", obj!({ "mode": mode, "value": num(value) }));
        put(&mut echo, "swapFloor", self.swap_floor.into());
        put(&mut echo, "attempts", num(self.attempts));
        echo
    }
}

/// A level range a monster is fought over in one loadout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DepthRange {
    /// 1 from the swap floor on.
    pub depth: u32,
    pub low: i64,
    pub high: i64,
    /// Another loadout takes over above `high`.
    pub below_swap: bool,
}

impl DepthRange {
    pub fn to_json(self) -> Map<String, Value> {
        let mut range = Map::new();
        put(&mut range, "depth", self.depth.into());
        put(&mut range, "low", self.low.into());
        put(&mut range, "high", self.high.into());
        if self.below_swap {
            put(&mut range, "belowSwap", true.into());
        }
        range
    }
}

/// One range, or two split at the swap floor.
pub fn depth_ranges(swap_floor: Option<u32>) -> Vec<DepthRange> {
    let (low, high) = (floor_levels(1).0.into(), MAX_ROOM_LEVEL as i64);
    let Some(floor) = swap_floor else { return vec![DepthRange { depth: 0, low, high, below_swap: false }] };
    let split = floor_levels(floor).0.into();
    vec![DepthRange { depth: 0, low, high: split - 1, below_swap: true }, DepthRange { depth: 1, low: split, high, below_swap: false }]
}

fn odds(metrics: &Value) -> RoomOdds {
    let clears = to_number(metrics.get("clearsPerHour"));
    RoomOdds { chance: to_number(metrics.get("clearRatePercent")) / 100.0, seconds: if clears > 0.0 { 3600.0 / clears } else { f64::INFINITY } }
}

fn room(monster: &str, level: i64, crates: &Value) -> Value {
    obj!({ "labyrinthHrid": monster, "roomLevel": level, "crates": crates.clone() })
}

/// The pool answers job for job; one that does not would have each result read as another's.
fn answered(results: Vec<JobResult>, jobs: usize) -> Result<Vec<JobResult>, Failure> {
    if results.len() == jobs { Ok(results) } else { Err(Failure::Error(format!("csim search: {} results for {jobs} jobs", results.len()))) }
}

/// Where to look for a limit.
pub struct Range {
    pub id: String,
    pub monster: &'static str,
    pub party: Party,
    pub low: i64,
    pub high: i64,
    pub hint: Option<f64>,
}

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub level: i64,
    pub odds: RoomOdds,
    pub ok: bool,
}

impl Sample {
    pub fn to_json(self) -> Value {
        obj!({ "level": self.level, "chance": num(self.odds.chance), "seconds": num(self.odds.seconds), "ok": self.ok })
    }
}

#[derive(Clone)]
pub struct Found {
    pub party: Party,
    /// The highest level that meets the target; one under the range when even its lowest does not.
    pub limit: i64,
    /// By level.
    pub samples: Vec<Sample>,
}

/// Which levels below a limit to look at as well, for the clear times on the way there.
pub enum Fill {
    No,
    /// Every [`FILL_STEP`].
    Steps,
    At(Vec<i64>),
}

pub struct Look<'a> {
    pub target: Target,
    pub attempts: f64,
    pub crates: &'a Value,
    pub seed: f64,
    pub fill: Fill,
}

const PRECISION: i64 = 2;
const FIRST_STEP: i64 = 16;
const FILL_STEP: usize = 40;

struct State<'a> {
    range: &'a Range,
    pass: i64,
    fail: i64,
    step: i64,
    samples: BTreeMap<i64, Sample>,
}

impl State<'_> {
    fn next(&mut self) -> Option<i64> {
        let Range { low, high, hint, .. } = *self.range;
        if self.samples.is_empty() {
            return Some((js::round(hint.unwrap_or((low + high) as f64 / 2.0)) as i64).max(low).min(high));
        }
        if self.pass == high || self.fail == low {
            return None;
        }
        let at = if self.fail > high {
            (self.pass + self.step).min(high)
        } else if self.pass < low {
            (self.fail - self.step).max(low)
        } else {
            return (self.fail - self.pass > PRECISION).then(|| (self.pass + self.fail) / 2);
        };
        self.step *= 2;
        Some(at)
    }
}

async fn measure(io: &Io, look: &Look<'_>, states: &mut [State<'_>], asked: &[(usize, i64)]) -> Result<(), Failure> {
    let job = |(i, level): &(usize, i64)| {
        let Range { id, monster, party, .. } = states[*i].range;
        Job { id: format!("{id}@{level}"), players: party.clone(), labyrinth: Some(room(monster, *level, look.crates)), time_limit: look.attempts * ROOM_SECONDS * 1e9, seed: look.seed }
    };
    let results = io.evaluate(asked.iter().map(job).collect()).await?;
    for (&(i, level), result) in asked.iter().zip(answered(results, asked.len())?) {
        let state = &mut states[i];
        let monster = state.range.monster.rsplit('/').next().unwrap_or_default();
        let odds = odds(&result.outcome.map_err(|why| Failure::Error(format!("{monster} at level {level}: {why}")))?);
        state.samples.insert(level, Sample { level, odds, ok: look.target.met(&odds) });
    }
    Ok(())
}

/// The limit of each range, in order. Every round asks one level of every unfinished range, so the pool stays busy: up from the hint in
/// doubling steps until one fails (or down until one passes), then halving the gap to [`PRECISION`] levels. `on_round` hears the round, how
/// many ranges were settled before it, and how many there are.
pub async fn find_limits(io: &Io, ranges: &[Range], look: Look<'_>, on_round: impl Fn(u32, usize, usize)) -> Result<Vec<Found>, Failure> {
    let mut states: Vec<State> = ranges.iter().map(|range| State { range, pass: range.low - 1, fail: range.high + 1, step: FIRST_STEP, samples: BTreeMap::new() }).collect();
    for round in 1.. {
        let asked: Vec<(usize, i64)> = states.iter_mut().enumerate().filter_map(|(i, state)| Some((i, state.next()?))).collect();
        if asked.is_empty() {
            break;
        }
        measure(io, &look, &mut states, &asked).await?;
        for &(i, level) in &asked {
            let state = &mut states[i];
            *(if state.samples[&level].ok { &mut state.pass } else { &mut state.fail }) = level;
        }
        on_round(round, ranges.len() - asked.len(), ranges.len());
    }
    if !matches!(look.fill, Fill::No) {
        let below = |(i, state): (usize, &State)| {
            let levels: Vec<i64> = match &look.fill {
                Fill::At(levels) => levels.clone(),
                _ => (state.range.low..state.pass).step_by(FILL_STEP).collect(),
            };
            let new: Vec<_> = levels.into_iter().filter(|level| (state.range.low..state.pass).contains(level) && !state.samples.contains_key(level)).map(|level| (i, level)).collect();
            new
        };
        let asked: Vec<(usize, i64)> = states.iter().enumerate().flat_map(below).collect();
        measure(io, &look, &mut states, &asked).await?;
    }
    Ok(states.into_iter().map(|s| Found { party: s.range.party.clone(), limit: s.pass, samples: s.samples.into_values().collect() }).collect())
}

impl Found {
    /// Average clear time at `level`: infinite above the limit, else between the samples either side.
    pub fn seconds_at(&self, level: i64) -> f64 {
        if level > self.limit {
            return f64::INFINITY;
        }
        let usable = || self.samples.iter().filter(|s| s.level <= self.limit && s.odds.seconds < f64::INFINITY);
        let (above, below) = (usable().find(|s| s.level >= level), usable().rfind(|s| s.level <= level));
        match (above, below) {
            (Some(above), Some(below)) if above.level != below.level => {
                below.odds.seconds + ((above.odds.seconds - below.odds.seconds) * (level - below.level) as f64) / (above.level - below.level) as f64
            }
            _ => above.or(below).map_or(f64::INFINITY, |s| s.odds.seconds),
        }
    }

    /// At the limit itself: the tie-break between builds with the same one.
    fn limit_seconds(&self) -> f64 {
        self.seconds_at(self.limit)
    }

    /// Average seconds a clear over the rooms a run clears from `low` to the limit ([`rooms_at_level`]); infinite when it clears none.
    pub fn average_seconds(&self, low: i64, rush_floor: f64) -> f64 {
        let (mut time, mut rooms) = (0.0, 0.0);
        for level in low..=self.limit {
            let count = rooms_at_level(level as f64, rush_floor);
            time += count * self.seconds_at(level);
            rooms += count;
        }
        if rooms > 0.0 { time / rooms } else { f64::INFINITY }
    }
}

/// `a - b` as a comparator's answer: infinity less infinity, two builds that clear nothing, is a tie.
fn gap(a: f64, b: f64) -> f64 {
    let gap = a - b;
    if gap.is_nan() { 0.0 } else { gap }
}

/// Deeper first; at the same depth (two builds that both reach the end of the range, say) the quicker.
fn deeper_first(a: &Found, b: &Found) -> f64 {
    if a.limit != b.limit { (b.limit - a.limit) as f64 } else { gap(a.limit_seconds(), b.limit_seconds()) }
}

const AVERAGE_LEVELS: f64 = 5.0;

/// [`AVERAGE_LEVELS`] levels, each in the middle of an equal share of the rooms cleared from `low` to `high`: their plain mean stands for
/// the average.
pub fn levels_to_average(low: i64, high: i64, rush_floor: f64) -> Vec<i64> {
    let count = |level: i64| rooms_at_level(level as f64, rush_floor);
    let total = (low..=high).fold(0.0, |sum, level| sum + count(level));
    let (mut picked, mut rooms) = (Vec::new(), 0.0);
    for level in low..=high {
        rooms += count(level);
        if rooms / total >= (picked.len() as f64 + 0.5) / AVERAGE_LEVELS {
            picked.push(level);
        }
    }
    picked
}

/// `io` for a ranking in one room.
fn in_room(io: &Io, monster: &'static str, level: i64, crates: &Value) -> Io {
    let (pool, room) = (io.clone(), room(monster, level, crates));
    io.through(move |mut jobs| {
        jobs.iter_mut().for_each(|job| job.labyrinth = Some(room.clone()));
        let pool = pool.clone();
        Box::pin(async move { pool.evaluate(jobs).await })
    })
}

/// What a ranking over several levels ranks on: minus the mean seconds a clear, since a ranking wants more to be better.
const MINUS_SECONDS: &str = "minusSeconds";

/// `io` for a ranking over several levels: a job's time is split evenly between them, and [`MINUS_SECONDS`] is its one metric. One figure a
/// seed, so the seeds stay the independent pairs the ranking's t-test counts.
fn over_levels(io: &Io, monster: &'static str, levels: &Rc<[i64]>, crates: &Value) -> Io {
    let (pool, levels, crates) = (io.clone(), levels.clone(), crates.clone());
    io.through(move |jobs| {
        let (pool, levels, crates) = (pool.clone(), levels.clone(), crates.clone());
        Box::pin(async move {
            let n = levels.len();
            let at = |job: &Job, level: i64| Job {
                id: format!("{}@{level}", job.id),
                players: job.players.clone(),
                labyrinth: Some(room(monster, level, &crates)),
                time_limit: job.time_limit / n as f64,
                seed: job.seed,
            };
            let results = pool.evaluate(jobs.iter().flat_map(|job| levels.iter().map(move |level| at(job, *level))).collect()).await?;
            let results = answered(results, jobs.len() * n)?;
            let one = |(job, own): (Job, &[JobResult])| {
                // No clear counts as one when the time ran out: an endless time would drop the pair, and with it the failure.
                let longest = job.time_limit / n as f64 / 1e9;
                let sum = own.iter().try_fold(0.0, |sum, r| r.outcome.as_ref().map(|m| sum + js::min(longest, odds(m).seconds)));
                JobResult { id: job.id, outcome: sum.map(|sum| obj!({ "minusSeconds": num(-sum / n as f64) })).map_err(String::clone) }
            };
            Ok(jobs.into_iter().zip(results.chunks(n)).map(one).collect())
        })
    })
}

const CHARM: &str = "/equipment_types/charm";

fn equipment(player: &Value) -> Option<&Map<String, Value>> {
    player.get("equipment")?.as_object()
}

/// `player` in another loadout's charm (or none): a charm only moves experience, so it is never part of a build's answer.
fn with_charm_of(player: &Value, other: &Value) -> Value {
    let mut worn = equipment(player).cloned().unwrap_or_default();
    worn.shift_remove(CHARM);
    if let Some(charm) = equipment(other).and_then(|e| e.get(CHARM)).filter(|c| truthy(Some(c))) {
        put(&mut worn, CHARM, charm.clone());
    }
    with_fields(player, [(&"equipment".to_string(), &worn.into())])
}

fn hrid_of(slot: Option<&Value>) -> Option<&str> {
    slot?.get("hrid")?.as_str().filter(|hrid| !hrid.is_empty())
}

/// The combat style of the weapon in hand.
fn style_of(items: &Value, player: &Value) -> String {
    let weapon = ["/equipment_types/two_hand", "/equipment_types/main_hand"].iter().find_map(|slot| hrid_of(equipment(player)?.get(*slot)));
    let styles = weapon.and_then(|hrid| items.get(hrid)?.get("equipmentDetail")?.get("combatStats")?.get("combatStyleHrids"));
    styles.and_then(|all| all.get(0)?.as_str()).unwrap_or("none").into()
}

/// What to change in loadout `a` to get `b`, one step (`{ label }`) per gear slot, ability, cast order and talisman set.
pub fn changes_from(catalog: &Catalog, a: &Value, b: &Value) -> Result<Vec<Value>, Failure> {
    let (items, words) = (catalog.get("itemDetailMap")?, Words::of(catalog)?);
    let piece = |player: &Value, slot: &str| {
        let piece = equipment(player).and_then(|worn| worn.get(slot));
        let Some(hrid) = hrid_of(piece) else { return "empty".into() };
        let level = given(piece.and_then(|p| p.get("enhancementLevel"))).map_or("0".into(), |level| js::to_text(Some(level)));
        format!("{} +{level}", named(&items, Some(&hrid.into())))
    };
    let slot_name = |slot: &str| {
        let words = slot.rsplit('/').next().unwrap_or_default().split('_');
        words.map(|w| w.chars().take(1).flat_map(char::to_uppercase).chain(w.chars().skip(1)).collect::<String>()).collect::<Vec<_>>().join(" ")
    };
    let mut slots: Vec<&String> = Vec::new();
    for (slot, _) in entries(a.get("equipment")).into_iter().chain(entries(b.get("equipment"))) {
        if !slots.contains(&slot) {
            slots.push(slot);
        }
    }
    let mut labels: Vec<String> = Vec::new();
    for slot in slots {
        let (was, is) = (piece(a, slot), piece(b, slot));
        if was != is {
            labels.push(format!("{}: {was} → {is}", slot_name(slot)));
        }
    }
    // The aura apart: it only ever swaps with another aura.
    for (kind, from, to) in [("Aura", 0, 1), ("Ability", 1, 5)] {
        let cast = |player: &Value| -> Vec<(String, Value)> {
            let all = player.get("abilities").and_then(Value::as_array).into_iter().flatten().skip(from).take(to - from);
            all.filter_map(|ability| Some((hrid_of(Some(ability))?.to_string(), ability.clone()))).collect()
        };
        let (was, is) = (cast(a), cast(b));
        let has = |all: &[(String, Value)], hrid: &str| all.iter().any(|(h, _)| h == hrid);
        let lost: Vec<&str> = was.iter().map(|(h, _)| h.as_str()).filter(|h| !has(&is, h)).collect();
        let gained: Vec<&str> = is.iter().map(|(h, _)| h.as_str()).filter(|h| !has(&was, h)).collect();
        for i in 0..lost.len().max(gained.len()) {
            labels.push(format!("{kind}: {} → {}", words.name(lost.get(i).copied()), words.name(gained.get(i).copied())));
        }
        for (hrid, now) in &is {
            if let Some((_, old)) = was.iter().find(|(h, _)| h == hrid).filter(|(_, old)| words.triggers(old) != words.triggers(now)) {
                labels.push(format!("{kind}: {}", words.other_triggers(old, now)));
            }
        }
        // The old order with each lost ability's place taken by the one listed against it.
        let mut swapped = gained.iter().copied();
        let mut order: Vec<&str> = was.iter().filter_map(|(h, _)| if has(&is, h) { Some(h.as_str()) } else { swapped.next() }).collect();
        order.extend(swapped);
        if order.iter().zip(&is).any(|(h, (now, _))| h != now) {
            labels.push(format!("Cast order: {}", is.iter().map(|(h, _)| words.name(Some(h))).collect::<Vec<_>>().join(" → ")));
        }
    }
    let talismans = |player: &Value| player.get("talismans").filter(|t| truthy(Some(t))).map_or("[]".into(), Value::to_string);
    if talismans(a) != talismans(b) {
        labels.push("Talismans: another set".into());
    }
    Ok(labels.into_iter().map(|label| obj!({ "label": label })).collect())
}

pub const MAX_ROUNDS: usize = 5;
const FINALISTS: usize = 4;
const SCREEN_REPLICATES: f64 = 2.0;
const CONFIRM_REPLICATES: f64 = 6.0;
/// Times the screening attempts, per replicate.
const CONFIRM_ATTEMPTS: f64 = 3.0;
/// A limit this many levels or fewer under the top may be one unlucky look.
const NEAR_TOP: i64 = 20;

/// A build to look for.
pub struct Wanted {
    pub id: String,
    pub monster: &'static str,
    pub range: DepthRange,
    /// The loadout the monster has now, an index in [`Setup::kits`].
    pub assigned: Option<usize>,
}

/// What the character can wear and cast besides its loadouts, and how many weapon styles to start from.
pub struct Means {
    pub catalog: Catalog,
    /// `[{ itemHrid, enhancementLevel }]`.
    pub owned: Value,
    /// `{ hrid: level }`.
    pub abilities: Value,
    pub starts: usize,
}

/// A build on the way, and the changes that made it from the loadout it began at.
#[derive(Clone)]
struct Stage {
    party: Party,
    steps: Vec<Value>,
}

/// Where the search from one loadout ended.
struct Final {
    /// The index of that loadout.
    from: usize,
    limit: i64,
    end: Stage,
    /// Every build that met the target up to the top, in turn.
    held: Vec<Stage>,
    /// Those of them that a later look put under it: the final look decides.
    lost: Vec<Stage>,
}

/// What both ways of looking for a build need.
struct Hunt<'a> {
    io: &'a Io,
    setup: &'a Setup,
    wanted: &'a Wanted,
    seed: f64,
    salt: Cell<f64>,
    averaged: Rc<[i64]>,
}

impl Hunt<'_> {
    /// A seed that nothing was measured on yet.
    fn fresh(&self) -> f64 {
        self.salt.set(self.salt.get() + 1000.0);
        self.seed + self.salt.get()
    }

    /// `times` the attempts asked for, a level. The search may look under the range's own levels: a build that cannot yet hold floor 10 is
    /// improved where it can stand.
    async fn limits(&self, parties: impl IntoIterator<Item = Party>, times: f64, hint: i64, from: i64) -> Result<Vec<Found>, Failure> {
        let Wanted { id, monster, range, .. } = self.wanted;
        let ranges: Vec<Range> = parties.into_iter().enumerate().map(|(i, party)| Range { id: format!("{id}:{i}"), monster, party, low: from, high: range.high, hint: Some(hint as f64) }).collect();
        let fill = if range.below_swap { Fill::At([range.low].iter().chain(self.averaged.iter()).copied().collect()) } else { Fill::No };
        find_limits(self.io, &ranges, Look { target: self.setup.target, attempts: self.setup.attempts * times, crates: &self.setup.crates, seed: self.fresh(), fill }, |_, _, _| {}).await
    }

    fn average(&self, found: &Found) -> f64 {
        found.average_seconds(self.wanted.range.low, self.setup.supplies.rush_floor.into())
    }

    fn better(&self, a: &Found, b: &Found) -> f64 {
        let DepthRange { high, below_swap, .. } = self.wanted.range;
        if below_swap && a.limit == high && b.limit == high { gap(self.average(a), self.average(b)) } else { deeper_first(a, b) }
    }

    fn near_miss(&self, found: &Found) -> bool {
        let high = self.wanted.range.high;
        found.limit < high && found.limit >= high - NEAR_TOP
    }

    /// `found` with those that are `doubtful` measured again on more attempts, below the swap floor only.
    async fn look_again(&self, mut found: Vec<Found>, times: f64, doubtful: impl Fn(&Found) -> bool) -> Result<Vec<Found>, Failure> {
        let picked: Vec<usize> = (0..found.len()).filter(|i| self.wanted.range.below_swap && doubtful(&found[*i])).collect();
        if !picked.is_empty() {
            let looks = self.limits(picked.iter().map(|i| found[*i].party.clone()), times, self.wanted.range.high, 1).await?;
            for (i, look) in picked.into_iter().zip(looks) {
                found[i] = look;
            }
        }
        Ok(found)
    }

    /// One build's limit, for the search to go on from.
    async fn look(&self, party: &Party, hint: i64) -> Result<Found, Failure> {
        let found = self.limits([party.clone()], 4.0, hint, 1).await?;
        only(self.look_again(found, 8.0, |f| self.near_miss(f)).await?)
    }

    /// The best of one coordinate's `rows`, as a ranking has it: screened on few attempts, and the best few confirmed on many with fresh seeds.
    /// `speed`: ranked on the average below the top, and then only one that still meets the target at the top is sure. With the party it makes.
    async fn best_of(&self, io: &Io, objective: &str, speed: bool, player: &Value, rows: Vec<Value>, changes: &dyn Changes) -> Result<(Value, Party), Failure> {
        let players = Rc::new(vec![player.clone()]);
        let parties: Vec<(String, Party)> = rows.iter().map(|row| (js::to_text(row.get("id")), Rc::new(vec![changes.apply(player, row)]))).collect();
        let party = |id: &str| parties.iter().find(|(own, _)| own == id).map(|(_, party)| party.clone());
        let ranked = async |ids: Vec<&str>, attempts: f64, replicates: f64| -> Result<Vec<Value>, Failure> {
            let candidates = ids.into_iter().filter_map(|id| Some((obj!({ "id": id }), party(id)?))).collect();
            let hours = attempts * ROOM_SECONDS / 3600.0; // at least this many attempts: a quick clear leaves room for more
            let run = Run { players: players.clone(), candidates, objective: objective.into(), fidelity: Fidelity { hours, replicates, alpha: DEFAULT_FIDELITY.alpha }, seed_base: self.fresh() };
            Ok(rank(io, run).await?["rows"].as_array_mut().map(std::mem::take).unwrap_or_default())
        };
        let gained = |row: &&Value| to_number(row.get("delta")) > 0.0;

        let screened = ranked(parties.iter().map(|(id, _)| id.as_str()).collect(), self.setup.attempts, SCREEN_REPLICATES).await?;
        let promising: Vec<&str> = screened.iter().filter(gained).filter_map(|row| row["id"].as_str()).collect();
        let mut best = screened.first().cloned();
        let mut left = promising.chunks(FINALISTS).peekable();
        while let Some(finalists) = left.next() {
            let ranked = ranked(finalists.to_vec(), self.setup.attempts * CONFIRM_ATTEMPTS, CONFIRM_REPLICATES).await?;
            let faster: Vec<&Value> = ranked.iter().filter(|row| speed && row["significant"] == true).filter(gained).collect();
            best = ranked.first().cloned();
            if faster.is_empty() {
                break;
            }
            let high = self.wanted.range.high;
            let tops = self.limits(faster.iter().filter_map(|row| party(row["id"].as_str()?)), 4.0, high, high).await?;
            if let Some((holds, _)) = faster.iter().zip(&tops).find(|(_, top)| top.limit == high) {
                best = Some((*holds).clone());
                break;
            }
            // All faster, none meets the target at the top: the next few may. With none left the build stays as it is.
            if left.peek().is_none() {
                best = Some(with_fields(faster[0], [(&"significant".to_string(), &false.into())]));
            }
        }
        let best = best.and_then(|best| Some((rows.iter().find(|row| row["id"] == best["id"])?, party(best["id"].as_str()?)?, best)));
        let (row, party, best) = best.ok_or_else(|| Failure::Error("csim search: a ranking has no best candidate".into()))?;
        // The change itself, with what it gained.
        Ok((with_fields(row, ["delta", "deltaPct", "significant"].map(|key| (key.to_string(), best[key].clone())).iter().map(|(k, v)| (k, v))), party))
    }

    /// Improves `start`, the limit found of loadout `from`. `say` hears of each step.
    async fn improve(&self, start: Found, from: usize, means: &Means, say: impl Fn(String)) -> Result<Final, Failure> {
        let Wanted { monster, range: DepthRange { high, below_swap, .. }, .. } = *self.wanted;
        let subject = start.party[0].clone();
        let everything = means.owned.as_array().into_iter().flatten().filter_map(|o| o.get("itemHrid")?.as_str().map(String::from)).collect();
        let pieces = Swaps::of(&means.catalog, &subject, Some(&means.owned), Some(everything), false, |_| false)?;
        // Every loadout's triggers, its own over the others'.
        let kits = &self.setup.kits;
        let mut memory = Map::new();
        for kit in kits.iter().chain([&kits[from]]) {
            memory.extend(entries(Some(&kit.memory)).into_iter().map(|(hrid, triggers)| (hrid.clone(), triggers.clone())));
        }
        let casts = Abilities::of(&means.catalog, &subject, Some(&means.abilities), Some(&memory.into()))?;
        let (slots, casting): (Vec<&str>, Vec<&str>) = (gear().collect(), COORDINATES.to_vec());

        let mut best = start;
        let mut steps: Vec<Value> = Vec::new();
        let (mut held, mut lost) = (Vec::new(), Vec::new());
        if below_swap && best.limit == high {
            held.push(Stage { party: best.party.clone(), steps: Vec::new() });
        }
        for round in 1..=MAX_ROUNDS {
            let level = best.limit.max(1).min(high);
            let speed = below_swap && best.limit == high;
            // A build that clears the whole range on odds alone still has time to win.
            let on_odds = matches!(self.setup.target, Target::Chance(_)) && best.limit < high;
            let objective = if speed { MINUS_SECONDS } else if on_odds { "clearRatePercent" } else { "clearsPerHour" };
            let io = if speed { over_levels(self.io, monster, &self.averaged, &self.setup.crates) } else { in_room(self.io, monster, level, &self.setup.crates) };
            let say = |label: &str| say(if speed { format!("round {round} · average · {label}") } else { format!("round {round} · level {level} · {label}") });
            let mut trail = vec![Stage { party: best.party.clone(), steps: std::mem::take(&mut steps) }]; // the round's builds, one more change each
            for (changes, coordinates) in [(&pieces as &dyn Changes, &slots), (&casts, &casting)] {
                let mut made = Vec::new();
                let begin = trail[trail.len() - 1].party[0].clone();
                let (_, ranked) = descend(changes, begin, coordinates, 1.0, "significant", async |player, rows, label| {
                    say(&label);
                    let (best, party) = self.best_of(&io, objective, speed, player, rows, changes).await?;
                    made.push(party);
                    Ok(best)
                })
                .await?;
                for (step, party) in ranked.into_iter().zip(made).filter(|(step, _)| step["taken"] == true) {
                    let mut steps = trail[trail.len() - 1].steps.clone();
                    steps.push(obj!({ "round": round, "level": if speed { Value::Null } else { level.into() }, "label": step["best"].clone(), "deltaPct": step["deltaPct"].clone() }));
                    trail.push(Stage { party, steps });
                }
            }
            if trail.len() == 1 {
                steps = trail.remove(0).steps;
                break;
            }
            say("how deep now");
            best = self.look(&trail[trail.len() - 1].party, level).await?;
            while speed && best.limit < high && trail.len() > 1 {
                trail.pop();
                best = self.look(&trail[trail.len() - 1].party, level).await?;
            }
            if speed && best.limit < high {
                lost.push(trail[0].clone());
            }
            steps = trail[trail.len() - 1].steps.clone();
            if below_swap && best.limit == high {
                held.extend(trail.drain(if speed { 1 } else { trail.len() - 1 }..));
            }
        }
        Ok(Final { from, limit: best.limit, end: Stage { party: best.party, steps }, held, lost })
    }
}

fn only(found: Vec<Found>) -> Result<Found, Failure> {
    found.into_iter().next().ok_or_else(|| Failure::Error("csim search: no limit was found".into()))
}

/// The best build for one monster over one level range, from what the character owns. Every saved loadout is tried as it is; the deepest of
/// each weapon style (at most `starts` styles) is then improved: at the level where it stops meeting the target — where a change shows most
/// — every owned piece in each gear slot, then every owned ability in each slot and every cast order, keeping what helps; then the new
/// limit, and again until a round changes nothing. A search per style, because one slot at a time never walks from a bow to a staff.
/// Every loadout is tried in the assigned one's charm, which the build keeps.
///
/// `below_swap`: builds that meet the target up to the top of the range are told apart by their average clear time over the rooms a run
/// clears there, not the time at the top. Once the best one does, changes are scored on that average too, and kept only if the target is
/// still met at the top. That is measured again on fresh seeds after each round and at the end, and where it fails the search steps back to
/// the last build that meets it. A limit just under the top is measured again on more attempts before it counts.
///
/// Answers `{ kit, from, unchanged, steps, before, after, low, high }`. `before`: the assigned loadout's limit (null: none assigned), with
/// `average` when `below_swap`; `steps`: the changes from `from`, the assigned loadout (none assigned: the saved one the search started at).
/// shortcut: a weapon and its off hand change one at a time, so a pair good only together is found only if a saved loadout wears it; try
/// pairs if that ever hides a build.
pub async fn best_build(io: &Io, setup: &Setup, means: &Means, wanted: &Wanted, seed: f64, on_step: impl Fn(String)) -> Result<Map<String, Value>, Failure> {
    let DepthRange { low, high, below_swap, .. } = wanted.range;
    let charm = |kit: &Kit| wanted.assigned.map_or_else(|| kit.party.clone(), |a| Rc::new(vec![with_charm_of(&kit.party[0], &setup.kits[a].party[0])]));
    let kits: Vec<Party> = setup.kits.iter().map(charm).collect();
    let averaged = if below_swap { levels_to_average(low, high, setup.supplies.rush_floor.into()) } else { Vec::new() };
    let hunt = Hunt { io, setup, wanted, seed, salt: Cell::new(0.0), averaged: averaged.into() };

    on_step("trying every saved loadout".into());
    // On the first, few attempts a pass at the top may be luck and a near miss bad luck; either would mislead the search.
    let tried = hunt.limits(kits.iter().cloned(), 1.0, high.min(200), 1).await?;
    let mut tried: Vec<(usize, Found)> = hunt.look_again(tried, 4.0, |f| f.limit == high || hunt.near_miss(f)).await?.into_iter().enumerate().collect();
    js::sort_js(&mut tried, |a, b| hunt.better(&a.1, &b.1));
    let items = means.catalog.get("itemDetailMap")?;
    let mut styles = HashSet::new();
    let mut begin: Vec<(usize, Found)> = tried.into_iter().filter(|(_, found)| styles.insert(style_of(&items, &found.party[0]))).collect();
    begin.truncate(means.starts);

    let count = begin.len();
    let mut finals = Vec::new();
    for (s, (from, start)) in begin.into_iter().enumerate() {
        finals.push(hunt.improve(start, from, means, |label| on_step(format!("start {}/{count} · {label}", s + 1))).await?);
    }

    // On seeds nothing was chosen on, beside the loadout the monster has now: the search must beat it here, or it stays.
    on_step("confirming".into());
    let mut field: Vec<(usize, Stage)> = finals.iter().map(|f| (f.from, f.end.clone())).collect();
    let now = wanted.assigned.map(|a| (field.len(), a));
    field.extend(now.map(|(_, a)| (a, Stage { party: kits[a].clone(), steps: Vec::new() })));
    field.extend(finals.iter().flat_map(|f| f.lost.iter().map(|stage| (f.from, stage.clone()))));
    let deepest = finals.iter().map(|f| f.limit).max().unwrap_or(1).max(1);
    let mut confirmed = hunt.limits(field.iter().map(|(_, stage)| stage.party.clone()), 8.0, deepest, 1).await?;
    for (i, Final { from, held, .. }) in finals.iter_mut().enumerate() {
        let mut at = i;
        while confirmed[at].limit < high {
            let Some(stage) = held.pop() else { break };
            if Rc::ptr_eq(&stage.party, &confirmed[at].party) {
                continue;
            }
            at = confirmed.len();
            confirmed.push(only(hunt.limits([stage.party.clone()], 8.0, high, 1).await?)?);
            field.push((*from, stage));
        }
    }
    let mut order: Vec<usize> = (0..confirmed.len()).collect();
    js::sort_js(&mut order, |a, b| hunt.better(&confirmed[*a], &confirmed[*b]));
    let (winner, (from, stage)) = (&confirmed[order[0]], &field[order[0]]);
    let brief = |found: &Found| {
        let mut brief = obj!({ "limit": found.limit, "seconds": num(found.limit_seconds()), "capped": found.limit == high });
        if below_swap {
            brief["average"] = num(hunt.average(found));
        }
        brief
    };
    let player = &winner.party[0];
    // A search that began at another loadout has steps from there, not from the assigned one.
    let steps = match now {
        Some((_, a)) if setup.kits[*from].name != setup.kits[a].name => changes_from(&means.catalog, &kits[a][0], player)?,
        _ => stage.steps.clone(),
    };
    let of = |key: &str| player.get(key).cloned().unwrap_or_else(|| json!("@undefined"));
    let mut answer = Map::new();
    put(&mut answer, "kit", obj!({ "equipment": of("equipment"), "abilities": of("abilities"), "talismans": of("talismans") }));
    put(&mut answer, "from", setup.kits[now.map_or(*from, |(_, a)| a)].name.as_str().into());
    // Also when the search ended where it began, or at the same loadout under another name.
    put(&mut answer, "unchanged", (now.is_some() && steps.is_empty()).into());
    put(&mut answer, "steps", steps.into());
    put(&mut answer, "before", now.map(|(at, _)| brief(&confirmed[at])).into());
    put(&mut answer, "after", brief(winner));
    put(&mut answer, "low", low.into());
    put(&mut answer, "high", high.into());
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::optimizer::exec::{Planned, Running, Search};
    use crate::test_support::{answer, catalog, lab_player as player, room_clears as clears, room_level as level};
    use std::cell::RefCell;

    type Start = Box<dyn FnOnce(Io) -> Running>;

    const SWORD: &str = "/items/cheese_sword";
    const BETTER: &str = "/items/azure_sword";
    const BOOTS: &str = "/items/azure_boots";
    const MAIN: &str = "/equipment_types/main_hand";
    const FEET: &str = "/equipment_types/feet";
    const SIREN: &str = "/monsters/siren";

    fn worn<'a>(player: &'a Value, slot: &str) -> &'a str {
        player["equipment"][slot]["hrid"].as_str().unwrap_or_default()
    }

    fn setup(body: Value) -> Setup {
        let mut whole = json!({ "kits": { "A": { "player": player(SWORD) } }, "attempts": 100 });
        whole.as_object_mut().unwrap().extend(body.as_object().unwrap().clone());
        Setup::of(catalog(), &whole).unwrap()
    }

    /// Runs `search`, whose pool clears a room in `seconds(job)`.
    fn on_pool(run: Planned, mut seconds: impl FnMut(&Job) -> f64) -> Result<Value, Failure> {
        answer(Search::new(run.evaluator, run.run), |job| Ok(clears(seconds(job))))
    }

    fn planned(run: Start) -> Planned {
        Planned { start: Value::Null, evaluator: setup(json!({})).evaluator(""), run }
    }

    fn limits(low: i64, hint: Option<f64>, fill: bool, seconds: impl FnMut(&Job) -> f64) -> Found {
        let found = Rc::new(RefCell::new(None));
        let out = found.clone();
        on_pool(planned(Box::new(move |io| Box::pin(async move {
            let range = Range { id: "a".into(), monster: SIREN, party: Rc::default(), low, high: 500, hint };
            let look = Look { target: Target::Time(120.0), attempts: 100.0, crates: &json!([]), seed: 1.0, fill: if fill { Fill::Steps } else { Fill::No } };
            *out.borrow_mut() = Some(only(find_limits(&io, &[range], look, |_, _, _| {}).await?)?);
            Ok(Value::Null)
        }))), seconds).unwrap();
        found.take().unwrap()
    }

    // findLimits: finds the last level that meets the target, from any hint, in few tries
    #[test]
    fn the_last_level_that_meets_the_target_is_found_from_any_hint() {
        for limit in [20, 21, 87, 200, 333, 499, 500] {
            for hint in [20.0, 200.0, 480.0] {
                let mut tries = 0;
                let found = limits(20, Some(hint), false, |job| { tries += 1; if level(job) <= f64::from(limit) { 60.0 } else { 200.0 } });
                assert!((i64::from(limit) - 1..=i64::from(limit)).contains(&found.limit), "{limit} from {hint}: {}", found.limit);
                assert!(tries <= 14, "{tries} tries for {limit} from {hint}");
            }
        }
    }

    // findLimits: a range failed at its lowest level says so; secondsAtLevel interpolates and stops at the limit
    #[test]
    fn a_range_that_fails_at_its_lowest_level_ends_under_it_and_times_are_interpolated() {
        assert_eq!(limits(300, None, false, |job| level(job) / 2.0).limit, 299);
        let found = limits(20, None, true, |job| level(job) / 2.0);
        assert!((found.seconds_at(71) - 35.5).abs() < 1e-9);
        assert_eq!(found.seconds_at(found.limit + 1), f64::INFINITY);
    }

    #[test]
    fn a_failed_room_ends_the_search_and_names_the_room() {
        let run: Start = Box::new(|io| Box::pin(async move {
            let range = Range { id: "a".into(), monster: SIREN, party: Rc::default(), low: 20, high: 500, hint: Some(30.0) };
            find_limits(&io, &[range], Look { target: Target::Time(1.0), attempts: 1.0, crates: &json!([]), seed: 1.0, fill: Fill::No }, |_, _, _| {}).await?;
            Ok(Value::Null)
        }));
        let run = planned(run);
        let failed = answer(Search::new(run.evaluator, run.run), |_| Err("boom".into())).unwrap_err();
        assert_eq!(failed.message().0, "siren at level 30: boom");
    }

    // depthRanges: the swap floor belongs to the second loadout
    #[test]
    fn the_swap_floor_belongs_to_the_second_loadout() {
        assert_eq!(depth_ranges(None), [DepthRange { depth: 0, low: 20, high: 500, below_swap: false }]);
        assert_eq!(depth_ranges(Some(10)).iter().map(|r| (r.low, r.high)).collect::<Vec<_>>(), [(20, 199), (200, 500)]);
    }

    // rooms a run clears: averages count each level as often as a run clears a room of it
    #[test]
    fn an_average_counts_each_level_as_often_as_a_run_clears_a_room_of_it() {
        // Two bands of 20 levels, 5 and 7 rooms: the average of the level itself, up to the limit.
        let itself = |limit: i64| Found { party: Rc::default(), limit, samples: [20, limit].map(|level| Sample { level, odds: RoomOdds { chance: 1.0, seconds: level as f64 }, ok: true }).into() };
        assert!((itself(59).average_seconds(20, 4.0) - (5.0 * 29.5 + 7.0 * 49.5) / 12.0).abs() < 1e-9);
        assert!((itself(39).average_seconds(20, 4.0) - 29.5).abs() < 1e-9);
        assert_eq!(Found { party: Rc::default(), limit: 19, samples: vec![] }.average_seconds(20, 4.0), f64::INFINITY);
        for (high, rush) in [(39, 4.0), (199, 0.0), (199, 4.0), (199, 24.0), (479, 4.0)] {
            let levels = levels_to_average(20, high, rush);
            assert_eq!(levels.len(), 5);
            let mean = levels.iter().sum::<i64>() as f64 / 5.0;
            assert!((mean - itself(high).average_seconds(20, rush)).abs() < 1.0 + (high - 20) as f64 / 40.0, "{levels:?} to {high}, rushing to {rush}");
        }
    }

    /// The best build over `range`: depth 0 or 1 of `more.swapFloor`.
    fn build(more: Value, depth: usize, owned: &[&str], seconds: impl FnMut(&Job) -> f64) -> Value {
        build_heard(more, depth, owned, seconds, |_| {})
    }

    fn build_heard(more: Value, depth: usize, owned: &[&str], seconds: impl FnMut(&Job) -> f64, on_step: impl Fn(String) + 'static) -> Value {
        let setup = setup(more);
        let means = Means { catalog: catalog().clone(), owned: owned.iter().map(|hrid| json!({ "itemHrid": hrid, "enhancementLevel": 0 })).collect(), abilities: json!({}), starts: 2 };
        let wanted = Wanted { id: "x".into(), monster: SIREN, range: depth_ranges(setup.swap_floor)[depth], assigned: Some(0) };
        on_pool(planned(Box::new(move |io| Box::pin(async move { best_build(&io, &setup, &means, &wanted, 1.0, on_step).await.map(Value::Object) }))), seconds).unwrap()
    }

    fn below_swap(saved: bool) -> Value {
        json!({ "swapFloor": 10, "kits": kits(saved.then(|| player(BETTER))) })
    }

    fn kits(other: Option<Value>) -> Value {
        let mut kits = json!({ "A": { "player": player(SWORD) } });
        if let Some(other) = other {
            kits["B"] = json!({ "player": other });
        }
        kits
    }

    fn weapon(job: &Job) -> &str {
        worn(&job.players[0], MAIN)
    }

    fn noise(job: &Job) -> f64 {
        1.0 + job.seed % 7.0 / 1000.0
    }

    /// With the sword a room takes `sword(level)` seconds, with the better one (owned, or `saved`) `other(level)`.
    fn sword_or(saved: bool, sword: impl Fn(f64) -> f64, other: impl Fn(f64) -> f64) -> Value {
        let owned: &[&str] = if saved { &[] } else { &[BETTER] };
        build(below_swap(saved), 0, owned, |job| match weapon(job) {
            SWORD => sword(level(job)),
            BETTER => other(level(job)),
            _ => 1000.0,
        } * noise(job))
    }

    fn made(build: &Value) -> &str {
        worn(&build["kit"], MAIN)
    }

    fn limit_of(build: &Value, which: &str) -> i64 {
        build[which]["limit"].as_i64().unwrap()
    }

    // Lab Builds: owned gear that helps is worn, and a build no better than the assigned loadout is not offered
    #[test]
    fn owned_gear_that_helps_is_worn_and_no_better_build_is_not_offered() {
        let seconds = |job: &Job| level(job) / match weapon(job) { BETTER => 2.0, SWORD => 1.0, _ => 0.5 } * noise(job);
        let better = build(json!({}), 0, &[SWORD, BETTER], seconds);
        assert_eq!((made(&better), &better["unchanged"]), (BETTER, &json!(false)));
        assert!(limit_of(&better, "after") > limit_of(&better, "before") + 80);
        let same = build(json!({}), 0, &[SWORD], seconds);
        assert_eq!((made(&same), &same["unchanged"]), (SWORD, &json!(true)));
        assert_eq!(limit_of(&same, "after"), limit_of(&same, "before"));
    }

    // Lab Builds: the changes are from the assigned loadout, also when the search began at another
    // Lab Builds: a build keeps the assigned loadout's charm and never lists one as a change
    #[test]
    fn the_changes_are_from_the_assigned_loadout_whose_charm_stays() {
        let with_charm = |weapon: &str, charm: Option<&str>| {
            let mut player = player(weapon);
            if let Some(charm) = charm {
                player["equipment"][CHARM] = json!({ "hrid": format!("/items/expert_{charm}_charm"), "enhancementLevel": 3 });
            }
            player
        };
        for (mine, other) in [(None, None), (Some("defense"), Some("attack")), (None, Some("attack"))] {
            let mine = with_charm(SWORD, mine);
            let body = json!({ "kits": { "A": { "player": mine }, "B": { "player": with_charm(BETTER, other) } } });
            let build = build(body, 0, &[], |job| level(job) / if weapon(job) == BETTER { 2.0 } else { 1.0 });
            assert_eq!((&build["from"], &build["unchanged"]), (&json!("A"), &json!(false)));
            assert_eq!(build["kit"]["equipment"].get(CHARM), mine["equipment"].get(CHARM));
            assert_eq!(build["steps"], json!([{ "label": "Main Hand: Cheese Sword +0 → Azure Sword +0" }]));
        }
    }

    // Lab Builds below the swap floor: faster on average wins though slower at the top level
    #[test]
    fn below_the_swap_floor_faster_on_average_wins_though_slower_at_the_top() {
        for saved in [false, true] {
            let build = sword_or(saved, |_| 50.0, |level| if level <= 180.0 { 20.0 } else { 100.0 });
            assert_eq!((made(&build), limit_of(&build, "before"), limit_of(&build, "after")), (BETTER, 199, 199));
            assert!((build["before"]["average"].as_f64().unwrap() - 50.0).abs() < 0.5);
            assert!(build["after"]["average"].as_f64().unwrap() < 40.0 && build["after"]["seconds"].as_f64().unwrap() > 99.0);
            let step = &build["steps"][0];
            assert!(saved || (step["level"].is_null() && step["deltaPct"].as_f64().unwrap() > 0.2));
        }
    }

    // Lab Builds below the swap floor: a faster build that does not cover the range loses
    #[test]
    fn below_the_swap_floor_a_faster_build_that_does_not_cover_the_range_loses() {
        for saved in [false, true] {
            let build = sword_or(saved, |_| 50.0, |level| if level <= 190.0 { 10.0 } else { 200.0 });
            assert_eq!((made(&build), &build["unchanged"]), (SWORD, &json!(true)));
        }
        // When neither covers it, the deeper, however slow.
        let build = sword_or(true, |level| if level <= 100.0 { 10.0 } else { 200.0 }, |level| if level <= 150.0 { 90.0 } else { 200.0 });
        assert_eq!(made(&build), BETTER);
        assert!((build["before"]["average"].as_f64().unwrap() - 10.0).abs() < 0.5, "averaged up to its own limit");
    }

    // Lab Builds below the swap floor: a build that never clears a room loses to one that does
    #[test]
    fn below_the_swap_floor_a_build_that_never_clears_a_room_loses() {
        assert_eq!(made(&sword_or(false, |_| 50.0, |level| if level > 90.0 && level < 199.0 { f64::INFINITY } else { 1.0 })), SWORD);
    }

    // Lab Builds below the swap floor: one swap that proves too slow at the top does not take the others with it
    #[test]
    fn below_the_swap_floor_one_swap_too_slow_at_the_top_does_not_take_the_others_with_it() {
        // The boots are a little faster, but miss the target at the top when looked at again: after the round, or only at the end.
        for misses_at in [2, 3] {
            let mut looks = 0;
            let build = build(below_swap(false), 0, &[BETTER, BOOTS], |job| {
                let boots = worn(&job.players[0], FEET) == BOOTS;
                if boots && level(job) == 199.0 && !job.id.contains('#') {
                    looks += 1;
                    if looks >= misses_at {
                        return 130.0;
                    }
                }
                let sword = match weapon(job) { SWORD => 50.0, BETTER => 30.0, _ => 1000.0 };
                sword - if boots { 5.0 } else { 0.0 } + job.seed % 7.0 / 1000.0
            });
            assert_eq!((made(&build), worn(&build["kit"], FEET), limit_of(&build, "after")), (BETTER, "", 199));
            assert_eq!(build["steps"].as_array().unwrap().len(), 1);
        }
    }

    // Lab Builds below the swap floor: when the fastest few all fail at the top, the next few are tried
    #[test]
    fn below_the_swap_floor_when_the_fastest_few_fail_at_the_top_the_next_are_tried() {
        // The first four are faster still, but too slow at the top.
        let swords = ["verdant", "azure", "burble", "crimson", "rainbow"].map(|n| format!("/items/{n}_sword"));
        let owned: Vec<&str> = swords.iter().map(String::as_str).collect();
        let build = build(below_swap(false), 0, &owned, |job| match swords.iter().position(|s| s == weapon(job)) {
            Some(4) => 40.0,
            Some(at) => if level(job) == 199.0 { 200.0 } else { 10.0 + at as f64 },
            None => if weapon(job) == SWORD { 50.0 } else { 1000.0 },
        });
        assert_eq!(made(&build), swords[4]);
    }

    // Lab Builds below the swap floor: a loadout that reached the top by luck is still improved there
    #[test]
    fn below_the_swap_floor_a_loadout_that_reached_the_top_by_luck_is_still_improved_there() {
        // The sword really takes 125 s at the top, and only its first look says less; the better one is slower lower down.
        let mut looks = 0;
        let build = build(below_swap(false), 0, &[BETTER], |job| {
            let level = level(job);
            let sword = weapon(job) == SWORD;
            looks += i32::from(sword && level == 199.0);
            match weapon(job) {
                BETTER => if level < 150.0 { 60.0 } else { 80.0 },
                SWORD if level < 150.0 => 40.0,
                SWORD if level == 199.0 && looks == 1 => 110.0,
                SWORD => 125.0 - 2.0 * (199.0 - level),
                _ => 1000.0,
            }
        });
        assert_eq!((made(&build), &build["before"]["capped"], &build["after"]["capped"]), (BETTER, &json!(false), &json!(true)));
    }

    // Lab Builds below the swap floor: one unlucky first look at the top does not decide the measure or the start
    #[test]
    fn below_the_swap_floor_one_unlucky_first_look_does_not_decide() {
        // `unlucky` meets the target at the top, but not on its first look there.
        let lucky = |saved: bool, unlucky: &'static str, sword: fn(f64) -> f64, other: fn(f64) -> f64| {
            let mut looks = 0;
            build(below_swap(saved), 0, if saved { &[] } else { &[BETTER] }, move |job| {
                if weapon(job) == unlucky && level(job) == 199.0 && !job.id.contains('#') {
                    looks += 1;
                    if looks == 1 {
                        return 125.0;
                    }
                }
                match weapon(job) { SWORD => sword(level(job)), BETTER => other(level(job)), _ => 1000.0 }
            })
        };
        // The assigned one: the owned sword is quicker on average, slower near the top. Then another saved one of the same style.
        assert_eq!(made(&lucky(false, SWORD, |l| if l < 180.0 { 40.0 } else { 100.0 }, |l| if l < 180.0 { 20.0 } else { 119.0 })), BETTER);
        assert_eq!(made(&lucky(true, BETTER, |_| 60.0, |l| if l < 180.0 { 20.0 } else { 110.0 })), BETTER);
    }

    // Lab Builds below the swap floor: a fast build lost to bad luck is still in the final comparison
    #[test]
    fn below_the_swap_floor_a_fast_build_lost_to_bad_luck_is_still_compared_at_the_end() {
        const SLOW: &str = "/items/burble_sword";
        let confirming = Rc::new(Cell::new(false));
        let heard = confirming.clone();
        let (mut looks, mut saw_slow) = ([0, 0], false);
        // The better sword holds the top for a round, then looks too slow there until the end; the slow one holds it throughout.
        let build = build_heard(below_swap(false), 0, &[BETTER, BOOTS, SLOW], |job| {
            let (level, boots) = (level(job), worn(&job.players[0], FEET) == BOOTS);
            saw_slow |= confirming.get() && weapon(job) == SLOW;
            match (weapon(job), boots) {
                (SWORD, false) => 70.0,
                (SWORD, true) => 80.0,
                (SLOW, false) => 60.0,
                (SLOW, true) => 70.0,
                (BETTER, _) => {
                    if level == 199.0 && !job.id.contains('#') && !confirming.get() {
                        looks[usize::from(boots)] += 1;
                        if looks[usize::from(boots)] > if boots { 1 } else { 2 } {
                            return 130.0;
                        }
                    }
                    match (level < 180.0, boots) { (true, true) => 15.0, (true, false) => 20.0, (false, true) => 115.0, (false, false) => 110.0 }
                }
                _ => 1000.0,
            }
        }, move |label| heard.set(heard.get() || label == "confirming"));
        assert!(saw_slow, "the search ended at the slow one");
        assert_eq!((made(&build), limit_of(&build, "after")), (BETTER, 199));
    }

    // Lab Builds from the swap floor on, or without one: the time at the top level decides, as before
    #[test]
    fn from_the_swap_floor_on_or_without_one_the_time_at_the_top_decides() {
        for (body, depth) in [(json!({ "swapFloor": 10 }), 1), (json!({}), 0)] {
            let build = build(body, depth, &[BETTER], |job| {
                assert!(!job.id.contains('#') || level(job) == 500.0, "changes are scored at one level");
                let seconds = match weapon(job) { SWORD => 50.0, BETTER if level(job) <= 480.0 => 20.0, BETTER => 100.0, _ => 1000.0 };
                seconds * noise(job)
            });
            assert_eq!(build["unchanged"], true);
            assert_eq!(build["after"], json!({ "limit": 500, "seconds": build["after"]["seconds"], "capped": true }));
        }
    }

    // changesFrom: swaps, a new cast order and triggers, and nothing between equals
    #[test]
    fn the_changes_name_swaps_cast_orders_and_triggers_and_nothing_between_equals() {
        let cast = |names: &[&str]| json!({ "equipment": {}, "abilities": names.iter().map(|n| json!({ "hrid": format!("/abilities/{n}"), "level": 1, "triggers": [] })).collect::<Vec<_>>() });
        let labels = |a: &Value, b: &Value| changes_from(catalog(), a, b).unwrap().iter().map(|s| s["label"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let a = cast(&["insanity", "berserk", "precision", "puncture", "frenzy"]);
        assert!(labels(&a, &a).is_empty());
        assert_eq!(labels(&a, &cast(&["invincible", "berserk", "toughness", "puncture", "frenzy"])), ["Aura: Insanity → Invincible", "Ability: Precision → Toughness"]);
        assert_eq!(labels(&a, &cast(&["insanity", "precision", "berserk", "puncture", "frenzy"])), ["Cast order: Precision → Berserk → Puncture → Frenzy"]);
        assert_eq!(labels(&a, &cast(&["insanity", "berserk", "precision", "puncture"])), ["Ability: Frenzy → empty"]);
        let twice = cast(&["insanity", "berserk", "berserk", "puncture", "frenzy"]);
        assert_eq!(labels(&twice, &cast(&["insanity", "precision", "toughness", "puncture", "frenzy"])), ["Ability: Berserk → Precision", "Ability: Berserk → Toughness"]);
        let mut other = a.clone();
        let trigger = |condition: &str, comparator: &str, value: i32| json!({ "dependencyHrid": "/combat_trigger_dependencies/self", "conditionHrid": format!("/combat_trigger_conditions/{condition}"), "comparatorHrid": format!("/combat_trigger_comparators/{comparator}"), "value": value });
        other["abilities"][1]["triggers"] = json!([trigger("missing_hp", "greater_than_equal", 500), trigger("berserk", "is_inactive", 0)]);
        assert_eq!(labels(&a, &other), ["Ability: Berserk, other triggers: whenever ready → My Missing Hp >= 500 and My Berserk Is Inactive"]);
        let mut same = other.clone();
        same["abilities"][1]["triggers"][1].as_object_mut().unwrap().remove("value"); // not read by Is Inactive
        assert!(labels(&other, &same).is_empty());
    }
}
