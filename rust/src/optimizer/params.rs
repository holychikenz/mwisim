//! Which trigger values can be searched, and up to what.
//!
//! Of the game's trigger conditions only seven compare a number ([`SEARCHABLE`]); the rest are "is active" checks, whose value the
//! engine does not read. A dependency on a single unit ("My") needs a condition on a single unit: the engine has no answer to "My
//! lowest HP %". The trigger editor offers such pairs all the same, so what is posted is checked here.
//!
//! A trigger has no id: it is named by where it is, `{ playerIndex, slotKind, slotIndex, triggerIndex }`. Food and drinks count as
//! much as abilities: "eat when missing HP >= N" is the threshold people tune most.

use crate::api::{num, number, number_or_zero, obj, to_number, truthy, Failure};
use crate::catalog::Catalog;
use crate::js;
use serde_json::{Map, Value};
use std::rc::Rc;

/// The conditions with a number: hrid, the scale of the grid (grids.rs), and which ceiling it has ([`max_value`]).
pub const SEARCHABLE: [(&str, &str, &str); 7] = [
    ("/combat_trigger_conditions/current_hp", "absolute", "hp"),
    ("/combat_trigger_conditions/missing_hp", "absolute", "hp"),
    ("/combat_trigger_conditions/current_mp", "absolute", "mp"),
    ("/combat_trigger_conditions/missing_mp", "absolute", "mp"),
    ("/combat_trigger_conditions/lowest_hp_percentage", "percentage", "percent"),
    ("/combat_trigger_conditions/number_of_active_units", "count", "units"),
    ("/combat_trigger_conditions/number_of_dead_units", "count", "units"),
];

/// Where a player's triggers are.
pub const SLOT_KINDS: [&str; 3] = ["abilities", "food", "drinks"];

/// Said, not left out: a row that is missing looks like one that was searched and found wanting.
pub const LABYRINTH_CONSUMABLE_REASON: &str = "food and drinks are stripped on labyrinth entry";

/// The kind and the ceiling of a condition with a number.
pub fn classify(condition: &str) -> Option<(&'static str, &'static str)> {
    SEARCHABLE.iter().find(|(hrid, ..)| *hrid == condition).map(|(_, kind, bound)| (*kind, *bound))
}

/// The game's words for a trigger, and what goes with what.
pub struct Rules {
    dependencies: Rc<Value>,
    conditions: Rc<Value>,
    comparators: Rc<Value>,
}

impl Rules {
    pub fn of(catalog: &Catalog) -> Result<Rules, Failure> {
        Ok(Rules {
            dependencies: catalog.get("combatTriggerDependencyDetailMap")?,
            conditions: catalog.get("combatTriggerConditionDetailMap")?,
            comparators: catalog.get("combatTriggerComparatorDetailMap")?,
        })
    }

    /// Whether the engine can evaluate the three together: an error says why not.
    pub fn check(&self, trigger: &Value) -> Result<(), String> {
        let find = |map: &'_ Rc<Value>, what: &str, key: &str| {
            let hrid = js::to_text(trigger.get(key));
            map.get(&hrid).filter(|detail| truthy(Some(detail))).cloned().ok_or_else(|| format!("unknown {what} {hrid}"))
        };
        let dependency = find(&self.dependencies, "dependency", "dependencyHrid")?;
        let condition = find(&self.conditions, "condition", "conditionHrid")?;
        let comparator = find(&self.comparators, "comparator", "comparatorHrid")?;
        let name = |detail: &Value| js::to_text(detail.get("name"));
        if truthy(dependency.get("isSingleTarget")) && !truthy(condition.get("isSingleTarget")) {
            return Err(format!("{} is multi-target only and cannot be used with {}", name(&condition), name(&dependency)));
        }
        if !condition.get("allowedComparatorHrids").and_then(Value::as_array).is_some_and(|all| all.contains(&trigger["comparatorHrid"])) {
            return Err(format!("{} is not permitted for {}", name(&comparator), name(&condition)));
        }
        Ok(())
    }

    /// The kind and the ceiling of a trigger's value, or why it cannot be swept.
    pub fn searchable(&self, trigger: &Value, slot_kind: &str, labyrinth: bool) -> Result<(&'static str, &'static str), String> {
        if labyrinth && matches!(slot_kind, "food" | "drinks") {
            return Err(LABYRINTH_CONSUMABLE_REASON.into());
        }
        self.check(trigger)?;
        let hrid = |key: &str| js::to_text(trigger.get(key));
        let comparator = &self.comparators[&hrid("comparatorHrid")];
        if !truthy(comparator.get("allowValue")) {
            return Err(format!("{} ignores the value", js::to_text(comparator.get("name"))));
        }
        // Only the seven have such a comparator, so this is a change in the game's data.
        classify(&hrid("conditionHrid")).ok_or_else(|| format!("{} carries no searchable unit", hrid("conditionHrid")))
    }

    fn names(&self, trigger: &Value) -> [Value; 3] {
        [(&self.dependencies, "dependencyHrid"), (&self.conditions, "conditionHrid"), (&self.comparators, "comparatorHrid")]
            .map(|(map, key)| map.get(js::to_text(trigger.get(key))).and_then(|detail| detail.get("name")).filter(|name| truthy(Some(name))).cloned().unwrap_or_else(|| property(trigger, key)))
    }
}

/// What a property holds, undefined when it is not there: the row keeps its key.
fn property(v: &Value, key: &str) -> Value {
    v.get(key).cloned().unwrap_or_else(|| "@undefined".into())
}

/// The most the value of a trigger can mean: of its own player's hitpoints for "My", not the enemy's. `bounds`: bounds.rs `derive`.
pub fn max_value(dependency: &str, bound: &str, bounds: &Value, player: Option<usize>) -> Value {
    if bound == "percent" {
        return 100.into();
    }
    let of = |side: &str, key: &str| bounds.get(side).map_or_else(|| "@undefined".into(), |side| property(side, key));
    let either = |mp: &'static str, hp: &'static str| if bound == "mp" { mp } else { hp };
    match dependency {
        "/combat_trigger_dependencies/self" => {
            let players = bounds.get("players");
            let own = |k: usize| players.and_then(|all| all.get(k)).filter(|p| truthy(Some(p)));
            player.and_then(own).or_else(|| own(0)).map_or_else(|| "@undefined".into(), |p| property(p, either("maxManapoints", "maxHitpoints")))
        }
        "/combat_trigger_dependencies/targeted_enemy" => of("enemies", either("targetManapoints", "targetHitpoints")),
        "/combat_trigger_dependencies/all_allies" => of("party", if bound == "units" { "size" } else { either("maxManapoints", "maxHitpoints") }),
        "/combat_trigger_dependencies/all_enemies" => of("enemies", if bound == "units" { "maxSpawnCount" } else { either("totalManapoints", "totalHitpoints") }),
        _ => 1.into(),
    }
}

/// The player's name, to show beside a trigger; null sends the page back to P1 to P5.
fn player_name(player: &Value) -> Value {
    // A number here is the spelling of one, "@NaN".
    player.get("name").filter(|name| number(name).is_none()).and_then(Value::as_str).map(js::trim).filter(|name| !name.is_empty()).map_or(Value::Null, Value::from)
}

/// An array index as posted: 3, or "3".
fn index(address: &Value, key: &str) -> Option<usize> {
    let text = js::to_text(address.get(key));
    js::is_array_index(&text).then(|| text.parse().ok())?
}

/// `players[playerIndex][slotKind][slotIndex].triggers[triggerIndex]` as a path. None when the address cannot be one.
fn path(address: &Value) -> Option<(usize, &str, usize, usize)> {
    let kind = address.get("slotKind").and_then(Value::as_str).filter(|kind| SLOT_KINDS.contains(kind))?;
    Some((index(address, "playerIndex")?, kind, index(address, "slotIndex")?, index(address, "triggerIndex")?))
}

/// The player, the slot and the trigger at an address, if there is one.
fn at<'a>(players: &'a [Value], address: &Value) -> Option<(&'a Value, &'a Value, &'a Value)> {
    let (player, kind, slot, trigger) = path(address)?;
    let player = players.get(player)?;
    let slot = player.get(kind)?.get(slot)?;
    slot.get("triggers")?.get(trigger).filter(|t| truthy(Some(t))).map(|t| (player, slot, t))
}

/// The triggers of `selection`, a list of addresses, as rows with a ceiling, and those that cannot be searched, with the reason.
pub fn collect(rules: &Rules, players: &[Value], selection: &[Value], bounds: &Value, labyrinth: bool) -> (Vec<Value>, Vec<Value>) {
    let (mut params, mut rejected) = (Vec::new(), Vec::new());
    for address in selection {
        match param(rules, players, address, bounds, labyrinth) {
            Ok(param) => params.push(param),
            Err(reason) => {
                let mut row = address.as_object().cloned().unwrap_or_default();
                row.insert("reason".into(), reason.into());
                rejected.push(row.into());
            }
        }
    }
    (params, rejected)
}

fn param(rules: &Rules, players: &[Value], address: &Value, bounds: &Value, labyrinth: bool) -> Result<Value, String> {
    let (player, slot, trigger) = at(players, address).ok_or("no trigger at that position")?;
    let (kind, bound) = rules.searchable(trigger, address["slotKind"].as_str().unwrap_or(""), labyrinth)?;
    let ceiling = max_value(trigger["dependencyHrid"].as_str().unwrap_or(""), bound, bounds, index(address, "playerIndex"));
    let most = to_number(Some(&ceiling));
    if !(most > 0.0) {
        return Err("derived ceiling was zero".into());
    }
    if !most.is_finite() {
        return Err("derived ceiling was not finite".into());
    }
    let (value, [dependency, condition, comparator]) = (number_or_zero(trigger.get("value")), rules.names(trigger));
    // ">= 2 enemies" where one spawns at a time, always so in a labyrinth, or ">= 5000 missing HP" on a build that has 2000: it never
    // fires, and no search will make it useful.
    let unreachable = trigger["comparatorHrid"] == "/combat_trigger_comparators/greater_than_equal" && value > most;
    Ok(obj!({
        "playerIndex": address["playerIndex"].clone(), "slotKind": address["slotKind"].clone(), "slotIndex": address["slotIndex"].clone(), "triggerIndex": address["triggerIndex"].clone(),
        "playerHrid": property(player, "hrid"), "playerName": player_name(player), "slotHrid": property(slot, "hrid"),
        "dependencyHrid": property(trigger, "dependencyHrid"), "conditionHrid": property(trigger, "conditionHrid"), "comparatorHrid": property(trigger, "comparatorHrid"),
        "conditionName": condition, "dependencyName": dependency, "comparatorName": comparator,
        "kind": kind, "boundKey": bound, "maxValue": ceiling, "initialValue": num(value), "unreachable": unreachable,
    }))
}

/// Each filled slot of each player: the player's index, the slot's kind and index, and the slot.
fn slots(players: &[Value]) -> impl Iterator<Item = (usize, &'static str, usize, &Value)> {
    players.iter().enumerate().flat_map(|(p, player)| {
        SLOT_KINDS.into_iter().flat_map(move |kind| {
            let all = player.get(kind).and_then(Value::as_array).into_iter().flatten().enumerate();
            all.filter(|(_, slot)| truthy(slot.get("hrid"))).map(move |(s, slot)| (p, kind, s, slot))
        })
    })
}

fn triggers(slot: &Value) -> &[Value] {
    slot.get("triggers").and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

/// Every trigger of the party, with whether its value can be swept, and why not.
pub fn enumerate(rules: &Rules, players: &[Value], labyrinth: bool) -> Vec<Value> {
    let mut rows = Vec::new();
    for (p, kind, s, slot) in slots(players) {
        for (t, trigger) in triggers(slot).iter().enumerate() {
            let (searchable, [dependency, condition, comparator]) = (rules.searchable(trigger, kind, labyrinth), rules.names(trigger));
            rows.push(obj!({
                "playerIndex": p, "slotKind": kind, "slotIndex": s, "triggerIndex": t,
                "playerHrid": property(&players[p], "hrid"), "playerName": player_name(&players[p]), "slotHrid": property(slot, "hrid"),
                "dependencyHrid": property(trigger, "dependencyHrid"), "conditionHrid": property(trigger, "conditionHrid"), "comparatorHrid": property(trigger, "comparatorHrid"),
                "value": num(number_or_zero(trigger.get("value"))), "dependencyName": dependency, "conditionName": condition, "comparatorName": comparator,
                "searchable": searchable.is_ok(), "kind": searchable.as_ref().ok().map(|(kind, _)| *kind), "reason": searchable.err(),
            }));
        }
    }
    rows
}

/// The players with `values[i]` in the trigger `params[i]`; one that is not finite is left as it was.
pub fn apply(players: &[Value], params: &[Value], values: &[f64]) -> Vec<Value> {
    let mut players = players.to_vec();
    for (param, value) in params.iter().zip(values).filter(|(_, value)| value.is_finite()) {
        let trigger = path(param).and_then(|(player, kind, slot, trigger)| players.get_mut(player)?.get_mut(kind)?.get_mut(slot)?.get_mut("triggers")?.get_mut(trigger)?.as_object_mut());
        if let Some(trigger) = trigger {
            trigger.insert("value".into(), num(*value));
        }
    }
    players
}

/// How many triggers the party has: of two equal candidates, the simpler is the better.
pub fn count(players: &[Value]) -> usize {
    slots(players).map(|(.., slot)| triggers(slot).len()).sum()
}

/// What `params` are set to.
pub fn read(players: &[Value], params: &[Value]) -> Vec<f64> {
    params.iter().map(|param| number_or_zero(at(players, param).and_then(|(.., trigger)| trigger.get("value")))).collect()
}

/// The address of a row, alone.
pub fn address(row: &Value) -> Value {
    ["playerIndex", "slotKind", "slotIndex", "triggerIndex"].into_iter().map(|key| (key.to_string(), row[key].clone())).collect::<Map<_, _>>().into()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::test_support::catalog;
    use serde_json::json;

    fn rules() -> Rules {
        Rules::of(catalog()).unwrap()
    }

    pub fn trigger(dependency: &str, condition: &str, comparator: &str, value: f64) -> Value {
        json!({ "dependencyHrid": format!("/combat_trigger_dependencies/{dependency}"), "conditionHrid": format!("/combat_trigger_conditions/{condition}"),
            "comparatorHrid": format!("/combat_trigger_comparators/{comparator}"), "value": value })
    }

    fn check(dependency: &str, condition: &str, comparator: &str) -> Result<(), String> {
        rules().check(&trigger(dependency, condition, comparator, 0.0))
    }

    // a single-target dependency rejects a multi-target condition
    // a comparator outside allowedComparatorHrids is rejected
    // unknown hrids are rejected rather than thrown on
    #[test]
    fn a_trigger_the_engine_cannot_evaluate_is_said_to_be_one() {
        assert!(check("self", "lowest_hp_percentage", "less_than_equal").unwrap_err().contains("multi-target"));
        assert_eq!(check("all_allies", "lowest_hp_percentage", "less_than_equal"), Ok(()));
        assert!(check("self", "berserk", "greater_than_equal").unwrap_err().contains("not permitted"));
        assert_eq!(check("self", "berserk", "is_inactive"), Ok(()));
        for (dependency, condition, comparator) in [("nope", "current_hp", "less_than_equal"), ("self", "nope", "less_than_equal"), ("self", "current_hp", "nope")] {
            assert!(check(dependency, condition, comparator).unwrap_err().contains("unknown"));
        }
        for junk in [Value::Null, json!(3), json!("x"), json!([]), json!({ "dependencyHrid": 7 })] {
            assert!(rules().check(&junk).unwrap_err().contains("unknown dependency"), "{junk}");
        }
    }

    // exactly the seven allowValue conditions are searchable
    #[test]
    fn only_a_condition_with_a_number_is_searchable() {
        let of = |t: Value| rules().searchable(&t, "abilities", false);
        assert_eq!(of(trigger("self", "current_hp", "less_than_equal", 100.0)), Ok(("absolute", "hp")));
        assert!(of(trigger("self", "mystic_aura", "is_inactive", 0.0)).unwrap_err().contains("ignores the value"));
        assert_eq!(of(trigger("all_enemies", "number_of_active_units", "greater_than_equal", 2.0)), Ok(("count", "units")));
        let (conditions, comparators) = (catalog().get("combatTriggerConditionDetailMap").unwrap(), catalog().get("combatTriggerComparatorDetailMap").unwrap());
        let numeric = |c: &Value| c["allowedComparatorHrids"].as_array().unwrap().iter().any(|m| comparators[m.as_str().unwrap()]["allowValue"] == true);
        let mut in_game: Vec<&str> = conditions.as_object().unwrap().iter().filter(|(_, c)| numeric(c)).map(|(hrid, _)| hrid.as_str()).collect();
        let mut here = SEARCHABLE.map(|(hrid, ..)| hrid);
        in_game.sort();
        here.sort();
        assert_eq!(in_game, here);
    }

    fn bounds() -> Value {
        json!({
            "players": [{ "hrid": "player1", "maxHitpoints": 2025, "maxManapoints": 1750 }, { "hrid": "player2", "maxHitpoints": 900, "maxManapoints": 400 }],
            "party": { "maxHitpoints": 2925, "maxManapoints": 2150, "size": 2 },
            "enemies": { "totalHitpoints": 40000, "totalManapoints": 12000, "targetHitpoints": 9000, "targetManapoints": 3000, "maxSpawnCount": 5 },
        })
    }

    // self bounds come from the OWNING player, not the enemy
    // each dependency resolves to its own ceiling
    #[test]
    fn each_dependency_has_its_own_ceiling() {
        for (dependency, bound, player, want) in [
            ("self", "hp", 0, 2025), ("self", "hp", 1, 900), ("self", "mp", 1, 400), ("targeted_enemy", "hp", 0, 9000), ("targeted_enemy", "mp", 0, 3000), ("all_enemies", "hp", 0, 40000),
            ("all_enemies", "units", 0, 5), ("all_allies", "hp", 0, 2925), ("all_allies", "units", 0, 2), ("all_allies", "percent", 0, 100), ("unknown", "hp", 0, 1),
        ] {
            assert_eq!(max_value(&format!("/combat_trigger_dependencies/{dependency}"), bound, &bounds(), Some(player)), want, "{dependency} {bound}");
        }
    }

    fn player() -> Value {
        json!({
            "hrid": "player1",
            "abilities": [{ "hrid": "/abilities/mystic_aura", "level": 1, "triggers": [trigger("self", "mystic_aura", "is_inactive", 0.0)] },
                { "hrid": "/abilities/fireball", "level": 1, "triggers": [trigger("targeted_enemy", "current_hp", "greater_than_equal", 1.0)] }, null],
            "food": [{ "hrid": "/items/marsberry_donut", "triggers": [trigger("self", "missing_hp", "greater_than_equal", 350.0)] }, null],
            "drinks": [{ "hrid": "/items/wisdom_coffee", "triggers": [trigger("self", "wisdom_coffee", "is_inactive", 0.0)] }],
        })
    }

    fn searchable(players: &[Value]) -> Vec<Value> {
        enumerate(&rules(), players, false).iter().filter(|row| row["searchable"] == true).map(address).collect()
    }

    // enumerateTriggers covers abilities, food AND drinks
    // empty slots are skipped without throwing
    #[test]
    fn every_trigger_is_listed_with_a_reason_or_as_searchable() {
        let rows = enumerate(&rules(), &[player()], false);
        assert_eq!(rows.iter().map(|r| r["slotKind"].as_str().unwrap()).collect::<Vec<_>>(), ["abilities", "abilities", "food", "drinks"]);
        let donut = rows.iter().find(|r| r["slotHrid"] == "/items/marsberry_donut").unwrap();
        assert_eq!((&donut["searchable"], &donut["slotKind"]), (&json!(true), &json!("food")));
        assert_eq!(searchable(&[player()]).len(), 2);
        assert!(rows.iter().all(|r| r["searchable"] == true || r["reason"].is_string()));
        assert!(enumerate(&rules(), &[json!({ "hrid": "p", "abilities": [null, null], "food": [], "drinks": null }), Value::Null], false).is_empty());
    }

    /// The JS threw a TypeError on a null here; a row that says why leaves the rest of the party's triggers usable.
    #[test]
    fn a_junk_trigger_is_a_row_that_cannot_be_searched() {
        let mut player = player();
        player["food"] = json!([{ "hrid": "/items/donut", "triggers": [null, 3, "x", trigger("self", "missing_hp", "greater_than_equal", 5.0)] }]);
        let rows: Vec<Value> = enumerate(&rules(), &[player.clone()], false).into_iter().filter(|row| row["slotKind"] == "food").collect();
        assert_eq!(rows.iter().map(|row| row["searchable"] == true).collect::<Vec<_>>(), [false, false, false, true]);
        assert!(rows[..3].iter().all(|row| row["reason"] == "unknown dependency undefined"), "{rows:?}");
        let (params, rejected) = collect(&rules(), &[player], &rows.iter().map(address).collect::<Vec<_>>(), &bounds(), false);
        assert_eq!((params.len(), rejected.len()), (1, 3));
    }

    // applyValues clones and never mutates the baseline
    #[test]
    fn values_go_into_new_players() {
        let players = [player()];
        let (params, _) = collect(&rules(), &players, &searchable(&players), &bounds(), false);
        assert_eq!(read(&players, &params), [1.0, 350.0]);
        let changed = apply(&players, &params, &[42.0, 900.0]);
        assert_eq!(read(&changed, &params), [42.0, 900.0]);
        assert_eq!(read(&players, &params), [1.0, 350.0]);
        assert_eq!(read(&apply(&players, &params, &[f64::NAN, 7.0]), &params), [1.0, 7.0]);
    }

    // collectSearchParams reports rejections instead of dropping them silently
    #[test]
    fn what_cannot_be_searched_is_given_back_with_the_reason() {
        let at = |kind: &str, slot: Value| json!({ "playerIndex": 0, "slotKind": kind, "slotIndex": slot, "triggerIndex": 0 });
        let selection = [at("abilities", json!(0)), at("abilities", json!(9)), at("nonsense", json!(0)), at("food", json!(0)), at("food", json!(-1)), at("food", json!(1e300)), at("food", Value::Null), Value::Null, json!([1]), json!("x")];
        let (params, rejected) = collect(&rules(), &[player()], &selection, &bounds(), false);
        assert_eq!((params.len(), rejected.len()), (1, 9));
        assert!(rejected.iter().all(|r| r["reason"].is_string()));
    }

    // audit3-e: an infinite derived ceiling is rejected, not gridded
    #[test]
    fn an_infinite_ceiling_is_rejected() {
        let mut bounds = bounds();
        bounds["players"][0]["maxHitpoints"] = "@Infinity".into();
        let (params, rejected) = collect(&rules(), &[player()], &[json!({ "playerIndex": 0, "slotKind": "food", "slotIndex": 0, "triggerIndex": 0 })], &bounds, false);
        assert!(params.is_empty());
        assert_eq!(rejected[0]["reason"], "derived ceiling was not finite");
    }

    // countConditions counts every slot kind
    #[test]
    fn every_kind_of_slot_counts() {
        assert_eq!(count(&[player()]), 4);
        assert_eq!(count(&[player(), player()]), 8);
        assert_eq!(count(&[]), 0);
    }

    // enumerateTriggers names the player who owns each trigger
    #[test]
    fn a_row_names_its_player_or_nobody() {
        let named = |name: Value| {
            let mut p = player();
            p["name"] = name;
            enumerate(&rules(), &[p], false)[0]["playerName"].clone()
        };
        assert_eq!(enumerate(&rules(), &[player()], false)[0]["playerName"], Value::Null);
        assert_eq!([named(json!(" Alice ")), named(json!("  ")), named(json!(7))], [json!("Alice"), Value::Null, Value::Null]);
    }

    // food and drink triggers are listed with a reason, not hidden, in a labyrinth
    // a consumable address is rejected by collectSearchParams in a labyrinth
    #[test]
    fn a_labyrinth_has_no_food_to_search() {
        let mut p = player();
        p["drinks"][0]["triggers"] = json!([trigger("self", "missing_mp", "greater_than_equal", 40.0)]);
        let rows = enumerate(&rules(), &[p.clone()], true);
        assert_eq!(rows.len(), 4, "every trigger is still reported");
        for row in &rows[2..] {
            assert_eq!((&row["searchable"], &row["reason"]), (&json!(false), &json!(LABYRINTH_CONSUMABLE_REASON)));
        }
        let selection = searchable(&[p.clone()]);
        assert_eq!(selection.len(), 3);
        let (params, rejected) = collect(&rules(), &[p.clone()], &selection, &bounds(), true);
        assert_eq!((params.len(), &params[0]["slotKind"]), (1, &json!("abilities")));
        assert!(rejected.iter().all(|r| r["reason"] == LABYRINTH_CONSUMABLE_REASON));
        assert_eq!(collect(&rules(), &[p], &selection, &bounds(), false).0.len(), 3);
    }
}
