//! One job of the optimiser's pool: simulate a candidate from its seed, and score it here. The same seed gives every candidate of a
//! sweep the same random stream, which is what makes them comparable; and a dozen numbers go back, not a SimResult.

use super::score::score_sim_result;
use crate::api::{obj, to_number, truthy, Failure};
use crate::catalog::Catalog;
use crate::data::GameData;
use crate::{js, passes};
use serde_json::{json, Value};

/// `v` as it would arrive had it crossed as plain JSON: no undefined, and null for NaN and the infinities.
pub(super) fn plain(v: Value) -> Value {
    match v {
        Value::Object(all) => all.into_iter().filter(|(_, v)| v != "@undefined").map(|(k, v)| (k, plain(v))).collect(),
        Value::Array(all) => all.into_iter().map(plain).collect(),
        Value::String(s) => match s.as_str() {
            "@-0" => 0.into(),
            "@undefined" | "@NaN" | "@Infinity" | "@-Infinity" => Value::Null,
            _ => s.into(),
        },
        v => v,
    }
}

/// `{ metrics }` of `{ playersData, zoneConfig | labyrinthConfig, extraBuffs, simulationTimeLimit, seed, consumableCosts?, dropCreditCosts? }`.
/// `playersData` are whole player DTOs, each with its own extraBuffs; `extraBuffs` are the party's. Drop credit needs the catalog's
/// combatMonsterDetailMap.
pub fn run_job(data: &GameData, catalog: &Catalog, mut job: Value) -> Result<Value, Failure> {
    let mut take = |key: &str| job.get_mut(key).map(Value::take).filter(|v| v != "@undefined");
    let (consumable_costs, drop_credit_costs) = (take("consumableCosts").unwrap_or_default(), take("dropCreditCosts").unwrap_or_default());
    let seed = to_number(take("seed").as_ref());
    let (zone, mut labyrinth) = (take("zoneConfig"), take("labyrinthConfig"));
    if let Some(Value::Object(room)) = &mut labyrinth {
        if !truthy(room.get("crates")) {
            room.insert("crates".into(), json!([]));
        }
    }
    let kind = if truthy(zone.as_ref()) { "zone" } else { "labyrinth" };
    let request = plain(obj!({
        "kind": kind,
        "players": take("playersData").unwrap_or_default(),
        "partyBuffs": take("extraBuffs").unwrap_or_else(|| json!([])),
        "zone": zone.filter(|_| kind == "zone"),
        "labyrinth": labyrinth.filter(|_| kind == "labyrinth"),
        "simulationTimeLimit": take("simulationTimeLimit"),
        "attackDetail": "summary", // only the totals are read
        "rngState": js::to_u32(seed),
    }));
    // As text: from_value would be a second copy of every deserializer, 66 kB of wasm.
    let request = serde_json::from_str(&request.to_string()).map_err(|e| Failure::Error(format!("twin request: {e}")))?;
    let mut result = Value::Null;
    passes(data, &request, None, &mut |sim| {
        // Large, and not scored.
        sim.player_stats.clear();
        sim.monster_stats.clear();
        result = sim.tree().into();
        Ok(())
    })
    .map_err(|(message, range, _)| Failure::thrown(message, range))?;
    Ok(obj!({ "metrics": score_sim_result(&result, catalog, &consumable_costs, &drop_credit_costs)? }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{data, dto_json};

    fn job(more: Value) -> Value {
        let mut job = json!({ "playersData": [dto_json("melee", 100.0, 1)], "zoneConfig": { "zoneHrid": "/actions/combat/fly", "difficultyTier": 0 }, "simulationTimeLimit": 360e9, "seed": 5 });
        job.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        job
    }

    fn run(more: Value) -> Result<Value, Failure> {
        run_job(data(), &Catalog::default(), job(more))
    }

    /// Undefined is as good as not there, and a seed is what `>>> 0` makes of it: the goldens have the numbers themselves.
    #[test]
    fn a_job_reads_as_its_json_would() {
        let plain = run(json!({})).unwrap();
        assert!(plain["metrics"]["encountersPerHour"].as_f64().unwrap() > 0.0);
        assert_eq!(run(json!({ "extraBuffs": "@undefined", "labyrinthConfig": "@undefined", "consumableCosts": "@undefined", "seed": 4294967301.0 })).unwrap(), plain);
        assert_ne!(run(json!({ "seed": 6 })).unwrap(), plain);
        assert_eq!(run(json!({ "seed": "@undefined" })).unwrap(), run(json!({ "seed": 0 })).unwrap());
    }

    #[test]
    fn a_bad_job_is_refused_not_a_panic() {
        let message = |more: Value| run(more).unwrap_err().message().0;
        assert_eq!(message(json!({ "zoneConfig": null })), "twin: a labyrinth request needs `labyrinth`");
        assert!(message(json!({ "playersData": null })).starts_with("twin request: "));
        assert!(message(json!({ "extraBuffs": null })).starts_with("twin request: "));
        assert!(message(json!({ "dropCreditCosts": {} })).contains("combatMonsterDetailMap is not loaded"));
        for not_a_job in [Value::Null, json!([]), json!(3), json!({}), json!("@undefined")] {
            assert!(run_job(data(), &Catalog::default(), not_a_job).is_err());
        }
    }
}
