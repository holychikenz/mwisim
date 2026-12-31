//! rust/src/generated.rs: the engine-semantics tables that csim-twin needs, from engineTables.json (beside this crate's Cargo.toml), the game
//! data and rust/src. A stat added to EQUIPMENT_COMBAT_STATS, a trigger condition regrouped, or a buff type added to the data reaches the twin
//! by running this again, and a test below fails until then: a list wrong by omission gives a wrong combat number with no error.

use crate::{data_dir, has_extension, listed, read, read_json, root, write};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const PREFIX: &str = "/buff_types/";

struct Tables {
    /// Engine semantics, not derivable from the game data: five equipment stats are granted by no item, and attackInterval, foodSlots and
    /// drinkSlots come from the weapon and pouch instead.
    equipment: Vec<String>,
    monster_zeroed: Vec<String>,
    monster_residual: Vec<String>,
    conditions: BTreeMap<String, String>,
    buff_types: BTreeSet<String>,
    data_names: Vec<String>,
}

fn engine_tables() -> Result<Value, String> {
    serde_json::from_str(include_str!("../engineTables.json")).map_err(|e| format!("engineTables.json: {e}"))
}

fn strings(tables: &Value, name: &str) -> Result<Vec<String>, String> {
    let all = tables[name].as_array().and_then(|all| all.iter().map(|v| v.as_str().map(String::from)).collect());
    all.ok_or_else(|| format!("engineTables.json: {name} is not a list of names"))
}

/// Every stat of any monster's block that is not in the zero-fill list. Those are written only when present, where a zero-filled one is
/// written as its value or 0. One missed here would be dropped from every monster.
fn residual_monster_stats(zeroed: &[String]) -> Result<Vec<String>, String> {
    let monsters = read_json(&data_dir().join("combatMonsterDetailMap.json"))?;
    let stats = monsters.as_object().into_iter().flatten().filter_map(|(_, m)| m["combatDetails"]["combatStats"].as_object());
    let residual: BTreeSet<_> = stats.flat_map(|s| s.keys()).filter(|k| !zeroed.contains(k)).cloned().collect();
    Ok(residual.into_iter().collect())
}

/// Condition hrid -> kind: which conditions read their buff by exact hrid, which by prefix, and the scalar kinds. lowest_hp_percentage,
/// number_of_active_units and number_of_dead_units look at several targets and are handled elsewhere, so they are absent.
fn trigger_kinds(tables: &Value) -> Result<BTreeMap<String, String>, String> {
    let named = |name: &str, kind: &str| Ok::<_, String>(strings(tables, name)?.into_iter().map(|hrid| (hrid, kind.to_string())).collect::<Vec<_>>());
    let scalars = tables["SCALAR_CONDITION_KINDS"].as_object().into_iter().flatten().map(|(hrid, kind)| (hrid.clone(), kind.as_str().unwrap_or("").to_string()));
    let mut kinds = BTreeMap::new();
    for (hrid, kind) in named("EXACT_BUFF_CONDITIONS", "EXACT_BUFF")?.into_iter().chain(named("PREFIX_BUFF_CONDITIONS", "PREFIX_BUFF")?).chain(scalars) {
        if let Some(other) = kinds.insert(hrid.clone(), kind.clone()) {
            return Err(format!("{hrid} is in two groups: {other} and {kind}"));
        }
    }
    Ok(kinds)
}

/// Buff types a source text names. Digits are in the class: hpRegenPer10 was once lost to a scan without them.
fn scan_hrids(text: &str) -> impl Iterator<Item = String> + '_ {
    let word = |rest: &str| rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect::<String>();
    text.split(PREFIX).skip(1).map(word).filter(|name| !name.is_empty()).map(|name| format!("{PREFIX}{name}"))
}

/// Buff types a JSON tree names, as a value or as a key (permanentBuffs is keyed by type).
fn walk_json(node: &Value, out: &mut BTreeSet<String>) {
    let mut note = |s: &str| {
        if s.len() > PREFIX.len() && s.starts_with(PREFIX) {
            out.insert(s.into());
        }
    };
    match node {
        Value::String(s) => note(s),
        Value::Array(all) => all.iter().for_each(|v| walk_json(v, out)),
        Value::Object(fields) => {
            fields.keys().for_each(|k| note(k));
            fields.values().for_each(|v| walk_json(v, out));
        }
        _ => {}
    }
}

/// The .rs files of a folder and those below it, without generated.rs: BUFF_TYPE_NAMES there is this table's output.
fn rust_files(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut all = Vec::new();
    for path in listed(dir)? {
        if path.is_dir() {
            all.extend(rust_files(&path)?);
        } else if has_extension(&path, "rs") && !path.ends_with("generated.rs") {
            all.push(path);
        }
    }
    Ok(all)
}

fn buff_types() -> Result<BTreeSet<String>, String> {
    let mut found = BTreeSet::new();
    for file in listed(&data_dir())?.iter().filter(|f| has_extension(f, "json")) {
        walk_json(&read_json(file)?, &mut found);
    }
    // The combat-effect buffs (fury, damage taken and so on) are the engine's own: no data map declares them.
    for file in rust_files(&root().join("rust/src"))? {
        found.extend(scan_hrids(&read(&file)?));
    }
    // Real buff types of the game that no bundled map mentions today. An absent type is an error at run time, so carry a few unused ones.
    let unmentioned = ["combat_experience", "essence_find", "mana_leech", "skilling_experience", "task_action_speed"].map(String::from);
    // The engine puts these together from the skill's name, which no scan can see.
    let levels = ["stamina", "intelligence", "attack", "melee", "defense", "ranged", "magic"].map(|stat| format!("{stat}_level"));
    found.extend(unmentioned.into_iter().chain(levels).map(|name| format!("{PREFIX}{name}")));
    Ok(found)
}

/// TWIN_DATA_NAMES of shared/twinEngine.js, which hands the maps over: the one list, read as text.
fn data_names(source: &str) -> Result<Vec<String>, String> {
    let list = source.split_once("export const TWIN_DATA_NAMES = [").and_then(|(_, rest)| rest.split_once("];")).map(|(list, _)| list);
    let names: Option<Vec<String>> = list.and_then(|list| list.split(',').map(str::trim).filter(|s| !s.is_empty()).map(|s| Some(s.strip_prefix('\'')?.strip_suffix('\'')?.to_string())).collect());
    names.filter(|names| !names.is_empty()).ok_or_else(|| "shared/twinEngine.js: no TWIN_DATA_NAMES list of quoted names".into())
}

fn collect() -> Result<Tables, String> {
    let tables = engine_tables()?;
    let monster_zeroed = strings(&tables, "MONSTER_ZEROED_COMBAT_STATS")?;
    Ok(Tables {
        equipment: strings(&tables, "EQUIPMENT_COMBAT_STATS")?,
        monster_residual: residual_monster_stats(&monster_zeroed)?,
        monster_zeroed,
        conditions: trigger_kinds(&tables)?,
        buff_types: buff_types()?,
        data_names: data_names(&read(&root().join("shared/twinEngine.js"))?)?,
    })
}

fn quoted(s: &str) -> String {
    Value::from(s).to_string()
}

fn render(t: &Tables) -> String {
    let list = |name: &str, items: &mut dyn Iterator<Item = &String>| {
        format!("pub const {name}: &[&str] = &[\n{}];\n\n", items.map(|n| format!("    {},\n", quoted(n))).collect::<String>())
    };
    let mut out = String::from(
        "// GENERATED FILE — DO NOT EDIT BY HAND.
// Produced by rust/crates/csim-gen, one of whose tests runs the generator again
// and compares this file byte for byte. Regenerate with:
//     ./build.sh gen

",
    );
    out += &list("EQUIPMENT_COMBAT_STATS", &mut t.equipment.iter());
    out += &list("MONSTER_ZEROED_COMBAT_STATS", &mut t.monster_zeroed.iter());
    out += &list("MONSTER_RESIDUAL_STATS", &mut t.monster_residual.iter());
    out += "/// (condition hrid, kind name), sorted by hrid.\npub const TRIGGER_CONDITION_KINDS: &[(&str, &str)] = &[\n";
    out.extend(t.conditions.iter().map(|(hrid, kind)| format!("    ({}, {}),\n", quoted(hrid), quoted(kind))));
    out += "];\n\n";
    out += &list("BUFF_TYPE_NAMES", &mut t.buff_types.iter());
    out += &list("TWIN_DATA_NAMES", &mut t.data_names.iter());
    out.pop(); // one newline ends the file
    out
}

pub fn run(stdout: bool) -> Result<(), String> {
    let text = render(&collect()?);
    if stdout {
        print!("{text}");
        return Ok(());
    }
    write(&root().join("rust/src/generated.rs"), &text)?;
    eprintln!("wrote rust/src/generated.rs");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // rustTables: rust/src/generated.rs is byte-for-byte what the generator produces
    #[test]
    fn generated_rs_is_current() {
        let committed = read(&root().join("rust/src/generated.rs")).unwrap_or_default();
        assert!(render(&collect().unwrap()) == committed, "rust/src/generated.rs is stale: run ./build.sh gen");
    }

    // rustTables: the stat lists are tools/engineTables.json, in order
    #[test]
    fn the_stat_lists_are_those_of_engine_tables() {
        let (t, tables) = (collect().unwrap(), engine_tables().unwrap());
        assert_eq!((json!(t.equipment), json!(t.monster_zeroed)), (tables["EQUIPMENT_COMBAT_STATS"].clone(), tables["MONSTER_ZEROED_COMBAT_STATS"].clone()));
        for name in ["hpRegenPer10", "mpRegenPer10"].map(String::from) {
            assert!(t.equipment.contains(&name) && t.monster_zeroed.contains(&name), "{name}: the digit-bearing regen stats survive");
        }
        assert!(strings(&tables, "NOPE").is_err());
    }

    // rustTables: zero-fill plus residual covers every key any monster block carries, sorted and disjoint
    #[test]
    fn every_monster_stat_is_covered_once() {
        let t = collect().unwrap();
        let monsters = read_json(&data_dir().join("combatMonsterDetailMap.json")).unwrap();
        for (hrid, monster) in monsters.as_object().unwrap() {
            for stat in monster["combatDetails"]["combatStats"].as_object().into_iter().flat_map(|s| s.keys()) {
                assert!(t.monster_zeroed.contains(stat) != t.monster_residual.contains(stat), "{hrid}: {stat}");
            }
        }
        assert!(t.monster_residual.is_sorted() && ["combatStyleHrids", "attackInterval"].iter().all(|s| t.monster_residual.iter().any(|r| r == s)));
        assert!(!t.monster_residual.iter().any(|s| t.monster_zeroed.contains(s)));
    }

    // rustTables: trigger conditions: every listed condition once, sorted, with its group
    #[test]
    fn every_condition_has_one_kind() {
        let tables = json!({ "EXACT_BUFF_CONDITIONS": ["/c/b"], "PREFIX_BUFF_CONDITIONS": ["/c/a"], "SCALAR_CONDITION_KINDS": { "/c/c": "HP" } });
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(trigger_kinds(&tables).unwrap().into_iter().collect::<Vec<_>>(), [pair("/c/a", "PREFIX_BUFF"), pair("/c/b", "EXACT_BUFF"), pair("/c/c", "HP")]);
        let mut twice = tables;
        twice["SCALAR_CONDITION_KINDS"]["/c/b"] = "MP".into();
        assert_eq!(trigger_kinds(&twice).unwrap_err(), "/c/b is in two groups: EXACT_BUFF and MP");
        let real = engine_tables().unwrap();
        let listed = ["EXACT_BUFF_CONDITIONS", "PREFIX_BUFF_CONDITIONS"].iter().map(|n| real[n].as_array().unwrap().len()).sum::<usize>() + real["SCALAR_CONDITION_KINDS"].as_object().unwrap().len();
        assert_eq!(trigger_kinds(&real).unwrap().len(), listed);
    }

    // rustTables: the buff-type scanner keeps digit-bearing names; the JSON walk finds keys and values at any depth
    #[test]
    fn the_scan_and_the_walk_find_every_name() {
        assert_eq!(scan_hrids("x \"/buff_types/foo_10\" y /buff_types/bar2 z /buff_types/ \"/buff_types/\"").collect::<Vec<_>>(), ["/buff_types/foo_10", "/buff_types/bar2"]);
        let mut out = BTreeSet::new();
        walk_json(&json!({ "a": [{ "typeHrid": "/buff_types/deep_value" }], "permanentBuffs": { "/buff_types/deep_key": { "flatBoost": 1 } }, "noise": ["/items/not_a_buff", "/buff_types/"] }), &mut out);
        assert_eq!(out.into_iter().collect::<Vec<_>>(), ["/buff_types/deep_key", "/buff_types/deep_value"]);
    }

    // rustTables: buff types: sorted, duplicate-free, and every one the game data or the Rust engine names is there
    #[test]
    fn buff_types_come_from_the_data_the_engine_and_the_lists() {
        let found = buff_types().unwrap();
        // One of each source: a map's value, the engine's own, one below rust/src's folders or in the data, a carried one, a level.
        for name in ["armor", "fury_accuracy", "damage_taken", "mana_leech", "melee_level"] {
            assert!(found.contains(&format!("{PREFIX}{name}")), "{name}");
        }
        assert!(rust_files(&root().join("rust/src")).unwrap().iter().any(|f| f.ends_with("optimizer/search.rs")), "folders below are scanned");
    }

    #[test]
    fn the_data_names_are_read_from_the_javascript() {
        assert_eq!(data_names("x\nexport const TWIN_DATA_NAMES = [\n  'a',\n  'b',\n];\n['c']").unwrap(), ["a", "b"]);
        for bad in ["", "export const TWIN_DATA_NAMES = [];", "export const TWIN_DATA_NAMES = [\n  ...OTHER,\n];"] {
            assert!(data_names(bad).is_err(), "{bad}");
        }
    }
}
