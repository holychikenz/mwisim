//! Swaps: other owned food, drinks and gear for one party member against what it wears now; or a descent to the best combination.

use super::{texts, Prepared, Subject};
use crate::optimizer::descent::{Changes, Plan};
use crate::optimizer::swap::{Swaps, COORDINATES};
use crate::optimizer::target::is_labyrinth;

pub(super) static TOOL: Subject = Subject {
    prepare: |catalog, setup, k, body| {
        let player = &setup.players[k];
        let unpriced = |hrid: &str| setup.costs.counts_as_free(&setup.objective, hrid);
        // Nothing is eaten in a labyrinth, so only gear is swapped there.
        let swaps = Swaps::of(catalog, player, body.get("owned"), texts(body, "allowed"), !is_labyrinth(&setup.target), unpriced)?;
        let coordinates: Vec<&str> = COORDINATES.iter().map(|(key, _)| *key).collect();
        let rows = coordinates.iter().flat_map(|key| swaps.offers(player, key)).collect();
        let (groups, per_pass) = (swaps.groups(), swaps.per_pass());
        Ok(Prepared::searching(Plan::of(Box::new(swaps), k, coordinates, rows, body, per_pass, "Untick some items."), "groups", groups))
    },
    cancelled: "Swap search cancelled",
    empty: "Nothing this character owns is ticked to try",
};

#[cfg(test)]
mod tests {
    use crate::optimizer::exec::{drive, JobResult};
    use crate::optimizer::tools::{plan, preview};
    use crate::test_support::catalog;
    use serde_json::{json, Value};

    /// An archer at level 100 with three drink slots, or two with `pouch: large_pouch`.
    fn body(pouch: &str, more: Value) -> Value {
        let levels = ["stamina", "intelligence", "attack", "melee", "defense", "ranged", "magic"].map(|s| (format!("{s}Level"), json!(100)));
        let mut player: Value = levels.into_iter().collect();
        player["hrid"] = "player1".into();
        player["equipment"] = json!({
            "/equipment_types/body": { "hrid": "/items/anchorbound_plate_body", "enhancementLevel": 5 }, "/equipment_types/two_hand": { "hrid": "/items/cursed_bow", "enhancementLevel": 3 },
            "/equipment_types/pouch": { "hrid": pouch, "enhancementLevel": 0 },
        });
        player["drinks"] = json!([{ "hrid": "/items/stamina_coffee", "triggers": [] }, null, null]);
        let mut body = json!({ "players": [player], "subjectIndex": 0, "zone": { "zoneHrid": "/actions/combat/fly" }, "scan": { "hours": 1, "replicates": 2 }, "seedBase": 1 });
        body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        body
    }

    fn shown(body: &Value) -> Value {
        let reply = preview(None, catalog(), "optimize-swaps", body, &json!(1));
        assert_eq!(reply.status, 200, "{}", reply.json);
        reply.json
    }

    fn drinks(shown: &Value) -> Vec<(&str, bool, bool)> {
        let group = shown["groups"].as_array().unwrap().iter().find(|g| g["key"] == "drinks").unwrap();
        group["items"].as_array().unwrap().iter().map(|i| (i["hrid"].as_str().unwrap(), i["default"] == true, i["label"].as_str().unwrap().contains("no price"))).collect()
    }

    // a best-combination pass past the cap is refused; one swap at a time is capped and reports the rest
    #[test]
    fn too_big_a_pass_is_refused_and_single_swaps_are_capped() {
        let items = catalog().get("itemDetailMap").unwrap();
        let usable = |item: &Value| item["consumableDetail"]["usableInActionTypeMap"]["/action_types/combat"] == true && ["food", "drink"].iter().any(|k| item["categoryHrid"].as_str().unwrap().contains(k));
        let owned: Value = items.as_object().unwrap().iter().filter(|(_, item)| usable(item)).map(|(hrid, _)| json!({ "itemHrid": hrid })).collect();
        let with = |more: Value| {
            let mut body = body("/items/guzzling_pouch", more);
            body["owned"] = owned.clone();
            body
        };
        let best = with(json!({ "search": "best" }));
        let seen = shown(&best);
        // Every coordinate less what it never offers: the slotted coffee, and the worn body and bow.
        assert_eq!(seen["workload"]["candidates"], (3 * 30 + 3 * 26) as f64);
        assert!(seen["refusal"].as_str().unwrap().ends_with("Untick some items."));
        let refused = plan(None, catalog(), "optimize-swaps", &best).err().unwrap();
        assert_eq!((refused.status, &refused.json["error"]), (400, &seen["refusal"]));
        assert_eq!(shown(&with(json!({ "search": "best", "allowed": [] })))["refusal"], Value::Null);
        let swaps = shown(&with(json!({ "search": "swaps" })));
        assert_eq!((&swaps["refusal"], &swaps["candidates"], &swaps["skipped"]), (&Value::Null, &json!(150), &json!(12)));
    }

    // a labyrinth swaps gear only
    #[test]
    fn a_labyrinth_swaps_gear_only() {
        let room = json!({ "zone": null, "labyrinth": { "labyrinthHrid": "/monsters/siren", "roomLevel": 100 }, "owned": [{ "itemHrid": "/items/defense_coffee" }, { "itemHrid": "/items/maelstrom_plate_body" }] });
        let shown = shown(&body("/items/large_pouch", room));
        assert_eq!((&shown["candidates"], shown["groups"].as_array().unwrap().len(), &shown["groups"][0]["key"]), (&json!(1), 1, &json!("/equipment_types/body")));
    }

    // the descent climbs to the best combination and is confirmed against the start
    #[test]
    fn a_descent_climbs_and_is_confirmed_against_the_start() {
        let owned = json!({ "search": "best", "passes": 3, "owned": [{ "itemHrid": "/items/maelstrom_plate_body" }, { "itemHrid": "/items/defense_coffee" }, { "itemHrid": "/items/attack_coffee" }] });
        let planned = plan(None, catalog(), "optimize-swaps", &body("/items/large_pouch", owned)).unwrap();
        let total = planned.start["workload"]["total"].as_f64().unwrap();
        let worth = |x: &Value| match x["hrid"].as_str() { Some("/items/maelstrom_plate_body") => 10.0, Some("/items/defense_coffee") => 5.0, Some("/items/attack_coffee") => 3.0, _ => 0.0 };
        let score = |p: &Value| 100.0 + worth(&p["equipment"]["/equipment_types/body"]) + p["drinks"].as_array().unwrap().iter().map(worth).sum::<f64>();
        let (_, result) = drive(planned, |jobs| jobs.iter().map(|job| JobResult { id: job.id.clone(), outcome: Ok(json!({ "encountersPerHour": score(&job.players[0]) })) }).collect());
        let result = result.unwrap();
        let row = &result["rows"][0];
        assert_eq!((&row["id"], &row["delta"]), (&json!("best"), &json!(18.0)));
        assert_eq!(row["state"]["equipment"]["/equipment_types/body"]["hrid"], "/items/maelstrom_plate_body");
        assert_eq!(row["state"]["drinks"].as_array().unwrap().iter().map(|d| d["hrid"].as_str()).collect::<Vec<_>>(), [Some("/items/defense_coffee"), Some("/items/attack_coffee"), None]);
        assert_eq!(result["baseline"]["metrics"]["encountersPerHour"], 100.0);
        assert!(result["simulationsRun"].as_f64().unwrap() <= total);
    }

    // under a costed objective an unpriced consumable is not ticked by default and says so; a cost of 0 is a price
    #[test]
    fn what_nobody_can_price_is_not_ticked_where_prices_count() {
        let at = |more: Value| {
            let mut body = body("/items/large_pouch", json!({ "owned": [{ "itemHrid": "/items/defense_coffee" }, { "itemHrid": "/items/attack_coffee" }], "objective": "effectiveEncountersPerHour", "consumableCosts": { "/items/defense_coffee": 0 } }));
            body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            body
        };
        let costed = shown(&at(json!({})));
        assert_eq!(drinks(&costed), [("/items/attack_coffee", false, true), ("/items/defense_coffee", true, false)]);
        assert_eq!(costed["candidates"], 2, "the priced one, in either slot");
        // The raw rate ignores prices, and with none known the costed one is the raw one.
        for more in [json!({ "objective": "encountersPerHour" }), json!({ "consumableCosts": null })] {
            assert_eq!(shown(&at(more))["candidates"], 4);
        }
        // Drop credit alone costs the objective where nothing is slotted, and then nothing has a price.
        let mut credited = at(json!({ "consumableCosts": null, "dropCreditCosts": { "/items/sugar": 1 } }));
        credited["players"][0]["drinks"] = json!([null, null, null]);
        let credited = shown(&credited);
        assert_eq!(drinks(&credited), [("/items/attack_coffee", false, true), ("/items/defense_coffee", false, true)]);
        assert_eq!(credited["candidates"], 0);
    }
}
