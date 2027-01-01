//! Progress: what one party member should level next. Each stat and slotted ability some levels higher against the levels it has, and
//! what those cost. Advice only: there is nothing to apply.

use super::{Prepared, Subject};
use crate::optimizer::progress::{apply, rows, with_costs, Tables};
use crate::optimizer::scan::scan;
use serde_json::{json, Map, Value};
use std::rc::Rc;

pub(super) static TOOL: Subject = Subject {
    prepare: |catalog, setup, k, body| {
        let rows = rows(&Tables::of(catalog)?, &setup.players[k], body.get("levels"), body.get("stats"));
        // `probes`, not `rows`: the echo goes over the result, whose rows are the scan's.
        let probes = rows.iter().map(|r| json!({ "id": r["id"], "label": r["label"], "scannable": r["scannable"], "reason": r["reason"] })).collect();
        let rows: Vec<Value> = rows.into_iter().filter(|r| r["scannable"] == true).collect();
        Ok(Prepared {
            candidates: rows.len(), workload: None, refusal: None, echo: Map::from_iter([("probes".to_string(), probes)]),
            run: Box::new(move |io, mut run| {
                run.candidates = rows.into_iter().map(|r| (Rc::new(apply(&run.players, k, &r)), r)).map(|(players, r)| (r, players)).collect();
                Box::pin(async move {
                    let mut result = scan(&io, run).await?;
                    for row in result["rows"].as_array_mut().into_iter().flatten() {
                        *row = with_costs(row.as_object().cloned().unwrap_or_default()).into();
                    }
                    Ok(result)
                })
            }),
        })
    },
    cancelled: "Progress scan cancelled",
    empty: "Nothing to raise: every probed stat and ability is already level 200",
};

#[cfg(test)]
mod tests {
    use crate::optimizer::exec::{drive, JobResult};
    use crate::optimizer::tools::plan;
    use crate::test_support::catalog;
    use serde_json::json;

    // the run ranks stats and abilities by gain per level, with what a level costs
    #[test]
    fn stats_and_abilities_rank_together_with_what_a_level_costs() {
        let archer = json!({
            "hrid": "player1", "equipment": { "/equipment_types/two_hand": { "hrid": "/items/cursed_bow", "enhancementLevel": 0 } }, "rangedLevel": 195, "attackLevel": 50, "intelligenceLevel": 20,
            "abilities": [null, { "hrid": "/abilities/rain_of_arrows", "level": 10 }, null, null, null],
        });
        let body = json!({ "players": [archer], "subjectIndex": 0, "levels": 10, "zone": { "zoneHrid": "/actions/combat/fly" }, "scan": { "hours": 1, "replicates": 2 }, "seedBase": 1 });
        let planned = plan(None, catalog(), "optimize-progress", &body).unwrap();
        let (_, result) = drive(planned, |jobs| {
            let eph = |p: &serde_json::Value| 100.0 + 2.0 * p["rangedLevel"].as_f64().unwrap() + p["abilities"][1]["level"].as_f64().unwrap();
            jobs.iter().map(|job| JobResult { id: job.id.clone(), outcome: Ok(json!({ "encountersPerHour": eph(&job.players[0]) })) }).collect()
        });
        let result = result.unwrap();
        let rows = result["rows"].as_array().unwrap();
        assert_eq!(rows.iter().map(|r| r["id"].as_str().unwrap()).collect::<Vec<_>>(), ["stat:ranged", "ability:/abilities/rain_of_arrows", "stat:attack"]);
        let (ranged, rain) = (&rows[0], &rows[1]);
        assert_eq!((&ranged["perLevel"], &ranged["perLevelPct"], &rain["perLevel"]), (&json!(2.0), &json!(2.0 / 500.0), &json!(1.0)));
        assert_eq!((&ranged["xpPerLevel"], &ranged["pctPerMillionXp"]), (&json!(33719405047.0 / 5.0), &json!((10.0 / 500.0) / (33719405047.0 / 1e6))));
        let books = rain["books"].as_f64().unwrap();
        assert_eq!((&rain["booksPerLevel"], &rain["pctPerBook"]), (&json!(books / 10.0), &json!((10.0 / 500.0) / books)));
        assert_eq!(result["probes"].as_array().unwrap().len(), 3);
    }
}
