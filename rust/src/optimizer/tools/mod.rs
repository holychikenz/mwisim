//! The optimiser's tools, by the path the page asks for: a preview, which says what a run would do and cost, and the plan of a run.
//! Adding one: a module with `prepare` for a tool that varies one player (loadout.rs), or else `preview` and `plan` (equipment.rs),
//! and its line in [`tool_of`]. Only the trigger search needs the engine's own data, for its bounds.

pub mod abilities;
pub mod equipment;
pub mod loadout;
pub mod progress;
pub mod swaps;
pub mod triggers;

use super::descent::{self, Plan};
use super::exec::{Evaluator, Io, Planned, Running};
use super::scan::{seed_base, Run, Workload};
use super::tool::{self, refusal, Fidelity, Setup};
use crate::api::{engine, obj, put, Failure};
use crate::catalog::Catalog;
use crate::data::GameData;
use crate::js;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::rc::Rc;

enum Tool {
    Equipment,
    Triggers,
    Subject(&'static Subject),
}

fn tool_of(path: &str) -> Option<Tool> {
    Some(match path {
        "optimize-equipment" => Tool::Equipment,
        "optimize-abilities" => Tool::Subject(&abilities::TOOL),
        "optimize-loadout" => Tool::Subject(&loadout::TOOL),
        "optimize-progress" => Tool::Subject(&progress::TOOL),
        "optimize-swaps" => Tool::Subject(&swaps::TOOL),
        "optimize-triggers" => Tool::Triggers,
        _ => return None,
    })
}

pub fn knows(path: &str) -> bool {
    tool_of(path).is_some()
}

/// An answer that is not a run: an HTTP status and a body.
#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub json: Value,
}

impl Reply {
    fn error(failure: Failure, otherwise: u16) -> Reply {
        let (status, error, extra) = match failure {
            Failure::Refusal { message, status, extra } => (status, message, extra),
            Failure::Error(m) | Failure::Type(m) | Failure::Range(m) | Failure::Abort(m) => (otherwise, m, Map::new()),
        };
        let mut json = json!({ "success": false, "error": error });
        json.as_object_mut().unwrap().extend(extra);
        Reply { status, json }
    }

    fn unknown(path: &str) -> Reply {
        Reply { status: 404, json: json!({ "success": false, "error": format!("No optimiser tool {path}") }) }
    }
}

pub fn preview(data: Option<&GameData>, catalog: &Catalog, path: &str, body: &Value, pool_size: &Value) -> Reply {
    let shown = match tool_of(path) {
        None => return Reply::unknown(path),
        Some(Tool::Equipment) => equipment::preview(catalog, body),
        Some(Tool::Triggers) => engine(data).and_then(|data| triggers::preview(data, catalog, body)),
        Some(Tool::Subject(tool)) => tool.prepared(catalog, body).map(|(setup, prepared)| tool.echo(&setup, &prepared, body)),
    };
    match shown {
        Err(failure) => Reply::error(failure, 500),
        Ok(shown) => {
            let mut json = json!({ "success": true });
            let all = json.as_object_mut().unwrap();
            all.extend(shown);
            all.insert("poolSize".into(), pool_size.clone());
            Reply { status: 200, json }
        }
    }
}

pub fn plan(data: Option<&GameData>, catalog: &Catalog, path: &str, body: &Value) -> Result<Planned, Reply> {
    let planned = match tool_of(path) {
        None => return Err(Reply::unknown(path)),
        Some(Tool::Equipment) => equipment::plan(catalog, body),
        Some(Tool::Triggers) => engine(data).and_then(|data| triggers::plan(data, catalog, body)),
        Some(Tool::Subject(tool)) => tool.plan(catalog, body),
    };
    planned.map_err(|failure| Reply::error(failure, 400))
}

fn evaluator(setup: &Setup, cancelled: &str) -> Evaluator {
    Evaluator {
        zone: setup.target["zone"].clone(),
        labyrinth: setup.target["labyrinth"].clone(),
        extra_buffs: setup.extra_buffs.clone(),
        consumable_costs: setup.costs.consumables.clone(),
        drop_credit_costs: setup.costs.drop_credit.clone(),
        cancelled: cancelled.into(),
    }
}

/// `{ ...a, ...b }`.
pub(super) fn merged(a: Value, b: Map<String, Value>) -> Value {
    let mut all = if let Value::Object(a) = a { a } else { Map::new() };
    all.extend(b);
    all.into()
}

/// A tool that ranks replacements for one member of the party, `players[subjectIndex]`.
struct Subject {
    prepare: fn(&Catalog, &Setup, usize, &Value) -> Result<Prepared, Failure>,
    cancelled: &'static str,
    /// What it says when there is nothing to try.
    empty: &'static str,
}

struct Prepared {
    /// How many it tries, or a descent could at its start; none, and there is nothing to run.
    candidates: usize,
    /// The estimate, when it is not that of one paired run.
    workload: Option<Value>,
    /// Why this run must not start: the preview shows it, a run is refused with it.
    refusal: Option<String>,
    /// The tool's own fields.
    echo: Map<String, Value>,
    /// Runs it, given the run without its candidates.
    run: Box<dyn FnOnce(Io, Run) -> Running>,
}

impl Prepared {
    /// For a tool that searches what one player can change; `key: value` is what it shows of that.
    fn searching(plan: Plan, key: &str, value: Vec<Value>) -> Prepared {
        let mut echo = plan.echo();
        put(&mut echo, key, value.into());
        Prepared { candidates: plan.rows.len(), workload: plan.descent.clone(), refusal: plan.refusal.clone(), echo, run: Box::new(|io, run| Box::pin(descent::search(io, run, plan))) }
    }
}

impl Subject {
    fn prepared(&self, catalog: &Catalog, body: &Value) -> Result<(Setup, Prepared), Failure> {
        let setup = Setup::of(catalog, body, true)?;
        let prepared = (self.prepare)(catalog, &setup, tool::subject_index(body), body)?;
        Ok((setup, prepared))
    }

    /// What the panel and the results describe a run by. Never the players.
    fn echo(&self, setup: &Setup, prepared: &Prepared, body: &Value) -> Map<String, Value> {
        let fidelity = Fidelity::of(body);
        let workload = || Workload::of(prepared.candidates as f64, fidelity.hours, fidelity.replicates).to_json();
        let shown = obj!({
            "objective": setup.objective.as_str(), "target": setup.target.clone(), "reportedMetrics": tool::metrics_of(&setup.target), "consumableCostsKnown": setup.costs.known,
            "subjectIndex": body["subjectIndex"].clone(), "scan": fidelity.to_json(), "workload": prepared.workload.clone().unwrap_or_else(workload),
            "candidates": prepared.candidates, "refusal": prepared.refusal.clone(),
        });
        let mut shown = if let Value::Object(shown) = shown { shown } else { Map::new() };
        shown.extend(prepared.echo.clone());
        shown
    }

    fn plan(&self, catalog: &Catalog, body: &Value) -> Result<Planned, Failure> {
        let (setup, prepared) = self.prepared(catalog, body)?;
        if prepared.refusal.is_some() || prepared.candidates == 0 {
            return Err(refusal(prepared.refusal.unwrap_or_else(|| self.empty.into()), Map::new()));
        }
        let echo = self.echo(&setup, &prepared, body);
        let (start, evaluator) = (echo.clone().into(), evaluator(&setup, self.cancelled));
        let run = Run { players: Rc::new(setup.players), candidates: Vec::new(), objective: setup.objective, fidelity: Fidelity::of(body), seed_base: seed_base(body) };
        Ok(Planned { start, evaluator, run: Box::new(move |io| Box::pin(async move { Ok(merged((prepared.run)(io, run).await?, echo)) })) })
    }
}

/// The texts of a list in the body; None when there is no list.
fn texts(body: &Value, key: &str) -> Option<HashSet<String>> {
    Some(body.get(key)?.as_array()?.iter().map(|v| js::to_text(Some(v))).collect())
}

/// `players` with number `k` replaced.
fn with_player(players: &[Value], k: usize, player: Value) -> Rc<Vec<Value>> {
    let mut players = players.to_vec();
    players[k] = player;
    Rc::new(players)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::optimizer::exec::{Event, JobResult, Search};
    use crate::test_support::{catalog, data, two_slot_build};

    const PATHS: [&str; 6] = ["optimize-abilities", "optimize-equipment", "optimize-loadout", "optimize-progress", "optimize-swaps", "optimize-triggers"];

    fn body(more: Value) -> Value {
        let mut body = json!({ "players": two_slot_build(), "subjectIndex": 0, "zone": { "zoneHrid": "/actions/combat/fly" }, "candidates": [{ "name": "b", "player": {} }] });
        body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        body
    }

    // Loadout route: no candidates, or a subjectIndex outside the party, is a 400
    #[test]
    fn a_run_that_cannot_start_is_refused_with_the_reason() {
        let refused = |more| plan(Some(data()), catalog(), "optimize-loadout", &body(more)).err().map(|r| (r.status, r.json["success"].clone(), r.json["error"].as_str().unwrap().to_string()));
        assert_eq!(refused(json!({ "candidates": [] })), Some((400, false.into(), "This character has no other saved loadout to compare".into())));
        assert_eq!(refused(json!({ "subjectIndex": 3 })), Some((400, false.into(), "subjectIndex must name one of the players".into())));
        assert_eq!(refused(json!({})), None);
    }

    // audit-7c: both routes answer 400 to an unknown objective and accept a known one
    #[test]
    fn an_objective_is_checked_by_every_tool() {
        for path in PATHS {
            let with = |objective: &str| preview(Some(data()), catalog(), path, &body(json!({ "objective": objective })), &json!(1));
            let bad = with("profitPerHour");
            assert!(bad.status == 400 && bad.json["error"].as_str().unwrap().contains("objective"), "{path}");
            let good = with("experiencePerHour");
            assert_eq!((good.status, &good.json["objective"], &good.json["poolSize"]), (200, &json!("experiencePerHour"), &json!(1)), "{path}");
        }
    }

    #[test]
    fn a_search_cancelled_midway_ends_and_says_which_it_was() {
        let owned = json!({ "ownedAbilities": { "/abilities/poke": 1, "/abilities/cleave": 1 }, "owned": [{ "itemHrid": "/items/verdant_sword" }, { "itemHrid": "/items/verdant_helmet" }], "scan": { "replicates": 3 } });
        for (path, message) in [("optimize-abilities", "Ability search cancelled"), ("optimize-swaps", "Swap search cancelled")] {
            for search in ["swaps", "best"] {
                let mut body = body(owned.clone());
                body["search"] = search.into();
                for skill in ["attack", "melee", "defense", "intelligence"] {
                    body["players"][0][format!("{skill}Level")] = 100.into();
                }
                let planned = plan(Some(data()), catalog(), path, &body).unwrap();
                let mut running = Search::new(planned.evaluator, planned.run);
                let mut done = Vec::new();
                for _ in 0..2 {
                    let step = running.step(std::mem::take(&mut done), false).unwrap();
                    assert!(step.finished.is_none());
                    for event in step.events {
                        if let Event::Batch(batch, jobs) = event {
                            done.push((batch, jobs.into_iter().map(|job| JobResult { id: job.id, outcome: Ok(json!({ "encountersPerHour": 1 })) }).collect()));
                        }
                    }
                }
                let step = running.step(done, true).unwrap();
                assert!(matches!(step.finished, Some(Err(Failure::Abort(m))) if m == message), "{path} {search}");
            }
        }
    }

    #[test]
    fn no_body_panics_and_an_unknown_tool_is_a_404() {
        let junk = [Value::Null, json!(1), json!("x"), json!([]), json!({}), json!([[null]]), json!({ "a": { "b": null } }), json!(-0.5), json!(true), json!("@undefined")];
        for path in PATHS {
            for value in &junk {
                preview(Some(data()), catalog(), path, value, &json!(1));
                assert!(plan(Some(data()), catalog(), path, value).is_err());
                for key in ["players", "subjectIndex", "zone", "labyrinth", "candidates", "extra", "guildBuffs", "scan", "selection", "levels", "stats", "consumableCosts", "dropCreditCosts", "seedBase", "objective", "ownedAbilities", "triggerMemory", "coordinates", "exclude", "search", "passes", "owned", "allowed", "stages", "epsilons", "stableMode", "resumeCheckpoint"] {
                    for search in ["swaps", "best"] {
                        let mut body = body(json!({ "search": search, "owned": [{ "itemHrid": "/items/azure_sword" }], "ownedAbilities": { "/abilities/poke": 1 } }));
                        body[key] = value.clone();
                        preview(Some(data()), catalog(), path, &body, value);
                        let _ = plan(Some(data()), catalog(), path, &body);
                    }
                }
                for (key, inside) in [("ownedAbilities", json!({ "/abilities/poke": value })), ("triggerMemory", json!({ "/abilities/poke": [value] })), ("owned", json!([{ "itemHrid": value, "enhancementLevel": value }]))] {
                    let body = body(json!({ key: inside }));
                    preview(Some(data()), catalog(), path, &body, value);
                    let _ = plan(Some(data()), catalog(), path, &body);
                }
                for key in ["equipment", "abilities", "food", "drinks", "intelligenceLevel", "meleeLevel", "hrid"] {
                    let mut body = body(json!({}));
                    body["players"][0][key] = value.clone();
                    body["candidates"][0]["player"][key] = value.clone();
                    preview(Some(data()), catalog(), path, &body, value);
                    let _ = plan(Some(data()), catalog(), path, &body);
                }
            }
        }
        assert_eq!(preview(Some(data()), catalog(), "nope", &json!({}), &json!(1)).status, 404);
        assert_eq!(plan(Some(data()), catalog(), "nope", &json!({})).err().map(|r| r.status), Some(404));
    }
}
