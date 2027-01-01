//! The ability changes tried for one player: another owned ability in a slot, or another cast order of slots 1 to 4.
//!
//! The rules are the game's and the engine's:
//!   * Slot i (0 is the special) unlocks at a base intelligence of `abilitySlotsLevelRequirementList[i + 1]`. A locked slot is never
//!     filled or changed.
//!   * Slot 0 takes special abilities only, slots 1 to 4 the rest.
//!   * No ability is slotted twice, and only owned ones are tried, never a monster's, whatever an old store says is owned.
//!   * The engine casts an ability with no triggers always, and reads the game's defaults only for one that has no list at all. So an
//!     ability swapped in carries a list: the one its loadout remembers for it, else the defaults. One that stays keeps its own, and a
//!     new order moves it with the ability.

use super::descent::{with_fields, Changes};
use crate::api::{entries, given, num, num_or_null, obj, to_number, truthy, Failure};
use crate::buffs_config::MONSTER_ABILITIES;
use crate::catalog::Catalog;
use crate::js;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

/// What can vary: each slot, and the cast order.
pub const COORDINATES: [&str; 6] = ["s0", "s1", "s2", "s3", "s4", "order"];
/// As the page names the slots, and the order.
const LABELS: [&str; 6] = ["Aura", "Ability 1", "Ability 2", "Ability 3", "Ability 4", "Cast order"];
const ORDER: usize = 5;

fn place_of(coordinate: &str) -> Option<usize> {
    COORDINATES.iter().position(|c| *c == coordinate)
}

pub fn label_of(coordinate: &str) -> &'static str {
    place_of(coordinate).map_or("", |i| LABELS[i])
}

/// Whether a player casts from ability slot `i` (0 to 4). `requirements`: abilitySlotsLevelRequirementList.
pub fn slot_unlocked(requirements: &Value, player: &Value, i: usize) -> bool {
    let list = requirements.as_array().map_or(&[][..], Vec::as_slice);
    list.is_empty() || list.get(i + 1).is_some_and(|needs| to_number(player.get("intelligenceLevel")) >= to_number(Some(needs)))
}

fn hrid_of(slot: &Value) -> Option<&str> {
    slot.get("hrid").filter(|h| truthy(Some(h))).and_then(Value::as_str)
}

/// A slot's own list of triggers, if it has one.
fn triggers_of(slot: &Value) -> Option<&Vec<Value>> {
    slot.get("triggers").and_then(Value::as_array)
}

/// The game's names for abilities and for what their triggers test.
pub struct Words {
    abilities: Rc<Value>,
    dependencies: Rc<Value>,
    conditions: Rc<Value>,
    comparators: Rc<Value>,
}

impl Words {
    pub fn of(catalog: &Catalog) -> Result<Words, Failure> {
        Ok(Words {
            abilities: catalog.get("abilityDetailMap")?,
            dependencies: catalog.get("combatTriggerDependencyDetailMap")?,
            conditions: catalog.get("combatTriggerConditionDetailMap")?,
            comparators: catalog.get("combatTriggerComparatorDetailMap")?,
        })
    }

    pub fn name(&self, ability: Option<&str>) -> String {
        let Some(hrid) = ability else { return "empty".into() };
        named(&self.abilities, Some(&hrid.into()))
    }

    /// An ability's triggers in the game's words, all of which must hold: "My Missing HP >= 500 and My Toughness Is Inactive".
    pub fn triggers(&self, ability: &Value) -> String {
        let defaults = || self.abilities.get(hrid_of(ability)?).and_then(|a| given(a.get("defaultCombatTriggers")));
        let list = given(ability.get("triggers")).or_else(defaults).and_then(Value::as_array);
        let text = |t: &Value| {
            let comparator = t.get("comparatorHrid");
            let mut words = vec![named(&self.dependencies, t.get("dependencyHrid")), named(&self.conditions, t.get("conditionHrid")), named(&self.comparators, comparator)];
            if truthy(comparator.and_then(Value::as_str).and_then(|c| self.comparators.get(c)).and_then(|c| c.get("allowValue"))) {
                words.push(given(t.get("value")).map_or("0".into(), |v| js::to_text(Some(v))));
            }
            words.join(" ")
        };
        let texts: Vec<String> = list.into_iter().flatten().map(text).collect();
        if texts.is_empty() { "whenever ready".into() } else { texts.join(" and ") }
    }

    /// The label of the same ability with other triggers.
    pub fn other_triggers(&self, was: &Value, is: &Value) -> String {
        format!("{}, other triggers: {} → {}", self.name(hrid_of(is)), self.triggers(was), self.triggers(is))
    }
}

/// `map[hrid].name`, or the hrid of what the map does not have.
pub fn named(map: &Value, hrid: Option<&Value>) -> String {
    let Some(hrid) = given(hrid) else { return String::new() };
    let hrid = js::to_text(Some(hrid));
    given(map.get(&hrid).and_then(|detail| detail.get("name"))).map_or(hrid, |name| js::to_text(Some(name)))
}

/// A player's five slots, null where empty.
fn five(player: &Value) -> Vec<Value> {
    let slotted = player.get("abilities").filter(|a| a.is_array());
    (0..5).map(|i| given(slotted.and_then(|a| a.get(i))).cloned().unwrap_or_default()).collect()
}

/// Every order of a list, the list itself first.
fn permutations(list: &[usize]) -> Vec<Vec<usize>> {
    if list.len() <= 1 {
        return vec![list.to_vec()];
    }
    let mut all = Vec::new();
    for (i, first) in list.iter().enumerate() {
        let rest = [&list[..i], &list[i + 1..]].concat();
        all.extend(permutations(&rest).into_iter().map(|order| [&[*first][..], &order].concat()));
    }
    all
}

/// What one player may slot, and where.
pub struct Abilities {
    start: Vec<Value>,
    /// Level by ability: known ones of at least level 1, and those slotted already.
    owned: BTreeMap<String, f64>,
    unlocked: [bool; 5],
    /// The triggers a loadout remembers for an ability; none, the game's defaults. An empty list is one: cast whenever ready.
    remembered: HashMap<String, Vec<Value>>,
    requirements: Rc<Value>,
    words: Words,
}

impl Abilities {
    /// `owned`: `{ ability: level }`. `memory`: `{ ability: triggers }`.
    pub fn of(catalog: &Catalog, player: &Value, owned: Option<&Value>, memory: Option<&Value>) -> Result<Abilities, Failure> {
        let (words, requirements, start) = (Words::of(catalog)?, catalog.get("abilitySlotsLevelRequirementList")?, five(player));
        let players = |hrid: &str| words.abilities.get(hrid).is_some() && !MONSTER_ABILITIES.contains(&hrid);
        let level = |v: Option<&Value>| to_number(v).floor();
        let mut may: BTreeMap<String, f64> = entries(owned).into_iter().filter(|(hrid, _)| players(hrid)).map(|(hrid, v)| (hrid.clone(), level(Some(v)))).filter(|(_, level)| *level >= 1.0).collect();
        for slot in &start {
            if let Some(hrid) = hrid_of(slot).filter(|hrid| players(hrid)) {
                let level = level(slot.get("level"));
                may.entry(hrid.into()).or_insert(js::max(1.0, if js::truthy(level) { level } else { 1.0 }));
            }
        }
        let list = |v: &Value| v.as_array().filter(|list| list.iter().all(|t| t.is_object() || t.is_array())).cloned();
        let remembered = entries(memory).into_iter().filter(|(hrid, _)| words.abilities.get(*hrid).is_some()).filter_map(|(hrid, v)| Some((hrid.clone(), list(v)?))).collect();
        Ok(Abilities { unlocked: std::array::from_fn(|i| slot_unlocked(&requirements, player, i)), start, owned: may, remembered, requirements, words })
    }

    fn special(&self, hrid: &str) -> bool {
        truthy(self.words.abilities.get(hrid).and_then(|a| a.get("isSpecialAbility")))
    }

    /// The owned abilities that are not among `slots`, by hrid. A locked slot counts: an ability in it is not slotted again.
    fn spare(&self, slots: &[Value]) -> Vec<(&String, f64)> {
        let slotted: HashSet<&str> = slots.iter().filter_map(hrid_of).collect();
        self.owned.iter().filter(|(hrid, _)| !slotted.contains(hrid.as_str())).map(|(hrid, level)| (hrid, *level)).collect()
    }

    /// Slots 1 to 4 that are unlocked.
    fn open(&self) -> Vec<usize> {
        (1..5).filter(|i| self.unlocked[*i]).collect()
    }

    fn swaps(&self, slots: &[Value], slot: usize) -> Vec<Value> {
        if !self.unlocked[slot] {
            return Vec::new();
        }
        let into = |(hrid, level): (&String, f64)| {
            let defaults = || self.words.abilities[hrid]["defaultCombatTriggers"].as_array().cloned().unwrap_or_default();
            let triggers = self.remembered.get(hrid).cloned().unwrap_or_else(defaults);
            let mut next = slots.to_vec();
            next[slot] = obj!({ "hrid": hrid.as_str(), "level": num(level), "triggers": triggers });
            let label = format!("{}: {} → {}", LABELS[slot], self.words.name(hrid_of(&slots[slot])), self.words.name(Some(hrid)));
            obj!({ "id": format!("s{slot}:{hrid}"), "label": label, "slot": slot, "to": hrid.as_str(), "abilities": next })
        };
        self.spare(slots).into_iter().filter(|(hrid, _)| self.special(hrid) == (slot == 0)).map(into).collect()
    }

    fn orders(&self, slots: &[Value]) -> Vec<Value> {
        let filled: Vec<usize> = self.open().into_iter().filter(|i| truthy(Some(&slots[*i]))).collect();
        let row = |order: Vec<usize>| {
            let mut next = slots.to_vec();
            for (to, from) in filled.iter().zip(&order) {
                next[*to] = slots[*from].clone();
            }
            let ids: Vec<String> = order.iter().map(usize::to_string).collect();
            let names: Vec<String> = order.iter().map(|i| self.words.name(hrid_of(&slots[*i]))).collect();
            obj!({ "id": format!("order:{}", ids.join("-")), "label": format!("Cast order: {}", names.join(" → ")), "abilities": next })
        };
        permutations(&filled).into_iter().skip(1).map(row).collect() // the first is the order they are in
    }

    fn offered(&self, slots: &[Value], coordinate: &str) -> Vec<Value> {
        match place_of(coordinate) {
            Some(ORDER) => self.orders(slots),
            Some(slot) => self.swaps(slots, slot),
            None => Vec::new(),
        }
    }

    /// For the panel: each coordinate's label, whether and at what intelligence it unlocks, and how many changes it offers now.
    pub fn summary(&self) -> Vec<Value> {
        let row = |(i, key): (usize, &&str)| {
            let level = if i == ORDER { None } else { given(self.requirements.get(i + 1)) };
            obj!({
                "key": *key, "label": LABELS[i], "unlocked": i == ORDER || self.unlocked[i], "unlockLevel": num_or_null(level.map(|v| to_number(Some(v)))),
                "count": self.offered(&self.start, key).len(),
            })
        };
        COORDINATES.iter().enumerate().map(row).collect()
    }

    /// At most how many setups a pass over `coordinates` simulates at each seed, for a loadout the game can have. A slot never offers
    /// more than it does now, since moves only fill or swap. A cast order counts the open slots that are filled or can be: each fill
    /// takes an ability that is not slotted and not special.
    pub fn per_pass(&self, coordinates: &[&str]) -> f64 {
        let open = self.open();
        let spare = self.spare(&self.start).into_iter().filter(|(hrid, _)| !self.special(hrid)).count();
        let sims = |key: &&str| {
            if *key == COORDINATES[ORDER] {
                let k = open.len().min(open.iter().filter(|i| truthy(Some(&self.start[**i]))).count() + spare);
                return if k >= 2 { (1..=k).product() } else { 0 }; // k! - 1 orders and the baseline
            }
            let count = self.offered(&self.start, key).len();
            if count > 0 { count + 1 } else { 0 }
        };
        coordinates.iter().map(sims).sum::<usize>() as f64
    }
}

impl Changes for Abilities {
    fn label(&self, coordinate: &str) -> &'static str {
        label_of(coordinate)
    }

    fn offers(&self, player: &Value, coordinate: &str) -> Vec<Value> {
        self.offered(&five(player), coordinate)
    }

    fn apply(&self, player: &Value, row: &Value) -> Value {
        with_fields(player, row.as_object().into_iter().flatten().filter(|(key, _)| *key == "abilities"))
    }

    fn start(&self) -> Value {
        obj!({ "abilities": self.start.clone() })
    }

    /// The same abilities with other triggers are a change worth offering: one that was swapped out and back in has its remembered or
    /// default ones.
    fn best(&self, player: &Value) -> Option<Value> {
        let end = five(player);
        let label = |i: usize| {
            let (was, is) = (&self.start[i], &end[i]);
            if hrid_of(was) != hrid_of(is) {
                return Some(format!("{}: {} → {}", LABELS[i], self.words.name(hrid_of(was)), self.words.name(hrid_of(is))));
            }
            // Maps compare by content: the order of a trigger's fields is no difference, that of the list is.
            (triggers_of(was) != triggers_of(is)).then(|| format!("{}: {}", LABELS[i], self.words.other_triggers(was, is)))
        };
        let changes: Vec<String> = (0..5).filter_map(label).collect();
        (!changes.is_empty()).then(|| obj!({ "id": "best", "label": changes.join(", "), "abilities": end }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::catalog;
    use serde_json::json;

    fn a(name: &str) -> String {
        format!("/abilities/{name}")
    }

    fn trigger(value: u32) -> Value {
        json!({ "dependencyHrid": "/combat_trigger_dependencies/self", "conditionHrid": "x", "comparatorHrid": "y", "value": value })
    }

    /// Slotted, with a trigger that is not the game's default.
    fn slot(name: &str) -> Value {
        json!({ "hrid": a(name), "level": 1, "triggers": [trigger(name.len() as u32)] })
    }

    fn owned(names: &[&str]) -> Value {
        names.iter().map(|n| (a(n), json!(1))).collect()
    }

    fn player(intelligence: u32, abilities: Value) -> Value {
        json!({ "intelligenceLevel": intelligence, "abilities": abilities })
    }

    fn of(player: &Value, owned: Value, memory: Value) -> Abilities {
        Abilities::of(catalog(), player, Some(&owned), Some(&memory)).unwrap()
    }

    fn all(abilities: &Abilities, player: &Value) -> Vec<Value> {
        COORDINATES.iter().flat_map(|key| abilities.offers(player, key)).collect()
    }

    fn defaults(name: &str) -> Value {
        catalog().get("abilityDetailMap").unwrap()[a(name)]["defaultCombatTriggers"].clone()
    }

    fn slotted(row: &Value) -> Vec<&str> {
        row["abilities"].as_array().unwrap().iter().filter_map(hrid_of).collect()
    }

    /// Two auras' worth of swaps, two open combat slots, and an ability parked in a locked one.
    fn half_locked() -> (Value, Value) {
        (player(20, json!([slot("critical_aura"), slot("berserk"), null, slot("precision"), null])), owned(&["critical_aura", "fierce_aura", "mystic_aura", "berserk", "cleave", "maim", "precision"]))
    }

    // slots unlock at the engine's base-intelligence levels
    #[test]
    fn slots_unlock_with_intelligence() {
        for (level, count) in [(1, 2), (19, 2), (20, 3), (50, 4), (90, 5)] {
            let abilities = of(&player(level, json!([])), json!({}), Value::Null);
            assert_eq!(abilities.unlocked.iter().filter(|open| **open).count(), count, "intelligence {level}");
        }
    }

    // monster-only abilities are never offered to a player
    // only owned abilities are tried, and none is slotted twice
    #[test]
    fn only_a_players_own_abilities_are_tried_and_none_twice() {
        let (player, mine) = half_locked();
        let mut posted = mine.clone();
        for (hrid, level) in [("/abilities/promote", 1), ("/abilities/dragonbreath", 1), ("/abilities/meteor_shower", 1), ("/abilities/not_a_thing", 5), ("__proto__", 3), ("/abilities/poke", 0)] {
            posted[hrid] = level.into();
        }
        let abilities = of(&player, posted, Value::Null);
        assert_eq!(abilities.owned.keys().collect::<HashSet<_>>(), mine.as_object().unwrap().keys().collect());
        for row in all(&abilities, &player) {
            let hrids = slotted(&row);
            assert_eq!(hrids.iter().collect::<HashSet<_>>().len(), hrids.len(), "{}", row["id"]);
            assert_ne!(row["to"], a("precision"), "it is in a locked slot");
        }
    }

    // locked slots are never changed; slot 0 takes specials only, the rest never
    #[test]
    fn a_locked_slot_stays_and_only_the_first_takes_specials() {
        let (player, mine) = half_locked();
        let abilities = of(&player, mine, Value::Null);
        let counts: Vec<usize> = COORDINATES.iter().map(|key| abilities.offers(&player, key).len()).collect();
        assert_eq!(counts, [2, 2, 2, 0, 0, 0]);
        for row in all(&abilities, &player) {
            assert_eq!((&row["abilities"][3], &row["abilities"][4]), (&player["abilities"][3], &Value::Null));
            assert_eq!(abilities.special(row["to"].as_str().unwrap()), row["slot"] == 0, "{}", row["id"]);
        }
    }

    // a swapped-in ability carries copies of the game's default triggers; kept slots keep theirs
    // a swapped-in ability carries the triggers its loadout remembers; [] is kept (cast whenever ready); none or junk means the game defaults
    #[test]
    fn a_swapped_in_ability_has_its_remembered_triggers_or_the_defaults() {
        let player = player(20, json!([slot("critical_aura"), slot("berserk"), null, null, null]));
        let memory = json!({ "/abilities/cleave": [trigger(42)], "/abilities/maim": [], "/abilities/fierce_aura": "junk", "/abilities/poke": [7], "/abilities/not_a_thing": [trigger(42)] });
        let abilities = of(&player, owned(&["critical_aura", "fierce_aura", "berserk", "cleave", "maim", "poke", "provoke", "scratch"]), memory);
        let rows = all(&abilities, &player);
        for (name, triggers) in [("cleave", json!([trigger(42)])), ("maim", json!([])), ("fierce_aura", defaults("fierce_aura")), ("poke", defaults("poke")), ("scratch", defaults("scratch")), ("provoke", json!([]))] {
            let row = rows.iter().find(|row| row["to"] == a(name)).unwrap();
            assert_eq!(row["abilities"][row["slot"].as_u64().unwrap() as usize]["triggers"], triggers, "{name}");
        }
        for row in &rows {
            for i in (0..3).filter(|i| row["slot"] != *i) {
                assert_eq!(row["abilities"][i], player["abilities"][i]);
            }
        }
        let ids: HashSet<&str> = rows.iter().map(|row| row["id"].as_str().unwrap()).collect();
        assert!(ids.len() == rows.len() && ids.iter().all(|id| !id.contains('#')));
    }

    // cast orders permute the filled unlocked slots 1-4 and move triggers with the ability
    #[test]
    fn a_cast_order_moves_abilities_with_their_triggers() {
        let start = player(90, json!([slot("fierce_aura"), slot("poke"), slot("cleave"), slot("maim"), null]));
        let abilities = of(&start, json!({}), Value::Null);
        let orders = abilities.offers(&start, "order");
        assert_eq!(orders.iter().map(|row| row["id"].as_str().unwrap()).collect::<Vec<_>>(), ["order:1-3-2", "order:2-1-3", "order:2-3-1", "order:3-1-2", "order:3-2-1"]);
        assert_eq!(orders[2]["abilities"], json!([slot("fierce_aura"), slot("cleave"), slot("maim"), slot("poke"), null]));
        assert_eq!(orders[2]["label"], "Cast order: Cleave → Maim → Poke");
        let one = player(90, json!([null, slot("poke"), null, null, null]));
        assert!(of(&one, json!({}), Value::Null).offers(&one, "order").is_empty());
    }

    // estimateDescent counts cast orders only over slots that are, or can be, filled
    #[test]
    fn a_pass_counts_the_orders_of_slots_that_can_be_filled() {
        let start = player(90, json!([null, slot("berserk"), slot("cleave"), null, null]));
        let orders = |names: &[&str]| of(&start, owned(names), Value::Null).per_pass(&["order"]);
        assert_eq!(orders(&["berserk", "cleave"]), 2.0, "nothing to fill the rest with");
        assert_eq!(orders(&["berserk", "cleave", "maim"]), 6.0);
        assert_eq!(orders(&["berserk", "cleave", "maim", "precision", "fierce_aura"]), 24.0, "a special fills no combat slot");
    }

    // coordinateSummary reports counts, locks and unlock levels; the cast order is always open
    #[test]
    fn the_panel_sees_what_is_locked_and_how_much_there_is() {
        let start = player(1, json!([null, slot("poke"), null, null, null]));
        let summary = of(&start, owned(&["poke", "cleave"]), Value::Null).summary();
        assert_eq!(summary.iter().map(|row| row["key"].as_str().unwrap()).collect::<Vec<_>>(), COORDINATES);
        assert_eq!((&summary[1]["count"], &summary[1]["unlocked"]), (&json!(1), &json!(true)));
        assert_eq!(summary[2], json!({ "key": "s2", "label": "Ability 2", "unlocked": false, "unlockLevel": 20.0, "count": 0 }));
        assert_eq!((&summary[5]["unlocked"], &summary[5]["unlockLevel"]), (&json!(true), &Value::Null));
    }

    // bestCandidate: the same triggers with their keys in another order are no change; another list order is
    #[test]
    fn the_same_triggers_written_otherwise_are_no_change() {
        let poke = |triggers: Value| player(90, json!([null, { "hrid": a("poke"), "level": 1, "triggers": triggers }, null, null, null]));
        let reordered: Value = trigger(1).as_object().unwrap().iter().rev().map(|(k, v)| (k.clone(), v.clone())).collect();
        let abilities = of(&poke(json!([trigger(1), trigger(2)])), owned(&["poke"]), Value::Null);
        assert_eq!(abilities.best(&poke(json!([reordered, trigger(2)]))), None);
        assert!(abilities.best(&poke(json!([trigger(2), trigger(1)]))).unwrap()["label"].as_str().unwrap().starts_with("Ability 1: Poke, other triggers: "));
    }
}
