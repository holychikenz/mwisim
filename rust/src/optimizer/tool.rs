//! What every optimiser tool reads of a request: whether it is usable, how long to simulate, what the food costs, what to rank on.

use super::score::{costs_known, default_objective, reported_metrics, COSTED_OBJECTIVES, OBJECTIVE_METRICS};
use super::target::{self, is_labyrinth};
use crate::api::{entries, given, num, to_number, truthy, Failure};
use crate::catalog::Catalog;
use crate::costs::known_cost;
use crate::{buffs_config, js};
use serde_json::{json, Map, Value};

/// How long and how often a paired run simulates, and how sure it has to be.
#[derive(Clone, Copy, Debug)]
pub struct Fidelity {
    pub hours: f64,
    pub replicates: f64,
    pub alpha: f64,
}

/// 24 h because there the rate varies by 0.08% on a quiet zone and 2.9% on a loud one; six replicates of the loud one know a paired
/// difference to about 1.7% before pairing helps. A seventh would cost as much as the first and add little, and five degrees of
/// freedom is where Student-t stops being punitive.
pub const DEFAULT_FIDELITY: Fidelity = Fidelity { hours: 24.0, replicates: 6.0, alpha: 0.05 };

impl Fidelity {
    pub fn of(body: &Value) -> Fidelity {
        Fidelity::sanitised(body.get("scan").unwrap_or(&Value::Null))
    }

    /// `{ hours?, replicates?, alpha? }` as the page's number fields post it: clamped, or the default where it is too small or no
    /// number. Two replicates is the least that gives any error bar.
    pub fn sanitised(input: &Value) -> Fidelity {
        let clamp = |key: &str, fallback: f64, min: f64, max: f64| {
            let n = to_number(input.get(key));
            if n.is_finite() && n >= min { js::min(max, n) } else { fallback }
        };
        let d = DEFAULT_FIDELITY;
        Fidelity { hours: clamp("hours", d.hours, 0.1, 1000.0), replicates: clamp("replicates", d.replicates, 2.0, 40.0).floor(), alpha: clamp("alpha", d.alpha, 0.0001, 0.5) }
    }

    pub fn to_json(self) -> Value {
        json!({ "hours": num(self.hours), "replicates": num(self.replicates), "alpha": num(self.alpha) })
    }
}

/// `{ item hrid: seconds of production }` without the entries that are no cost: the page sends -1 for an item nobody can price, and
/// a negative cost would make eating it look like a saving. 0 stays: it says the item is free to this player, and it keeps the
/// table from being empty. An empty table is null, and ranks on raw throughput.
pub fn known_costs(input: &Value) -> Value {
    let costs: Map<String, Value> = match input {
        Value::Array(all) => all.iter().enumerate().filter_map(|(i, v)| Some((i.to_string(), num(known_cost(Some(v))?)))).collect(),
        _ => entries(Some(input)).into_iter().filter_map(|(hrid, v)| Some((hrid.clone(), num(known_cost(Some(v))?)))).collect(),
    };
    if costs.is_empty() { Value::Null } else { costs.into() }
}

/// The Loadout tool simulates only the first this many of the loadouts it is sent.
pub const MAX_LOADOUT_CANDIDATES: usize = 40;

/// `body.candidates` that can run at all, in order: each needs a player.
pub fn posted_loadouts(body: &Value) -> Vec<&Value> {
    let playable = |c: &&Value| matches!(c.get("player"), Some(Value::Object(_) | Value::Array(_)));
    body.get("candidates").and_then(Value::as_array).into_iter().flatten().filter(playable).collect()
}

/// Whether a player slots any food or drink that `test` says yes to.
pub fn slots_consumable(player: &Value, test: impl Fn(&str) -> bool) -> bool {
    let slotted = ["food", "drinks"].into_iter().filter_map(|k| player.get(k)?.as_array()).flatten();
    slotted.filter_map(|c| c.get("hrid").filter(|h| truthy(Some(h)))).any(|h| test(&js::to_text(Some(h))))
}

/// The two tables, and whether the bill is known: with either, the objective is on the real clock.
pub struct Costs {
    pub consumables: Value,
    pub drop_credit: Value,
    pub known: bool,
}

impl Costs {
    /// Nothing is eaten in a labyrinth, so there is no bill there. Drop credit needs a bill known before the run: a cost table, or no
    /// food slotted by the party or by any loadout the run would swap in. (The zone results ask what was eaten, which only a finished
    /// run knows; no optimiser can promise that of a candidate.)
    pub fn of(body: &Value, labyrinth: bool, players: &[Value]) -> Costs {
        let table = |key: &str| known_costs(body.get(key).unwrap_or(&Value::Null));
        let consumables = if labyrinth { Value::Null } else { table("consumableCosts") };
        let eats = || {
            let loadouts = posted_loadouts(body).into_iter().take(MAX_LOADOUT_CANDIDATES).map(|c| &c["player"]);
            players.iter().chain(loadouts).any(|p| slots_consumable(p, |_| true))
        };
        let drop_credit = if !labyrinth && (!consumables.is_null() || !eats()) { table("dropCreditCosts") } else { Value::Null };
        Costs { known: costs_known(&consumables, &drop_credit), consumables, drop_credit }
    }

    /// Whether a ranking on `objective` would count a consumable as free only because nobody could price it.
    pub fn counts_as_free(&self, objective: &str, hrid: &str) -> bool {
        self.known && COSTED_OBJECTIVES.contains(&objective) && self.consumables.get(hrid).is_none()
    }
}

/// What is wrong with a posted objective: it must be a metric the target reports, of which more is better. None is the default's.
pub fn objective_error(body: &Value, target: &Value) -> Option<String> {
    let objective = given(body.get("objective"))?;
    let known = objective.as_str().is_some_and(|o| OBJECTIVE_METRICS.contains(&o) && metrics_of(target).contains(&o));
    (!known).then(|| format!("Unknown objective {} for this target (it must be a higher-is-better metric the target reports)", js::to_text(Some(objective))))
}

/// The metrics a target reports.
pub fn metrics_of(target: &Value) -> &'static [&'static str] {
    reported_metrics(is_labyrinth(target), truthy(target.get("dungeon")))
}

/// A request a tool will not run: an answer with status 400, not a crash.
pub fn refusal(message: impl Into<String>, extra: Map<String, Value>) -> Failure {
    Failure::Refusal { message: message.into(), status: 400, extra }
}

/// A usable request: what is fought, by whom, with which buffs, and what the food costs.
pub struct Setup {
    pub target: Value,
    /// As simulated: without food and drinks in a labyrinth.
    pub players: Vec<Value>,
    pub extra_buffs: Vec<Value>,
    pub costs: Costs,
    pub objective: String,
}

impl Setup {
    /// Checks and reads a request body. `subject`: for a tool that varies one player, which `subjectIndex` must name.
    pub fn of(catalog: &Catalog, body: &Value, subject: bool) -> Result<Setup, Failure> {
        let refused = |message: String| Err(refusal(message, Map::new()));
        let Some(players) = body.get("players").and_then(Value::as_array).filter(|p| !p.is_empty()) else { return refused("Players array is required".into()) };
        let target = target::normalise(catalog, body)?;
        if let Some(error) = target["error"].as_str() {
            return refused(error.into());
        }
        let target = target::mark_dungeon(catalog, &target)?;
        if let Some(error) = objective_error(body, &target) {
            return refused(error);
        }
        if subject && !players.get(subject_index(body)).is_some_and(|p| p.is_object() || p.is_array()) {
            return refused("subjectIndex must name one of the players".into());
        }
        // The page's own runs add the same buffs, so a candidate is scored on the build a plain simulation has. A tool with a subject
        // takes null for "none", as an absent field; for the others null is an error or, among the guild's buffs, a buff that is none.
        let given = |key: &str| body.get(key).filter(|v| *v != "@undefined" && !(subject && !truthy(Some(v))));
        let mut extra_buffs = buffs_config::community_buffs(given("extra"))?;
        match given("guildBuffs") {
            Some(Value::Array(all)) => extra_buffs.extend(all.iter().cloned()),
            Some(one) => extra_buffs.push(one.clone()),
            None => {}
        }
        extra_buffs.extend(target::extra_buffs(&target));
        let labyrinth = is_labyrinth(&target);
        let players = target::sim_players(players, &target);
        let costs = Costs::of(body, labyrinth, &players);
        let objective = body.get("objective").and_then(Value::as_str).filter(|o| *o != "@undefined");
        let objective = objective.unwrap_or_else(|| default_objective(costs.known, labyrinth, truthy(target.get("dungeon")))).to_string();
        Ok(Setup { target, players, extra_buffs, costs, objective })
    }
}

/// `body.subjectIndex`, or one no party has.
pub fn subject_index(body: &Value) -> usize {
    body.get("subjectIndex").and_then(Value::as_f64).filter(|k| *k >= 0.0 && k.fract() == 0.0).map_or(usize::MAX, |k| k as usize)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::catalog;

    fn setup(body: Value) -> Result<Setup, Failure> {
        Setup::of(catalog(), &body, false)
    }

    // audit2-7: an objective must be higher-is-better and reported by the target
    #[test]
    fn an_objective_is_a_metric_the_target_reports_of_which_more_is_better() {
        let (zone, dungeon, lab) = (json!({ "kind": "zone", "dungeon": false }), json!({ "kind": "zone", "dungeon": true }), json!({ "kind": "labyrinth" }));
        for (target, objective, fine) in [
            (&zone, "deathsPerHour", false), (&zone, "consumableSecondsPerHour", false), (&zone, "consumablesPerHour", false), (&zone, "outOfManaSecondsPerHour", false),
            (&dungeon, "dungeonFailuresPerHour", false), (&lab, "timeoutsPerHour", false), (&lab, "roomDeathsPerHour", false), (&lab, "attemptsPerHour", false),
            (&zone, "clearRatePercent", false), (&dungeon, "encountersPerHour", false),
            (&zone, "experiencePerHour", true), (&dungeon, "completionsPerHour", true), (&lab, "clearRatePercent", true),
        ] {
            assert_eq!(objective_error(&json!({ "objective": objective }), target).is_none(), fine, "{objective} {target}");
        }
        assert_eq!(objective_error(&json!({}), &zone), None);
    }

    // audit-7c: both routes answer 400 to an unknown objective and accept a known one
    #[test]
    fn a_bad_request_is_refused_with_a_400() {
        let fly = json!({ "zoneHrid": "/actions/combat/fly" });
        for body in [Value::Null, json!([]), json!(3), json!({ "players": "x" }), json!({ "players": [] }), json!({ "players": [{}] }), json!({ "players": [{}], "zone": fly, "objective": "profitPerHour" })] {
            assert!(matches!(setup(body.clone()), Err(Failure::Refusal { status: 400, .. })), "{body}");
        }
        assert_eq!(setup(json!({ "players": [{}], "zone": fly, "objective": "experiencePerHour" })).unwrap().objective, "experiencePerHour");
        for index in [json!(null), json!(-1), json!(1), json!(0.5), json!("0"), json!(1e300)] {
            assert!(Setup::of(catalog(), &json!({ "players": [{}], "zone": fly, "subjectIndex": index }), true).is_err(), "{index}");
        }
    }

    // fidelity: hours, replicates and alpha clamp or fall back to the defaults (the equipment scan's step: tools/equipment)
    #[test]
    fn fidelity_is_clamped_or_the_default() {
        for (scan, want) in [
            (json!({ "hours": 5000, "replicates": 45.5, "alpha": 0.9 }), (1000.0, 40.0, 0.5)), (json!({ "hours": 0.05, "replicates": 2.5, "alpha": 0.0001 }), (24.0, 2.0, 0.0001)),
            (json!({ "hours": 0.1, "replicates": 2, "alpha": 0.5 }), (0.1, 2.0, 0.5)), (json!({ "hours": "x", "replicates": 1.99, "alpha": -1 }), (24.0, 6.0, 0.05)), (Value::Null, (24.0, 6.0, 0.05)),
        ] {
            let f = Fidelity::sanitised(&scan);
            assert_eq!((f.hours, f.replicates, f.alpha), want, "{scan}");
        }
    }

    fn credit(candidates: Value, costs: Value) -> Value {
        let none = json!({ "food": [null, null, null], "drinks": [null, null, null] });
        Costs::of(&json!({ "dropCreditCosts": { "/items/sugar": 1 }, "consumableCosts": costs, "candidates": candidates }), false, &[none]).drop_credit
    }

    // sanitiseDropCreditCosts: a candidate loadout that slots food counts as eating; a cost table admits it
    #[test]
    fn drop_credit_needs_a_known_bill() {
        let eats = json!({ "name": "eats", "player": { "food": [{ "hrid": "/items/donut", "triggers": [] }, null, null], "drinks": [] } });
        let table = json!({ "/items/sugar": 1.0 });
        assert_eq!(credit(Value::Null, Value::Null), table);
        assert_eq!(credit(json!([eats]), Value::Null), Value::Null);
        assert_eq!(credit(json!([eats]), json!({ "/items/donut": 30 })), table);
        assert_eq!(credit(json!([{ "name": "bare", "player": {} }, null, { "player": "junk" }]), Value::Null), table);
    }

    // sanitiseDropCreditCosts: only the loadouts a run simulates count, the first 40 that have a player
    #[test]
    fn only_the_loadouts_that_are_simulated_count_as_eating() {
        let eats = json!({ "player": { "food": [{ "hrid": "/items/donut" }] } });
        let mut candidates = vec![json!({ "player": {} }); 40];
        candidates.push(eats);
        assert!(credit(candidates.clone().into(), Value::Null).is_object());
        candidates[0] = Value::Null; // takes no place
        assert!(credit(candidates.into(), Value::Null).is_null());
    }
}
