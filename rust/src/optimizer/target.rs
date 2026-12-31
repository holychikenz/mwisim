//! What an optimiser run is fought against: a zone, or a labyrinth room. As JSON,
//! `{ kind: "zone" | "labyrinth", zone, labyrinth, error }` with one of the two set, and `dungeon` once [`mark_dungeon`] has seen it.
//!
//! A labyrinth differs in four ways: one monster scaled by the room's level, not a spawn table; no food, drinks or teas, which the
//! game takes at the door (a simulator that lets the build eat predicts clear rates that are too high); supply crates and lab-shop
//! upgrades, which nothing else has; and a 120 s limit per room, so that a run has attempts as well as clears.

use crate::api::{number_or_zero, obj, truthy, Failure};
use crate::buffs_config::{lab_upgrade_buffs, LAB_UPGRADE_DEFS, MAX_LAB_UPGRADE_LEVEL};
use crate::catalog::Catalog;
use crate::js;
use serde_json::{json, Map, Value};

/// The room levels on offer. A level outside is clamped, not refused.
pub const MIN_ROOM_LEVEL: f64 = 1.0;
pub const MAX_ROOM_LEVEL: f64 = 500.0;

pub fn is_labyrinth(target: &Value) -> bool {
    target.get("kind").is_some_and(|k| k == "labyrinth")
}

/// The buffs of supply crates. One the game does not have is skipped, so a typo cannot end up in a buff list.
pub fn crate_buffs(catalog: &Catalog, crates: &[Value]) -> Result<Vec<Value>, Failure> {
    let known = catalog.get("labyrinthCrateDetailMap")?;
    let mut buffs = Vec::new();
    for hrid in crates {
        match known.get(js::to_text(Some(hrid))) {
            Some(Value::Array(all)) => buffs.extend(all.iter().cloned()),
            Some(one) if truthy(Some(one)) => buffs.push(one.clone()),
            _ => {}
        }
    }
    Ok(buffs)
}

pub fn known_crates(catalog: &Catalog) -> Result<Vec<String>, Failure> {
    Ok(catalog.get("labyrinthCrateDetailMap")?.as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default())
}

/// The players with every food and drink slot emptied, as new DTOs.
pub fn strip_consumables(players: &[Value]) -> Vec<Value> {
    let strip = |dto: &Value| {
        let mut dto = dto.as_object().cloned().unwrap_or_default();
        for slots in ["food", "drinks"] {
            dto.insert(slots.into(), json!([null, null, null]));
        }
        Value::Object(dto)
    };
    players.iter().map(strip).collect()
}

/// The players as they are simulated against `target`.
pub fn sim_players(players: &[Value], target: &Value) -> Vec<Value> {
    if is_labyrinth(target) { strip_consumables(players) } else { players.to_vec() }
}

/// The buffs the target adds to the caller's community, seal and guild ones. A zone's own buffs come from the zone.
pub fn extra_buffs(target: &Value) -> Vec<Value> {
    if is_labyrinth(target) { lab_upgrade_buffs(target.get("labyrinth").and_then(|l| l.get("upgrades"))) } else { Vec::new() }
}

/// `body.zone` or `body.labyrinth`, checked and clamped. Both at once is an error, not a silent preference: they have different
/// objectives and different bounds.
pub fn normalise(catalog: &Catalog, body: &Value) -> Result<Value, Failure> {
    let given = |kind: &str, hrid: &str| body.get(kind).filter(|t| truthy(t.get(hrid)));
    let failed = |kind: &str, error: String| Ok(obj!({ "kind": kind, "zone": Value::Null, "labyrinth": Value::Null, "error": error }));
    match (given("zone", "zoneHrid"), given("labyrinth", "labyrinthHrid")) {
        (Some(_), Some(_)) => failed("zone", "Send either a zone or a labyrinth, not both".into()),
        (None, None) => failed("zone", "Zone or labyrinth configuration is required".into()),
        (Some(zone), None) => {
            let hrid = js::to_text(zone.get("zoneHrid"));
            let actions = catalog.get("actionDetailMap")?;
            let Some(action) = actions.get(&hrid).filter(|a| truthy(a.get("combatZoneInfo"))) else { return failed("zone", format!("Unknown combat zone {hrid}")) };
            // The engine scales monsters by formula, so a tier out of range would give a plausible row for a fight the game lacks.
            let max_tier = action.get("maxDifficulty").and_then(Value::as_f64).unwrap_or(5.0);
            let tier = js::min(max_tier, js::max(0.0, number_or_zero(zone.get("difficultyTier")).floor()));
            Ok(obj!({ "kind": "zone", "zone": obj!({ "zoneHrid": hrid, "difficultyTier": tier }), "labyrinth": Value::Null, "error": Value::Null }))
        }
        (None, Some(labyrinth)) => {
            let hrid = js::to_text(labyrinth.get("labyrinthHrid"));
            let monsters = catalog.get("combatMonsterDetailMap")?;
            let Some(monster) = monsters.get(&hrid).filter(|m| truthy(Some(m))) else { return failed("labyrinth", format!("Unknown labyrinth monster {hrid}")) };
            // Scaling by room level means something for these alone: a zone's monster put through it exists nowhere in the game.
            if !truthy(monster.get("isLabyrinthMonster")) {
                return failed("labyrinth", format!("{} is not a labyrinth monster", js::to_text(monster.get("name"))));
            }
            let level = number_or_zero(labyrinth.get("roomLevel")).floor();
            let level = js::min(MAX_ROOM_LEVEL, js::max(MIN_ROOM_LEVEL, level));
            // Dropped here as well as in crate_buffs, so that the echo says which were applied.
            let known = catalog.get("labyrinthCrateDetailMap")?;
            let crates = labyrinth.get("crates").and_then(Value::as_array).into_iter().flatten().map(|c| js::to_text(Some(c)));
            let crates: Vec<String> = crates.filter(|c| truthy(known.get(c))).collect();
            let bought = |field: &str| number_or_zero(labyrinth.get("upgrades").and_then(|u| u.get(field))).floor();
            let upgrades: Map<String, Value> =
                LAB_UPGRADE_DEFS.iter().map(|[field, ..]| (field.to_string(), js::min(MAX_LAB_UPGRADE_LEVEL, js::max(0.0, bought(field))).into())).collect();
            Ok(obj!({
                "kind": "labyrinth", "zone": Value::Null,
                "labyrinth": obj!({ "labyrinthHrid": hrid, "roomLevel": level, "crates": crates, "upgrades": upgrades }), "error": Value::Null,
            }))
        }
    }
}

/// `target` with `dungeon`: a dungeon is fought as a zone, but is ranked on whole runs, not waves. An unknown zone is not one.
pub fn mark_dungeon(catalog: &Catalog, target: &Value) -> Result<Value, Failure> {
    let zone = target.get("zone").and_then(|z| z.get("zoneHrid")).filter(|hrid| !is_labyrinth(target) && truthy(Some(hrid)));
    let dungeon = match zone {
        Some(hrid) => {
            let actions = catalog.get("actionDetailMap")?;
            truthy(actions.get(js::to_text(Some(hrid))).and_then(|a| a.get("combatZoneInfo")).and_then(|z| z.get("isDungeon")))
        }
        None => false,
    };
    let mut target = target.as_object().cloned().unwrap_or_default();
    target.insert("dungeon".into(), dungeon.into());
    Ok(target.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::catalog;

    const CYCLOPS: &str = "/monsters/cyclops";

    fn normal(body: Value) -> Value {
        normalise(catalog(), &body).unwrap()
    }

    fn error(body: Value) -> String {
        normal(body)["error"].as_str().unwrap().into()
    }

    // normaliseTarget accepts a zone and a labyrinth, but never both
    #[test]
    fn a_zone_or_a_labyrinth_but_never_both() {
        let zone = normal(json!({ "zone": { "zoneHrid": "/actions/combat/fly", "difficultyTier": 2 } }));
        assert_eq!((&zone["error"], &zone["kind"], &zone["labyrinth"]), (&Value::Null, &json!("zone"), &Value::Null));
        assert_eq!(zone["zone"]["difficultyTier"], 2.0);
        let lab = normal(json!({ "labyrinth": { "labyrinthHrid": CYCLOPS, "roomLevel": 140 } }));
        assert_eq!((&lab["error"], &lab["kind"], &lab["zone"]), (&Value::Null, &json!("labyrinth"), &Value::Null));
        assert_eq!(lab["labyrinth"]["roomLevel"], 140.0);
        assert!(error(json!({ "zone": { "zoneHrid": "/actions/combat/fly" }, "labyrinth": { "labyrinthHrid": CYCLOPS } })).contains("not both"));
        assert!(error(json!({})).contains("required"));
    }

    // normaliseTarget rejects a monster that is not a labyrinth monster
    #[test]
    fn only_a_labyrinth_monster_will_do() {
        assert!(error(json!({ "labyrinth": { "labyrinthHrid": "/monsters/fly" } })).contains("not a labyrinth monster"));
        assert!(error(json!({ "labyrinth": { "labyrinthHrid": "/monsters/nope" } })).contains("Unknown"));
    }

    // normaliseTarget clamps the room level and drops unknown crates
    #[test]
    fn a_room_is_clamped_and_unknown_crates_are_dropped() {
        let upgrades = json!({ "combatDamage": 900, "attackSpeed": -3 });
        let target = normal(json!({ "labyrinth": { "labyrinthHrid": CYCLOPS, "roomLevel": 99999, "crates": ["/items/expert_tea_crate", "/items/not_a_crate", 17], "upgrades": upgrades } }));
        let room = &target["labyrinth"];
        assert_eq!((&room["roomLevel"], &room["crates"]), (&json!(MAX_ROOM_LEVEL), &json!(["/items/expert_tea_crate"])));
        assert_eq!((&room["upgrades"]["combatDamage"], &room["upgrades"]["attackSpeed"]), (&json!(MAX_LAB_UPGRADE_LEVEL), &json!(0.0)));
        // Zero is a level that was left out.
        assert_eq!(normal(json!({ "labyrinth": { "labyrinthHrid": CYCLOPS, "roomLevel": 0 } }))["labyrinth"]["roomLevel"], 1.0);
    }

    // audit-7b: an unknown zone is refused, and the tier is clamped to the game range
    #[test]
    fn an_unknown_zone_is_refused_and_the_tier_clamped() {
        for hrid in ["/actions/combat/no_such_zone", "/actions/brewing/tea"] {
            assert!(error(json!({ "zone": { "zoneHrid": hrid } })).contains("Unknown combat zone"));
        }
        for (hrid, tier, want) in [("fly", 9, 5.0), ("fly", -2, 0.0), ("fly", 5, 5.0), ("chimerical_den", 4, 2.0)] {
            let zone = json!({ "zoneHrid": format!("/actions/combat/{hrid}"), "difficultyTier": tier });
            assert_eq!(normal(json!({ "zone": zone }))["zone"]["difficultyTier"], want, "{hrid} {tier}");
        }
    }

    // buildCrateBuffs drops unknown crates instead of concatenating undefined
    #[test]
    fn unknown_crates_give_no_buffs() {
        let known = known_crates(catalog()).unwrap();
        let buffs = |crates: Value| crate_buffs(catalog(), crates.as_array().unwrap()).unwrap();
        let some = buffs(json!([known[0], "/items/not_a_crate"]));
        assert!(!some.is_empty() && some.iter().all(Value::is_object));
        assert!(buffs(json!(["/items/not_a_crate", null, 3])).is_empty());
        assert!(buffs(json!([])).is_empty());
    }

    // a labyrinth target strips consumables and adds its upgrades; a zone does neither
    #[test]
    fn a_labyrinth_takes_the_food_and_adds_its_upgrades() {
        let players = [json!({ "hrid": "player1", "food": [{ "hrid": "/items/donut", "triggers": [] }, null, null], "drinks": [{ "hrid": "/items/swiftness_coffee", "triggers": [] }, null, null] })];
        let lab = normal(json!({ "labyrinth": { "labyrinthHrid": CYCLOPS, "roomLevel": 100, "upgrades": { "attackSpeed": 2 } } }));
        let stripped = &sim_players(&players, &lab)[0];
        assert_eq!((&stripped["food"], &stripped["drinks"]), (&json!([null, null, null]), &json!([null, null, null])));
        assert_eq!(extra_buffs(&lab).len(), 1);
        let zone = normal(json!({ "zone": { "zoneHrid": "/actions/combat/fly" } }));
        assert_eq!(sim_players(&players, &zone), players);
        assert!(extra_buffs(&zone).is_empty());
    }

    // stripConsumables leaves equipment and abilities alone
    #[test]
    fn the_rest_of_a_player_is_left_alone() {
        let mut dto = json!({
            "hrid": "player1", "equipment": { "/equipment_types/head": { "hrid": "/items/acrobatic_hood", "enhancementLevel": 3 } },
            "abilities": [{ "hrid": "/abilities/fireball", "level": 10, "triggers": [] }], "food": [{ "hrid": "/items/donut" }], "drinks": [{ "hrid": "/items/swiftness_coffee" }],
        });
        let stripped = strip_consumables(std::slice::from_ref(&dto));
        dto["food"] = json!([null, null, null]);
        dto["drinks"] = json!([null, null, null]);
        assert_eq!(stripped, [dto]);
    }

    // markDungeon flags a dungeon zone and leaves planets alone
    #[test]
    fn only_a_dungeon_is_marked_as_one() {
        for (hrid, want) in [("chimerical_den", true), ("fly", false), ("no_such_zone", false)] {
            let target = mark_dungeon(catalog(), &normal(json!({ "zone": { "zoneHrid": format!("/actions/combat/{hrid}"), "difficultyTier": 0 } }))).unwrap();
            assert_eq!((&target["dungeon"], &target["kind"]), (&json!(want), &json!("zone")), "{hrid}");
        }
    }
}
