//! The stats the simulator gives a labyrinth's monster and its player, in the shape of the game's own stat sheet, so that `lab:check` can
//! compare them with numbers read in the live game (fixtures/lab).

use crate::api::{num, obj, Failure};
use crate::buff::Buff;
use crate::buffs_config::lab_upgrade_buffs;
use crate::catalog::Catalog;
use crate::data::{GameData, RawBuff};
use crate::optimizer::target::crate_buffs;
use crate::sim_result::combat_details_j;
use crate::unit::{Unit, ATTACK, DEFENSE, INTELLIGENCE, LEVEL_NAMES, MAGIC, MELEE, RANGED, STAMINA};
use crate::{js, monster, player_unit, request};
use serde_json::{Map, Value};

/// A number to four places, as the fixtures have them.
fn rounded(x: f64) -> f64 {
    if x.fract() == 0.0 { x } else { js::to_fixed(x, 4).parse().unwrap_or(x) }
}

/// The derived stats: ratings, resistances, levels, maximum HP and MP. The base inputs (`combatStats`) are not on the sheet, except for
/// the three the engine keeps there with their buffs on.
fn derived(unit: &Unit) -> Value {
    let Value::Object(details) = combat_details_j(&unit.cd).into() else { return Value::Null };
    let on_sheet = |(key, value): &(String, Value)| key != "currentHitpoints" && key != "currentManapoints" && !value.is_object() && !value.is_array();
    let mut sheet: Map<String, Value> = details.into_iter().filter(on_sheet).map(|(key, value)| { let value = value.as_f64().map_or(value, |x| num(rounded(x))); (key, value) }).collect();
    // The attack interval in ns, as the game records it.
    let (attack, cast) = (unit.cd.cs.attack_interval, unit.cd.cs.cast_speed);
    for (key, value) in [("attackInterval", attack), ("totalCastSpeed", rounded(cast)), ("attackIntervalSeconds", rounded(attack / 1e9)), ("combatLevel", rounded(combat_level(&unit.base)))] {
        sheet.insert(key.into(), num(value));
    }
    sheet.into()
}

/// The sheet's value: from unbuffed levels, and not floored.
fn combat_level(base: &[f64; 7]) -> f64 {
    let offence = js::max(base[MELEE], js::max(base[RANGED], base[MAGIC]));
    let best = js::max(base[ATTACK], js::max(base[DEFENSE], offence));
    0.1 * (base[STAMINA] + base[INTELLIGENCE] + base[ATTACK] + base[DEFENSE] + offence) + 0.5 * best
}

pub fn monster_stats(data: &GameData, catalog: &Catalog, hrid: &str, room_level: f64) -> Result<Value, Failure> {
    let mut unit = monster::create_monster(data, &mut monster::AbilityCache::default(), hrid, 0.0, room_level, 1).map_err(Failure::Error)?;
    unit.update_combat_details();
    let known = catalog.get("abilityDetailMap")?;
    let name = |hrid: &str| known.get(hrid).and_then(|a| a.get("name")).cloned().unwrap_or("@undefined".into());
    let abilities: Vec<Value> = unit.abilities.iter().flatten().map(|a| obj!({ "hrid": a.hrid.to_string(), "name": name(&a.hrid), "level": num(a.level) })).collect();
    Ok(obj!({ "monsterHrid": hrid, "roomLevel": num(room_level), "derived": derived(&unit), "abilities": abilities }))
}

/// Of `player` at the start of a room, with the buffs of `crates` and lab-shop `upgrades`, and none of its own.
pub fn player_stats(data: &GameData, catalog: &Catalog, player: &Value, crates: &[Value], upgrades: Option<&Value>) -> Result<Value, Failure> {
    let buffs = |all: Vec<Value>| all.iter().map(|b| Buff::raw(&request::from_json::<RawBuff>(b)?)).collect::<Result<Vec<_>, String>>().map_err(Failure::Error);
    let (zone, party) = (buffs(crate_buffs(catalog, crates)?)?, buffs(lab_upgrade_buffs(upgrades))?);
    let mut player = player.clone();
    if let Some(player) = player.as_object_mut() {
        player.shift_remove("extraBuffs");
    }
    let unit = player_unit(data, &player, 0, &zone, &party, false).map_err(Failure::Error)?;
    let base: Map<String, Value> = LEVEL_NAMES.iter().zip(&unit.base).map(|(name, level)| (name.to_string(), num(*level))).collect();
    // The style is what the loadout's weapon makes it: a fixture recorded in another loadout is told apart by it.
    Ok(obj!({ "baseLevels": base, "combatStyleHrid": unit.cd.cs.combat_style_hrid.to_string(), "derived": derived(&unit) }))
}
