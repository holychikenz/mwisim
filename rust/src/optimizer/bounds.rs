//! How far a trigger's number can usefully go, read from what is fought and who fights. Too low a ceiling and the best value lies
//! outside the grid; too high and most of the grid means the same.
//!
//! The enemies' side of a zone is the most that any wave of it can hold: every random spawn within the budget of units and strength,
//! the boss, every dungeon wave. A labyrinth room holds one monster, scaled by the room's level. The party's side is each player as
//! the engine builds it at combat start, with the same buffs, because "My current HP" is bounded by the player's own maximum.

use super::job::plain;
use super::target::{crate_buffs, is_labyrinth};
use crate::api::{entries, num, number_or_zero, obj, to_number, truthy, Failure};
use crate::buff::Buff;
use crate::catalog::Catalog;
use crate::data::{GameData, RawBuff};
use crate::monster::{create_monster, AbilityCache};
use crate::{js, player_unit, request};
use serde_json::Value;

/// For what cannot be read.
const FALLBACK: f64 = 10_000.0;

/// The waves looked at. Eight kinds of spawn in six places are some 260,000, but the game's data can change.
const MAX_WAVES: usize = 500_000;

/// The most any wave holds, all together and in one unit.
#[derive(Clone, Copy)]
struct Wave {
    total: [f64; 2],
    single: [f64; 2],
    units: f64,
}

impl Wave {
    const EMPTY: Wave = Wave { total: [1.0; 2], single: [1.0; 2], units: 1.0 };
    const UNKNOWN: Wave = Wave { total: [FALLBACK; 2], single: [FALLBACK; 2], units: 1.0 };

    fn or(self, other: Wave) -> Wave {
        let most = |a: [f64; 2], b: [f64; 2]| [js::max(a[0], b[0]), js::max(a[1], b[1])];
        Wave { total: most(self.total, other.total), single: most(self.single, other.single), units: js::max(self.units, other.units) }
    }

    /// `resolved`: whether the enemies are known; None says nothing of it.
    fn to_json(self, resolved: Option<bool>) -> Value {
        let mut wave = obj!({
            "totalHitpoints": num(self.total[0]), "totalManapoints": num(self.total[1]), "targetHitpoints": num(self.single[0]), "targetManapoints": num(self.single[1]),
            "maxSpawnCount": num(self.units),
        });
        if let Some(resolved) = resolved {
            wave["resolved"] = resolved.into();
        }
        wave
    }
}

fn at_least_one(x: f64) -> f64 {
    js::max(1.0, if js::truthy(x) { x } else { 1.0 })
}

/// A monster's most HP and MP. 1 and 1 for one the game does not have: the rest of the wave still counts.
fn vitals(data: &GameData, hrid: &str, tier: f64, room_level: f64) -> [f64; 2] {
    let Ok(mut monster) = create_monster(data, &mut AbilityCache::default(), hrid, tier, room_level, 1) else { return [1.0; 2] };
    monster.update_combat_details();
    [at_least_one(monster.cd.max_hitpoints), at_least_one(monster.cd.max_manapoints)]
}

fn spawn_vitals(data: &GameData, spawn: &Value, tier: f64) -> [f64; 2] {
    vitals(data, &js::to_text(spawn.get("combatMonsterHrid")), tier + number_or_zero(spawn.get("difficultyTier")), 0.0)
}

/// The most of `{ maxSpawnCount, maxTotalStrength, spawns }`. Every wave is looked at: strength says little about hitpoints.
fn random_wave(data: &GameData, info: &Value, tier: f64) -> Wave {
    let spawns = info.get("spawns").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    if spawns.is_empty() {
        return Wave::EMPTY;
    }
    let slots = at_least_one(number_or_zero(info.get("maxSpawnCount")).floor());
    let budget = to_number(info.get("maxTotalStrength"));
    let budget = if budget.is_finite() { js::max(0.0, budget) } else { f64::INFINITY };
    let kinds: Vec<(f64, [f64; 2])> = spawns.iter().map(|spawn| (js::max(0.0, number_or_zero(spawn.get("strength"))), spawn_vitals(data, spawn, tier))).collect();
    let mut most = Wave::EMPTY;
    let mut seen = 0;
    // Depth first, on a stack of its own: a wave can be as long as the data says.
    let mut waves = vec![(0.0, Wave { total: [0.0; 2], single: [1.0; 2], units: 0.0 })];
    while let Some((strength, wave)) = waves.pop() {
        most.single = most.or(wave).single;
        seen += 1;
        if seen > MAX_WAVES + 1 {
            continue;
        }
        most = most.or(wave);
        if wave.units < slots {
            let with = |(more, vitals): &(f64, [f64; 2])| (strength + more, Wave { total: [wave.total[0] + vitals[0], wave.total[1] + vitals[1]], single: *vitals, units: wave.units + 1.0 });
            waves.extend(kinds.iter().rev().map(with).filter(|(strength, _)| *strength <= budget));
        }
    }
    most
}

/// A wave that is always the same: a boss, or one of a dungeon's.
fn fixed_wave(data: &GameData, spawns: &Value, tier: f64) -> Wave {
    let spawns = spawns.as_array().map_or(&[][..], Vec::as_slice);
    let mut wave = Wave { total: [0.0; 2], ..Wave::EMPTY };
    for spawn in spawns {
        let vitals = spawn_vitals(data, spawn, tier);
        wave = Wave { total: [wave.total[0] + vitals[0], wave.total[1] + vitals[1]], ..wave.or(Wave { total: [0.0; 2], single: vitals, units: 1.0 }) };
    }
    Wave { units: spawns.len() as f64, ..wave }.or(Wave::EMPTY)
}

pub fn of_spawn_info(data: &GameData, info: &Value, tier: f64) -> Value {
    random_wave(data, info, tier).to_json(None)
}

/// The enemies of a zone, over all its waves.
pub fn of_zone(data: &GameData, catalog: &Catalog, zone: &str, tier: f64) -> Result<Value, Failure> {
    let actions = catalog.get("actionDetailMap")?;
    let Some(info) = actions.get(zone).and_then(|a| a.get("combatZoneInfo")).filter(|i| truthy(Some(i))) else { return Ok(Wave::UNKNOWN.to_json(Some(false))) };
    let (fight, dungeon) = (&info["fightInfo"], &info["dungeonInfo"]);
    let fixed = entries(dungeon.get("fixedSpawnsMap")).into_iter().map(|(_, spawns)| fixed_wave(data, spawns, tier));
    let random = entries(dungeon.get("randomSpawnInfoMap")).into_iter().map(|(_, info)| random_wave(data, info, tier));
    let most = fixed.chain(random).fold(random_wave(data, &fight["randomSpawnInfo"], tier).or(fixed_wave(data, &fight["bossSpawns"], tier)), Wave::or);
    Ok(most.to_json(Some(true)))
}

/// The one monster of a labyrinth room.
pub fn of_room(data: &GameData, monster: Option<&str>, room_level: f64) -> Value {
    let Some(monster) = monster.filter(|m| !m.is_empty()) else { return Wave::UNKNOWN.to_json(Some(false)) };
    let vitals = vitals(data, monster, 0.0, room_level);
    Wave { total: vitals, single: vitals, units: 1.0 }.to_json(Some(true))
}

/// The party: `{ players: [{ hrid, maxHitpoints, maxManapoints }], party: { maxHitpoints, maxManapoints, size } }`. A player the engine
/// refuses gets the fallback, and so does everyone when it refuses the buffs: the run will say what is wrong with them.
pub fn of_players(data: &GameData, players: &[Value], zone_buffs: &Value, party_buffs: &Value) -> Value {
    let buffs = |list: &Value| request::from_json::<Vec<RawBuff>>(&plain(list.clone()))?.iter().map(Buff::raw).collect::<Result<Vec<_>, _>>();
    let buffs = buffs(zone_buffs).and_then(|zone| Ok((zone, buffs(party_buffs)?)));
    let mut sum = [0.0; 2];
    let mut row = |(i, dto): (usize, &Value)| {
        let unit = buffs.as_ref().ok().and_then(|(zone, party)| player_unit(data, &plain(dto.clone()), i, zone, party, false).ok());
        let [hp, mp] = unit.map_or([FALLBACK; 2], |u| [at_least_one(u.cd.max_hitpoints), at_least_one(u.cd.max_manapoints)]);
        sum = [sum[0] + hp, sum[1] + mp];
        obj!({ "hrid": dto.get("hrid").cloned().unwrap_or_else(|| "@undefined".into()), "maxHitpoints": num(hp), "maxManapoints": num(mp) })
    };
    let rows: Vec<Value> = players.iter().enumerate().map(&mut row).collect();
    let party = obj!({ "maxHitpoints": num(js::max(1.0, sum[0])), "maxManapoints": num(js::max(1.0, sum[1])), "size": rows.len().max(1) });
    obj!({ "players": rows, "party": party })
}

/// Every ceiling of a run against `target`: [`of_players`] and `enemies`. The engine's "zone buffs" are what a place grants; in a
/// labyrinth those are the supply crates, and they raise HP and MP.
pub fn derive(data: &GameData, catalog: &Catalog, players: &[Value], target: &Value, extra_buffs: &Value) -> Result<Value, Failure> {
    let (place_buffs, enemies) = if is_labyrinth(target) {
        let room = &target["labyrinth"];
        let crates = room.get("crates").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        (crate_buffs(catalog, crates)?.into(), of_room(data, room.get("labyrinthHrid").and_then(Value::as_str), number_or_zero(room.get("roomLevel"))))
    } else {
        let hrid = js::to_text(target["zone"].get("zoneHrid"));
        let buffs = catalog.get("actionDetailMap")?.get(&hrid).and_then(|a| a.get("buffs")).filter(|b| truthy(Some(b))).cloned();
        (buffs.unwrap_or_else(|| Vec::<Value>::new().into()), of_zone(data, catalog, &hrid, number_or_zero(target["zone"].get("difficultyTier")))?)
    };
    let mut bounds = of_players(data, players, &place_buffs, extra_buffs);
    bounds["enemies"] = enemies;
    Ok(bounds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::optimizer::target::normalise;
    use crate::test_support::{catalog, data, dto_json, read};
    use serde_json::json;

    const CYCLOPS: &str = "/monsters/cyclops";

    fn hp(v: &Value) -> f64 {
        v["maxHitpoints"].as_f64().unwrap()
    }

    // boundsFromSpawnInfo respects the strength budget
    // boundsFromSpawnInfo degrades gracefully
    #[test]
    fn a_random_wave_stays_within_its_budget() {
        let one = of_spawn_info(data(), &json!({ "maxSpawnCount": 3, "maxTotalStrength": 1, "spawns": [{ "combatMonsterHrid": "/monsters/fly", "difficultyTier": 0, "rate": 1, "strength": 1 }] }), 0.0);
        assert_eq!((&one["maxSpawnCount"], &one["totalHitpoints"]), (&json!(1.0), &one["targetHitpoints"]));
        for none in [Value::Null, json!({}), json!({ "spawns": [] }), json!({ "spawns": "x" }), json!(3)] {
            assert_eq!(of_spawn_info(data(), &none, 0.0)["totalHitpoints"], 1.0, "{none}");
        }
        for long in [json!(1e9), json!("@Infinity")] {
            let wave = of_spawn_info(data(), &json!({ "maxSpawnCount": long, "spawns": [{ "combatMonsterHrid": "/monsters/fly", "strength": 0 }, null] }), 0.0);
            assert_eq!(wave["maxSpawnCount"], MAX_WAVES as f64, "{long}: ends, and without a deep call stack");
        }
    }

    // deriveEnemyBounds flags an unresolved zone rather than pretending
    // deriveEnemyBounds scales with difficulty tier
    #[test]
    fn a_zone_is_known_or_not_and_its_tier_counts() {
        let of = |zone: &str, tier| of_zone(data(), catalog(), &format!("/actions/combat/{zone}"), tier).unwrap();
        assert_eq!(of("does_not_exist", 0.0)["resolved"], false);
        let (t0, t2) = (of("fly", 0.0), of("fly", 2.0));
        assert_eq!(t0["resolved"], true);
        let number = |v: &Value| v.as_f64().unwrap();
        assert!(number(&t0["totalHitpoints"]) >= number(&t0["targetHitpoints"]) && number(&t0["targetHitpoints"]) > 1.0);
        assert!(number(&t2["targetHitpoints"]) > number(&t0["targetHitpoints"]));
    }

    // labyrinth enemy bounds come from one room-scaled monster
    #[test]
    fn a_room_holds_one_monster_of_its_level() {
        let (low, high) = (of_room(data(), Some(CYCLOPS), 50.0), of_room(data(), Some(CYCLOPS), 200.0));
        assert_eq!((&low["resolved"], &low["maxSpawnCount"], &low["totalHitpoints"]), (&json!(true), &json!(1.0), &low["targetHitpoints"]));
        assert!(high["targetHitpoints"].as_f64() > low["targetHitpoints"].as_f64());
        assert_eq!(of_room(data(), None, 100.0)["resolved"], false);
    }

    // deriveBounds produces every field resolveMaxValue reads
    // deriveBounds routes on the target kind
    // crate buffs reach the player bounds
    #[test]
    fn a_target_gives_the_party_and_the_enemies_their_ceilings() {
        let players = [serde_json::from_str::<Value>(&read("fixtures/lab/cyclops.holychikenz.game.json")).unwrap()["player"]["dto"].take()];
        let of = |body: Value| derive(data(), catalog(), &players, &normalise(catalog(), &body).unwrap(), &json!([])).unwrap();
        let zone = of(json!({ "zone": { "zoneHrid": "/actions/combat/fly", "difficultyTier": 0 } }));
        assert!(hp(&zone["players"][0]) > 1.0 && hp(&zone["players"][0]) != FALLBACK && zone["players"][0]["maxManapoints"].as_f64() > Some(1.0));
        assert_eq!((&zone["party"]["size"], &zone["party"]["maxHitpoints"], &zone["enemies"]["resolved"]), (&json!(1), &zone["players"][0]["maxHitpoints"], &json!(true)));
        let room = |crates: Value| of(json!({ "labyrinth": { "labyrinthHrid": CYCLOPS, "roomLevel": 100, "crates": crates } }));
        let bare = room(json!([]));
        assert_eq!(bare["enemies"]["maxSpawnCount"], 1.0);
        assert!(hp(&room(json!(["/items/expert_food_crate"]))["players"][0]) >= hp(&bare["players"][0]));
    }

    // two players in one party can carry different buffs
    // a shared extraBuffs list still reaches every player
    #[test]
    fn a_player_has_their_own_buffs_and_the_partys() {
        let spirit = json!([
            { "uniqueHrid": "/buff_uniques/a", "typeHrid": "/buff_types/max_hitpoints", "ratioBoost": 0.1, "flatBoost": 0, "duration": 0 },
            { "uniqueHrid": "/buff_uniques/b", "typeHrid": "/buff_types/max_manapoints", "ratioBoost": 0.1, "flatBoost": 0, "duration": 0 },
        ]);
        let (mut buffed, plain) = (dto_json("melee", 100.0, 1), dto_json("melee", 100.0, 2));
        buffed["extraBuffs"] = spirit.clone();
        let own = of_players(data(), &[buffed, plain.clone()], &json!([]), &json!([]));
        assert!(hp(&own["players"][0]) > hp(&own["players"][1]) && own["players"][0]["maxManapoints"].as_f64() > own["players"][1]["maxManapoints"].as_f64());
        let shared = of_players(data(), &[plain.clone(), plain], &json!([]), &spirit);
        assert_eq!(hp(&shared["players"][0]), hp(&shared["players"][1]));
        assert!(hp(&shared["players"][0]) > hp(&own["players"][1]));
    }

    #[test]
    fn what_the_engine_refuses_gets_the_fallback() {
        let players = [dto_json("melee", 100.0, 1), Value::Null, json!("x"), json!({ "hrid": 3 })];
        let of = |zone: Value, party: Value| of_players(data(), &players, &zone, &party);
        let fine = of(json!([]), json!([]));
        assert!(hp(&fine["players"][0]) != FALLBACK && hp(&fine["players"][1]) == FALLBACK && hp(&fine["players"][3]) == FALLBACK);
        for junk in [json!("x"), json!([3]), json!([{ "typeHrid": "/nope" }]), Value::Null] {
            assert_eq!(hp(&of(junk.clone(), json!([]))["players"][0]), FALLBACK, "{junk}");
            assert_eq!(hp(&of(json!([]), junk)["players"][0]), FALLBACK);
        }
    }
}
