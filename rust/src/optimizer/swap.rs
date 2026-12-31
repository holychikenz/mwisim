//! The swaps tried for one player from what the character owns: another food or drink in an open consumable slot, or another piece it
//! can wear in a gear slot.
//!
//! The rules are the game's and the engine's:
//!   * A pouch opens consumable slots. Nothing is slotted twice, a closed slot counts too, and what is swapped in carries the game's
//!     default triggers.
//!   * A piece goes in the slot of its type at the highest enhancement owned, but the one worn at the start goes back as it was. A
//!     two-hander clears the main and off hand, and either of those clears a two-hander; no off hand is tried under a two-hander.
//!   * Combat level requirements are checked against the build. The import dropped what fails any other (characterToStore.js).
//!   * The pouch, belt and charm stay: a player simply wears the best.
//!   * Owned is the posted inventory and whatever is worn or slotted.

use super::candidates::Multipliers;
use super::descent::{with_fields, Changes};
use crate::api::{given, num, obj, to_number, truthy, Failure};
use crate::catalog::Catalog;
use crate::js;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

const MAIN: &str = "/equipment_types/main_hand";
const TWO: &str = "/equipment_types/two_hand";
const OFF: &str = "/equipment_types/off_hand";
const POUCH: &str = "/equipment_types/pouch";
const KINDS: [&str; 2] = ["food", "drinks"];

/// What can vary, and its label: the consumable slots, then the gear slots as the page lists them, less the pouch, belt and charm.
pub const COORDINATES: [(&str, &str); 18] = [
    ("food:0", "Food 1"), ("food:1", "Food 2"), ("food:2", "Food 3"), ("drinks:0", "Drink 1"), ("drinks:1", "Drink 2"), ("drinks:2", "Drink 3"),
    ("/equipment_types/head", "Head"), ("/equipment_types/body", "Body"), ("/equipment_types/legs", "Legs"), ("/equipment_types/feet", "Feet"),
    ("/equipment_types/hands", "Hands"), (MAIN, "Main Hand"), (TWO, "Two Hand"), (OFF, "Off Hand"), ("/equipment_types/back", "Back"),
    ("/equipment_types/neck", "Neck"), ("/equipment_types/earrings", "Earrings"), ("/equipment_types/ring", "Ring"),
];
/// How many of them are consumable slots.
const CONSUMABLE_SLOTS: usize = 6;

const LEVEL_FIELDS: [(&str, &str); 7] = [
    ("/skills/stamina", "staminaLevel"), ("/skills/intelligence", "intelligenceLevel"), ("/skills/attack", "attackLevel"), ("/skills/melee", "meleeLevel"),
    ("/skills/defense", "defenseLevel"), ("/skills/ranged", "rangedLevel"), ("/skills/magic", "magicLevel"),
];

pub fn label_of(coordinate: &str) -> &'static str {
    COORDINATES.iter().find(|(key, _)| *key == coordinate).map_or("", |(_, label)| label)
}

/// The gear slots alone.
pub fn gear() -> impl Iterator<Item = &'static str> {
    COORDINATES[CONSUMABLE_SLOTS..].iter().map(|(key, _)| *key)
}

/// `drinks:2` as `("drinks", 2)`; None for a gear slot.
fn consumable_slot(coordinate: &str) -> Option<(&'static str, usize)> {
    let place = COORDINATES[..CONSUMABLE_SLOTS].iter().position(|(key, _)| *key == coordinate)?;
    Some((KINDS[place / 3], place % 3))
}

fn hrid_of(thing: Option<&Value>) -> Option<&str> {
    thing?.get("hrid")?.as_str()
}

/// What a player wears and slots: `{ equipment, food, drinks }`, three of each.
struct State {
    equipment: Map<String, Value>,
    consumables: [[Value; 3]; 2],
}

impl State {
    fn of(player: &Value) -> State {
        let slotted = |kind: &str| std::array::from_fn(|i| given(player.get(kind).and_then(|list| list.get(i))).cloned().unwrap_or_default());
        State { equipment: player.get("equipment").and_then(Value::as_object).cloned().unwrap_or_default(), consumables: KINDS.map(slotted) }
    }

    fn worn(&self, slot: &str) -> Option<&Value> {
        self.equipment.get(slot).filter(|piece| truthy(Some(piece)))
    }

    fn slotted(&self, kind: &str) -> &[Value; 3] {
        &self.consumables[(kind == KINDS[1]) as usize]
    }

    fn holds(&self, kind: &str, hrid: &str) -> bool {
        self.slotted(kind).iter().any(|c| hrid_of(Some(c)) == Some(hrid))
    }

    fn to_json(&self) -> Value {
        let [food, drinks] = &self.consumables;
        obj!({ "equipment": self.equipment.clone(), "food": food.to_vec(), "drinks": drinks.to_vec() })
    }
}

/// What one player may wear and slot, and which of it is tried.
pub struct Swaps {
    start: State,
    /// The highest enhancement owned, by item.
    best: BTreeMap<String, f64>,
    /// What fits each gear slot and kind of consumable, by hrid.
    pool: BTreeMap<String, Vec<String>>,
    /// The ticked items; None, the defaults: every food and drink with a price, and gear that needs the skills of the piece worn now.
    allowed: Option<HashSet<String>>,
    /// Consumables that the objective would count as free, for want of a price.
    unpriced: HashSet<String>,
    items: Rc<Value>,
}

impl Swaps {
    /// `owned`: `[{ itemHrid, enhancementLevel }]`. `consumables`: whether food and drinks are swapped at all.
    pub fn of(catalog: &Catalog, player: &Value, owned: Option<&Value>, allowed: Option<HashSet<String>>, consumables: bool, unpriced: impl Fn(&str) -> bool) -> Result<Swaps, Failure> {
        let (items, max, start) = (catalog.get("itemDetailMap")?, Multipliers::of(catalog)?.max_level(), State::of(player));
        let mut best: BTreeMap<String, f64> = BTreeMap::new();
        let mut own = |hrid: Option<&Value>, enhancement: Option<&Value>| {
            let Some(hrid) = hrid.and_then(Value::as_str).filter(|hrid| items.get(hrid).is_some()) else { return };
            let level = to_number(enhancement).floor();
            let level = js::min(max, js::max(0.0, if level.is_nan() { 0.0 } else { level }));
            let most = best.entry(hrid.into()).or_insert(0.0);
            *most = js::max(*most, level);
        };
        for entry in owned.and_then(Value::as_array).into_iter().flatten() {
            own(entry.get("itemHrid"), entry.get("enhancementLevel"));
        }
        for piece in start.equipment.values() {
            own(piece.get("hrid"), piece.get("enhancementLevel"));
        }
        // Slotted means owned: a descent may put it back.
        for consumable in start.consumables.iter().flatten() {
            own(consumable.get("hrid"), None);
        }
        let mut swaps = Swaps { start, best, pool: BTreeMap::new(), allowed, unpriced: HashSet::new(), items };
        for hrid in swaps.best.keys() {
            let kind = swaps.kind(hrid);
            let place = match kind {
                Some(_) => kind.filter(|_| consumables),
                None => swaps.gear_slot(hrid).filter(|_| swaps.meets(player, hrid)),
            };
            let Some(place) = place else { continue };
            if kind.is_some() && unpriced(hrid) {
                swaps.unpriced.insert(hrid.clone());
            }
            swaps.pool.entry(place.into()).or_default().push(hrid.clone());
        }
        Ok(swaps)
    }

    fn name(&self, hrid: Option<&str>) -> String {
        let Some(hrid) = hrid else { return "empty".into() };
        given(self.items.get(hrid).and_then(|item| item.get("name"))).map_or(hrid.into(), |name| js::to_text(Some(name)))
    }

    /// As the page sorts food from drinks (useGameData.js).
    fn kind(&self, hrid: &str) -> Option<&'static str> {
        let item = &self.items[hrid];
        let usable = item.get("consumableDetail").and_then(|c| c.get("usableInActionTypeMap")).and_then(|m| m.get("/action_types/combat"));
        let category = item.get("categoryHrid").and_then(Value::as_str).filter(|_| truthy(usable))?;
        if category.contains("drink") { Some(KINDS[1]) } else { category.contains("food").then_some(KINDS[0]) }
    }

    fn gear_slot(&self, hrid: &str) -> Option<&'static str> {
        let slot = self.items[hrid].get("equipmentDetail")?.get("type")?.as_str()?;
        gear().find(|s| *s == slot)
    }

    fn requirements(&self, hrid: &str) -> impl Iterator<Item = (&str, Option<&Value>)> {
        let list = self.items.get(hrid).and_then(|item| item.get("equipmentDetail")).and_then(|e| e.get("levelRequirements")).and_then(Value::as_array);
        list.into_iter().flatten().map(|r| (r.get("skillHrid").and_then(Value::as_str).unwrap_or(""), r.get("level")))
    }

    fn meets(&self, player: &Value, hrid: &str) -> bool {
        self.requirements(hrid).all(|(skill, level)| LEVEL_FIELDS.iter().find(|(s, _)| *s == skill).is_none_or(|(_, field)| to_number(player.get(field)) >= to_number(level)))
    }

    fn skills(&self, hrid: Option<&str>) -> Vec<&str> {
        let mut skills: Vec<&str> = hrid.into_iter().flat_map(|hrid| self.requirements(hrid)).map(|(skill, _)| skill).collect();
        skills.sort_unstable();
        skills
    }

    fn is_default(&self, place: &str, hrid: &str) -> bool {
        if KINDS.contains(&place) {
            return !self.unpriced.contains(hrid);
        }
        self.start.worn(place).is_some_and(|worn| self.skills(Some(hrid)) == self.skills(hrid_of(Some(worn))))
    }

    /// What it starts with is tried, ticked or not, since the panel lists only the alternatives: a descent may put it back.
    fn tried(&self, place: &str, hrid: &str) -> bool {
        let started = || self.start.equipment.values().chain(self.start.consumables.iter().flatten()).any(|x| hrid_of(Some(x)) == Some(hrid));
        self.allowed.as_ref().map_or_else(|| self.is_default(place, hrid), |allowed| allowed.contains(hrid)) || started()
    }

    fn pool(&self, place: &str) -> &[String] {
        self.pool.get(place).map_or(&[], Vec::as_slice)
    }

    /// How many slots of a kind a player opens.
    fn open(&self, state: &State, kind: &str) -> usize {
        let field = if kind == KINDS[0] { "foodSlots" } else { "drinkSlots" };
        let pouch = hrid_of(state.worn(POUCH)).and_then(|hrid| self.items.get(hrid)).and_then(|item| item.pointer("/equipmentDetail/combatStats"));
        let more = to_number(pouch.and_then(|stats| stats.get(field)));
        js::min(3.0, 1.0 + if more.is_nan() { 0.0 } else { more }).ceil() as usize
    }

    fn food_or_drink(&self, kind: &str, hrid: &str) -> Value {
        let started = self.start.slotted(kind).iter().find(|c| hrid_of(Some(c)) == Some(hrid));
        started.cloned().unwrap_or_else(|| obj!({ "hrid": hrid, "triggers": self.items[hrid]["consumableDetail"]["defaultCombatTriggers"].as_array().cloned().unwrap_or_default() }))
    }

    /// Slot by slot what differs, as the page applies it, and as a label.
    fn changes(&self, from: &State, to: &State) -> (Vec<Value>, String) {
        let piece = |state: &State, slot: &str| state.worn(slot).map(|p| (js::to_text(p.get("hrid")), given(p.get("enhancementLevel")).map_or("0".into(), |e| js::to_text(Some(e)))));
        let slots = from.equipment.keys().chain(to.equipment.keys().filter(|slot| !from.equipment.contains_key(*slot)));
        let changed = |state: &State, kind: &str, i: usize| hrid_of(Some(&state.slotted(kind)[i])).map(String::from);
        let (mut changes, mut labels) = (Vec::new(), Vec::new());
        let mut label = |place: &str, was: Option<&str>, is: Option<&str>| labels.push(format!("{}: {} → {}", label_of(place), self.name(was), self.name(is)));
        for slot in slots.filter(|slot| piece(from, slot) != piece(to, slot)) {
            let (was, is) = (hrid_of(from.worn(slot)), to.worn(slot));
            label(slot, was, hrid_of(is));
            changes.push(obj!({ "kind": "gear", "slot": slot.as_str(), "from": was, "item": is.cloned() }));
        }
        for (place, _) in &COORDINATES[..CONSUMABLE_SLOTS] {
            let Some((kind, i)) = consumable_slot(place) else { continue };
            let (was, is) = (changed(from, kind, i), changed(to, kind, i));
            if was != is {
                label(place, was.as_deref(), is.as_deref());
                changes.push(obj!({ "kind": kind, "index": i, "from": was, "item": to.slotted(kind)[i].clone() }));
            }
        }
        (changes, labels.join(", "))
    }

    fn row(&self, id: String, from: &State, to: &State) -> Option<Value> {
        let (changes, label) = self.changes(from, to);
        (!changes.is_empty()).then(|| obj!({ "id": id, "label": label, "state": to.to_json(), "changes": changes }))
    }

    fn offered(&self, state: &State, coordinate: &str) -> Vec<Value> {
        let with = |hrid: &String| {
            let mut next = State { equipment: state.equipment.clone(), consumables: state.consumables.clone() };
            if let Some((kind, i)) = consumable_slot(coordinate) {
                next.consumables[(kind == KINDS[1]) as usize][i] = self.food_or_drink(kind, hrid);
            } else {
                let worn = self.start.worn(coordinate).filter(|worn| hrid_of(Some(worn)) == Some(hrid));
                let piece = worn.cloned().unwrap_or_else(|| obj!({ "hrid": hrid.as_str(), "enhancementLevel": num(self.best[hrid]) }));
                next.equipment.insert(coordinate.into(), piece);
                let cleared: &[&str] = match coordinate { TWO => &[MAIN, OFF], MAIN | OFF => &[TWO], _ => &[] };
                for slot in cleared {
                    next.equipment.shift_remove(*slot);
                }
            }
            self.row(format!("{coordinate}:{hrid}"), state, &next)
        };
        let (place, open) = match consumable_slot(coordinate) {
            Some((kind, i)) => (kind, i < self.open(state, kind)),
            None => (coordinate, coordinate != OFF || state.worn(TWO).is_none()),
        };
        let there = |hrid: &str| if KINDS.contains(&place) { state.holds(place, hrid) } else { hrid_of(state.worn(place)) == Some(hrid) };
        self.pool(place).iter().filter(|hrid| open && !there(hrid) && self.tried(place, hrid)).filter_map(with).collect()
    }

    /// At most how many setups a pass simulates at each seed: the items tried in each slot, less those `offered` never offers there. That
    /// is a consumable slotted at the start, since no swap empties a slot, and the slot's own piece, unless a weapon swap can empty the
    /// slot. The off hand counts under a two-hander only if a main hand, which clears it, is tried.
    pub fn per_pass(&self) -> f64 {
        let tried = |place: &str| self.pool(place).iter().filter(|hrid| self.tried(place, hrid)).count();
        let held = |place: &str| self.pool(place).iter().filter(|hrid| if KINDS.contains(&place) { self.start.holds(place, hrid) } else { hrid_of(self.start.worn(place)) == Some(hrid) }).count();
        let sims = |key: &str| {
            let count = match consumable_slot(key) {
                Some((kind, i)) => if i < self.open(&self.start, kind) { tried(kind) - held(kind) } else { 0 },
                None if key == OFF && self.start.worn(TWO).is_some() && tried(MAIN) == 0 => 0,
                None => {
                    let emptied = match key { MAIN | OFF => tried(TWO) > 0, TWO => tried(MAIN) > 0, _ => false };
                    tried(key) - if emptied { 0 } else { held(key) }
                }
            };
            if count > 0 { count + 1 } else { 0 }
        };
        COORDINATES.iter().map(|(key, _)| sims(key)).sum::<usize>() as f64
    }

    /// For the panel: each slot with something to try, what it holds now, and each owned alternative with its default tick.
    pub fn groups(&self) -> Vec<Value> {
        let group = |place: &str, label: &str, current: String, items: Vec<Value>| (!items.is_empty()).then(|| obj!({ "key": place, "label": label, "current": current, "items": items }));
        let item = |place: &str, hrid: &String, label: String| obj!({ "hrid": hrid.as_str(), "label": label, "default": self.is_default(place, hrid) });
        let consumables = KINDS.iter().zip(["Food", "Drinks"]).filter_map(|(kind, label)| {
            let mut slotted: Vec<&str> = Vec::new();
            for hrid in self.start.slotted(kind).iter().filter_map(|c| hrid_of(Some(c))) {
                if !slotted.contains(&hrid) {
                    slotted.push(hrid);
                }
            }
            let names: Vec<String> = slotted.iter().map(|hrid| self.name(Some(hrid))).collect();
            let named = |hrid: &String| self.name(Some(hrid)) + if self.unpriced.contains(hrid) { " · no price" } else { "" };
            let items = self.pool(kind).iter().filter(|hrid| !slotted.contains(&hrid.as_str())).map(|hrid| item(kind, hrid, named(hrid))).collect();
            group(kind, label, if names.is_empty() { "none".into() } else { names.join(", ") }, items)
        });
        let gear = COORDINATES[CONSUMABLE_SLOTS..].iter().filter_map(|(slot, label)| {
            let now = self.start.worn(slot);
            let current = now.map_or("empty".into(), |p| format!("{} +{}", self.name(hrid_of(now)), given(p.get("enhancementLevel")).map_or("0".into(), |e| js::to_text(Some(e)))));
            let named = |hrid: &String| format!("{} +{}", self.name(Some(hrid)), js::num_str(self.best[hrid]));
            let items = self.pool(slot).iter().filter(|hrid| hrid_of(now) != Some(hrid)).map(|hrid| item(slot, hrid, named(hrid))).collect();
            group(slot, label, current, items)
        });
        consumables.chain(gear).collect()
    }
}

impl Changes for Swaps {
    fn label(&self, coordinate: &str) -> &'static str {
        label_of(coordinate)
    }

    fn offers(&self, player: &Value, coordinate: &str) -> Vec<Value> {
        self.offered(&State::of(player), coordinate)
    }

    fn apply(&self, player: &Value, row: &Value) -> Value {
        with_fields(player, row.get("state").and_then(Value::as_object).into_iter().flatten())
    }

    fn start(&self) -> Value {
        obj!({ "state": self.start.to_json() })
    }

    fn best(&self, player: &Value) -> Option<Value> {
        self.row("best".into(), &self.start, &State::of(player))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::catalog;
    use serde_json::json;

    fn i(name: &str) -> String {
        format!("/items/{name}")
    }

    fn e(slot: &str) -> String {
        format!("/equipment_types/{slot}")
    }

    fn archer() -> Value {
        let mut player = json!({
            "equipment": { "/equipment_types/body": { "hrid": "/items/anchorbound_plate_body", "enhancementLevel": 5 }, "/equipment_types/two_hand": { "hrid": "/items/cursed_bow", "enhancementLevel": 3 } },
            "food": [null, null, null], "drinks": [{ "hrid": "/items/stamina_coffee", "triggers": [] }, null, null], "abilities": [],
        });
        for (_, field) in LEVEL_FIELDS {
            player[field] = 100.into();
        }
        player
    }

    fn with(mut player: Value, slot: &str, name: &str) -> Value {
        player["equipment"][e(slot)] = json!({ "hrid": i(name), "enhancementLevel": 0 });
        player
    }

    fn own(names: &[&str]) -> Value {
        names.iter().map(|name| json!({ "itemHrid": i(name) })).collect()
    }

    fn swaps(player: &Value, owned: Value, allowed: Option<&[&str]>) -> Swaps {
        let allowed = allowed.map(|names| names.iter().map(|name| i(name)).collect());
        Swaps::of(catalog(), player, Some(&owned), allowed, true, |_| false).unwrap()
    }

    fn all(swaps: &Swaps, player: &Value) -> Vec<String> {
        COORDINATES.iter().flat_map(|(key, _)| swaps.offers(player, key)).map(|row| row["id"].as_str().unwrap().to_string()).collect()
    }

    /// The player after the only swap a coordinate offers.
    fn take(swaps: &Swaps, player: &Value, coordinate: &str) -> Value {
        let rows = swaps.offers(player, coordinate);
        assert_eq!(rows.len(), 1, "{coordinate}");
        swaps.apply(player, &rows[0])
    }

    // candidates come only from what is owned or worn
    #[test]
    fn only_what_is_owned_is_tried() {
        let owned = json!([{ "itemHrid": "/items/maelstrom_plate_body", "enhancementLevel": 2 }, { "itemHrid": "/items/defense_coffee" }, { "itemHrid": "/items/not_a_thing" }, { "itemHrid": "__proto__" }, null]);
        let swaps = swaps(&archer(), owned, None);
        assert_eq!(all(&swaps, &archer()), ["drinks:0:/items/defense_coffee", "/equipment_types/body:/items/maelstrom_plate_body"]);
        let row = &swaps.offers(&archer(), &e("body"))[0];
        let piece = json!({ "hrid": "/items/maelstrom_plate_body", "enhancementLevel": 2.0 });
        assert_eq!(row["state"]["equipment"][e("body")], piece);
        assert_eq!(row["changes"], json!([{ "kind": "gear", "slot": e("body"), "from": "/items/anchorbound_plate_body", "item": piece }]));
    }

    // combat requirements are checked against the build
    #[test]
    fn a_piece_the_build_cannot_wear_is_not_tried() {
        for (level, count) in [(94, 0), (95, 1)] {
            let mut player = archer();
            player["defenseLevel"] = level.into();
            assert_eq!(all(&swaps(&player, own(&["maelstrom_plate_body"]), None), &player).len(), count);
        }
    }

    // consumable slots open with the pouch, and nothing is slotted twice
    #[test]
    fn a_pouch_opens_slots_and_nothing_is_slotted_twice() {
        let mut base = archer();
        base["drinks"][1] = json!({ "hrid": "/items/defense_coffee", "triggers": [] });
        let counts = |player: &Value, kind: &str, names: &[&str]| {
            let swaps = swaps(player, own(names), None);
            (0..3).map(|i| swaps.offers(player, &format!("{kind}:{i}")).len()).collect::<Vec<_>>()
        };
        let coffees = ["defense_coffee", "attack_coffee"];
        assert_eq!(counts(&base, "drinks", &coffees), [1, 0, 0]);
        assert_eq!(counts(&with(base.clone(), "pouch", "large_pouch"), "drinks", &coffees), [1, 1, 0]);
        assert_eq!(counts(&with(base, "pouch", "guzzling_pouch"), "drinks", &coffees), [1, 1, 1]);
        assert_eq!(counts(&with(archer(), "pouch", "large_pouch"), "food", &["donut", "cupcake"]), [2, 2, 2]);
    }

    // weapons: no off hand under a two-hander; a main hand clears it and a two-hander clears the main hand
    #[test]
    fn weapons_clear_the_hands_they_need() {
        let names = ["regal_sword", "knights_aegis", "griffin_bulwark"];
        let swaps = swaps(&archer(), own(&names), Some(&names));
        assert!(swaps.offers(&archer(), OFF).is_empty());
        let sword = take(&swaps, &archer(), MAIN);
        assert_eq!(sword["equipment"].get(TWO), None);
        let aegis = take(&swaps, &sword, OFF);
        assert_eq!(aegis["equipment"][OFF]["hrid"], "/items/knights_aegis");
        let bulwark = swaps.offers(&aegis, TWO).into_iter().find(|row| row["id"].as_str().unwrap().ends_with("griffin_bulwark")).unwrap();
        assert_eq!((bulwark["state"]["equipment"].get(MAIN), bulwark["state"]["equipment"].get(OFF)), (None, None));
    }

    // defaults: gear needing the same skills as the slot's item now, and every consumable; `allowed` overrides
    #[test]
    fn like_for_like_is_ticked_until_the_page_says_otherwise() {
        let owned = own(&["maelstrom_plate_body", "griffin_bulwark", "defense_coffee"]);
        let ticked = |swaps: &Swaps, key: &str| swaps.groups().into_iter().find(|g| g["key"] == key).unwrap()["items"][0]["default"].clone();
        let default = swaps(&archer(), owned.clone(), None);
        assert_eq!((ticked(&default, &e("body")), ticked(&default, TWO), ticked(&default, "drinks")), (json!(true), json!(false), json!(true)));
        assert!(!all(&default, &archer()).iter().any(|id| id.contains("griffin_bulwark")));
        assert_eq!(all(&swaps(&archer(), owned, Some(&["griffin_bulwark"])), &archer()), ["/equipment_types/two_hand:/items/griffin_bulwark"]);
    }

    // the pouch, belt and charm are never swapped, even when asked for
    #[test]
    fn the_pouch_belt_and_charm_stay() {
        let player = with(with(with(archer(), "pouch", "large_pouch"), "belt", "talisman_belt"), "charm", "advanced_ranged_charm");
        let names = ["guzzling_pouch", "orions_belt", "expert_ranged_charm"];
        let swaps = swaps(&player, own(&names), Some(&names));
        assert!(all(&swaps, &player).is_empty() && swaps.groups().is_empty());
    }

    // a starting item is always tried, ticked or not, so a descent can put it back
    // a worn piece swapped out and back returns at its worn enhancement, not the best owned
    #[test]
    fn a_worn_piece_goes_back_as_it_was_worn() {
        let owned = json!([{ "itemHrid": "/items/maelstrom_plate_body" }, { "itemHrid": "/items/anchorbound_plate_body", "enhancementLevel": 8 }]);
        let swaps = swaps(&archer(), owned, Some(&["maelstrom_plate_body"]));
        let back = take(&swaps, &take(&swaps, &archer(), &e("body")), &e("body"));
        assert_eq!(back["equipment"][e("body")], archer()["equipment"][e("body")]);
        assert_eq!(swaps.best(&back), None, "back at the start");
    }

    // a starting consumable swapped out and back keeps the user's own triggers, not the game defaults
    #[test]
    fn a_slotted_drink_goes_back_with_its_own_triggers() {
        let mut player = archer();
        player["drinks"][0]["triggers"] = json!([{ "conditionHrid": "/combat_trigger_conditions/current_hp", "value": 1 }]);
        let swaps = swaps(&player, own(&["defense_coffee"]), Some(&["defense_coffee"]));
        let swapped = take(&swaps, &player, "drinks:0");
        assert_eq!(swapped["drinks"][0]["triggers"], catalog().get("itemDetailMap").unwrap()["/items/defense_coffee"]["consumableDetail"]["defaultCombatTriggers"]);
        assert_eq!(take(&swaps, &swapped, "drinks:0")["drinks"], player["drinks"]);
    }

    // the descent estimate counts the off hand only where candidatesAt can offer one
    // the descent estimate counts only what is offered: never the slot's own piece or a slotted consumable, unless a weapon swap empties the slot
    #[test]
    fn a_pass_counts_only_what_can_be_offered() {
        let per_pass = |names: &[&str]| swaps(&archer(), own(names), Some(&["knights_aegis", "regal_sword"])).per_pass();
        assert_eq!(per_pass(&[]), 0.0);
        assert_eq!(per_pass(&["knights_aegis"]), 0.0, "under the bow, with nothing to clear it");
        // A main hand clears the bow, and the emptied slot then offers it back.
        assert_eq!(per_pass(&["regal_sword"]), 4.0);
        assert_eq!(per_pass(&["knights_aegis", "regal_sword"]), 6.0);
        let sword = swaps(&archer(), own(&["regal_sword"]), Some(&["regal_sword"]));
        assert_eq!(sword.offers(&take(&sword, &archer(), MAIN), TWO).len(), 1);
    }
}
