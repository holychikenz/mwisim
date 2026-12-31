//! Gear: what the next enhancement level is worth, for every piece the party wears. It does not narrow, as a search would: which slot
//! is worth the next level is a question about all of them at once.

use super::{evaluator, fidelity_of, merged};
use crate::api::{num, obj, to_number, Failure};
use crate::catalog::Catalog;
use crate::js;
use crate::optimizer::candidates::{apply_enhancement, enumerate_equipment, Multipliers, DEFAULT_STEP};
use crate::optimizer::exec::Planned;
use crate::optimizer::scan::{scan, seed_base, Candidate, Run, Workload};
use crate::optimizer::tool::{metrics_of, refusal, Fidelity, Setup};
use serde_json::{Map, Value};
use std::rc::Rc;

/// A guard against a request that would never end.
const MAX_CANDIDATES: usize = 40;

struct Prepared {
    setup: Setup,
    fidelity: Fidelity,
    step: f64,
    max_level: f64,
    equipment: Vec<Value>,
    candidates: Vec<Value>,
    skipped: Vec<Value>,
}

fn prepare(catalog: &Catalog, body: &Value) -> Result<Prepared, Failure> {
    let setup = Setup::of(catalog, body, false)?;
    let max_level = Multipliers::of(catalog)?.max_level();
    let step = to_number(body.get("scan").and_then(|s| s.get("step"))).floor();
    let step = if step.is_finite() && step >= 1.0 { js::min(max_level, step) } else { DEFAULT_STEP };
    // Of the players as simulated: a pouch in a labyrinth, where there are no drinks, is measured at zero, not skipped.
    let equipment = enumerate_equipment(catalog, &setup.players, step)?;
    // A selection lists row ids, "0:/equipment_types/head". Without one, everything that can be is scanned.
    let selected: Option<Vec<String>> = body.get("selection").and_then(Value::as_array).map(|all| all.iter().map(|id| js::to_text(Some(id))).collect());
    let wanted = |row: &&Value| selected.as_ref().is_none_or(|all| all.iter().any(|id| row["id"] == *id.as_str()));
    let (scannable, skipped): (Vec<&Value>, Vec<&Value>) = equipment.iter().partition(|row| row["scannable"] == true);
    let candidates = scannable.into_iter().filter(wanted).take(MAX_CANDIDATES).cloned().collect();
    let skipped = skipped.into_iter().cloned().collect();
    Ok(Prepared { fidelity: fidelity_of(body), setup, step, max_level, candidates, skipped, equipment })
}

impl Prepared {
    fn scan_json(&self) -> Value {
        merged(self.fidelity.to_json(), Map::from_iter([("step".to_string(), num(self.step))]))
    }

    fn workload(&self) -> Value {
        Workload::of(self.candidates.len() as f64, self.fidelity.hours, self.fidelity.replicates).to_json()
    }

    fn priced(&self) -> Vec<String> {
        self.setup.costs.consumables.as_object().map_or(Vec::new(), |costs| costs.keys().cloned().collect())
    }
}

pub fn preview(catalog: &Catalog, body: &Value) -> Result<Map<String, Value>, Failure> {
    let p = prepare(catalog, body)?;
    let (scan, workload, priced, metrics) = (p.scan_json(), p.workload(), p.priced(), metrics_of(&p.setup.target));
    let shown = obj!({
        "objective": p.setup.objective, "target": p.setup.target, "reportedMetrics": metrics, "consumableCostsKnown": p.setup.costs.known,
        "pricedConsumables": priced, "maxEnhancementLevel": num(p.max_level), "equipment": p.equipment, "candidates": p.candidates, "skipped": p.skipped,
        "scan": scan, "workload": workload,
    });
    Ok(if let Value::Object(shown) = shown { shown } else { Map::new() })
}

pub fn plan(catalog: &Catalog, body: &Value) -> Result<Planned, Failure> {
    let p = prepare(catalog, body)?;
    if p.candidates.is_empty() {
        return Err(refusal("No equipment in the selection can be enhanced further", Map::from_iter([("skipped".to_string(), p.skipped.into())])));
    }
    let metrics = metrics_of(&p.setup.target);
    let start = obj!({
        "scan": p.scan_json(), "objective": p.setup.objective.as_str(), "target": p.setup.target.clone(), "reportedMetrics": metrics, "consumableCostsKnown": p.setup.costs.known,
        "candidates": p.candidates.clone(), "skipped": p.skipped.clone(), "workload": p.workload(),
    });
    let echo = obj!({
        "skipped": p.skipped.clone(), "target": p.setup.target.clone(), "reportedMetrics": metrics, "consumableCostsKnown": p.setup.costs.known, "pricedConsumables": p.priced(),
    });
    let evaluator = evaluator(&p.setup, "Equipment scan cancelled");
    let candidate = |row: Value| -> Result<Candidate, Failure> {
        let players = apply_enhancement(p.max_level, &p.setup.players, &row)?;
        Ok((row, Rc::new(players)))
    };
    let candidates = p.candidates.into_iter().map(candidate).collect::<Result<_, _>>()?;
    let run = Run { candidates, objective: p.setup.objective, fidelity: p.fidelity, seed_base: seed_base(body), players: Rc::new(p.setup.players) };
    let echo = if let Value::Object(echo) = echo { echo } else { Map::new() };
    Ok(Planned { start, evaluator, run: Box::new(move |io| Box::pin(async move { Ok(merged(scan(&io, run).await?, echo)) })) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{catalog, two_slot_build};
    use serde_json::json;

    fn prepared(body: Value) -> Prepared {
        prepare(catalog(), &body).unwrap()
    }

    fn player(drinks: Value) -> Value {
        json!({ "hrid": "player1", "equipment": {}, "abilities": [], "food": [], "drinks": drinks })
    }

    // a dungeon target ranks equipment on completions per hour
    // a dungeon with priced food ranks on completions per hour of total time
    // a planet keeps encounters per hour
    // a labyrinth keeps its completion chance
    #[test]
    fn what_a_target_is_ranked_on() {
        let priced = json!({ "/items/marsberry_donut": 30 });
        for (key, target, costs, dungeon, objective, shown, hidden) in [
            ("zone", json!({ "zoneHrid": "/actions/combat/chimerical_den" }), Value::Null, true, "completionsPerHour", "dungeonFailuresPerHour", "encountersPerHour"),
            ("zone", json!({ "zoneHrid": "/actions/combat/chimerical_den" }), priced.clone(), true, "effectiveCompletionsPerHour", "completionsPerHour", "encountersPerHour"),
            ("zone", json!({ "zoneHrid": "/actions/combat/fly" }), Value::Null, false, "encountersPerHour", "encountersPerHour", "completionsPerHour"),
            ("zone", json!({ "zoneHrid": "/actions/combat/fly" }), priced.clone(), false, "effectiveEncountersPerHour", "encountersPerHour", "completionsPerHour"),
            ("labyrinth", json!({ "labyrinthHrid": "/monsters/cyclops", "roomLevel": 100 }), priced.clone(), false, "clearRatePercent", "clearRatePercent", "encountersPerHour"),
        ] {
            let p = prepared(json!({ "players": [player(json!([]))], key: target, "consumableCosts": costs }));
            let metrics = metrics_of(&p.setup.target);
            assert_eq!((p.setup.target["dungeon"] == true, p.setup.objective.as_str()), (dungeon, objective), "{target}");
            assert!(metrics.contains(&shown) && !metrics.contains(&hidden), "{target}");
        }
    }

    // the credit table rides beside a known bill — a cost table, or a party that slots nothing — never into a labyrinth
    #[test]
    fn drop_credit_needs_a_known_bill_and_no_labyrinth() {
        let (none, eats) = (player(json!([])), player(json!([{ "hrid": "/items/stamina_coffee", "triggers": [] }])));
        let table = json!({ "/items/sugar": 2.0 });
        let run = |player: &Value, costs: Value, credit: bool, lab: bool| {
            let mut body = json!({ "players": [player], "consumableCosts": costs });
            body[if lab { "labyrinth" } else { "zone" }] = if lab { json!({ "labyrinthHrid": "/monsters/cyclops", "roomLevel": 100 }) } else { json!({ "zoneHrid": "/actions/combat/gummy_bear" }) };
            if credit {
                body["dropCreditCosts"] = json!({ "/items/sugar": 2, "/items/wheat": -1, "/items/egg": null });
            }
            let p = prepared(body);
            (p.setup.costs.drop_credit, p.setup.objective)
        };
        let costs = || json!({ "/items/donut": 30 });
        assert_eq!(run(&eats, costs(), true, false).0, table);
        assert_eq!(run(&eats, costs(), false, false).0, Value::Null);
        assert_eq!(run(&none, Value::Null, true, false), (table, "effectiveEncountersPerHour".into()), "nothing to eat is a bill of zero");
        assert_eq!(run(&eats, Value::Null, true, false), (Value::Null, "encountersPerHour".into()), "a coffee with no price");
        assert_eq!(run(&none, Value::Null, false, false).1, "encountersPerHour");
        assert_eq!(run(&none, costs(), true, true).0, Value::Null);
    }

    // fidelity: hours, replicates and alpha clamp or fall back to the defaults; the equipment scan adds its step (the rest: tool.rs)
    #[test]
    fn a_step_is_whole_and_within_the_levels_there_are() {
        for (step, want) in [(json!(99), 20.0), (json!(0), 6.0), (json!(1), 1.0), (json!(2.7), 2.0), (json!("x"), 6.0), (Value::Null, 6.0)] {
            assert_eq!(prepared(json!({ "players": two_slot_build(), "zone": { "zoneHrid": "/actions/combat/fly" }, "scan": { "step": step } })).step, want, "{step}");
        }
    }
}
