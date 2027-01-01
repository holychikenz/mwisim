//! Abilities: other owned abilities in each slot of one party member, and other cast orders, against what it has now; or a descent to the
//! best combination.

use super::{texts, Prepared, Subject};
use crate::optimizer::ability::{Abilities, COORDINATES};
use crate::optimizer::descent::{Changes, Plan};
use crate::js;
use serde_json::Value;

pub(super) static TOOL: Subject = Subject {
    prepare: |catalog, setup, k, body| {
        let player = &setup.players[k];
        let abilities = Abilities::of(catalog, player, body.get("ownedAbilities"), body.get("triggerMemory"))?;
        let asked = texts(body, "coordinates");
        let coordinates: Vec<&str> = COORDINATES.into_iter().filter(|key| asked.as_ref().is_none_or(|asked| asked.contains(*key))).collect();
        // The party loop's prune list: what an earlier pass measured as clearly worse.
        let excluded = texts(body, "exclude").unwrap_or_default();
        let rows: Vec<Value> = coordinates.iter().flat_map(|key| abilities.offers(player, key)).filter(|row| !excluded.contains(&js::to_text(row.get("id")))).collect();
        let (slots, per_pass) = (abilities.summary(), abilities.per_pass(&coordinates));
        Ok(Prepared::searching(Plan::of(Box::new(abilities), k, coordinates, rows, body, per_pass, "Untick a slot."), "slots", slots))
    },
    cancelled: "Ability search cancelled",
    empty: "No owned ability fits the chosen slots, and there is no other cast order to try",
};

#[cfg(test)]
mod tests {
    use crate::optimizer::exec::{drive, JobResult};
    use crate::optimizer::tools::plan;
    use crate::test_support::catalog;
    use serde_json::{json, Value};

    /// Runs a best-combination search where a party of one is worth `100 + worth(its abilities)`: the plan's start frame, the frames and the result.
    fn search(abilities: Value, more: Value, worth: impl Fn(&[Value]) -> f64) -> (Value, Vec<Value>, Value) {
        let mut body = json!({
            "players": [{ "hrid": "player1", "intelligenceLevel": 90, "abilities": abilities }], "subjectIndex": 0, "zone": { "zoneHrid": "/actions/combat/fly" },
            "scan": { "hours": 1, "replicates": 2 }, "seedBase": 1, "search": "best", "passes": 3,
        });
        body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let planned = plan(None, catalog(), "optimize-abilities", &body).unwrap();
        let start = planned.start.clone();
        let score = |players: &[Value]| 100.0 + worth(players[0]["abilities"].as_array().unwrap());
        let (frames, result) = drive(planned, |jobs| jobs.iter().map(|job| JobResult { id: job.id.clone(), outcome: Ok(json!({ "encountersPerHour": score(&job.players) })) }).collect());
        (start, frames, result.unwrap())
    }

    fn hrids(abilities: &Value) -> Vec<&str> {
        abilities.as_array().unwrap().iter().map(|a| a["hrid"].as_str().unwrap_or("")).collect()
    }

    // descent climbs to the best combination and stops on a pass that changes nothing
    // best combination: the result counts the whole search; ending where it started confirms and offers nothing
    #[test]
    fn a_descent_climbs_to_the_best_combination_and_counts_all_it_ran() {
        let worth = |abilities: &[Value]| {
            let of = |a: &Value| match a["hrid"].as_str() { Some("/abilities/fierce_aura") => 10.0, Some("/abilities/precision") => 5.0, Some("/abilities/cleave") => 4.0, Some("/abilities/maim") => 3.0, Some("/abilities/poke") => 2.0, _ => 0.0 };
            abilities.iter().enumerate().map(|(i, a)| of(a) * (6 - i) as f64).sum::<f64>()
        };
        let owned = json!({ "ownedAbilities": { "/abilities/poke": 1, "/abilities/cleave": 1, "/abilities/maim": 1, "/abilities/precision": 1, "/abilities/fierce_aura": 1 } });
        let searched = |result: &Value| result["steps"].as_array().unwrap().iter().map(|s| (s["tried"].as_f64().unwrap() + 1.0) * 2.0).sum::<f64>();

        let (start, frames, climb) = search(json!([null, { "hrid": "/abilities/poke", "level": 1, "triggers": [] }, null, null, null]), owned.clone(), worth);
        let rows = climb["rows"].as_array().unwrap();
        assert_eq!((rows.len(), &rows[0]["id"]), (1, &json!("best")));
        assert_eq!(hrids(&rows[0]["abilities"]), ["/abilities/fierce_aura", "/abilities/precision", "/abilities/cleave", "/abilities/maim", "/abilities/poke"]);
        let label = rows[0]["label"].as_str().unwrap();
        assert!(label.contains("Aura: empty → Fierce Aura") && label.contains("Ability 1: Poke → Precision"), "{label}");
        assert_eq!(climb["steps"].as_array().unwrap().last().unwrap()["taken"], false);
        let total = start["workload"]["total"].as_f64().unwrap();
        assert_eq!(climb["simulationsRun"], searched(&climb) + 4.0, "and the confirmation");
        assert!(climb["simulationsRun"].as_f64().unwrap() <= total && climb["estimatedSimulations"] == total);
        assert_eq!(climb["seedBase"], 1_000_001.0, "confirmed on seeds nothing was chosen on");
        assert!(frames.iter().all(|f| f["stage"] == "descent" && f["total"] == total && f["progress"].as_f64().unwrap() <= 1.0));
        assert!(frames.windows(2).all(|f| f[0]["completed"].as_f64() <= f[1]["completed"].as_f64()));
        assert_eq!((&frames[0]["label"], &frames.last().unwrap()["label"]), (&json!("pass 1 · Aura · preparing"), &json!("confirming · replicate 2 of 2")));

        let best = rows[0]["abilities"].clone();
        let (_, _, top) = search(best.clone(), owned, worth);
        assert_eq!((&top["rows"], &top["simulationsRun"]), (&json!([]), &json!(searched(&top))), "nothing to confirm");
        assert!(top["steps"].as_array().unwrap().iter().all(|s| s["taken"] == false));
        assert_eq!(top["baseline"]["metrics"]["encountersPerHour"], 100.0 + worth(best.as_array().unwrap()));
    }

    // best combination: ending on the starting abilities with other triggers is offered, measured against the true start
    #[test]
    fn a_descent_that_ends_on_other_triggers_offers_them() {
        let defaults = catalog().get("abilityDetailMap").unwrap()["/abilities/poke"]["defaultCombatTriggers"].clone();
        let worth = |abilities: &[Value]| if abilities[1]["hrid"] == "/abilities/cleave" { 20.0 } else if abilities[1]["triggers"] == defaults { 30.0 } else { 10.0 };
        let own = json!([null, { "hrid": "/abilities/poke", "level": 1, "triggers": [{ "conditionHrid": "x", "value": 99 }] }, null, null, null]);
        let (_, _, result) = search(own, json!({ "coordinates": ["s1"], "ownedAbilities": { "/abilities/poke": 1, "/abilities/cleave": 1 } }), worth);
        let row = &result["rows"][0];
        assert_eq!((&row["id"], &row["delta"], &row["abilities"][1]["triggers"]), (&json!("best"), &json!(20.0), &defaults));
        assert!(row["label"].as_str().unwrap().contains("Poke, other triggers"));
        assert_eq!(result["baseline"]["metrics"]["encountersPerHour"], 110.0, "the true start, not the last ranking's");
    }
}
