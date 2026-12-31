//! What one simulated candidate is worth, and which of several is best. A SimResult holds counts and histograms and no rates.
//!
//! The objective is a rate per hour (or a labyrinth's completion chance). Candidates that tie on it, within an epsilon:
//!   1. fewer player deaths per hour: a build that dies is not really faster;
//!   2. fewer consumables per hour, which an unpriced objective cannot see;
//!   3. fewer trigger conditions: given equal performance, the simpler set-up;
//!   4. fewer thresholds changed from the incumbent. Early stages run at low fidelity, where most values tie; without this the
//!      optimiser advised "change this threshold from 1 to 45" about two values it had measured as identical;
//!   5. the raw objective, then the id, so that the output is deterministic.

use crate::api::{entries, num, number_map, number_or_zero, truthy};
use crate::catalog::Catalog;
use crate::{api::Failure, costs, js, trial_stats};
use serde_json::{json, Map, Value};

pub const ONE_HOUR_NS: f64 = 3600e9;

/// Floor of the relative epsilon inside which two objective values tie, and the epsilon when noise calibration is off.
///
/// Measured run-to-run standard deviation of encounters per hour, twelve seeds per cell:
///
///   zone                  6h       12h      24h
///   fly (trivial)         0.115%   0.101%   0.077%
///   chimerical_den        1.139%   0.483%   0.356%
///   enchanted_fortress    5.730%   3.665%   2.942%
///
/// so on a hard zone the noise is up to 57 times this. The working epsilon comes from measured noise: [`noise_aware_epsilons`].
pub const DEFAULT_RANK_EPSILON: f64 = 0.001;
/// Floor of the insensitivity band's epsilon.
pub const DEFAULT_INSENSITIVITY_EPSILON: f64 = 0.005;
/// Ceiling of a derived epsilon. Past it everything ties and the search only ever keeps the incumbent.
pub const MAX_DERIVED_EPSILON: f64 = 0.25;
/// A difference between two single samples has standard deviation sqrt(2) sigma; anything inside that is a tie.
pub const RANK_SIGMA_MULTIPLIER: f64 = 1.5;
/// "These are interchangeable" is a wider claim: about 2 sigma of a difference.
pub const INSENSITIVITY_SIGMA_MULTIPLIER: f64 = 3.0;

/// Metrics shown for a zone run, in order.
pub const REPORTED_METRICS: [&str; 9] = [
    "effectiveEncountersPerHour", "encountersPerHour", "consumableSecondsPerHour", "consumablesPerHour", "enemyKillsPerHour",
    "experiencePerHour", "damagePerSecond", "deathsPerHour", "outOfManaSecondsPerHour",
];
/// For a labyrinth run. There are no consumables there, and its encounters are clears, not comparable with a zone's.
pub const LABYRINTH_REPORTED_METRICS: [&str; 8] = [
    "clearRatePercent", "clearsPerHour", "timeoutsPerHour", "roomDeathsPerHour", "attemptsPerHour", "experiencePerHour", "damagePerSecond",
    "outOfManaSecondsPerHour",
];
/// For a dungeon run: completed runs in place of encounters, which are waves there.
pub const DUNGEON_REPORTED_METRICS: [&str; 10] = [
    "effectiveCompletionsPerHour", "completionsPerHour", "dungeonFailuresPerHour", "consumableSecondsPerHour", "consumablesPerHour",
    "enemyKillsPerHour", "experiencePerHour", "damagePerSecond", "deathsPerHour", "outOfManaSecondsPerHour",
];
/// The metrics that may be an objective: the ranking maximises, and higher is better on each. An allowlist, so that a new metric is
/// refused until someone decides its direction here.
pub const OBJECTIVE_METRICS: [&str; 9] = [
    "effectiveEncountersPerHour", "encountersPerHour", "enemyKillsPerHour", "experiencePerHour", "damagePerSecond",
    "effectiveCompletionsPerHour", "completionsPerHour", "clearRatePercent", "clearsPerHour",
];
/// The dungeon objectives, which can fall below one an hour ([`rank_order`]'s scale floor).
pub const COMPLETION_OBJECTIVES: [&str; 2] = ["completionsPerHour", "effectiveCompletionsPerHour"];
/// The objectives on the real clock: the ones a consumable's price, or its absence, moves.
pub const COSTED_OBJECTIVES: [&str; 2] = ["effectiveEncountersPerHour", "effectiveCompletionsPerHour"];

/// Every metric any kind of run can have. The drop-credit pair is in no display list: a run has it only with the credit on.
pub fn all_reported_metrics() -> Vec<&'static str> {
    let mut all = Vec::new();
    for key in LABYRINTH_REPORTED_METRICS.iter().chain(&REPORTED_METRICS).chain(&DUNGEON_REPORTED_METRICS).chain(&["dropCreditSecondsPerHour", "netConsumableSecondsPerHour"]) {
        if !all.contains(key) {
            all.push(*key);
        }
    }
    all
}

/// Which list a target calls for.
pub fn reported_metrics(labyrinth: bool, dungeon: bool) -> &'static [&'static str] {
    match (labyrinth, dungeon) {
        (true, _) => &LABYRINTH_REPORTED_METRICS,
        (_, true) => &DUNGEON_REPORTED_METRICS,
        _ => &REPORTED_METRICS,
    }
}

/// What to rank on. A zone and a dungeon on the real clock when the food can be priced, else on the raw rate, which cannot see the
/// food bill; a dungeon always on completed runs, since a build can clear waves faster while finishing fewer runs. A labyrinth on
/// the completion chance, the number the game shows and torches are spent against.
pub fn default_objective(costs_known: bool, labyrinth: bool, dungeon: bool) -> &'static str {
    match (labyrinth, dungeon, costs_known) {
        (true, ..) => "clearRatePercent",
        (_, true, true) => "effectiveCompletionsPerHour",
        (_, true, false) => "completionsPerHour",
        (_, _, true) => "effectiveEncountersPerHour",
        _ => "encountersPerHour",
    }
}

/// The bill is known, so the objective is on the real clock, with either table.
pub fn costs_known(consumable_costs: &Value, drop_credit_costs: &Value) -> bool {
    truthy(Some(consumable_costs)) || truthy(Some(drop_credit_costs))
}

/// The objective is pinned against a limit, so that every candidate ties: "ceiling" or "floor", which want opposite advice.
///
/// A clear rate is bounded at both ends. Measured, a level-146 magic build against the cyclops: 100% up to room level 140, 97.3% at
/// 200, 4.5% at 260, 0% at 300. A completion rate has only a floor: a party that never finishes a run. The measurement worked; it
/// says that this is not what limits the build (or that nothing will rescue it), which is not the same as inconclusive.
pub fn objective_saturation(objective: &str, baseline: f64) -> Option<&'static str> {
    let floor = baseline <= 1e-9;
    if !baseline.is_finite() {
        None
    } else if COMPLETION_OBJECTIVES.contains(&objective) {
        floor.then_some("floor")
    } else if objective != "clearRatePercent" {
        None
    } else if baseline >= 100.0 - 1e-9 {
        Some("ceiling")
    } else {
        floor.then_some("floor")
    }
}

/// The metrics of a run. Costs are `{ item: seconds of production each }`, or null for unknown; drop credit is opt-in, by its table.
///
/// Time is the unit of the whole trade: combat earns encounters, production buys the food that sustains it. Without costs the search
/// is biased: driving a `missing_hp >= N` food threshold from 400 to 1 bought 0.35% more encounters at 44 to 55 donuts an hour.
/// The effective rates are per hour of combat plus production, and equal the raw ones when nothing is owed.
pub fn score_sim_result(sim: &Value, catalog: &Catalog, consumable_costs: &Value, drop_credit_costs: &Value) -> Result<Map<String, Value>, Failure> {
    let of = |key: &str| sim.get(key).unwrap_or(&Value::Null);
    let number = |key: &str| number_or_zero(sim.get(key));
    let all = |key: &str| entries(sim.get(key));
    let hours = number("simulatedTime") / ONE_HOUR_NS;
    let seconds = number("simulatedTime") / 1e9;
    let per_hour = |x: f64| if hours > 0.0 { x / hours } else { 0.0 };

    // manaUsed has every player, one who did nothing too.
    let players: Vec<String> = all("manaUsed").into_iter().map(|(hrid, _)| hrid.clone()).collect();
    let (mut player_deaths, mut enemy_deaths) = (0.0, 0.0);
    for (hrid, count) in all("deaths") {
        *(if players.contains(hrid) { &mut player_deaths } else { &mut enemy_deaths }) += number_or_zero(Some(count));
    }
    let experience = all("experienceGained").into_iter().flat_map(|(_, skills)| entries(Some(skills))).fold(0.0, |sum, (_, xp)| sum + number_or_zero(Some(xp)));
    let party: Vec<&str> = players.iter().map(String::as_str).collect();
    let damage = party.iter().fold(0.0, |sum, player| sum + trial_stats::sum_damage_to_enemies(of("attacks"), player, &party));

    let credited = truthy(Some(drop_credit_costs));
    let monsters = if credited { Some(catalog.get("combatMonsterDetailMap")?) } else { None };
    let bill = costs::party_bill(of("consumablesUsed"), consumable_costs, monsters.as_ref().map(|monsters| (sim, &**monsters, drop_credit_costs)), &players, hours);
    let encounters_per_hour = per_hour(number("encounters"));

    // Running dry is invisible in encounters per hour until it is severe, and is what a badly set mana threshold does.
    let out_of_mana = all("playerRanOutOfManaTime").into_iter().fold(0.0, |sum, (_, time)| sum + number_or_zero(time.get("totalTimeForOutOfMana")) / 1e9);

    let mut m = Map::new();
    let mut put = |key: &str, value: Value| {
        m.insert(key.into(), value);
    };
    // A labyrinth's and a dungeon's own metrics are absent from any other run: zeroes would look like measurements.
    if truthy(sim.get("isLabyrinth")) {
        // Resolved rooms only: labyAttemptCount also has the one still in progress when time ran out, which would bias the rate down.
        let outcomes = |kind: &str| of("labRoomOutcomes").as_array().into_iter().flatten().filter(|o| o.get("outcome").is_some_and(|o| o == kind)).count() as f64;
        let (mut clears, deaths, mut timeouts) = (outcomes("win"), outcomes("death"), outcomes("timeout"));
        let mut attempts = clears + deaths + timeouts;
        if attempts == 0.0 {
            // The window was shorter than one attempt. A clear rate of 0 would read as failure, not as no measurement.
            clears = number("encounters");
            attempts = number("labyAttemptCount");
            timeouts = js::max(0.0, attempts - clears);
        }
        put("labyrinthAttempts", num(attempts));
        // Percent, not a fraction: the ranking's relative epsilon has a scale floor of 1.
        put("clearRatePercent", num(if attempts > 0.0 { (clears / attempts) * 100.0 } else { 0.0 }));
        put("clearsPerHour", num(per_hour(clears)));
        put("attemptsPerHour", num(per_hour(attempts)));
        put("roomDeathsPerHour", num(per_hour(deaths)));
        put("timeoutsPerHour", num(per_hour(timeouts)));
    }
    if truthy(sim.get("isDungeon")) {
        // Over the whole simulated time: a run in progress is time spent and not yet paid for.
        let (completed, failed) = (number("dungeonsCompleted"), number("dungeonsFailed"));
        put("dungeonsCompleted", num(completed));
        put("dungeonsFailed", num(failed));
        put("completionsPerHour", num(per_hour(completed)));
        put("effectiveCompletionsPerHour", num(bill.on_clock(per_hour(completed))));
        put("dungeonFailuresPerHour", num(per_hour(failed)));
    }
    put("hoursSimulated", num(hours));
    put("encounters", num(number("encounters")));
    put("encountersPerHour", num(encounters_per_hour));
    put("effectiveEncountersPerHour", num(bill.on_clock(encounters_per_hour)));
    put("enemyKillsPerHour", num(per_hour(enemy_deaths)));
    put("deathsPerHour", num(per_hour(player_deaths)));
    put("experiencePerHour", num(per_hour(experience)));
    put("damagePerSecond", num(if seconds > 0.0 { damage / seconds } else { 0.0 }));
    put("consumablesPerHour", num(bill.units));
    put("consumablesByItemPerHour", number_map(&bill.units_by_item).into());
    put("consumableSecondsPerHour", num(bill.seconds)); // the bill itself, before any credit
    if let Some(net) = &bill.net {
        put("dropCreditSecondsPerHour", num(net.credit));
        put("netConsumableSecondsPerHour", num(net.seconds));
        if net.floored {
            put("dropCreditFloored", true.into());
        }
    }
    put("consumableTimeShare", num(bill.time_share));
    put("consumableCostsKnown", costs_known(consumable_costs, drop_credit_costs).into());
    put("outOfManaSecondsPerHour", num(per_hour(out_of_mana)));
    put("ranOutOfMana", all("playerRanOutOfMana").iter().any(|(_, flag)| truthy(Some(flag))).into());
    Ok(m)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Noise {
    pub mean: f64,
    pub sd: f64,
    /// `sd / |mean|`, 0 when there is no telling.
    pub cv: f64,
    pub samples: usize,
}

/// Mean, standard deviation and coefficient of variation of finite samples.
pub fn coefficient_of_variation(finite: &[f64]) -> Noise {
    if finite.len() < 2 {
        return Noise { mean: finite.first().copied().unwrap_or(0.0), samples: finite.len(), ..Default::default() };
    }
    let (mean, sd) = (super::stats::mean(finite), super::stats::variance(finite).sqrt());
    Noise { mean, sd, cv: if mean.abs() > 1e-9 { sd / mean.abs() } else { 0.0 }, samples: finite.len() }
}

/// Monte-Carlo error falls as 1/sqrt(t), so noise measured at one simulated length predicts another (5.730% at 6h predicts 2.865%
/// at 24h; 2.942% was measured). One calibration at the cheapest length serves every stage.
pub fn scale_coefficient_of_variation(cv: f64, from_hours: f64, to_hours: f64) -> f64 {
    if cv > 0.0 && from_hours > 0.0 && to_hours > 0.0 {
        cv * (from_hours / to_hours).sqrt()
    } else if js::truthy(cv) {
        cv
    } else {
        0.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Epsilons {
    pub rank: f64,
    pub insensitivity: f64,
    pub cv_at_stage: f64,
}

/// A stage's epsilons, from noise measured at `from_hours`.
pub fn noise_aware_epsilons(cv: f64, from_hours: f64, to_hours: f64, rank_floor: f64, insensitivity_floor: f64) -> Epsilons {
    let cv_at_stage = scale_coefficient_of_variation(cv, from_hours, to_hours);
    let clamp = |value, floor| js::min(MAX_DERIVED_EPSILON, js::max(floor, value));
    Epsilons { rank: clamp(RANK_SIGMA_MULTIPLIER * cv_at_stage, rank_floor), insensitivity: clamp(INSENSITIVITY_SIGMA_MULTIPLIER * cv_at_stage, insensitivity_floor), cv_at_stage }
}

/// What the ranking reads of a candidate. A count that is not there skips its tie-break: as 0 it would favour whoever forgot it.
#[derive(Clone, Debug, Default)]
pub struct Ranked {
    pub id: String,
    pub objective: f64,
    pub deaths: f64,
    pub consumables: f64,
    pub conditions: Option<f64>,
    pub changed: Option<f64>,
}

impl Ranked {
    /// From `{ id, metrics, conditionCount?, changedFromBaseline? }`.
    pub fn of(entry: &Value, objective: &str) -> Ranked {
        let metric = |key: &str| metric(entry.get("metrics"), key);
        let count = |key: &str| entry.get(key).and_then(finite);
        let id = entry.get("id").filter(|id| !id.is_null() && *id != "@undefined").map_or(String::new(), |id| js::to_text(Some(id)));
        Ranked { id, objective: metric(objective), deaths: metric("deathsPerHour"), consumables: metric("consumablesPerHour"), conditions: count("conditionCount"), changed: count("changedFromBaseline") }
    }
}

fn metric(metrics: Option<&Value>, key: &str) -> f64 {
    number_or_zero(metrics.and_then(|m| m.get(key)))
}

/// What JS `Number.isFinite` accepts: numbers only.
pub fn finite(v: &Value) -> Option<f64> {
    if matches!(v, Value::String(s) if s == "@-0") { Some(-0.0) } else { v.as_f64() }
}

/// The candidates' order, best first, as indexes.
///
/// "Within epsilon is a tie" inside a comparator is not transitive (A ties B, B ties C, A beats C), and sorting by it gave
/// 29.75, 31.37, 32.12, 30.12. Rounding onto epsilon-wide buckets puts a boundary between values well inside epsilon. So: sort
/// strictly, then cut the list into clusters, each holding everything within epsilon of its first. That says what is meant, "among
/// those indistinguishable from the best, prefer the simplest". Done for the objective, then deaths, then consumables; the
/// remaining tie-breaks are counts, a total order already.
pub fn rank_order(entries: &[Ranked], objective: &str, epsilon: f64) -> Vec<usize> {
    let by_id = |a: usize, b: usize| js::locale_compare(&entries[a].id, &entries[b].id) as i32 as f64;
    let or_id = |gap: f64, a: usize, b: usize| if js::truthy(gap) { gap } else { by_id(a, b) };
    // `direction` 1: more is better; -1: less is.
    let clusters = |mut order: Vec<usize>, value: fn(&Ranked) -> f64, direction: f64, scale_floor: f64| {
        let value = |i: usize| value(&entries[i]);
        js::sort_js(&mut order, |&a, &b| or_id(direction * (value(b) - value(a)), a, b));
        let mut out: Vec<Vec<usize>> = Vec::new();
        let mut rest = &order[..];
        while let Some(&first) = rest.first() {
            let leader = value(first);
            // The floor keeps two values near zero from a spurious difference.
            let scale = js::max(leader.abs(), scale_floor);
            let end = rest.iter().take_while(|&&i| (leader - value(i)).abs() / scale <= epsilon).count().max(1);
            out.push(rest[..end].to_vec());
            rest = &rest[end..];
        }
        out
    };
    let fewer = |a: Option<f64>, b: Option<f64>| a.zip(b).map_or(0.0, |(a, b)| a - b);
    let tie_break = |&a: &usize, &b: &usize| {
        let (x, y) = (&entries[a], &entries[b]);
        [fewer(x.conditions, y.conditions), fewer(x.changed, y.changed), y.objective - x.objective].into_iter().find(|gap| *gap != 0.0).unwrap_or_else(|| by_id(a, b))
    };
    // A completion rate is compared relatively all the way down: with a floor of 1, 0.20 against 0.24 runs an hour would tie at 5%.
    let objective_floor = if COMPLETION_OBJECTIVES.contains(&objective) { 1e-9 } else { 1.0 };
    let mut ranked = Vec::with_capacity(entries.len());
    for tied in clusters((0..entries.len()).collect(), |e| e.objective, 1.0, objective_floor) {
        for tied in clusters(tied, |e| e.deaths, -1.0, 1.0) {
            for mut tied in clusters(tied, |e| e.consumables, -1.0, 1.0) {
                js::sort_js(&mut tied, tie_break);
                ranked.extend(tied);
            }
        }
    }
    ranked
}

/// Every swept value that did as well as the winner, ascending, the winner's too. "Anything from 4200 to 5400 behaves the same" is
/// honest about the noise where "set it to 4700" is not. Entries are `{ value, metrics }`.
pub fn insensitive_values(sweep: &[Value], best: &Value, objective: &str, epsilon: f64) -> Vec<f64> {
    let target = metric(best.get("metrics"), objective);
    let scale = target.abs();
    let close = |entry: &&Value| {
        let gap = (metric(entry.get("metrics"), objective) - target).abs();
        if scale > 1e-9 { gap / scale <= epsilon } else { gap <= 1e-9 }
    };
    let mut values: Vec<f64> = Vec::new();
    for value in std::iter::once(best).chain(sweep.iter().filter(close)).filter_map(|entry| entry.get("value").and_then(finite)) {
        if !values.contains(&value) {
            values.push(value);
        }
    }
    values.sort_by(f64::total_cmp);
    values
}

/// `{ key: { value, pct } }`: the change of each metric against a baseline; `pct` null at a zero baseline. A key neither has is left
/// out, so a zone run gets no labyrinth rows, and a labyrinth's objective is there whatever list the caller had in mind.
pub fn compute_deltas(metrics: Option<&Value>, baseline: Option<&Value>, keys: &[&str]) -> Map<String, Value> {
    let mut deltas = Map::new();
    let has = |m: Option<&Value>, key: &str| m.and_then(|m| m.get(key)).is_some_and(|v| v != "@undefined");
    for key in keys.iter().filter(|key| has(metrics, key) || has(baseline, key)) {
        let base = metric(baseline, key);
        let value = metric(metrics, key) - base;
        deltas.insert(key.to_string(), json!({ "value": num(value), "pct": if base.abs() > 1e-9 { num(value / base.abs()) } else { Value::Null } }));
    }
    deltas
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: f64 = ONE_HOUR_NS;

    fn catalog() -> Catalog {
        Catalog::from_dir(crate::DATA_DIR).unwrap()
    }

    /// No drop credit, so no catalog is read.
    fn score(sim: Value, costs: Value) -> Value {
        score_sim_result(&sim, &Catalog::default(), &costs, &Value::Null).unwrap().into()
    }

    fn close(got: &Value, want: f64) -> bool {
        (got.as_f64().unwrap() - want).abs() < 1e-9
    }

    fn rank(entries: &[Value], objective: &str, epsilon: f64) -> Vec<String> {
        let ranked: Vec<_> = entries.iter().map(|e| Ranked::of(e, objective)).collect();
        rank_order(&ranked, objective, epsilon).into_iter().map(|i| ranked[i].id.clone()).collect()
    }

    // scoreSimResult normalises by simulated time and separates player deaths
    #[test]
    fn rates_are_per_simulated_hour_and_player_deaths_apart() {
        let m = score(
            json!({
                "simulatedTime": 2.0 * HOUR, "encounters": 300,
                "manaUsed": { "player1": { "/abilities/fireball": 10 } },
                "deaths": { "player1": 4, "/monsters/fly": 600 },
                "experienceGained": { "player1": { "attack": 1000, "magic": 500 } },
                "attacks": { "player1": { "/monsters/fly": { "/abilities/fireball": { "50": 10, "miss": 3 } } } },
                "playerRanOutOfMana": { "player1": true },
                "playerRanOutOfManaTime": { "player1": { "totalTimeForOutOfMana": HOUR } },
            }),
            Value::Null,
        );
        for (key, want) in [
            ("hoursSimulated", 2.0), ("encountersPerHour", 150.0), ("deathsPerHour", 2.0), ("enemyKillsPerHour", 300.0),
            ("experiencePerHour", 750.0), ("damagePerSecond", 500.0 / 7200.0), ("outOfManaSecondsPerHour", 1800.0),
        ] {
            assert_eq!(m[key], want, "{key}");
        }
        assert_eq!(m["ranOutOfMana"], true);
    }

    /// One hour, 100 encounters, 40 donuts and 20 coffees: 1600 seconds of production at 30 s and 20 s each.
    fn fed() -> Value {
        json!({ "simulatedTime": HOUR, "encounters": 100, "manaUsed": { "player1": {} }, "deaths": {},
            "consumablesUsed": { "player1": { "/items/marsberry_donut": 40, "/items/wisdom_coffee": 20 } } })
    }

    fn prices(donut: i32, coffee: i32) -> Value {
        json!({ "/items/marsberry_donut": donut, "/items/wisdom_coffee": coffee })
    }

    // scoreSimResult counts consumables even with no cost table
    #[test]
    fn consumables_count_with_no_cost_table() {
        let m = score(fed(), Value::Null);
        assert_eq!(m["consumablesPerHour"], 60.0);
        assert_eq!(m["consumablesByItemPerHour"]["/items/marsberry_donut"], 40.0);
        assert_eq!((&m["consumableSecondsPerHour"], &m["consumableCostsKnown"]), (&json!(0.0), &json!(false)));
        assert_eq!(m["effectiveEncountersPerHour"], m["encountersPerHour"], "always safe to rank on");
    }

    // scoreSimResult converts consumption into production seconds
    #[test]
    fn consumption_becomes_production_seconds() {
        let m = score(fed(), prices(30, 20));
        assert_eq!((&m["consumableSecondsPerHour"], &m["consumableCostsKnown"]), (&json!(1600.0), &json!(true)));
        assert!(close(&m["effectiveEncountersPerHour"], 100.0 / (1.0 + 1600.0 / 3600.0)));
        assert!(close(&m["consumableTimeShare"], 1600.0 / 5200.0));
    }

    // an unknown or negative consumable cost contributes nothing
    // an explicit zero cost is honoured, not read as unknown
    // a build whose every consumable is free ranks on undiscounted throughput
    #[test]
    fn an_unknown_cost_adds_nothing_and_a_zero_is_known() {
        assert_eq!(score(fed(), prices(-1, 20))["consumableSecondsPerHour"], 400.0, "-1 is no saving");
        let some = score(fed(), prices(0, 20));
        assert_eq!((&some["consumableSecondsPerHour"], &some["consumableCostsKnown"]), (&json!(400.0), &json!(true)));
        assert!(close(&some["effectiveEncountersPerHour"], 100.0 / (1.0 + 400.0 / 3600.0)));
        let free = score(fed(), prices(0, 0));
        assert_eq!((&free["consumableSecondsPerHour"], &free["consumableTimeShare"], &free["consumablesPerHour"]), (&json!(0.0), &json!(0.0), &json!(60.0)));
        assert_eq!(free["consumableCostsKnown"], true, "free is not unpriced");
        assert_eq!(free["effectiveEncountersPerHour"], free["encountersPerHour"]);
    }

    // defaultObjective is time-denominated only when the food can be priced
    // a dungeon ranks on completions per hour, costed when the food can be priced
    // the objective and the reported metrics follow the target
    // a dungeon reports completions and never encounters per hour
    #[test]
    fn the_objective_and_the_metrics_follow_the_target() {
        assert_eq!((default_objective(true, false, false), default_objective(false, false, false)), ("effectiveEncountersPerHour", "encountersPerHour"));
        assert_eq!((default_objective(true, false, true), default_objective(false, false, true)), ("effectiveCompletionsPerHour", "completionsPerHour"));
        assert_eq!((default_objective(true, true, false), default_objective(false, true, false)), ("clearRatePercent", "clearRatePercent"));

        assert_eq!(reported_metrics(true, false), LABYRINTH_REPORTED_METRICS);
        assert_eq!(reported_metrics(false, false), REPORTED_METRICS);
        let dungeon = reported_metrics(false, true);
        assert_eq!(dungeon, DUNGEON_REPORTED_METRICS);
        assert!(COMPLETION_OBJECTIVES.iter().all(|key| dungeon.contains(key)));
        assert!(!dungeon.contains(&"encountersPerHour") && !dungeon.contains(&"effectiveEncountersPerHour"));
        // Encounters and the food bill mean nothing in a labyrinth.
        assert!(!LABYRINTH_REPORTED_METRICS.contains(&"encountersPerHour") && !LABYRINTH_REPORTED_METRICS.contains(&"consumableSecondsPerHour"));
        let all = all_reported_metrics();
        assert!(dungeon.iter().chain(&OBJECTIVE_METRICS).all(|key| all.contains(key)));
    }

    fn eaten(id: &str, encounters: f64, donuts: f64, coffees: f64, changed: u32, costs: &Value) -> Value {
        let sim = json!({ "simulatedTime": HOUR, "encounters": encounters, "manaUsed": { "player1": {} },
            "consumablesUsed": { "player1": { "/items/marsberry_donut": donuts, "/items/wisdom_coffee": coffees } } });
        json!({ "id": id, "metrics": score(sim, costs.clone()), "conditionCount": 1, "changedFromBaseline": changed })
    }

    // costing food in time reverses the eat-constantly recommendation
    #[test]
    fn costing_food_in_time_reverses_the_eat_constantly_recommendation() {
        // Measured: eating far more often bought 0.37% more encounters for 44 donuts an hour.
        let costs = prices(30, 20);
        let both = [eaten("greedy", 250.75, 44.3, 160.3, 1, &costs), eaten("thrifty", 249.83, 0.0, 160.3, 0, &costs)];
        assert_eq!(rank(&both, "encountersPerHour", 0.0)[0], "greedy");
        assert_eq!(rank(&both, "effectiveEncountersPerHour", 0.0036)[0], "thrifty");
    }

    // consumption breaks a throughput tie when no prices are available
    // the consumption tie-break does NOT rescue an unpriced run at the measured margin
    // consumption never overrides a genuine throughput gain
    #[test]
    fn consumption_breaks_a_tie_and_nothing_more() {
        let best = |greedy: f64, thrifty: f64, costs: Value, objective| {
            rank(&[eaten("greedy", greedy, 44.3, 0.0, 1, &costs), eaten("thrifty", thrifty, 0.0, 0.0, 0, &costs)], objective, 0.0036).remove(0)
        };
        assert_eq!(best(250.0, 249.83, Value::Null, "encountersPerHour"), "thrifty");
        // Measured on jungle_planet: a 0.367% gain against a noise floor of 0.362%, a hair outside the epsilon. Raw throughput then
        // recommends 44 donuts an hour, which is the argument for counting the cooking time. If this fails, the epsilon or the
        // clustering changed: check that it was for a good reason.
        assert_eq!(best(250.75, 249.83, Value::Null, "encountersPerHour"), "greedy");
        assert_eq!(best(250.75, 249.83, prices(30, 20), "effectiveEncountersPerHour"), "thrifty");
        assert_eq!(best(400.0, 250.0, Value::Null, "encountersPerHour"), "greedy", "60% more throughput is worth some donuts");
    }

    // scoreSimResult survives an empty or partial result
    #[test]
    fn an_empty_result_scores_zero() {
        for sim in [json!({}), Value::Null, json!({ "simulatedTime": 0 }), json!([]), json!("@undefined"), json!({ "attacks": 3, "deaths": "x", "manaUsed": { "player1": 1 } })] {
            let m = score(sim, Value::Null);
            assert_eq!((&m["encountersPerHour"], &m["damagePerSecond"]), (&json!(0.0), &json!(0.0)));
        }
    }

    /// One player, one hour, `kills` gummy bears (sugar 1 x 20-100, five gummies 0.5 x 1), 120 donuts eaten.
    fn bear(encounters: u32, kills: u32) -> Value {
        json!({ "simulatedTime": HOUR, "encounters": encounters, "manaUsed": { "player1": 0 }, "deaths": { "/monsters/gummy_bear": kills },
            "numberOfPlayers": 1, "difficultyTier": 0, "dropRateMultiplier": { "player1": 1 }, "rareFindMultiplier": { "player1": 1 },
            "combatDropQuantity": { "player1": 0 }, "debuffOnLevelGap": { "player1": 0 }, "consumablesUsed": { "player1": { "/items/donut": 120 } } })
    }

    /// At 30 s a donut, a 3600 s bill. `sugar`: the credit for one.
    fn credited(sim: &Value, sugar: Option<u32>) -> Value {
        let credit = sugar.map_or(Value::Null, |each| json!({ "/items/sugar": each }));
        score_sim_result(sim, &catalog(), &json!({ "/items/donut": 30 }), &credit).unwrap().into()
    }

    // scoreSimResult: without the table the output is byte-identical; with it, the breakdown and the net rate
    // the credit reported is the credit itself, each member's own as a plain mean over the roster; the floor is flagged
    #[test]
    fn drop_credit_is_opt_in_and_reported_as_itself() {
        let off = credited(&bear(110, 10), None);
        assert_eq!(off["effectiveEncountersPerHour"], costs::effective_rate_per_hour(110.0, 3600.0));
        for key in ["dropCreditSecondsPerHour", "netConsumableSecondsPerHour", "dropCreditFloored"] {
            assert_eq!(off.get(key), None);
        }

        let on = credited(&bear(110, 10), Some(1));
        assert_eq!(on["consumableSecondsPerHour"], 3600.0, "the bill itself is unchanged");
        assert_eq!(on["dropCreditSecondsPerHour"], 600.0, "10 bears x 60 sugar x 1 s");
        assert_eq!(on["netConsumableSecondsPerHour"], 3000.0);
        assert_eq!(on["effectiveEncountersPerHour"], 110.0 / (1.0 + 3000.0 / 3600.0));
        assert_eq!(on.get("dropCreditFloored"), None);

        // 600 sugar at 20 s against a 3600 s bill: the net stops at the floor, the credit does not (bill less net would say 6840).
        let floored = credited(&bear(110, 10), Some(20));
        assert_eq!(floored["dropCreditSecondsPerHour"], 12000.0);
        assert_eq!(floored["netConsumableSecondsPerHour"], (costs::MIN_CLOCK_DIVISOR - 1.0) * 3600.0);
        assert_eq!(floored["dropCreditFloored"], true);
        assert_eq!(floored["effectiveEncountersPerHour"], 110.0 / costs::MIN_CLOCK_DIVISOR);

        // Two members on the same kills, 300 sugar each; only player1 ate.
        let mut pair = bear(110, 10);
        pair["numberOfPlayers"] = 2.into();
        pair["manaUsed"]["player2"] = 0.into();
        pair["dropRateMultiplier"]["player2"] = 1.into();
        pair["combatDropQuantity"]["player2"] = 0.into();
        let party = credited(&pair, Some(1));
        assert_eq!((&party["dropCreditSecondsPerHour"], party.get("dropCreditFloored")), (&json!(300.0), None));
    }

    // credit can flip a ranking: the build that kills more bears wins once their sugar counts
    #[test]
    fn credit_can_flip_a_ranking() {
        let first = |sugar| rank(&[json!({ "id": "faster", "metrics": credited(&bear(110, 10), sugar) }), json!({ "id": "more bears", "metrics": credited(&bear(100, 60), sugar) })], "effectiveEncountersPerHour", DEFAULT_RANK_EPSILON).remove(0);
        assert_eq!(first(None), "faster"); // 55 against 50
        assert_eq!(first(Some(1)), "more bears"); // 100 against 60
    }

    // audit-11: the zone results and the optimiser cost a party on one rule (its UI half: consumableCost.test.mjs)
    #[test]
    fn a_party_is_costed_as_the_zone_results_cost_it() {
        let used = json!({ "player1": { "/items/peach_gummy": 20 }, "player2": { "/items/marsberry_donut": 40 } });
        let table = json!({ "/items/peach_gummy": 240, "/items/marsberry_donut": 30 });
        // player3 ate nothing and is not in the tally; the roster still counts them.
        let sim = json!({ "simulatedTime": HOUR, "encounters": 100, "manaUsed": { "player1": {}, "player2": {}, "player3": {} }, "deaths": {}, "consumablesUsed": used });
        let mean = (1.0 / (1.0 + 4800.0 / 3600.0) + 1.0 / (1.0 + 1200.0 / 3600.0) + 1.0) / 3.0;
        assert!(close(&score(sim, table)["consumableSecondsPerHour"], 3600.0 * (1.0 / mean - 1.0)));
    }

    /// Two hours in a dungeon: 6 runs finished, 2 wiped, 300 waves cleared.
    fn dungeon(donuts: u32) -> Value {
        json!({ "simulatedTime": 2.0 * HOUR, "encounters": 300, "isDungeon": true, "dungeonsCompleted": 6, "dungeonsFailed": 2, "manaUsed": { "player1": {} },
            "deaths": {}, "consumablesUsed": { "player1": { "/items/marsberry_donut": donuts } } })
    }

    // a dungeon run is scored in completed runs per hour, not waves
    // a dungeon completion rate is restated on total time when the food is priced
    #[test]
    fn a_dungeon_is_scored_in_completed_runs() {
        let m = score(dungeon(0), Value::Null);
        assert_eq!((&m["dungeonsCompleted"], &m["completionsPerHour"], &m["dungeonFailuresPerHour"], &m["effectiveCompletionsPerHour"]), (&json!(6.0), &json!(3.0), &json!(1.0), &json!(3.0)));
        // 1800 s of production per combat hour makes it 1.5 real hours.
        let fed = score(dungeon(120), prices(30, 20));
        assert_eq!((&fed["completionsPerHour"], &fed["consumableSecondsPerHour"]), (&json!(3.0), &json!(1800.0)));
        assert!(close(&fed["effectiveCompletionsPerHour"], 2.0));
    }

    // an ordinary zone run carries no dungeon metrics; a zone result carries no labyrinth metrics at all
    #[test]
    fn a_zone_run_has_only_its_own_metrics() {
        let m = score(json!({ "simulatedTime": HOUR, "encounters": 100, "manaUsed": { "player1": {} }, "deaths": {} }), Value::Null);
        assert_eq!(m["encountersPerHour"], 100.0);
        for key in ["dungeonsCompleted", "completionsPerHour", "effectiveCompletionsPerHour", "dungeonFailuresPerHour", "clearRatePercent", "labyrinthAttempts"] {
            assert_eq!(m.get(key), None, "{key}");
        }
    }

    fn labyrinth(wins: usize, deaths: usize, timeouts: usize, hours: f64, attempts: usize) -> Value {
        let outcomes: Vec<Value> = [("win", wins), ("death", deaths), ("timeout", timeouts)].iter().flat_map(|(kind, n)| vec![json!({ "outcome": kind }); *n]).collect();
        json!({ "isLabyrinth": true, "simulatedTime": hours * HOUR, "encounters": wins, "labyAttemptCount": attempts, "labRoomOutcomes": outcomes, "manaUsed": { "player1": 0 }, "deaths": { "player1": deaths } })
    }

    // scoreSimResult reports clears, timeouts and the completion chance
    // the clear rate counts RESOLVED rooms, not every room the engine spawned
    // scoring falls back to the coarse pair when no room resolved
    #[test]
    fn a_labyrinth_is_scored_on_its_resolved_rooms() {
        let m = score(labyrinth(30, 5, 5, 2.0, 40), Value::Null);
        for (key, want) in [("labyrinthAttempts", 40.0), ("clearRatePercent", 75.0), ("clearsPerHour", 15.0), ("roomDeathsPerHour", 2.5), ("timeoutsPerHour", 2.5), ("attemptsPerHour", 20.0)] {
            assert_eq!(m[key], want, "{key}");
        }
        let unfinished = score(labyrinth(9, 1, 0, 1.0, 11), Value::Null);
        assert_eq!((&unfinished["labyrinthAttempts"], &unfinished["clearRatePercent"]), (&json!(10.0), &json!(90.0)));
        let unresolved = score(json!({ "isLabyrinth": true, "simulatedTime": HOUR, "encounters": 3, "labyAttemptCount": 4, "labRoomOutcomes": [], "manaUsed": { "player1": 0 } }), Value::Null);
        assert_eq!((&unresolved["labyrinthAttempts"], &unresolved["clearRatePercent"], &unresolved["timeoutsPerHour"]), (&json!(4.0), &json!(75.0), &json!(1.0)));
    }

    // coefficientOfVariation needs two samples to mean anything
    #[test]
    fn noise_needs_two_samples() {
        assert_eq!(coefficient_of_variation(&[]), Noise::default());
        assert_eq!(coefficient_of_variation(&[5.0]), Noise { mean: 5.0, samples: 1, ..Default::default() });
        assert_eq!(coefficient_of_variation(&[100.0; 3]).cv, 0.0);
        assert_eq!(coefficient_of_variation(&[90.0, 100.0, 110.0]), Noise { mean: 100.0, sd: 10.0, cv: 0.1, samples: 3 });
    }

    // CV scales as 1/sqrt(t) — the law the funnel relies on
    #[test]
    fn noise_falls_as_the_root_of_the_length() {
        assert!((scale_coefficient_of_variation(0.0573, 6.0, 24.0) - 0.02865).abs() < 1e-6);
        assert_eq!(scale_coefficient_of_variation(0.0, 6.0, 24.0), 0.0);
    }

    // noiseAwareEpsilons respects the floor and the cap
    #[test]
    fn epsilons_stay_between_the_floor_and_the_cap() {
        let at = |cv| noise_aware_epsilons(cv, 6.0, 6.0, DEFAULT_RANK_EPSILON, DEFAULT_INSENSITIVITY_EPSILON);
        assert_eq!((at(0.0).rank, at(5.0).rank), (DEFAULT_RANK_EPSILON, MAX_DERIVED_EPSILON));
        let middling = at(0.05);
        assert!(middling.rank > DEFAULT_RANK_EPSILON && middling.rank < MAX_DERIVED_EPSILON && middling.insensitivity > middling.rank);
    }

    fn entry(id: &str, objective: f64, deaths: f64, changed: u32, conditions: u32) -> Value {
        json!({ "id": id, "metrics": { "encountersPerHour": objective, "deathsPerHour": deaths }, "conditionCount": conditions, "changedFromBaseline": changed })
    }

    // rankResults orders a clear winner first
    // rankResults is a TOTAL ORDER — a chain of overlapping ties still sorts
    // rankResults is independent of input order
    #[test]
    fn the_ranking_is_a_total_order() {
        let rank = |entries: &[Value], epsilon| rank(entries, "encountersPerHour", epsilon);
        let plain = |id, objective| entry(id, objective, 0.0, 1, 10);
        assert_eq!(rank(&[plain("low", 700.0), plain("high", 745.0)], 0.001), ["high", "low"]);
        // Each within epsilon of the next, the ends not.
        assert_eq!(rank(&[plain("x", 100.0), plain("y", 100.9), plain("z", 101.8)], 0.01), ["z", "y", "x"]);
        let mut list = vec![entry("a", 745.0, 0.0, 1, 10), entry("base", 744.75, 0.0, 0, 10), entry("b", 745.0, 0.0, 2, 10), entry("c", 746.0, 0.0, 3, 10)];
        let forward = rank(&list, 0.00123);
        list.reverse();
        assert_eq!(rank(&list, 0.00123), forward);
    }

    // rankResults prefers the incumbent when the difference is inside the epsilon
    // a real gain still beats the incumbent
    // rankResults prefers fewer conditions before preferring the incumbent
    // deaths only break a tie when they differ by more than the epsilon
    #[test]
    fn a_tie_goes_to_fewer_deaths_then_the_simpler_then_the_incumbent() {
        let first = |entries: &[Value], epsilon| rank(entries, "encountersPerHour", epsilon).remove(0);
        assert_eq!(first(&[entry("changed-one", 745.0, 0.0, 1, 10), entry("baseline", 744.75, 0.0, 0, 10), entry("changed-two", 745.0, 0.0, 2, 10)], 0.05), "baseline");
        assert_eq!(first(&[entry("better", 800.0, 0.0, 1, 10), entry("baseline", 700.0, 0.0, 0, 10)], 0.01), "better");
        assert_eq!(first(&[entry("complex", 745.0, 0.0, 0, 14), entry("simple", 745.0, 0.0, 3, 9)], 0.05), "simple");
        assert_eq!(first(&[entry("a", 745.0, 5.0, 1, 10), entry("baseline", 745.0, 5.01, 0, 10)], 0.05), "baseline", "0.2% fewer deaths is noise");
        assert_eq!(first(&[entry("safe", 745.0, 1.0, 1, 10), entry("baseline", 745.0, 20.0, 0, 10)], 0.05), "safe");
    }

    // rankResults tolerates empty and malformed input
    #[test]
    fn ranking_tolerates_malformed_entries() {
        assert!(rank(&[], "encountersPerHour", 0.001).is_empty());
        assert_eq!(rank(&[json!({ "id": "y" }), Value::Null, json!({ "id": "x" })], "encountersPerHour", 0.001), ["", "x", "y"]);
        assert_eq!(rank(&[entry("a", 1.0, 0.0, 0, 0), entry("b", 2.0, 0.0, 0, 0)], "encountersPerHour", f64::NAN), ["b", "a"]);
    }

    // completion rates below one an hour are still compared relatively
    #[test]
    fn completion_rates_below_one_are_compared_relatively() {
        let of = |id: &str, rate: f64, changed: u32| json!({ "id": id, "metrics": { "completionsPerHour": rate, "deathsPerHour": 0 }, "changedFromBaseline": changed });
        assert_eq!(rank(&[of("baseline", 0.2, 0), of("improved", 0.24, 1)], "completionsPerHour", 0.05)[0], "improved");
    }

    // a dungeon nobody finishes is reported as pinned at the floor
    // clear rate saturates at BOTH ends, and the two are named
    #[test]
    fn a_pinned_objective_is_named() {
        for (objective, value, want) in [
            ("completionsPerHour", 0.0, Some("floor")), ("effectiveCompletionsPerHour", 0.0, Some("floor")), ("completionsPerHour", 2.5, None), ("encountersPerHour", 0.0, None),
            ("clearRatePercent", 100.0, Some("ceiling")), ("clearRatePercent", 0.0, Some("floor")), ("clearRatePercent", 97.3, None), ("clearRatePercent", f64::NAN, None),
        ] {
            assert_eq!(objective_saturation(objective, value), want, "{objective} {value}");
        }
    }

    // insensitiveValues reports every value indistinguishable from the winner; insensitiveValues copes with a zero objective
    #[test]
    fn the_band_holds_every_value_as_good_as_the_winner() {
        let sweep = |of: &[(u32, f64)]| of.iter().map(|(value, eph)| json!({ "value": value, "metrics": { "encountersPerHour": eph } })).collect::<Vec<_>>();
        let four = sweep(&[(10, 90.0), (20, 100.0), (30, 99.8), (40, 50.0)]);
        assert_eq!(insensitive_values(&four, &four[1], "encountersPerHour", 0.005), [20.0, 30.0]);
        let zeroes = sweep(&[(1, 0.0), (2, 0.0)]);
        assert_eq!(insensitive_values(&zeroes, &zeroes[0], "encountersPerHour", 0.005), [1.0, 2.0]);
    }

    // computeDeltas gives absolute and relative change, and null pct at a zero baseline
    // computeDeltas covers the objective whichever target produced it
    #[test]
    fn deltas_are_absolute_and_relative_and_only_of_what_a_run_has() {
        let all = all_reported_metrics();
        let of = |metrics: Value, baseline: Value| Value::from(compute_deltas(Some(&metrics), Some(&baseline), &all));
        let up = of(json!({ "encountersPerHour": 110 }), json!({ "encountersPerHour": 100 }));
        assert_eq!(up, json!({ "encountersPerHour": { "value": 10.0, "pct": 0.1 } }));
        assert_eq!(of(json!({ "encountersPerHour": 5 }), json!({ "encountersPerHour": 0 }))["encountersPerHour"]["pct"], Value::Null);

        let lab = of(score(labyrinth(8, 2, 0, 1.0, 10), Value::Null), score(labyrinth(6, 4, 0, 1.0, 10), Value::Null));
        assert_eq!(lab["clearRatePercent"]["value"], 20.0);
        assert!(close(&lab["clearRatePercent"]["pct"], 20.0 / 60.0));
        let zone = of(score(fed(), Value::Null), score(fed(), Value::Null));
        assert_eq!((zone.get("clearRatePercent"), zone.get("timeoutsPerHour")), (None, None), "no zero that looks like a measurement");
    }
}
