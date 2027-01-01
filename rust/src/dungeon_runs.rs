//! A dungeon as a number of runs, and a planet zone as repeats: split across workers and batches, and merged back into one SimResult.
//!
//! A shard is the runs one worker owns; within it runs go in batches, so that no single simulation is asked for more than
//! `BATCH_BUDGET_HOURS` of worst-case simulated time. Shards are laid end to end on one clock: counts add, so a rate over the
//! merged `simulatedTime` is that of the whole, and timestamps move onto the clock.
//!
//! The engine does not simulate the few seconds between one run and the next: a run starts from a full reset, so the gap changes
//! only the clock. `add_run_idle_time` adds them once, to the final total; shards and batches stay raw.

use crate::api::{entries, num, number_or_zero, obj, to_number, truthy, Failure};
use crate::js;
use crate::roi::is_missing;
use serde_json::{json, Map, Value};

pub const ONE_HOUR_NS: f64 = 3600e9;
pub const DEFAULT_MAX_RUN_HOURS: f64 = 3.0;
pub const DEFAULT_DUNGEON_RUNS: f64 = 100.0;
pub const MAX_DUNGEON_RUNS: f64 = 10000.0;
pub const MIN_RUN_HOURS: f64 = 1.0;
pub const MAX_RUN_HOURS: f64 = 10.0;
pub const MIN_RUNS_PER_SHARD: f64 = 10.0;
pub const MAX_SHARDS: f64 = 16.0;
pub const DEFAULT_CONCURRENCY: f64 = 4.0;
pub const BATCH_BUDGET_HOURS: f64 = 100.0;
pub const MAX_ZONE_WORKERS: f64 = 64.0;
/// A planet zone's Duration field.
pub const MIN_DURATION_HOURS: f64 = 1.0;
pub const MAX_DURATION_HOURS: f64 = 1000.0;

/// `v` as a count of runs, or the RangeError that names `what`.
pub fn run_count(v: Option<&Value>, what: &str) -> Result<f64, Failure> {
    whole(v).ok_or_else(|| Failure::Range(format!("{what} must be a positive integer (got {})", js::to_text(v))))
}

/// A positive whole number, and not a string that holds one.
fn whole(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64).filter(|n| n.fract() == 0.0 && *n >= 1.0)
}

/// `total` as `count` near-equal whole numbers, the larger first.
fn even_split(total: f64, count: f64) -> Vec<f64> {
    let (base, extra) = ((total / count).floor(), total % count);
    (0..count as usize).map(|i| if (i as f64) < extra { base + 1.0 } else { base }).collect()
}

/// Runs per worker: at most one shard per core (`concurrency`), `MAX_SHARDS`, or one per `MIN_RUNS_PER_SHARD` runs.
pub fn plan_shards(total_runs: Option<&Value>, concurrency: Option<&Value>) -> Result<Vec<f64>, Failure> {
    let total = run_count(total_runs, "dungeon runs")?;
    let cores = if truthy(concurrency) { to_number(concurrency) } else { DEFAULT_CONCURRENCY };
    let count = [MAX_SHARDS, (total / MIN_RUNS_PER_SHARD).ceil(), total].into_iter().fold(cores, js::min);
    Ok(even_split(total, js::max(1.0, count)))
}

/// Runs per simulation within one shard.
pub fn plan_batches(total_runs: Option<&Value>, max_run_duration_ns: f64) -> Result<Vec<f64>, Failure> {
    let total = run_count(total_runs, "dungeon runs")?;
    let per_batch = js::max(1.0, (BATCH_BUDGET_HOURS / (max_run_duration_ns / ONE_HOUR_NS)).floor());
    let count = (total / per_batch).ceil();
    Ok(even_split(total, if count >= 1.0 { count } else { 1.0 }))
}

/// What was typed into a field, NaN when it is blank or no number.
fn typed(v: Option<&Value>) -> f64 {
    if is_missing(v) { f64::NAN } else { to_number(v) }
}

fn clamp(n: f64, low: f64, high: f64, otherwise: f64) -> f64 {
    if n.is_finite() { js::min(high, js::max(low, n)) } else { otherwise }
}

/// The Max run field in hours. Applied when the field loses focus and when a simulation starts, never on a keystroke: a
/// half-typed "2." must not be rewritten under the cursor.
pub fn clamp_run_hours(v: Option<&Value>) -> f64 {
    clamp(typed(v), MIN_RUN_HOURS, MAX_RUN_HOURS, DEFAULT_MAX_RUN_HOURS)
}

/// The Runs field.
pub fn clamp_run_count(v: Option<&Value>) -> f64 {
    clamp(js::round(typed(v)), 1.0, MAX_DUNGEON_RUNS, DEFAULT_DUNGEON_RUNS)
}

/// A planet zone's Workers field.
pub fn clamp_zone_workers(v: Option<&Value>) -> f64 {
    clamp(js::round(typed(v)), 1.0, MAX_ZONE_WORKERS, 1.0)
}

/// The Duration field, an imported file's and a restored session's: a file cannot ask for 1e9 hours, or for 0.
pub fn clamp_duration(v: Option<&Value>) -> f64 {
    clamp(to_number(v), MIN_DURATION_HOURS, MAX_DURATION_HOURS, MIN_DURATION_HOURS)
}

/// What a headless request simulates: `max_runs` runs of a dungeon, each failed if it goes on past `max_run_duration_ns`
/// (`DEFAULT_MAX_RUN_HOURS` when not given), or else `simulation_time_limit`. The fields are those of the engine's request.
pub fn run_limits(max_runs: Option<&Value>, max_run_duration_ns: Option<&Value>, simulation_time_limit: Option<&Value>) -> Result<Value, Failure> {
    let given = |v: Option<&Value>| v.is_some_and(|v| !v.is_null() && v != "@undefined");
    // A run with no positive limit simulates nothing, or never ends.
    let positive = |name: &str, v: Option<&Value>| Some(to_number(v)).filter(|n| *n > 0.0).ok_or_else(|| Failure::Range(format!("{name} must be greater than 0, got {}", js::to_text(v))));
    if !given(max_runs) {
        return Ok(json!({ "simulationTimeLimit": num(positive("simulationTimeLimit", simulation_time_limit)?) }));
    }
    let total = whole(max_runs).ok_or_else(|| Failure::Range(format!("maxRuns must be a positive integer, got {}", js::to_text(max_runs))))?;
    let duration = if given(max_run_duration_ns) { positive("maxRunDurationNs", max_run_duration_ns)? } else { DEFAULT_MAX_RUN_HOURS * ONE_HOUR_NS };
    Ok(json!({ "totalRuns": num(total), "runLimits": { "maxRunDurationNs": num(duration) } }))
}

// ---- merging

/// How each SimResult key combines across shards. A key not listed takes the first shard's value.
pub const MERGE_RULES: [(&str, &str); 49] = [
    ("simulatedTime", "sum"),
    ("encounters", "sum"),
    ("dungeonsCompleted", "sum"),
    ("dungeonsFailed", "sum"),
    ("dungeonsTimedOut", "sum"),
    ("labyAttemptCount", "sum"),
    ("deaths", "sumTree"),
    ("experienceGained", "sumTree"),
    ("attacks", "sumTree"),
    ("consumablesUsed", "sumTree"),
    ("hitpointsGained", "sumTree"),
    ("healingDone", "sumTree"),
    ("manapointsGained", "sumTree"),
    ("hitpointsSpent", "sumTree"),
    ("manaUsed", "sumTree"),
    ("maxWaveReached", "max"),
    ("maxEnrageStack", "max"),
    ("maxDungenonTime", "max"),
    ("minDungenonTime", "minNonZero"),
    ("playerRanOutOfMana", "or"),
    ("playerRanOutOfManaTime", "outOfManaClosed"),
    ("timeSpentAlive", "timeSpentAlive"),
    ("lastDungeonFinishTime", "lastOnClock"),
    ("lastEncounterFinishTime", "lastOnClock"),
    ("firstEncounterFinishTime", "firstOnClock"),
    ("labRoomOutcomes", "concatOnClock"),
    ("dungeonRunGapNs", "first"),
    ("zoneName", "first"),
    ("difficultyTier", "first"),
    ("labyrinthName", "first"),
    ("roomLevel", "first"),
    ("isDungeon", "first"),
    ("isLabyrinth", "first"),
    ("numberOfPlayers", "first"),
    ("dropRateMultiplier", "first"),
    ("rareFindMultiplier", "first"),
    ("combatDropQuantity", "first"),
    ("debuffOnLevelGap", "first"),
    ("bossSpawns", "first"),
    ("playerStats", "first"),
    ("monsterStats", "first"),
    ("trialTiersCleared", "first"),
    ("trialMaxTierCleared", "first"),
    ("trialCurrentTier", "first"),
    ("trialEndReason", "first"),
    ("trialEndTime", "first"),
    ("trialFinalTierHpRemovedFrac", "first"),
    ("trialTierTimes", "first"),
    ("trialPlayerDeaths", "first"),
];

/// One shard's value for the key being merged, the shard itself, and where it starts on the one clock.
struct Part<'a> {
    value: &'a Value,
    result: &'a Value,
    offset: f64,
}

/// Merge shard SimResults into one, laid end to end on one clock; a single one comes back as it is.
pub fn merge_sim_results(mut results: Vec<Value>) -> Result<Value, Failure> {
    if results.is_empty() {
        return Err(Failure::Error("mergeSimResults: nothing to merge".into()));
    }
    if results.iter().any(has_idle) {
        return Err(Failure::Error("mergeSimResults: an input already carries the idle between runs; add it once, after the last merge".into()));
    }
    if results.len() == 1 {
        return Ok(results.remove(0));
    }
    let mut clock = 0.0;
    let mut offsets = Vec::new();
    let mut keys: Vec<&String> = Vec::new();
    for result in &results {
        offsets.push(clock);
        clock += number_or_zero(result.get("simulatedTime"));
        for key in result.as_object().into_iter().flat_map(Map::keys) {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    // A key only some shards carry merges over those that have it, each at its own place on the clock.
    let merge = |key: &String| {
        let parts: Vec<Part> = results.iter().zip(&offsets).filter_map(|(result, &offset)| result.get(key).map(|value| Part { value, result, offset })).collect();
        (key.clone(), merge_key(key, &parts))
    };
    Ok(Value::Object(keys.into_iter().map(merge).collect()))
}

fn merge_key(key: &str, parts: &[Part]) -> Value {
    let numbers = || parts.iter().map(|p| number_or_zero(Some(p.value)));
    let on_clock = |found: Option<&Part>| num(found.map_or(0.0, |p| to_number(Some(p.value)) + p.offset));
    let finished = |p: &&Part| to_number(Some(p.value)) > 0.0;
    match MERGE_RULES.iter().find(|(k, _)| *k == key).map_or("first", |(_, rule)| rule) {
        "sum" => num(numbers().fold(0.0, |a, v| a + v)),
        "sumTree" => parts.iter().fold(json!({}), |a, p| sum_tree(Some(&a), p.value)),
        "max" => num(numbers().fold(f64::NEG_INFINITY, js::max)),
        "minNonZero" => num(numbers().filter(|v| *v > 0.0).reduce(js::min).unwrap_or(0.0)),
        "or" => {
            let mut any = Map::new();
            for (hrid, flag) in parts.iter().flat_map(|p| entries(Some(p.value))) {
                let before = any.get(hrid) == Some(&json!(true));
                any.insert(hrid.clone(), json!(before || truthy(Some(flag))));
            }
            js_object(any)
        }
        "outOfManaClosed" => out_of_mana_closed(parts),
        "timeSpentAlive" => time_spent_alive(parts),
        "lastOnClock" => on_clock(parts.iter().rfind(finished)),
        "firstOnClock" => on_clock(parts.iter().find(finished)),
        "concatOnClock" => {
            let moved = |p: &Part| {
                let offset = p.offset;
                p.value.as_array().cloned().unwrap_or_default().into_iter().map(move |timed| {
                    let mut timed = if timed.is_object() { timed } else { json!({}) };
                    for field in ["time", "startTime"] {
                        timed[field] = num(to_number(timed.get(field)) + offset);
                    }
                    timed
                })
            };
            parts.iter().flat_map(moved).collect()
        }
        _ => parts[0].value.clone(),
    }
}

/// Counts at the leaves add; a branch only one side has is that side's.
fn sum_tree(a: Option<&Value>, b: &Value) -> Value {
    let is_number = |v: &Value| v.is_number() || matches!(v.as_str(), Some("@NaN" | "@Infinity" | "@-Infinity" | "@-0"));
    if a.is_some_and(is_number) || is_number(b) {
        return num(number_or_zero(a) + number_or_zero(Some(b)));
    }
    let mut out = a.and_then(Value::as_object).cloned().unwrap_or_default();
    for (key, value) in entries(Some(b)) {
        let sum = sum_tree(out.get(key), value);
        out.insert(key.clone(), sum);
    }
    js_object(out)
}

/// The object with its keys in the order JS keeps them, integers first.
fn js_object(map: Map<String, Value>) -> Value {
    if map.keys().any(|k| js::is_array_index(k)) {
        entries(Some(&Value::Object(map))).into_iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    } else {
        Value::Object(map)
    }
}

/// A spell still open at a shard's end is closed there: the next shard starts with full mana.
fn out_of_mana_closed(parts: &[Part]) -> Value {
    let mut out: Vec<(&String, f64)> = Vec::new();
    for p in parts {
        for (hrid, spell) in entries(Some(p.value)) {
            let of = |key: &str| to_number(spell.get(key));
            let open = if truthy(spell.get("isOutOfMana")) { to_number(p.result.get("simulatedTime")) - of("startTimeForOutOfMana") } else { 0.0 };
            let i = out.iter().position(|(h, _)| *h == hrid).unwrap_or_else(|| {
                out.push((hrid, 0.0));
                out.len() - 1
            });
            out[i].1 = out[i].1 + of("totalTimeForOutOfMana") + open;
        }
    }
    js_object(out.into_iter().map(|(hrid, total)| (hrid.clone(), json!({ "isOutOfMana": false, "startTimeForOutOfMana": 0, "totalTimeForOutOfMana": num(total) }))).collect())
}

/// Time alive and count add by name; the latest shard says whether it is alive now, and since when.
fn time_spent_alive(parts: &[Part]) -> Value {
    let mut out: Vec<Value> = Vec::new();
    for p in parts {
        for e in p.value.as_array().into_iter().flatten() {
            let i = out.iter().position(|seen| seen["name"] == e["name"]);
            let sum = |key: &str| num(i.map_or(0.0, |i| number_or_zero(out[i].get(key))) + to_number(e.get(key)));
            let now = obj!({
                "name": e["name"].clone(),
                "timeSpentAlive": sum("timeSpentAlive"),
                "spawnedAt": num(to_number(e.get("spawnedAt")) + p.offset),
                "alive": e["alive"].clone(),
                "count": sum("count"),
            });
            match i {
                Some(i) => out[i] = now,
                None => out.push(now),
            }
        }
    }
    out.into()
}

fn has_idle(result: &Value) -> bool {
    result.get("dungeonIdleTime").is_some_and(|v| !v.is_null() && v != "@undefined")
}

/// Add the idle between runs to a merged run-mode result, once: `dungeonIdleTime`, and as much more `simulatedTime`.
///
/// N gaps for N runs, not N - 1: one run and its gap is the steady cycle, so N / (run times + N gaps) is the long-run throughput.
/// Each outcome has its own gap (`dungeonRunGapNs`), as the engine has a delay for each.
pub fn add_run_idle_time(mut result: Value) -> Result<Value, Failure> {
    if has_idle(&result) {
        return Err(Failure::Error("addRunIdleTime: the idle between runs is already added".into()));
    }
    let gap = |outcome: &str| result["dungeonRunGapNs"][outcome].as_f64();
    let (Some(completed), Some(failed)) = (gap("completed"), gap("failed")) else {
        return Err(Failure::Type("addRunIdleTime: not a run-mode result (no dungeonRunGapNs)".into()));
    };
    let idle = number_or_zero(result.get("dungeonsCompleted")) * completed + number_or_zero(result.get("dungeonsFailed")) * failed;
    result["dungeonIdleTime"] = num(idle);
    result["simulatedTime"] = num(to_number(result.get("simulatedTime")) + idle);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{data, dto_json};

    const HOUR: f64 = ONE_HOUR_NS;
    const SECOND: f64 = 1e9;
    const DEN: &str = "/actions/combat/chimerical_den";
    const PLANET: &str = "/actions/combat/smelly_planet";
    const MIXED_PARTY: [&str; 5] = ["tank", "healer", "melee", "ranged", "magic"];

    fn f(v: &Value) -> f64 {
        to_number(Some(v))
    }

    fn sum(all: impl IntoIterator<Item = f64>) -> f64 {
        all.into_iter().sum()
    }

    fn merge(results: &[&Value]) -> Value {
        merge_sim_results(results.iter().map(|r| (*r).clone()).collect()).unwrap()
    }

    fn is_range(e: Failure) -> bool {
        matches!(e, Failure::Range(_))
    }

    // dungeonRuns: a run defaults to 3 hours, within 1 to 10; clampRunHours puts what was typed into 1 to 10 hours, and a blank back to the default
    #[test]
    fn a_typed_run_length_is_one_to_ten_hours_or_the_default_three() {
        for (typed, want) in [(json!(0.5), 1.0), (json!("0.5"), 1.0), (json!(2.5), 2.5), (json!("7"), 7.0), (json!(11), 10.0), (json!(""), 3.0), (json!("-"), 3.0), (json!(null), 3.0), (json!("@undefined"), 3.0), (json!("@NaN"), 3.0)] {
            assert_eq!(clamp_run_hours(Some(&typed)), want, "{typed}");
        }
        assert_eq!(clamp_run_hours(None), DEFAULT_MAX_RUN_HOURS);
    }

    // dungeonRuns: clampRunCount puts what was typed into a whole number of runs from 1 to the maximum
    #[test]
    fn a_typed_run_count_is_whole_and_within_the_maximum() {
        for (typed, want) in [(json!(0), 1.0), (json!("25"), 25.0), (json!(12.6), 13.0), (json!(10001), 10000.0), (json!(""), 100.0), (json!(null), 100.0), (json!("@NaN"), 100.0)] {
            assert_eq!(clamp_run_count(Some(&typed)), want, "{typed}");
        }
        assert_eq!(clamp_run_count(None), DEFAULT_DUNGEON_RUNS);
    }

    // dungeonRuns: clampZoneWorkers gives a whole number from 1 to the maximum, blank to 1
    #[test]
    fn typed_zone_workers_are_whole_and_blank_is_one() {
        for (typed, want) in [(json!(""), 1.0), (json!("@undefined"), 1.0), (json!(0), 1.0), (json!("16"), 16.0), (json!(2.6), 3.0), (json!(1e6), MAX_ZONE_WORKERS)] {
            assert_eq!(clamp_zone_workers(Some(&typed)), want, "{typed}");
        }
    }

    // dungeonRuns: audit3-13: clampDuration keeps an imported or restored duration within 1..1000 h
    #[test]
    fn an_imported_duration_is_one_to_a_thousand_hours() {
        for (given, want) in [(json!(1e9), 1000.0), (json!(0), 1.0), (json!(-5), 1.0), (json!("@NaN"), 1.0), (json!(24), 24.0)] {
            assert_eq!(clamp_duration(Some(&given)), want, "{given}");
        }
    }

    // dungeonRuns: planShards splits runs evenly, larger shards first, and always sums
    #[test]
    fn shards_are_even_and_sum_to_the_runs() {
        let plan = |runs: u32, cores: Value| plan_shards(Some(&json!(runs)), Some(&cores)).unwrap();
        assert_eq!(plan(100, json!(8)), [13.0, 13.0, 13.0, 13.0, 12.0, 12.0, 12.0, 12.0]);
        assert_eq!(plan(100, json!(32)), [10.0; 10]);
        assert_eq!(plan(1, json!(8)), [1.0]);
        assert_eq!(plan(5, json!(8)), [5.0]);
        assert_eq!(plan(25, json!(8)), [9.0, 8.0, 8.0]);
        for (runs, cores, shards) in [(1000, json!(32), 16), (100, json!("@undefined"), 4)] {
            let split = plan(runs, cores);
            assert_eq!((split.len(), sum(split)), (shards, f64::from(runs)));
        }
    }

    // dungeonRuns: planShards refuses a run count that is not a positive integer
    #[test]
    fn a_run_count_is_a_positive_integer() {
        for bad in [json!(0), json!("@NaN"), json!(2.5), json!("5"), json!(null)] {
            assert!(is_range(plan_shards(Some(&bad), Some(&json!(8))).unwrap_err()), "{bad}");
        }
    }

    // dungeonRuns: planBatches keeps each batch within the simulated-time budget
    #[test]
    fn a_batch_keeps_to_the_simulated_time_budget() {
        let plan = |runs: u32, hours: f64| plan_batches(Some(&json!(runs)), hours * HOUR).unwrap();
        assert_eq!(plan(10, 3.0), [10.0]);
        assert_eq!(plan(100, 3.0), [25.0; 4]);
        assert_eq!(plan(5, 40.0), [2.0, 2.0, 1.0]);
        assert_eq!(plan(3, 150.0), [1.0; 3]);
    }

    fn shard_a() -> Value {
        json!({
            "simulatedTime": 100, "encounters": 10, "dungeonsCompleted": 2, "dungeonsFailed": 1, "dungeonsTimedOut": 1,
            "deaths": { "player1": 1, "boss": 2 },
            "experienceGained": { "player1": { "melee": 10, "stamina": 5 } },
            "attacks": { "player1": { "boss": { "/abilities/a": { "hit": 3, "miss": 1 } } } },
            "consumablesUsed": { "player1": { "food": 2 } }, "manaUsed": { "player1": 7 },
            "maxWaveReached": 50, "maxEnrageStack": 1, "maxDungenonTime": 40, "minDungenonTime": 30,
            "playerRanOutOfMana": { "player1": false, "player2": true },
            "playerRanOutOfManaTime": { "player1": { "isOutOfMana": true, "startTimeForOutOfMana": 90, "totalTimeForOutOfMana": 5 } },
            "timeSpentAlive": [
                { "name": "#1", "timeSpentAlive": 20, "spawnedAt": 60, "alive": false, "count": 2 },
                { "name": "boss", "timeSpentAlive": 8, "spawnedAt": 50, "alive": true, "count": 1 },
            ],
            "lastDungeonFinishTime": 80, "lastEncounterFinishTime": 95, "firstEncounterFinishTime": 4,
            "labRoomOutcomes": [{ "outcome": "death", "time": 70, "startTime": 60 }],
            "zoneName": DEN, "bossSpawns": ["#50,boss"],
        })
    }

    fn shard_b() -> Value {
        json!({
            "simulatedTime": 50, "encounters": 4, "dungeonsCompleted": 1, "dungeonsFailed": 0, "dungeonsTimedOut": 0,
            "deaths": { "boss": 1, "adds": 3 },
            "experienceGained": { "player1": { "melee": 4, "attack": 1 } },
            "attacks": { "player1": { "boss": { "/abilities/a": { "hit": 2 }, "/abilities/b": { "crit": 1 } } } },
            "consumablesUsed": {}, "manaUsed": { "player1": 3 },
            "maxWaveReached": 50, "maxEnrageStack": 3, "maxDungenonTime": 35, "minDungenonTime": 0,
            "playerRanOutOfMana": { "player1": true, "player2": false },
            "playerRanOutOfManaTime": { "player1": { "isOutOfMana": false, "startTimeForOutOfMana": 0, "totalTimeForOutOfMana": 2 } },
            "timeSpentAlive": [
                { "name": "boss", "timeSpentAlive": 6, "spawnedAt": 30, "alive": false, "count": 1 },
                { "name": "#1", "timeSpentAlive": 10, "spawnedAt": 5, "alive": true, "count": 1 },
                { "name": "adds", "timeSpentAlive": 3, "spawnedAt": 10, "alive": false, "count": 3 },
            ],
            "lastDungeonFinishTime": 0, "lastEncounterFinishTime": 45, "firstEncounterFinishTime": 2,
            "labRoomOutcomes": [{ "outcome": "win", "time": 20, "startTime": 10 }],
            "zoneName": DEN, "bossSpawns": ["#50,boss"],
        })
    }

    /// Equal as JS values: serde_json keeps 3 and 3.0 apart.
    fn same(got: &Value, want: &Value) -> bool {
        match (got, want) {
            (Value::Object(g), Value::Object(w)) => g.len() == w.len() && w.iter().all(|(k, w)| g.get(k).is_some_and(|g| same(g, w))),
            (Value::Array(g), Value::Array(w)) => g.len() == w.len() && g.iter().zip(w).all(|(g, w)| same(g, w)),
            (Value::Number(_), Value::Number(_)) => got.as_f64() == want.as_f64(),
            _ => got == want,
        }
    }

    // dungeonRuns: mergeSimResults adds counts and trees, and takes extremes; mergeSimResults closes an open out-of-mana spell at its shard end;
    // mergeSimResults sums time alive by name and puts later shards on one clock
    #[test]
    fn two_shards_read_as_one_run() {
        let m = merge(&[&shard_a(), &shard_b()]);
        for (key, want) in json!({
            "simulatedTime": 150, "encounters": 14, "dungeonsCompleted": 3, "dungeonsFailed": 1, "dungeonsTimedOut": 1,
            "deaths": { "player1": 1, "boss": 3, "adds": 3 },
            "experienceGained": { "player1": { "melee": 14, "stamina": 5, "attack": 1 } },
            "attacks": { "player1": { "boss": { "/abilities/a": { "hit": 5, "miss": 1 }, "/abilities/b": { "crit": 1 } } } },
            "consumablesUsed": { "player1": { "food": 2 } }, "manaUsed": { "player1": 10 },
            "maxWaveReached": 50, "maxEnrageStack": 3, "maxDungenonTime": 40, "minDungenonTime": 30,
            "playerRanOutOfMana": { "player1": true, "player2": true },
            // A: 5 closed, and 100 - 90 still open at its end; B: 2.
            "playerRanOutOfManaTime": { "player1": { "isOutOfMana": false, "startTimeForOutOfMana": 0, "totalTimeForOutOfMana": 17 } },
            "timeSpentAlive": [
                { "name": "#1", "timeSpentAlive": 30, "spawnedAt": 105, "alive": true, "count": 3 },
                { "name": "boss", "timeSpentAlive": 14, "spawnedAt": 130, "alive": false, "count": 2 },
                { "name": "adds", "timeSpentAlive": 3, "spawnedAt": 110, "alive": false, "count": 3 },
            ],
            "lastDungeonFinishTime": 80, "lastEncounterFinishTime": 145, "firstEncounterFinishTime": 4, // B never finished a dungeon
            "labRoomOutcomes": [{ "outcome": "death", "time": 70, "startTime": 60 }, { "outcome": "win", "time": 120, "startTime": 110 }],
            "zoneName": DEN, "bossSpawns": ["#50,boss"],
        })
        .as_object()
        .unwrap()
        {
            assert!(same(&m[key], want), "{key}: {}", m[key]);
        }
    }

    // dungeonRuns: mergeSimResults offsets labyrinth outcomes onto the clock
    #[test]
    fn labyrinth_outcomes_move_onto_the_clock() {
        let m = merge(&[
            &json!({ "simulatedTime": 10, "labRoomOutcomes": [{ "outcome": "win", "monsterHpPct": 0, "time": 5, "startTime": 1 }] }),
            &json!({ "simulatedTime": 10, "labRoomOutcomes": [{ "outcome": "timeout", "monsterHpPct": 40, "time": 8, "startTime": 2 }] }),
        ]);
        assert!(same(&m["labRoomOutcomes"][1], &json!({ "outcome": "timeout", "monsterHpPct": 40, "time": 18, "startTime": 12 })), "{m}");
    }

    // dungeonRuns: mergeSimResults omits dungeonsTimedOut when no input has it; mergeSimResults hands a single result back unchanged and refuses none
    #[test]
    fn a_merge_adds_no_key_and_one_result_is_itself() {
        let untimed = |mut shard: Value| {
            shard.as_object_mut().unwrap().shift_remove("dungeonsTimedOut");
            shard
        };
        assert!(merge(&[&untimed(shard_a()), &untimed(shard_b())]).get("dungeonsTimedOut").is_none());
        assert_eq!(merge(&[&shard_a()]), shard_a());
        assert!(merge_sim_results(Vec::new()).is_err());
    }

    // dungeonRuns: merged per-hour rates equal the rates of the concatenated totals
    #[test]
    fn a_merged_rate_is_the_rate_of_the_whole() {
        let m = merge(&[&shard_a(), &shard_b()]);
        assert_eq!(f(&m["dungeonsCompleted"]) / f(&m["simulatedTime"]), 3.0 / 150.0);
        assert_eq!(f(&m["experienceGained"]["player1"]["melee"]) / f(&m["simulatedTime"]), 14.0 / 150.0);
        assert_eq!(f(&m["deaths"]["boss"]) / f(&m["simulatedTime"]), 3.0 / 150.0);
        assert_eq!(f(&m["simulatedTime"]) / runs(&m), 150.0 / 4.0);
    }

    // dungeonRuns: every merge rule names a known strategy
    #[test]
    fn every_merge_rule_is_one_merge_key_knows() {
        let known = ["sum", "sumTree", "max", "minNonZero", "or", "outOfManaClosed", "timeSpentAlive", "lastOnClock", "firstOnClock", "concatOnClock", "first"];
        for (key, rule) in MERGE_RULES {
            assert!(known.contains(&rule), "{key}: {rule}");
        }
    }

    /// One engine-shaped result per run, as a shard of one run returns it.
    fn per_run_results() -> Vec<Value> {
        let shard = |(i, won): (usize, bool)| json!({ "simulatedTime": 1000e9 + i as f64 * 17e9, "dungeonsCompleted": u8::from(won), "dungeonsFailed": u8::from(!won), "dungeonRunGapNs": { "completed": 3e9, "failed": 3e9 } });
        [true, true, false, true, false, false, true].into_iter().enumerate().map(shard).collect()
    }

    // dungeonRuns: addRunIdleTime adds one gap per run, by outcome, and records it
    #[test]
    fn each_run_idles_by_its_outcome() {
        let r = add_run_idle_time(json!({ "simulatedTime": 100e9, "dungeonsCompleted": 3, "dungeonsFailed": 2, "dungeonRunGapNs": { "completed": 3e9, "failed": 5e9 } })).unwrap();
        assert_eq!((f(&r["dungeonIdleTime"]), f(&r["simulatedTime"])), (19e9, 119e9));
    }

    // dungeonRuns: addRunIdleTime refuses to be applied twice, or to a result without the gap; mergeSimResults refuses a result that already carries the idle
    #[test]
    fn the_idle_is_added_once() {
        let idle = add_run_idle_time(per_run_results().remove(0)).unwrap();
        assert!(matches!(add_run_idle_time(idle.clone()), Err(Failure::Error(m)) if m.contains("already")));
        assert!(matches!(add_run_idle_time(json!({ "simulatedTime": 10, "dungeonsCompleted": 1 })), Err(Failure::Type(_))));
        assert!(matches!(merge_sim_results(vec![idle, per_run_results().remove(1)]), Err(Failure::Error(m)) if m.contains("idle")));
    }

    // dungeonRuns: the idle total does not depend on how the runs were split
    #[test]
    fn the_split_does_not_change_the_idle() {
        let split = |k: usize| {
            let shards = (0..k).map(|shard| merge_sim_results(per_run_results().into_iter().skip(shard).step_by(k).collect()).unwrap());
            add_run_idle_time(merge_sim_results(shards.collect()).unwrap()).unwrap()
        };
        let total = sum(per_run_results().iter().map(|r| f(&r["simulatedTime"]))) + 21e9;
        for k in [1, 2, 4, 7] {
            assert_eq!((f(&split(k)["dungeonIdleTime"]), f(&split(k)["simulatedTime"])), (21e9, total), "{k} shards");
        }
    }

    // ---- the engine's run mode, on the seeds and numbers of dungeonRunMode.test.mjs (JavaScript, at 9cfb93a)

    fn runs(r: &Value) -> f64 {
        f(&r["dungeonsCompleted"]) + f(&r["dungeonsFailed"])
    }

    /// The reply to a zone request with `more` in it, and the progress it reported.
    fn reply(seed: u32, builds: &[&str], level: f64, zone: &str, more: Value) -> (Value, Vec<f64>) {
        let dto = |(build, i): (&&str, u32)| {
            if *build != "bare" {
                return dto_json(build, level, i);
            }
            let mut dto = dto_json("melee", level, i);
            dto.as_object_mut().unwrap().extend(json!({ "equipment": {}, "food": [], "drinks": [], "abilities": [], "houseRooms": {}, "achievements": {} }).as_object().unwrap().clone());
            dto
        };
        let players: Vec<Value> = builds.iter().zip(1..).map(dto).collect();
        let mut request = json!({ "kind": "zone", "players": players, "zone": { "zoneHrid": zone, "difficultyTier": 0 }, "rngState": seed });
        request.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let mut seen = Vec::new();
        let reply = crate::run(data(), &request.to_string(), Some(&mut |p| seen.push(p)));
        (serde_json::from_str(&reply).unwrap(), seen)
    }

    fn ran(seed: u32, builds: &[&str], level: f64, zone: &str, more: Value) -> Value {
        let mut reply = reply(seed, builds, level, zone, more).0;
        assert_eq!(reply["ok"], true, "{reply}");
        reply["simResult"].take()
    }

    fn limits(runs: u32, duration: f64) -> Value {
        json!({ "runLimits": { "maxRuns": runs, "maxRunDurationNs": duration } })
    }

    fn total(runs: u32, duration: f64) -> Value {
        json!({ "totalRuns": runs, "runLimits": { "maxRunDurationNs": duration } })
    }

    // dungeonRunMode: E1 a strong solo stops after exactly N runs, none timed out; F4 nothing of run N+1 happens: no time after the last run
    #[test]
    fn e1_f4_a_strong_solo_stops_at_its_last_boss_kill() {
        let r = ran(1, &["melee"], 600.0, DEN, limits(3, 3.0 * HOUR));
        assert_eq!((f(&r["dungeonsCompleted"]), f(&r["dungeonsFailed"]), f(&r["dungeonsTimedOut"])), (3.0, 0.0, 0.0));
        assert!(f(&r["simulatedTime"]) < 9.0 * HOUR);
        let first = r["timeSpentAlive"].as_array().unwrap().iter().find(|e| e["name"] == "#1").unwrap();
        assert_eq!(f(&first["count"]), 3.0);
        assert_eq!(f(&r["simulatedTime"]), f(&r["lastDungeonFinishTime"]));
    }

    // dungeonRunMode: E2 a run still going when its time runs out fails and is counted as timed out;
    // F6 timed-out runs: the engine clock is the runs alone, runSimulation adds one gap per run
    #[test]
    fn e2_f6_a_run_out_of_time_fails_and_only_the_total_idles() {
        let r = ran(1, &["melee"], 600.0, DEN, limits(3, 60.0 * SECOND));
        assert_eq!((f(&r["dungeonsCompleted"]), f(&r["dungeonsFailed"]), f(&r["dungeonsTimedOut"])), (0.0, 3.0, 3.0));
        assert_eq!(f(&r["simulatedTime"]), 180.0 * SECOND);
        let whole = ran(1, &["melee"], 600.0, DEN, total(3, 60.0 * SECOND));
        let gap = f(&whole["dungeonRunGapNs"]["failed"]);
        assert_eq!((f(&whole["dungeonIdleTime"]), f(&whole["simulatedTime"])), (3.0 * gap, 3.0 * (60.0 * SECOND + gap)));
    }

    // dungeonRunMode: E3 a party that wipes fails its runs without timing out
    #[test]
    fn e3_a_wipe_is_a_failure_not_a_timeout() {
        let r = ran(1, &["bare"], 10.0, DEN, limits(4, 3.0 * HOUR));
        assert_eq!((f(&r["dungeonsCompleted"]), f(&r["dungeonsFailed"]), f(&r["dungeonsTimedOut"])), (0.0, 4.0, 0.0));
    }

    // dungeonRunMode: E4 the default hour-based path assigns no run-mode key; F5 the engine carries the idle-gap constants in run mode only
    #[test]
    fn e4_f5_only_run_mode_has_its_keys_and_the_engine_never_idles() {
        let by_hours = ran(1, &["melee"], 600.0, DEN, json!({ "simulationTimeLimit": 0.5 * HOUR }));
        assert!(by_hours.get("dungeonsTimedOut").is_none() && by_hours.get("dungeonRunGapNs").is_none());
        let by_runs = ran(1, &["melee"], 600.0, DEN, limits(1, 3.0 * HOUR));
        assert!(f(&by_runs["dungeonRunGapNs"]["completed"]) > 0.0 && f(&by_runs["dungeonRunGapNs"]["failed"]) > 0.0);
        assert!(by_runs.get("dungeonIdleTime").is_none());
    }

    // dungeonRunMode: E6 run limits are refused outside a dungeon or when malformed
    #[test]
    fn e6_bad_run_limits_are_range_errors() {
        let refused = |zone: &str, more: Value| reply(1, &["melee"], 600.0, zone, more).0["errorKind"] == "RangeError";
        assert!(refused("/actions/combat/aqua_planet", limits(2, HOUR)));
        assert!(refused("/actions/combat/aqua_planet", total(2, HOUR)));
        for (runs, duration) in [(json!(0), json!(HOUR)), (json!(1.5), json!(HOUR)), (json!(2), json!(0)), (json!(2), json!(null))] {
            assert!(refused(DEN, json!({ "runLimits": { "maxRuns": runs, "maxRunDurationNs": duration } })), "{runs} {duration}");
            assert!(refused(DEN, json!({ "totalRuns": runs, "runLimits": { "maxRunDurationNs": duration } })), "total {runs} {duration}");
        }
        assert!(refused(DEN, json!({ "runLimits": { "maxRunDurationNs": HOUR } })), "no count");
    }

    // dungeonRunMode: audit3-j: runSimulation refuses a non-positive time limit or run duration
    #[test]
    fn a_run_with_no_positive_limit_is_refused() {
        let refused = |runs: Value, duration: Value, limit: Value| matches!(run_limits(Some(&runs), Some(&duration), Some(&limit)), Err(Failure::Range(_)));
        for limit in [json!(0), json!(-1), json!("@undefined"), json!("@NaN")] {
            assert!(refused(Value::Null, Value::Null, limit.clone()), "{limit}");
        }
        assert!(refused(json!(1), json!(0), Value::Null) && refused(json!(1), json!(-5), Value::Null) && refused(json!(0), Value::Null, Value::Null));
        assert!(run_limits(None, None, None).is_err() && !refused(json!(1), Value::Null, Value::Null) && !refused(Value::Null, Value::Null, json!(1)));
    }

    fn climbs(seen: &[f64]) -> bool {
        !seen.is_empty() && seen.iter().all(|p| (0.0..=1.0).contains(p)) && seen.windows(2).all(|w| w[0] <= w[1])
    }

    // dungeonRunMode: E7 run-mode progress counts runs, stays in [0, 1] and never goes back
    #[test]
    fn e7_progress_never_goes_back() {
        assert!(climbs(&reply(2, &["melee"], 600.0, DEN, limits(4, 3.0 * HOUR)).1));
        let seen = reply(3, &["melee"], 600.0, DEN, total(5, 40.0 * HOUR)).1;
        assert!(climbs(&seen) && seen.last() == Some(&1.0), "{seen:?}");
    }

    // dungeonRunMode: E8 runSimulation runs long-limit runs in batches and reports progress to 1 (its engine half);
    // dungeonRuns: runDungeonRunsSerial runs the planned batches, reports progress, and merges (headless)
    #[test]
    fn e8_batches_are_the_same_runs_on_one_random_stream() {
        let (reply_whole, _) = reply(3, &["melee"], 600.0, DEN, total(5, 40.0 * HOUR));
        let (mut state, mut batches) = (3, Vec::new());
        for n in [2, 2, 1] {
            let mut one = reply(state, &["melee"], 600.0, DEN, limits(n, 40.0 * HOUR)).0;
            state = one["rngState"].as_u64().unwrap() as u32;
            batches.push(one["simResult"].take());
        }
        assert_eq!(reply_whole["simResult"], add_run_idle_time(merge_sim_results(batches).unwrap()).unwrap());
        assert_eq!(reply_whole["rngState"], state);
        assert_eq!((runs(&reply_whole["simResult"]), f(&reply_whole["simResult"]["dungeonsTimedOut"])), (5.0, 0.0));
    }

    // dungeonRunMode: E9 a single batch through runSimulation is the engine run, bit for bit
    #[test]
    fn e9_a_single_batch_is_the_engine_run() {
        let direct = ran(4, &["melee"], 600.0, DEN, limits(3, 3.0 * HOUR));
        assert_eq!(ran(4, &["melee"], 600.0, DEN, total(3, 3.0 * HOUR)), add_run_idle_time(direct).unwrap());
    }

    /// Every count in a tree, but for the `skip` branches.
    fn leaves(tree: &Value, skip: &str) -> f64 {
        entries(Some(tree)).into_iter().filter(|(k, _)| skip.is_empty() || !k.starts_with(skip)).map(|(_, v)| if v.is_object() { leaves(v, "") } else { f(v) }).sum()
    }

    // dungeonRunMode: E10 twenty runs in one call and as four merged shards agree on the rates
    #[test]
    fn e10_a_whole_and_its_shards_agree() {
        let whole = ran(10, &MIXED_PARTY, 600.0, DEN, total(20, 3.0 * HOUR));
        let shards = (100..104).map(|seed| ran(seed, &MIXED_PARTY, 600.0, DEN, limits(5, 3.0 * HOUR))).collect();
        let merged = add_run_idle_time(merge_sim_results(shards).unwrap()).unwrap();
        assert_eq!((runs(&whole), runs(&merged)), (20.0, 20.0));
        let per_hour = |r: &Value, n: f64| n / (f(&r["simulatedTime"]) / HOUR);
        // Measured under three seed sets: within 0.7%. 3% leaves room for the dice, not for a per-batch cost.
        for (what, of) in [
            ("run time", &(|r: &Value| f(&r["simulatedTime"]) / runs(r)) as &dyn Fn(&Value) -> f64),
            ("XP/h", &|r| per_hour(r, leaves(&r["experienceGained"], ""))),
            ("monster deaths/h", &|r| per_hour(r, leaves(&r["deaths"], "player"))),
            ("consumables per run", &|r| leaves(&r["consumablesUsed"], "") / runs(r)),
        ] {
            let (a, b) = (of(&whole), of(&merged));
            assert!((a - b).abs() <= 0.03 * a.max(b) && a > 0.0, "{what}: {a} vs {b}");
        }
    }

    // dungeonRunMode: E11 every key of a run-mode SimResult has a merge rule; Z1 two planet runs merge into one result over their summed time, every key ruled;
    // dungeonRuns: audit2-13: every field of a real dungeon result has a merge rule
    #[test]
    fn e11_z1_every_field_of_a_real_result_has_a_rule() {
        let unruled = |r: &Value| r.as_object().unwrap().keys().filter(|k| !MERGE_RULES.iter().any(|(key, _)| key == k)).cloned().collect::<Vec<_>>();
        assert_eq!(unruled(&ran(5, &["melee"], 600.0, DEN, limits(2, 3.0 * HOUR))), Vec::<String>::new());
        assert_eq!(unruled(&ran(5, &["melee"], 150.0, DEN, total(2, HOUR))), ["dungeonIdleTime"]); // added after the merge
        let planet = |seed| ran(seed, &["melee"], 100.0, PLANET, json!({ "simulationTimeLimit": HOUR }));
        let (a, b) = (planet(11), planet(12));
        assert_eq!(unruled(&a), Vec::<String>::new());
        let (m, xp) = (merge(&[&a, &b]), |r: &Value| f(&r["experienceGained"]["player1"]["melee"]));
        for key in ["simulatedTime", "encounters"] {
            assert_eq!(f(&m[key]), f(&a[key]) + f(&b[key]), "{key}");
        }
        assert!(f(&a["encounters"]) > 0.0 && xp(&a) > 0.0 && xp(&b) > 0.0);
        assert_eq!(xp(&m), xp(&a) + xp(&b));
        assert!(m.get("dungeonIdleTime").is_none());
    }
}
