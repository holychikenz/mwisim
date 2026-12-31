//! What to level next: the stat a player's weapon damages with, attack, any extra stat asked for and every slotted ability, each some
//! levels higher, and what those levels cost.
//!
//! Experience tables are cumulative, and abilities share the skills' one. An ability levels from books. The page knows levels and not
//! experience, so a player is taken to stand at the start of theirs. The level-gap debuff is on experience only: raising a level
//! changes nothing for the rest of the party.

use crate::api::{num, num_or_null, to_number, truthy, Failure};
use crate::catalog::Catalog;
use crate::js;
use serde_json::{json, Map, Value};
use std::rc::Rc;

pub const DEFAULT_LEVELS: f64 = 10.0;
/// Probed when asked for; the weapon's stat and attack always are.
pub const EXTRA_STATS: [&str; 3] = ["defense", "stamina", "intelligence"];

/// The game data the probes read.
pub struct Tables {
    experience: Vec<f64>,
    items: Rc<Value>,
    abilities: Rc<Value>,
    /// Intelligence to unlock each ability slot, by slot number from 1.
    slots: Rc<Value>,
}

impl Tables {
    pub fn of(catalog: &Catalog) -> Result<Tables, Failure> {
        let experience = catalog.get("levelExperienceTable")?.as_array().into_iter().flatten().map(|v| to_number(Some(v))).collect();
        Ok(Tables { experience, items: catalog.get("itemDetailMap")?, abilities: catalog.get("abilityDetailMap")?, slots: catalog.get("abilitySlotsLevelRequirementList")? })
    }

    pub fn max_level(&self) -> f64 {
        self.experience.len().saturating_sub(1) as f64
    }

    /// From the start of one level to the start of another.
    pub fn xp_between(&self, from: f64, to: f64) -> f64 {
        let at = |level: f64| if level >= 0.0 && level.fract() == 0.0 { self.experience.get(level as usize).copied().unwrap_or(f64::NAN) } else { f64::NAN };
        at(to) - at(from)
    }

    /// The book that trains an ability, and the experience it gives. Promote has none. (No ability finds the first item that is no book.)
    pub fn book_for(&self, ability: Option<&str>) -> Option<(&String, f64)> {
        let detail = |item: &Value| item.get("abilityBookDetail").filter(|d| truthy(Some(d))).cloned();
        let trains = |item: &Value| detail(item).and_then(|d| Some(d.get("abilityHrid")?.as_str()?.to_string()));
        let (hrid, item) = self.items.as_object()?.iter().find(|(_, item)| trains(item).as_deref() == ability)?;
        Some((hrid, to_number(detail(item).as_ref().and_then(|d| d.get("experienceGain")))))
    }

    /// What the auto-attack damages with: ranged and magic by their own level, every other weapon and none by melee.
    pub fn main_stat(&self, player: &Value) -> &'static str {
        let worn = |slot: &str| player.get("equipment").and_then(|e| e.get(slot)).filter(|w| truthy(Some(w)));
        let weapon = worn("/equipment_types/main_hand").or_else(|| worn("/equipment_types/two_hand"));
        let styles = weapon.and_then(|w| self.items.get(w.get("hrid")?.as_str()?)?.pointer("/equipmentDetail/combatStats/combatStyleHrids/0"));
        match styles.and_then(Value::as_str) {
            Some("/combat_styles/ranged") => "ranged",
            Some("/combat_styles/magic") => "magic",
            _ => "melee",
        }
    }

    /// Whether a player casts from ability slot `i` (0 to 4): the engine never does from a locked one.
    pub fn unlocked(&self, player: &Value, i: usize) -> bool {
        let list = self.slots.as_array().map_or(&[][..], Vec::as_slice);
        list.is_empty() || list.get(i + 1).is_some_and(|needs| to_number(player.get("intelligenceLevel")) >= to_number(Some(needs)))
    }
}

/// `floor(value)` within 1..=max; what is no number is `fallback`.
fn whole(value: Option<&Value>, fallback: f64, max: f64) -> f64 {
    let n = to_number(value).floor();
    js::min(max, js::max(1.0, if js::truthy(n) { n } else { fallback }))
}

/// A row for each probe of `player`, `scannable` or, at the top level, not. No id has a '#'.
pub fn rows(tables: &Tables, player: &Value, levels: Option<&Value>, stats: Option<&Value>) -> Vec<Value> {
    let max = tables.max_level();
    let n = whole(levels, DEFAULT_LEVELS, max);
    let level = |value: Option<&Value>| whole(value, 1.0, max);
    // `{ ...head, from, to, step, … }` and its two levels.
    let probe = |head: Value, from: f64| {
        let to = js::min(max, from + n);
        let mut row: Map<String, Value> = if let Value::Object(head) = head { head } else { Map::new() };
        let reason = (to <= from).then(|| format!("already level {}", js::num_str(max)));
        for (key, value) in [("from", num(from)), ("to", num(to)), ("step", num(to - from)), ("requestedStep", num(n)), ("scannable", (to > from).into()), ("reason", reason.into())] {
            row.insert(key.into(), value);
        }
        (row, to)
    };

    let asked: Vec<String> = stats.and_then(Value::as_array).into_iter().flatten().map(|s| js::to_text(Some(s))).collect();
    let mut skills = vec![tables.main_stat(player)];
    for skill in ["attack"].into_iter().chain(EXTRA_STATS.into_iter().filter(|s| asked.iter().any(|a| a == s))) {
        if !skills.contains(&skill) {
            skills.push(skill);
        }
    }
    let mut rows: Vec<Value> = Vec::new();
    for skill in skills {
        let field = format!("{skill}Level");
        let from = level(player.get(&field));
        let (mut row, to) = probe(json!({ "id": format!("stat:{skill}"), "kind": "stat", "skill": skill, "field": field }), from);
        let name = format!("{}{}", skill[..1].to_uppercase(), &skill[1..]);
        row.insert("label".into(), format!("{name} +{}", js::num_str(to - from)).into());
        row.insert("xp".into(), num(tables.xp_between(from, to)));
        rows.push(row.into());
    }
    // One row for an ability, however many slots hold it.
    let mut seen: Vec<&str> = Vec::new();
    for i in (0..5).filter(|i| tables.unlocked(player, *i)) {
        let Some(slot) = player.get("abilities").and_then(|a| a.get(i)) else { continue };
        let Some(hrid) = slot.get("hrid").and_then(Value::as_str).filter(|h| !seen.contains(h)) else { continue };
        let Some(ability) = tables.abilities.get(hrid) else { continue };
        seen.push(hrid);
        let from = level(slot.get("level"));
        let (mut row, to) = probe(json!({ "id": format!("ability:{hrid}"), "kind": "ability", "hrid": hrid }), from);
        let book = tables.book_for(Some(hrid));
        row.insert("label".into(), format!("{} +{} lvls", js::to_text(ability.get("name")), js::num_str(to - from)).into());
        row.insert("bookHrid".into(), book.map(|(hrid, _)| hrid.clone()).into());
        row.insert("books".into(), num_or_null(book.map(|(_, gain)| (tables.xp_between(from, to) / gain).ceil())));
        rows.push(row.into());
    }
    rows
}

/// `players` with `row` applied to player `k`: the stat raised, or the ability in every slot that holds it.
pub fn apply(players: &[Value], k: usize, row: &Value) -> Vec<Value> {
    let mut players = players.to_vec();
    let Some(player) = players.get_mut(k).and_then(Value::as_object_mut) else { return players };
    let to = row.get("to").cloned().unwrap_or_default();
    if row.get("kind").is_some_and(|kind| kind == "stat") {
        player.insert(js::to_text(row.get("field")), to);
    } else if let Some(slots) = player.get_mut("abilities").and_then(Value::as_array_mut) {
        for slot in slots.iter_mut().filter_map(Value::as_object_mut).filter(|slot| slot.get("hrid") == row.get("hrid")) {
            slot.insert("level".into(), to.clone());
        }
    }
    players
}

/// A scanned row with what a level costs, in experience or books, and what the probe gains for it: per million experience, or per book.
pub fn with_costs(mut row: Map<String, Value>) -> Map<String, Value> {
    let of = |key: &str| row.get(key).filter(|v| !v.is_null() && *v != "@undefined").map(|v| to_number(Some(v)));
    let (gain, step) = (of("probeDeltaPct"), to_number(row.get("step")));
    let per = |cost: f64| num_or_null(gain.filter(|_| cost > 0.0).map(|gain| gain / cost));
    let costs = if row.get("kind").is_some_and(|kind| kind == "stat") {
        let xp = to_number(row.get("xp"));
        [("xpPerLevel", num(xp / step)), ("pctPerMillionXp", per(xp / 1e6))]
    } else {
        let books = of("books");
        [("booksPerLevel", num_or_null(books.map(|b| b / step))), ("pctPerBook", per(books.unwrap_or(0.0)))]
    };
    row.extend(costs.map(|(key, value): (&str, Value)| (key.to_string(), value)));
    row
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::catalog;

    fn tables() -> Tables {
        Tables::of(catalog()).unwrap()
    }

    fn wield(slot: &str, item: &str) -> Value {
        json!({ format!("/equipment_types/{slot}"): { "hrid": format!("/items/{item}"), "enhancementLevel": 0 } })
    }

    fn archer(more: Value) -> Value {
        let mut player = json!({ "equipment": wield("two_hand", "cursed_bow"), "attackLevel": 50 });
        player.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        player
    }

    // mainStatOf follows the weapon's first combat style, read as the engine reads the weapon
    #[test]
    fn the_main_stat_is_what_the_weapon_damages_with() {
        let mut both = wield("main_hand", "regal_sword");
        both.as_object_mut().unwrap().extend(wield("two_hand", "cursed_bow").as_object().unwrap().clone());
        for (equipment, stat) in [
            (wield("two_hand", "cursed_bow"), "ranged"), (wield("main_hand", "blazing_trident"), "magic"), (wield("main_hand", "regal_sword"), "melee"),
            (wield("main_hand", "cheese_spear"), "melee"), // trains attack
            (wield("two_hand", "griffin_bulwark"), "melee"), // trains defense
            (both, "melee"), (json!({}), "melee"),
        ] {
            assert_eq!(tables().main_stat(&json!({ "equipment": equipment })), stat, "{equipment}");
        }
    }

    // the level table is the game's
    #[test]
    fn the_level_table_is_the_games() {
        let t = tables();
        assert_eq!((t.experience.len(), t.max_level()), (201, 200.0));
        assert_eq!([1, 2, 100, 199, 200].map(|l| t.experience[l]), [0.0, 33.0, 1e7, 92125192822.0, 1e11]);
        assert_eq!(t.xp_between(1.0, 11.0), 964.0);
    }

    // stat probes stop at 200 and are divided by the levels actually added
    #[test]
    fn a_stat_is_raised_to_the_top_level_at_most() {
        let at = |level: u32, stats: Value| rows(&tables(), &archer(json!({ "rangedLevel": level, "abilities": [] })), Some(&json!(10)), Some(&stats));
        let ranged = |level| { let r = at(level, Value::Null).remove(0); (r["from"].as_f64().unwrap(), r["step"].as_f64().unwrap(), r["xp"].as_f64().unwrap(), r["label"].as_str().unwrap().to_string()) };
        let t = tables();
        assert_eq!(ranged(50), (50.0, 10.0, t.experience[60] - t.experience[50], "Ranged +10".into()));
        assert_eq!(ranged(195), (195.0, 5.0, 33719405047.0, "Ranged +5".into()));
        assert_eq!(ranged(199), (199.0, 1.0, 7874807178.0, "Ranged +1".into()));
        let top = at(200, Value::Null).remove(0);
        assert_eq!((&top["scannable"], &top["reason"]), (&json!(false), &json!("already level 200")));
        let ids = |stats| at(50, stats).iter().map(|r| r["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(ids(Value::Null), ["stat:ranged", "stat:attack"]);
        assert_eq!(ids(json!(["intelligence", "junk", "ranged"])), ["stat:ranged", "stat:attack", "stat:intelligence"]);
    }

    // ability probes: books at 50 or 500 XP, none for Promote, locked slots skipped, one row per ability
    #[test]
    fn an_ability_is_raised_with_books_in_every_open_slot_that_holds_it() {
        let slot = |name: &str, level: u32| json!({ "hrid": format!("/abilities/{name}"), "level": level });
        let abilities = |player: &Value| rows(&tables(), player, Some(&json!(10)), None).into_iter().filter(|r| r["kind"] == "ability").collect::<Vec<_>>();
        let found = abilities(&archer(json!({ "rangedLevel": 50, "intelligenceLevel": 20, "abilities": [slot("promote", 3), slot("poke", 1), slot("rain_of_arrows", 10), slot("cleave", 5), null] })));
        // Cleave's slot opens at intelligence 50.
        assert_eq!(found.iter().map(|r| r["hrid"].as_str().unwrap()).collect::<Vec<_>>(), ["/abilities/promote", "/abilities/poke", "/abilities/rain_of_arrows"]);
        assert_eq!(found.iter().map(|r| r["books"].as_f64()).collect::<Vec<_>>(), [None, Some((964.0f64 / 50.0).ceil()), Some((2959.0f64 / 500.0).ceil())]);
        assert_eq!((&found[2]["label"], &found[2]["bookHrid"]), (&json!("Rain Of Arrows +10 lvls"), &json!("/items/rain_of_arrows")));

        let twice = archer(json!({ "intelligenceLevel": 90, "abilities": [null, slot("poke", 1), null, slot("poke", 1), null] }));
        let pokes = abilities(&twice);
        assert_eq!(pokes.len(), 1);
        let after = apply(&[twice], 0, &pokes[0]);
        assert_eq!((&after[0]["abilities"][1]["level"], &after[0]["abilities"][3]["level"]), (&json!(11.0), &json!(11.0)));
    }
}
