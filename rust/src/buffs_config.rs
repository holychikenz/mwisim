//! The buffs a run gets from outside the fight: community and MooPass, lab-shop upgrades, and the seven combat seals.
//! Finished buff objects, in the shape the engine and the page both read. Shrines are the page's guildBuffs.js.

use crate::api::{num, number_or_zero, obj, to_number, truthy, wrong, Failure};
use crate::js;
use serde_json::{json, Value};

/// A guard: the shop bounds the levels, not we.
pub const MAX_LAB_UPGRADE_LEVEL: f64 = 40.0;
/// Each lab-shop level is worth this much.
const LAB_UPGRADE_STEP: f64 = 0.01;
/// Field of the upgrade levels, buff name, buff type, and which boost it raises.
pub const LAB_UPGRADE_DEFS: [[&str; 4]; 4] = [
    ["combatDamage", "combat_damage", "/buff_types/damage", "ratioBoost"],
    ["attackSpeed", "attack_speed", "/buff_types/attack_speed", "ratioBoost"],
    ["castSpeed", "cast_speed", "/buff_types/cast_speed", "flatBoost"],
    ["criticalRate", "critical_rate", "/buff_types/critical_rate", "flatBoost"],
];

/// Cast by monsters only: the game sells no ability book for them (a test keeps this list equal to that rule).
pub const MONSTER_ABILITIES: [&str; 3] = ["/abilities/promote", "/abilities/dragonbreath", "/abilities/meteor_shower"];

struct Seal {
    /// The item is `/items/seal_of_<name>`, the buff `/buff_uniques/personal_<name>`.
    name: &'static str,
    label: &'static str,
    type_hrid: &'static str,
    ratio: f64,
    flat: f64,
}

const fn seal(name: &'static str, label: &'static str, type_hrid: &'static str, ratio: f64, flat: f64) -> Seal {
    Seal { name, label, type_hrid, ratio, flat }
}

/// In the page's display order.
const SEALS: [Seal; 7] = [
    seal("attack_speed", "Attack Speed (+15%)", "/buff_types/attack_speed", 0.15, 0.0),
    seal("cast_speed", "Cast Speed (+15%)", "/buff_types/cast_speed", 0.0, 0.15),
    seal("combat_drop", "Combat Drop (+15%)", "/buff_types/combat_drop_quantity", 0.0, 0.15),
    seal("critical_rate", "Critical Rate (+10%)", "/buff_types/critical_rate", 0.0, 0.1),
    seal("damage", "Damage (+8%)", "/buff_types/damage", 0.08, 0.0),
    seal("rare_find", "Rare Find (+60%)", "/buff_types/rare_find", 0.0, 0.6),
    seal("wisdom", "Wisdom (+20%)", "/buff_types/wisdom", 0.0, 0.2),
];

impl Seal {
    fn item(&self) -> String {
        format!("/items/seal_of_{}", self.name)
    }

    fn buff(&self) -> Value {
        buff(&format!("personal_{}", self.name), self.type_hrid, self.ratio, self.flat)
    }
}

fn buff(unique: &str, type_hrid: &str, ratio: f64, flat: f64) -> Value {
    obj!({
        "uniqueHrid": format!("/buff_uniques/{unique}"),
        "typeHrid": type_hrid,
        "ratioBoost": num(ratio),
        "ratioBoostLevelBonus": 0,
        "flatBoost": num(flat),
        "flatBoostLevelBonus": 0,
        "startTime": "0001-01-01T00:00:00Z",
        "duration": 0,
    })
}

/// `extra`: `{ mooPass?, comExp?, comDrop? }`, the last two community buff levels. For the whole party, in every kind of run.
pub fn community_buffs(extra: Option<&Value>) -> Result<Vec<Value>, Failure> {
    if extra.is_some_and(Value::is_null) {
        return Err(Failure::Type("Cannot read properties of null (reading 'mooPass')".into()));
    }
    let field = |key| extra.and_then(|e| e.get(key));
    let mut buffs = Vec::new();
    if truthy(field("mooPass")) {
        buffs.push(buff("experience_moo_pass_buff", "/buff_types/wisdom", 0.0, 0.05));
    }
    for (key, unique, type_hrid) in [
        ("comExp", "experience_community_buff", "/buff_types/wisdom"),
        ("comDrop", "combat_community_buff", "/buff_types/combat_drop_quantity"),
    ] {
        let level = to_number(field(key));
        if level > 0.0 {
            buffs.push(buff(unique, type_hrid, 0.0, 0.005 * (level - 1.0) + 0.2));
        }
    }
    Ok(buffs)
}

/// `levels`: `{ combatDamage?, attackSpeed?, castSpeed?, criticalRate? }`. For the labyrinth only: the caller sees to that.
pub fn lab_upgrade_buffs(levels: Option<&Value>) -> Vec<Value> {
    let level = |field: &str| js::max(0.0, number_or_zero(levels.and_then(|l| l.get(field))).floor());
    let bought = LAB_UPGRADE_DEFS.iter().filter(|def| level(def[0]) > 0.0);
    bought
        .map(|[field, key, type_hrid, boost]| {
            let value = js::min(MAX_LAB_UPGRADE_LEVEL, level(field)) * LAB_UPGRADE_STEP;
            let (ratio, flat) = if *boost == "ratioBoost" { (value, 0.0) } else { (0.0, value) };
            buff(&format!("labyrinth_upgrade_{key}"), type_hrid, ratio, flat)
        })
        .collect()
}

/// `{ value: item hrid, label }` per seal.
pub fn seal_options() -> Vec<Value> {
    SEALS.iter().map(|s| json!({ "value": s.item(), "label": s.label })).collect()
}

/// `{ item hrid: { label, buff } }`.
pub fn seal_defs() -> Value {
    SEALS.iter().map(|s| (s.item(), json!({ "label": s.label, "buff": s.buff() }))).collect::<serde_json::Map<_, _>>().into()
}

/// The buffs of a list of seal items. One it does not know is skipped: the list comes from saved sessions and other tools,
/// and a seal the game has added since is no reason not to simulate.
pub fn seal_buffs(hrids: Option<&Value>) -> Result<Vec<Value>, Failure> {
    // What every JS object inherits: looked up in the old table these were found, with no buff.
    const INHERITED: [&str; 12] = [
        "constructor", "hasOwnProperty", "isPrototypeOf", "propertyIsEnumerable", "toLocaleString", "toString", "valueOf",
        "__proto__", "__defineGetter__", "__defineSetter__", "__lookupGetter__", "__lookupSetter__",
    ];
    let hrids = match hrids {
        Some(Value::Array(hrids)) => hrids,
        other if !truthy(other) => return Ok(Vec::new()),
        _ => return Err(wrong("hrids", "an array")),
    };
    let known = |hrid: &str| {
        let buff = SEALS.iter().find(|s| s.item() == hrid).map(Seal::buff);
        buff.or_else(|| INHERITED.contains(&hrid).then(|| "@undefined".into()))
    };
    Ok(hrids.iter().filter_map(|hrid| known(hrid.as_str()?)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::read;

    // monster-only abilities are those without a book, and are never offered to a player (optimizer/ability.rs tests the second half)
    #[test]
    fn monster_abilities_are_those_without_a_book() {
        let data = |name: &str| serde_json::from_str::<Value>(&read(&format!("src/combatsimulator/data/{name}.json"))).unwrap();
        let (abilities, items) = (data("abilityDetailMap"), data("itemDetailMap"));
        let books: Vec<&str> = items.as_object().unwrap().values().filter_map(|i| i["abilityBookDetail"]["abilityHrid"].as_str()).collect();
        for hrid in abilities.as_object().unwrap().keys() {
            assert_eq!(MONSTER_ABILITIES.contains(&hrid.as_str()), !books.contains(&hrid.as_str()), "{hrid}");
        }
    }

    // lab-shop upgrades become ratio or flat boosts, and only when purchased
    // audit3-12: the browser worker builds lab upgrades with the one capped function (its other half: ui/tests/workers.test.mjs)
    #[test]
    fn a_lab_upgrade_is_a_ratio_or_a_flat_boost_and_is_capped() {
        let buffs = |levels: Value| lab_upgrade_buffs(Some(&levels));
        assert!(buffs(json!({})).is_empty() && buffs(json!({ "combatDamage": 0 })).is_empty());
        let both = buffs(json!({ "combatDamage": 5, "castSpeed": 3 }));
        let boosts = |b: &Value| (b["typeHrid"].as_str().unwrap().to_string(), b["ratioBoost"].as_f64(), b["flatBoost"].as_f64());
        assert_eq!(both.iter().map(boosts).collect::<Vec<_>>(), [("/buff_types/damage".into(), Some(0.05), Some(0.0)), ("/buff_types/cast_speed".into(), Some(0.0), Some(0.03))]);
        assert_eq!(buffs(json!({ "combatDamage": MAX_LAB_UPGRADE_LEVEL + 60.0 }))[0]["ratioBoost"], MAX_LAB_UPGRADE_LEVEL * 0.01);
    }

    // resolveSealBuffs returns the finished buff for a known seal
    #[test]
    fn a_known_seal_gives_its_finished_buff() {
        let want = json!({
            "uniqueHrid": "/buff_uniques/personal_damage", "typeHrid": "/buff_types/damage", "ratioBoost": 0.08, "ratioBoostLevelBonus": 0,
            "flatBoost": 0.0, "flatBoostLevelBonus": 0, "startTime": "0001-01-01T00:00:00Z", "duration": 0,
        });
        assert_eq!(seal_buffs(Some(&json!(["/items/seal_of_damage"]))).unwrap(), [want]);
    }

    // resolveSealBuffs skips an unknown hrid rather than throwing
    #[test]
    fn a_seal_it_does_not_know_is_skipped() {
        let count = |hrids: Value| seal_buffs(Some(&hrids)).unwrap().len();
        assert_eq!(count(json!(["/items/seal_of_nothing_in_particular"])), 0);
        assert_eq!(count(json!([])), 0);
        assert!(seal_buffs(None).unwrap().is_empty());
        assert_eq!(count(json!(["/items/seal_of_damage", "/items/not_a_seal", "/items/seal_of_wisdom"])), 2);
    }

    // every SEAL_OPTIONS entry names a real definition
    #[test]
    fn every_seal_on_offer_has_a_buff() {
        let (options, defs) = (seal_options(), seal_defs());
        assert_eq!(options.len(), defs.as_object().unwrap().len());
        for option in &options {
            let def = &defs[option["value"].as_str().unwrap()];
            assert_eq!(option["label"], def["label"]);
            assert_eq!(seal_buffs(Some(&json!([option["value"]]))).unwrap(), [def["buff"].clone()]);
        }
    }
}
