//! Loadout: every saved loadout of one party member against the one it wears now, on shared seeds. The page sends each as a player;
//! the ids, and all that belongs to the character and not to the loadout, are ours.

use super::{with_player, Prepared, Subject};
use crate::api::given;
use crate::js;
use crate::optimizer::scan::rank;
use crate::optimizer::target;
use crate::optimizer::tool::{posted_loadouts, slots_consumable, Setup, MAX_LOADOUT_CANDIDATES};
use serde_json::{json, Map, Value};

pub(super) static TOOL: Subject = Subject {
    prepare: |_, setup, k, body| {
        let Loadouts { candidates, skipped } = loadouts(setup, &setup.players[k], body);
        Ok(Prepared {
            candidates: candidates.len(), workload: None, refusal: None, echo: Map::from_iter([("skipped".to_string(), skipped.into())]),
            run: Box::new(move |io, mut run| {
                run.candidates = candidates.into_iter().map(|(row, player)| (row, with_player(&run.players, k, player))).collect();
                Box::pin(async move { rank(&io, run).await })
            }),
        })
    },
    cancelled: "Loadout comparison cancelled",
    empty: "This character has no other saved loadout to compare",
};

struct Loadouts {
    /// `{ id, name, label }` and the player who wears it.
    candidates: Vec<(Value, Value)>,
    /// How many are over the limit, and not tried.
    skipped: usize,
}

fn loadouts(setup: &Setup, subject: &Value, body: &Value) -> Loadouts {
    let posted = posted_loadouts(body);
    let candidate = |(i, c): (usize, &&Value)| {
        // Not the page's name: that may hold the '#' job ids are split on.
        let id = format!("loadout{i}");
        let name = given(c.get("name")).map_or(id.clone(), |n| js::to_text(Some(n)));
        let mut player = c["player"].as_object().cloned().unwrap_or_default();
        for key in ["hrid", "extraBuffs", "debuffOnLevelGap"] {
            player.insert(key.into(), subject.get(key).cloned().unwrap_or_else(|| "@undefined".into()));
        }
        let player = target::sim_players(&[player.into()], &setup.target).remove(0);
        // As Swaps says of an owned item: this ranking counts food or drink nobody could price as free.
        let free = slots_consumable(&player, |hrid| setup.costs.counts_as_free(&setup.objective, hrid));
        let label = if free { format!("{name} · no price") } else { name.clone() };
        (json!({ "id": id, "name": name, "label": label }), player)
    };
    let candidates: Vec<_> = posted.iter().take(MAX_LOADOUT_CANDIDATES).enumerate().map(candidate).collect();
    Loadouts { skipped: posted.len() - candidates.len(), candidates }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::optimizer::tool::Costs;

    fn setup(kind: &str, objective: &str, consumables: Value) -> Setup {
        let known = !consumables.is_null();
        Setup { target: json!({ "kind": kind }), players: Vec::new(), extra_buffs: Vec::new(), costs: Costs { consumables, drop_credit: Value::Null, known }, objective: objective.into() }
    }

    // prepareLoadoutRun: server-owned ids, the subject's hrid / buffs / level gap, consumables stripped in a lab
    #[test]
    fn a_loadout_is_worn_by_the_subject() {
        let subject = json!({ "hrid": "player2", "extraBuffs": [{ "x": 1 }], "debuffOnLevelGap": -0.3 });
        let worn = json!({ "hrid": "x", "food": [{ "hrid": "/items/donut" }, null, null], "drinks": [{ "hrid": "/items/coffee" }, null, null] });
        let out = loadouts(&setup("labyrinth", "clearRatePercent", Value::Null), &subject, &json!({ "candidates": [{ "name": "tank#2", "player": worn }, { "name": "junk", "player": null }] }));
        assert_eq!(out.candidates.len(), 1);
        let (row, player) = &out.candidates[0];
        assert_eq!((&row["id"], &row["label"]), (&json!("loadout0"), &json!("tank#2")));
        for key in ["hrid", "extraBuffs", "debuffOnLevelGap"] {
            assert_eq!(player[key], subject[key]);
        }
        assert_eq!((&player["food"], &player["drinks"]), (&json!([null, null, null]), &json!([null, null, null])));
    }

    // prepareLoadoutRun: under a costed objective a loadout slotting unpriced food or drink says so, as Swaps does
    #[test]
    fn a_loadout_with_unpriced_food_says_so_where_prices_count() {
        let candidates = json!({ "candidates": [
            { "name": "priced", "player": { "food": [{ "hrid": "/items/donut" }, null, null], "drinks": [] } },
            { "name": "coffee", "player": { "food": [], "drinks": [{ "hrid": "/items/coffee" }, null, null] } }, { "name": "bare", "player": { "food": "junk" } },
        ] });
        let labels = |objective: &str, costs: Value| loadouts(&setup("zone", objective, costs), &json!({}), &candidates).candidates.into_iter().map(|(row, _)| row["label"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let priced = json!({ "/items/donut": 0 });
        assert_eq!(labels("effectiveEncountersPerHour", priced.clone()), ["priced", "coffee · no price", "bare"]);
        // The raw rate ignores prices, and with no bill known the costed one is the raw one.
        assert_eq!(labels("encountersPerHour", priced), ["priced", "coffee", "bare"]);
        assert_eq!(labels("effectiveEncountersPerHour", Value::Null), ["priced", "coffee", "bare"]);
    }

    // prepareLoadoutRun: loadouts past the cap are reported as skipped, not dropped silently
    #[test]
    fn loadouts_past_the_cap_are_counted() {
        let out = loadouts(&setup("zone", "encountersPerHour", Value::Null), &json!({}), &json!({ "candidates": vec![json!({ "player": {} }); 42] }));
        assert_eq!((out.candidates.len(), out.skipped), (40, 2));
    }
}
