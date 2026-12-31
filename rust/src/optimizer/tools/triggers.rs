//! Triggers: the thresholds of the party's abilities, food and drinks. The preview lists every trigger, which can be swept, over what
//! range, and what the search will cost.

use super::{evaluator, merged};
use crate::api::{given, obj, to_number, truthy, Failure};
use crate::catalog::Catalog;
use crate::data::GameData;
use crate::js;
use crate::optimizer::exec::Planned;
use crate::optimizer::params::{address, collect, enumerate, Rules};
use crate::optimizer::search::{optimise, Request, Stages, Workload, DEFAULT_SEED_BASE};
use crate::optimizer::target::is_labyrinth;
use crate::optimizer::tool::{metrics_of, refusal, Setup};
use crate::optimizer::bounds;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::rc::Rc;

/// Guards against a request that would never end.
const MAX_STAGE_HOURS: f64 = 1000.0;
const MAX_SELECTION: usize = 24;
/// The verification of "stable mode".
const STABLE_VERIFY_HOURS: f64 = 120.0;

/// The page's number fields, clamped, or the default for what is too small or no number.
fn stages(body: &Value) -> Stages {
    let stable = truthy(body.get("stableMode"));
    Stages::read(body.get("stages").unwrap_or(&Value::Null), |value, stage, key, default| {
        let count = |most: f64| {
            let n = to_number(value).floor();
            if n.is_finite() && n >= 1.0 { js::min(most, n) } else { default }
        };
        match key {
            // 0 is an answer here: measure no noise.
            "repeats" => {
                let n = given(value).map_or(default, |v| to_number(Some(v))).floor();
                if n.is_nan() { 0.0 } else { n.clamp(0.0, 20.0) }
            }
            "keepPerParam" => count(10.0),
            "beamWidth" => count(32.0),
            "keep" => count(20.0),
            _ => {
                let n = to_number(value);
                let default = if stable && stage == "verify" { STABLE_VERIFY_HOURS } else { default };
                if n.is_finite() && n > 0.0 { js::min(MAX_STAGE_HOURS, n) } else { default }
            }
        }
    })
}

struct Prepared {
    setup: Setup,
    stages: Stages,
    bounds: Value,
    triggers: Vec<Value>,
    selection: Vec<Value>,
    params: Vec<Value>,
    rejected: Vec<Value>,
}

fn prepare(data: &GameData, catalog: &Catalog, body: &Value) -> Result<Prepared, Failure> {
    let setup = Setup::of(catalog, body, false)?;
    let (rules, labyrinth) = (Rules::of(catalog)?, is_labyrinth(&setup.target));
    let bounds = bounds::derive(data, catalog, &setup.players, &setup.target, &setup.extra_buffs.as_slice().into())?;
    // Of the players as sent: with a labyrinth's food already gone there would be nothing to explain.
    let triggers = enumerate(&rules, body["players"].as_array().map_or(&[], Vec::as_slice), labyrinth);
    let selection: Vec<Value> = match body.get("selection").and_then(Value::as_array) {
        // A trigger named twice would be two thresholds fighting over one value.
        Some(asked) => {
            let mut seen = HashSet::new();
            let place = |row: &Value| ["playerIndex", "slotKind", "slotIndex", "triggerIndex"].map(|key| js::to_text(row.get(key))).join("|");
            asked.iter().filter(|row| seen.insert(place(row))).take(MAX_SELECTION).cloned().collect()
        }
        None => triggers.iter().filter(|row| row["searchable"] == true).take(MAX_SELECTION).map(address).collect(),
    };
    // Of the players as simulated, so a food slot left over from another target is rejected, not swept.
    let (params, rejected) = collect(&rules, &setup.players, &selection, &bounds, labyrinth);
    Ok(Prepared { stages: stages(body), setup, bounds, triggers, selection, params, rejected })
}

impl Prepared {
    fn priced(&self) -> Vec<String> {
        self.setup.costs.consumables.as_object().map_or(Vec::new(), |costs| costs.keys().cloned().collect())
    }

    fn workload(&self) -> Value {
        Workload::of(&self.params, &self.stages).to_json()
    }
}

pub fn preview(data: &GameData, catalog: &Catalog, body: &Value) -> Result<Map<String, Value>, Failure> {
    let p = prepare(data, catalog, body)?;
    let (priced, workload, metrics) = (p.priced(), p.workload(), metrics_of(&p.setup.target));
    let shown = obj!({
        "objective": p.setup.objective, "target": p.setup.target, "reportedMetrics": metrics, "consumableCostsKnown": p.setup.costs.known, "pricedConsumables": priced,
        "bounds": p.bounds, "triggers": p.triggers, "selection": p.selection, "params": p.params, "rejected": p.rejected, "stages": p.stages.to_json(), "workload": workload,
    });
    Ok(if let Value::Object(shown) = shown { shown } else { Map::new() })
}

pub fn plan(data: &GameData, catalog: &Catalog, body: &Value) -> Result<Planned, Failure> {
    let p = prepare(data, catalog, body)?;
    if p.params.is_empty() {
        return Err(refusal("No searchable trigger values in the selection", Map::from_iter([("rejected".to_string(), p.rejected.into())])));
    }
    let metrics = metrics_of(&p.setup.target);
    let start = obj!({
        "stages": p.stages.to_json(), "objective": p.setup.objective.as_str(), "target": p.setup.target.clone(), "reportedMetrics": metrics, "consumableCostsKnown": p.setup.costs.known,
        "params": p.params.clone(), "rejected": p.rejected.clone(), "workload": p.workload(),
    });
    let echo = obj!({ "target": p.setup.target.clone(), "reportedMetrics": metrics, "consumableCostsKnown": p.setup.costs.known, "pricedConsumables": p.priced() });
    let echo = if let Value::Object(echo) = echo { echo } else { Map::new() };
    let evaluator = evaluator(&p.setup, "Trigger optimisation cancelled");
    let seed = to_number(body.get("seedBase"));
    let request = Request {
        players: Rc::new(p.setup.players), params: p.params, objective: p.setup.objective, stages: p.stages, seed_base: if js::truthy(seed) { seed } else { DEFAULT_SEED_BASE },
        epsilons: body.get("epsilons").cloned().unwrap_or_default(),
    };
    Ok(Planned { start, evaluator, run: Box::new(move |io| Box::pin(async move { Ok(merged(optimise(io, request).await?, echo)) })) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::optimizer::exec::{drive, JobResult};
    use crate::optimizer::job::run_job;
    use crate::test_support::{catalog, data, dto_json};
    use serde_json::json;

    fn body(more: Value) -> Value {
        let base = json!({ "players": [dto_json("magic", 100.0, 1)], "zone": { "zoneHrid": "/actions/combat/fly", "difficultyTier": 0 } });
        merged(base, more.as_object().unwrap().clone())
    }

    fn shown(more: Value) -> Map<String, Value> {
        preview(data(), catalog(), &body(more)).unwrap()
    }

    // audit2-7: a metric of which less is better is refused as an objective
    #[test]
    fn fewer_deaths_is_no_objective() {
        assert!(matches!(preview(data(), catalog(), &body(json!({ "objective": "deathsPerHour" }))), Err(Failure::Refusal { status: 400, .. })));
    }

    // audit-7d: a trigger named twice in the selection is swept once
    #[test]
    fn a_trigger_named_twice_is_swept_once() {
        let row = shown(json!({}))["selection"][0].clone();
        assert!(row.is_object());
        let twice = shown(json!({ "selection": [row, row] }));
        assert_eq!((twice["selection"].as_array().unwrap().len(), twice["params"].as_array().unwrap().len()), (1, 1));
        assert_eq!(shown(json!({ "selection": (0..60).map(|i| json!({ "playerIndex": i })).collect::<Vec<_>>() }))["selection"].as_array().unwrap().len(), MAX_SELECTION);
    }

    // a null stages body is the default stages, not a 500
    #[test]
    fn stages_are_clamped_or_the_defaults() {
        let default = shown(json!({}))["stages"].clone();
        for junk in [Value::Null, json!("x"), json!([]), json!({ "initial": null, "coarse": 3, "fine": { "hours": -1, "keep": 0.5 }, "verify": { "hours": "x" } })] {
            assert_eq!(shown(json!({ "stages": junk }))["stages"], default, "{junk}");
        }
        let huge = json!({ "hours": 1e9, "keepPerParam": 1e9, "beamWidth": 1e9, "keep": 1e9 });
        assert_eq!(
            shown(json!({ "stages": { "calibration": { "repeats": 1e9 }, "initial": huge, "coarse": huge, "fine": huge, "verify": huge } }))["stages"],
            json!({ "calibration": { "repeats": 20.0 }, "initial": { "hours": 1000.0, "keepPerParam": 10.0 }, "coarse": { "hours": 1000.0, "beamWidth": 32.0 }, "fine": { "hours": 1000.0, "keep": 20.0 }, "verify": { "hours": 1000.0 } })
        );
        assert_eq!(shown(json!({ "stableMode": true }))["stages"]["verify"]["hours"], STABLE_VERIFY_HOURS);
        let repeats = |n: Value| shown(json!({ "stages": { "calibration": { "repeats": n } } }))["stages"]["calibration"]["repeats"].clone();
        assert_eq!([repeats(json!(-3)), repeats(json!("x")), repeats(json!(2.9)), repeats(Value::Null)], [json!(0.0), json!(0.0), json!(2.0), json!(5.0)]);
    }

    /// A search of real simulations.
    fn searched(more: Value) -> Value {
        let base = json!({ "players": [dto_json("melee", 200.0, 1)], "zone": { "zoneHrid": "/actions/combat/gobo_planet", "difficultyTier": 0 }, "seedBase": 11,
            "stages": { "calibration": { "repeats": 2 }, "initial": { "hours": 0.5, "keepPerParam": 2 }, "coarse": { "hours": 0.5, "beamWidth": 2 }, "fine": { "hours": 0.5, "keep": 2 }, "verify": { "hours": 1 } } });
        let mut body = merged(base, more.as_object().unwrap().clone());
        let first: Vec<Value> = preview(data(), catalog(), &body).unwrap()["selection"].as_array().unwrap().iter().take(2).cloned().collect();
        body["selection"] = first.into();
        let planned = plan(data(), catalog(), &body).unwrap();
        let shared = evaluator(&Setup::of(catalog(), &body, false).unwrap(), "");
        let run = |job| JobResult { outcome: run_job(data(), catalog(), shared.job_json(&job)).map(|mut r| r["metrics"].take()).map_err(|e| format!("{e:?}")), id: job.id };
        drive(planned, |jobs| jobs.into_iter().map(run).collect()).1.unwrap()
    }

    // audit-7a: a posted resumeCheckpoint is not trusted to skip phases
    /// The whole result, by its digest, is in api/tests/twinTriggerSearch.test.mjs: native exp and log may differ from V8's in the last bit.
    #[test]
    fn a_search_of_real_simulations_runs_every_stage_whatever_is_posted() {
        let result = searched(json!({}));
        assert_eq!((result["rows"].as_array().unwrap().len(), &result["simulationsRun"], &result["rows"][1]["values"]), (2, &json!(54.0), &json!([3.0, 1.0])));
        assert_eq!(searched(json!({ "resumeCheckpoint": { "completedPhase": "fine", "finalists": [[1e9, 1e9]] } })), result);
    }
}
