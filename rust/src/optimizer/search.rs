//! The trigger search. A party's thresholds multiply, so it narrows in stages, each simulating longer than the last: every value of
//! each threshold alone, then combinations of the survivors, then a fine sweep around the best of those. The finalists are then
//! compared with the current set-up on shared seeds (scan.rs `rank`), and only that comparison is evidence of a gain.
//!
//! All of a stage runs on one seed, so its candidates meet the same luck. Its noise is measured first, on the current set-up, and
//! differences within it are ties, which the current set-up wins.

use super::exec::{Io, Job, JobResult};
use super::grids::{coarse_size, of_param};
use super::params::{apply, count, read};
use super::scan::{rank_or_why, Run, Stopped};
use super::score::{
    all_reported_metrics, coefficient_of_variation, compute_deltas, finite, insensitive_values, noise_aware_epsilons, objective_saturation, rank_order, Epsilons, Noise, Ranked, COMPLETION_OBJECTIVES,
    DEFAULT_INSENSITIVITY_EPSILON, DEFAULT_RANK_EPSILON, MAX_DERIVED_EPSILON, ONE_HOUR_NS,
};
use super::tool::{Fidelity, DEFAULT_FIDELITY};
use crate::api::{given, num, num_or_null, number_or_zero, obj, to_number, truthy, Failure};
use crate::js;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The seed a search starts from when the request names none. The stages use it and the next three; the noise, those below it.
pub const DEFAULT_SEED_BASE: f64 = 20260811.0;

/// How long each stage simulates, and how much it hands to the next.
#[derive(Clone, Copy)]
pub struct Stages {
    /// Runs of the current set-up that measure the noise. Fewer than two measure none, and the epsilons are then the floors, which
    /// are 57 times too small on a hard zone.
    pub repeats: f64,
    pub initial_hours: f64,
    pub keep_per_param: f64,
    pub coarse_hours: f64,
    pub beam_width: f64,
    pub fine_hours: f64,
    pub keep: f64,
    pub verify_hours: f64,
}

pub const DEFAULT_STAGES: Stages = Stages { repeats: 5.0, initial_hours: 6.0, keep_per_param: 3.0, coarse_hours: 12.0, beam_width: 8.0, fine_hours: 24.0, keep: 5.0, verify_hours: 72.0 };

impl Stages {
    /// The defaults with each field that `overrides` has: `of(value, stage, field, default)`.
    pub fn read(overrides: &Value, of: impl Fn(Option<&Value>, &str, &str, f64) -> f64) -> Stages {
        let d = DEFAULT_STAGES;
        let field = |stage: &str, key: &str, default: f64| of(overrides.get(stage).and_then(|s| s.get(key)), stage, key, default);
        Stages {
            repeats: field("calibration", "repeats", d.repeats),
            initial_hours: field("initial", "hours", d.initial_hours),
            keep_per_param: field("initial", "keepPerParam", d.keep_per_param),
            coarse_hours: field("coarse", "hours", d.coarse_hours),
            beam_width: field("coarse", "beamWidth", d.beam_width),
            fine_hours: field("fine", "hours", d.fine_hours),
            keep: field("fine", "keep", d.keep),
            verify_hours: field("verify", "hours", d.verify_hours),
        }
    }

    pub fn to_json(self) -> Value {
        obj!({
            "calibration": obj!({ "repeats": num(self.repeats) }),
            "initial": obj!({ "hours": num(self.initial_hours), "keepPerParam": num(self.keep_per_param) }),
            "coarse": obj!({ "hours": num(self.coarse_hours), "beamWidth": num(self.beam_width) }),
            "fine": obj!({ "hours": num(self.fine_hours), "keep": num(self.keep) }),
            "verify": obj!({ "hours": num(self.verify_hours) }),
        })
    }
}

/// How many simulations a search is, by stage. An upper bound: a value met twice runs once, and the beam may narrow.
#[derive(Clone, Copy, Default)]
pub struct Workload {
    calibration: f64,
    initial: f64,
    coarse: f64,
    fine: f64,
    verify: f64,
    verify_replicates: f64,
}

impl Workload {
    pub fn of(params: &[Value], stages: &Stages) -> Workload {
        let calibration = if stages.repeats >= 2.0 { stages.repeats } else { 0.0 };
        if params.is_empty() {
            return Workload { calibration, verify: 1.0, verify_replicates: 1.0, ..Workload::default() };
        }
        let fine: usize = params.iter().map(|param| of_param(param, true, to_number(param.get("initialValue"))).len()).sum();
        // Each stage runs the current set-up too.
        Workload {
            calibration,
            initial: coarse_size(params) as f64 + 1.0,
            coarse: params.len() as f64 * stages.beam_width * js::max(1.0, stages.keep_per_param) + 1.0,
            fine: stages.keep * fine as f64 + 1.0,
            verify: (stages.keep + 1.0) * DEFAULT_FIDELITY.replicates,
            verify_replicates: DEFAULT_FIDELITY.replicates,
        }
    }

    fn total(&self) -> f64 {
        self.calibration + self.initial + self.coarse + self.fine + self.verify
    }

    pub fn to_json(self) -> Value {
        obj!({
            "calibration": num(self.calibration), "initial": num(self.initial), "coarse": num(self.coarse), "fine": num(self.fine), "verify": num(self.verify),
            "verifyReplicates": num(self.verify_replicates), "total": num(self.total()),
        })
    }
}

pub struct Request {
    pub players: Rc<Vec<Value>>,
    /// The rows of params.rs `collect`.
    pub params: Vec<Value>,
    pub objective: String,
    pub stages: Stages,
    pub seed_base: f64,
    /// `{ rank?, insensitivity? }`: floors, which measured noise can only widen.
    pub epsilons: Value,
}

/// A simulated combination of values.
#[derive(Clone)]
struct Scored {
    values: Vec<f64>,
    /// `{ id, metrics, conditionCount, changedFromBaseline }`, as the ranking reads it.
    row: Value,
}

/// A stage's fidelity, and how its frames name it.
#[derive(Clone, Copy)]
struct Stage {
    name: &'static str,
    hours: f64,
    seed: f64,
}

/// Identical values, identical key.
fn key_of(values: &[f64]) -> String {
    values.iter().map(|v| js::num_str(*v)).collect::<Vec<_>>().join("|")
}

fn with(values: &[f64], i: usize, value: f64) -> Vec<f64> {
    let mut values = values.to_vec();
    values[i] = value;
    values
}

fn at_least_one(n: f64) -> usize {
    js::max(1.0, n) as usize
}

fn text(v: &Value, key: &str) -> String {
    js::to_text(v.get(key))
}

fn list(values: &[f64]) -> Value {
    values.iter().map(|v| num(*v)).collect()
}

struct Funnel {
    io: Io,
    players: Rc<Vec<Value>>,
    params: Vec<Value>,
    objective: String,
    /// The values the party has now.
    current: Vec<f64>,
    conditions: usize,
    total: f64,
    completed: f64,
    /// Combinations met again: not simulated, but progress towards an estimate that counts them.
    reused: f64,
    /// By hours, seed and values: a seeded run gives the same answer twice.
    known: HashMap<String, Scored>,
    /// Why the first simulation that failed did, for a search in which all of them do.
    error: Option<String>,
}

impl Funnel {
    fn report(&self, stage: &str, label: &str) {
        self.io.progress(frame(stage, label, self.completed, self.reused, self.total));
    }

    fn job(&self, id: String, values: &[f64], hours: f64, seed: f64) -> Job {
        Job { id, players: Rc::new(apply(&self.players, &self.params, values)), labyrinth: None, time_limit: hours * ONE_HOUR_NS, seed }
    }

    /// Each combination's score, in order, without those that failed: a failed simulation does not compete.
    async fn evaluate(&mut self, all: &[Vec<f64>], stage: Stage, label: &str, prefix: &str) -> Result<Vec<Scored>, Failure> {
        let keys: Vec<String> = all.iter().map(|values| format!("{}|{}|{}", js::num_str(stage.hours), js::num_str(stage.seed), key_of(values))).collect();
        let (mut met, mut missing) = (HashSet::new(), Vec::new());
        for (key, values) in keys.iter().zip(all) {
            let n = met.len();
            if !met.insert(key) {
                continue;
            }
            if self.known.contains_key(key) { self.reused += 1.0 } else { missing.push((key, values, format!("{prefix}:{n}"))) }
        }
        self.report(stage.name, label);
        let jobs: Vec<Job> = missing.iter().map(|(_, values, id)| self.job(id.clone(), values, stage.hours, stage.seed)).collect();
        let ran = jobs.len() as f64;
        let results = if jobs.is_empty() { Vec::new() } else { self.io.evaluate(jobs).await? };
        self.completed += ran;
        self.report(stage.name, label);
        let mut outcomes: HashMap<String, Result<Value, String>> = results.into_iter().map(|JobResult { id, outcome }| (id, outcome)).collect();
        for (key, values, id) in missing {
            match outcomes.remove(&id) {
                Some(Ok(metrics)) if truthy(Some(&metrics)) => {
                    let changed = values.iter().zip(&self.current).filter(|(a, b)| a != b).count();
                    let row = obj!({ "id": id, "metrics": metrics, "conditionCount": self.conditions, "changedFromBaseline": changed });
                    self.known.insert(key.clone(), Scored { values: values.clone(), row });
                }
                Some(Err(error)) if self.error.is_none() => self.error = Some(error),
                _ => {}
            }
        }
        Ok(keys.iter().filter_map(|key| self.known.get(key).cloned()).collect())
    }

    /// The current set-up at a stage's fidelity; null when it failed.
    async fn baseline(&mut self, stage: Stage) -> Result<Value, Failure> {
        let scored = self.evaluate(&[self.current.clone()], stage, &format!("{} baseline", stage.name), &format!("{}-baseline", stage.name)).await?;
        Ok(scored.first().map_or(Value::Null, |s| s.row["metrics"].clone()))
    }

    /// The spread of the current set-up over seeds no stage uses. None when it was not measured.
    async fn noise(&mut self, repeats: f64, hours: f64, seed_base: f64) -> Result<Option<Noise>, Failure> {
        let repeats = repeats.floor();
        if !(repeats >= 2.0) {
            return Ok(None);
        }
        let label = format!("measuring noise: {} baseline runs at {}h", js::num_str(repeats), js::num_str(hours));
        let jobs = (0..repeats as usize).map(|i| self.job(format!("calibrate-{i}"), &self.current, hours, seed_base - 1.0 - i as f64)).collect();
        self.report("calibration", &label);
        let results = self.io.evaluate(jobs).await?;
        self.completed += repeats;
        self.report("calibration", &label);
        let rates = results.iter().filter_map(|r| r.outcome.as_ref().ok()).filter(|metrics| truthy(Some(metrics))).map(|metrics| number_or_zero(metrics.get(&self.objective)));
        Ok(Some(coefficient_of_variation(&rates.filter(|n| n.is_finite()).collect::<Vec<_>>())))
    }

    /// Best first.
    fn ranked(&self, all: &[Scored], epsilon: f64) -> Vec<Scored> {
        let rows: Vec<Ranked> = all.iter().map(|s| Ranked::of(&s.row, &self.objective)).collect();
        rank_order(&rows, &self.objective, epsilon).into_iter().map(|i| all[i].clone()).collect()
    }

    /// The values of parameter `i` that did as well as `best`.
    fn band(&self, i: usize, sweep: &[Scored], best: &Scored, epsilon: f64) -> Value {
        let entry = |s: &Scored| obj!({ "value": num(s.values[i]), "metrics": s.row["metrics"].clone() });
        list(&insensitive_values(&sweep.iter().map(entry).collect::<Vec<_>>(), &entry(best), &self.objective, epsilon))
    }

    fn nothing_ran(&self) -> Failure {
        Failure::Error(format!("Every simulation failed: {}", self.error.as_deref().unwrap_or("no result")))
    }
}

fn frame(stage: &str, label: &str, completed: f64, reused: f64, total: f64) -> Value {
    let progress = if total > 0.0 { js::min(1.0, (completed + reused) / total) } else { 0.0 };
    obj!({ "stage": stage, "label": label, "completed": num(completed), "total": num(total), "progress": num(progress) })
}

/// Which end of its scale the current set-up sits at. Not the floor when some finalist scored above it: "no threshold will rescue
/// this" is then false.
fn saturation(objective: &str, baseline: &Value, rows: &[Value]) -> Option<&'static str> {
    // A completion rate that was not measured is not a rate of zero.
    if COMPLETION_OBJECTIVES.contains(&objective) && given(baseline.get(objective)).is_none() {
        return None;
    }
    let end = objective_saturation(objective, to_number(baseline.get(objective)))?;
    let moved = || rows.iter().any(|row| number_or_zero(row["metrics"].get(objective)) > 1e-9);
    (end != "floor" || !moved()).then_some(end)
}

pub async fn optimise(io: Io, request: Request) -> Result<Value, Failure> {
    let Request { players, params, objective, stages, seed_base, epsilons } = request;
    // From the request, so clamped: with a negative floor every row was "significant".
    let floor = |key: &str, default: f64| epsilons.get(key).and_then(finite).map_or(default, |n| n.clamp(0.0, MAX_DERIVED_EPSILON));
    let floors = (floor("rank", DEFAULT_RANK_EPSILON), floor("insensitivity", DEFAULT_INSENSITIVITY_EPSILON));
    let n = params.len();
    let mut f = Funnel {
        current: read(&players, &params), conditions: count(&players), total: Workload::of(&params, &stages).total(), io, players, params, objective,
        completed: 0.0, reused: 0.0, known: HashMap::new(), error: None,
    };
    let [initial, coarse, fine, verify] = [("initial", stages.initial_hours), ("coarse", stages.coarse_hours), ("fine", stages.fine_hours), ("verify", stages.verify_hours)]
        .into_iter().zip([0.0, 1.0, 2.0, 3.0]).map(|((name, hours), k)| Stage { name, hours, seed: seed_base + k }).collect::<Vec<_>>().try_into().unwrap_or_else(|_| unreachable!());

    let noise = f.noise(stages.repeats, stages.initial_hours, seed_base).await?;
    let calibrated = noise.as_ref().filter(|noise| noise.samples >= 2);
    let epsilons_at = |stage: Stage| match calibrated {
        Some(noise) => noise_aware_epsilons(noise.cv, stages.initial_hours, stage.hours, floors.0, floors.1),
        None => Epsilons { rank: floors.0, insensitivity: floors.1, cv_at_stage: 0.0 },
    };
    let (mut baselines, mut screening) = (Map::new(), Map::new());
    let mut bands = vec![Value::Null; n];

    // Each threshold alone, the others as they are. That sees no interaction, which is what the beam is for.
    baselines.insert("initial".into(), f.baseline(initial).await?);
    let mut surviving: Vec<Vec<f64>> = Vec::with_capacity(n);
    let place = |i: usize| format!("({}/{n})", i + 1);
    for i in 0..n {
        let sweep: Vec<Vec<f64>> = of_param(&f.params[i], false, f.current[i]).into_iter().map(|value| with(&f.current, i, value)).collect();
        let label = format!("screen {} {} {}", text(&f.params[i], "slotHrid"), text(&f.params[i], "conditionName"), place(i));
        let results = f.evaluate(&sweep, initial, &label, &format!("initial-p{i}")).await?;
        let ranked = f.ranked(&results, epsilons_at(initial).rank);
        // What the party has now always stays, so that the search cannot end below it.
        let mut kept = vec![f.current[i]];
        if let Some(best) = ranked.first() {
            bands[i] = f.band(i, &results, best, epsilons_at(initial).insensitivity);
            for value in ranked.iter().take(at_least_one(stages.keep_per_param)).map(|s| s.values[i]) {
                if !kept.contains(&value) {
                    kept.push(value);
                }
            }
            kept.sort_by(f64::total_cmp);
        }
        surviving.push(kept);
    }

    let mut beam = vec![f.current.clone()];
    if n > 0 {
        screening.insert("initial".into(), surviving.iter().map(Vec::len).sum::<usize>().into());
        baselines.insert("coarse".into(), f.baseline(coarse).await?);
        for i in 0..n {
            let mut seen = HashSet::new();
            let combined = beam.iter().flat_map(|member| surviving[i].iter().map(move |value| with(member, i, *value)));
            let combined: Vec<Vec<f64>> = combined.filter(|values| seen.insert(key_of(values))).collect();
            let label = format!("beam {} {} {}", text(&f.params[i], "slotHrid"), text(&f.params[i], "conditionName"), place(i));
            let results = f.evaluate(&combined, coarse, &label, &format!("coarse-p{i}")).await?;
            let ranked = f.ranked(&results, epsilons_at(coarse).rank);
            if !ranked.is_empty() {
                beam = ranked.into_iter().take(at_least_one(stages.beam_width)).map(|s| s.values).collect();
            }
        }
        screening.insert("coarse".into(), beam.len().into());
        baselines.insert("fine".into(), f.baseline(fine).await?);
    }

    // One pass over each of the best combinations: the beam had the breadth, this is for resolution. A fine grid holds the value it is
    // around, so a pass cannot lose ground.
    let mut finalists = beam.clone();
    if n > 0 {
        let starts = &beam[..beam.len().min(at_least_one(stages.keep))];
        let mut refined = Vec::new();
        for (s, start) in starts.iter().enumerate() {
            let (mut here, mut best_here) = (start.clone(), None);
            for i in 0..n {
                let sweep: Vec<Vec<f64>> = of_param(&f.params[i], true, here[i]).into_iter().map(|value| with(&here, i, value)).collect();
                let label = format!("refine {}/{} · {} {}", s + 1, starts.len(), text(&f.params[i], "conditionName"), place(i));
                let results = f.evaluate(&sweep, fine, &label, &format!("fine-s{s}-p{i}")).await?;
                let Some(best) = f.ranked(&results, epsilons_at(fine).rank).into_iter().next() else { continue };
                // Measured longer than the screen's, and around the combination that will be recommended.
                if s == 0 {
                    bands[i] = f.band(i, &results, &best, epsilons_at(fine).insensitivity);
                }
                here.clone_from(&best.values);
                best_here = Some(best);
            }
            refined.extend(best_here);
        }
        finalists = f.ranked(&refined, epsilons_at(fine).rank).into_iter().take(at_least_one(stages.keep)).map(|s| s.values).collect();
        if finalists.is_empty() {
            finalists = vec![f.current.clone()];
        }
        screening.insert("fine".into(), finalists.len().into());
    }

    // The verify hours are split over the seeds. One long run and a bar of 1.5 sigma called no difference at all "Real" 29% of the time.
    let mut seen = HashSet::from([key_of(&f.current)]);
    let finalists: Vec<Vec<f64>> = finalists.into_iter().filter(|values| seen.insert(key_of(values))).collect();
    let replicates = if finalists.is_empty() { 1.0 } else { DEFAULT_FIDELITY.replicates };
    let (baseline, measured) = if finalists.is_empty() {
        let baseline = f.baseline(verify).await?;
        if baseline.is_null() {
            return Err(f.nothing_ran());
        }
        (baseline, Vec::new())
    } else {
        let candidates = finalists.iter().enumerate().map(|(i, values)| (obj!({ "id": format!("verify:{i}"), "values": list(values) }), Rc::new(apply(&f.players, &f.params, values)))).collect();
        let run = Run {
            players: Rc::new(apply(&f.players, &f.params, &f.current)), candidates, objective: f.objective.clone(), seed_base: verify.seed,
            fidelity: Fidelity { hours: verify.hours / replicates, ..DEFAULT_FIDELITY },
        };
        let label = format!("verify {} finalist{}", finalists.len(), if finalists.len() == 1 { "" } else { "s" });
        let (before, reused, total) = (f.completed, f.reused, f.total);
        let io = f.io.framed(move |x| frame("verify", &format!("{label} · {}", text(&x, "label")), before + to_number(x.get("completed")), reused, total));
        let mut ranked = match rank_or_why(&io, run).await {
            Ok(ranked) => ranked,
            Err(Stopped::NoBaseline { measured: false, error }) => {
                f.error = f.error.take().or(error);
                return Err(f.nothing_ran());
            }
            // Where only the current set-up failed there is no pair, so nothing is claimed.
            Err(stopped) => return Err(stopped.into()),
        };
        f.completed += to_number(ranked.get("simulationsRun"));
        let rows = if let Value::Array(rows) = ranked["rows"].take() { rows } else { Vec::new() };
        (ranked["baseline"]["metrics"].take(), rows.into_iter().filter(|row| row["unmeasured"] != true).collect())
    };

    // The current set-up leads unless a finalist measurably beats it.
    let (wins, rest): (Vec<Value>, Vec<Value>) = measured.into_iter().partition(|row| row["significantFamilywise"] == true && number_or_zero(row.get("delta")) > 0.0);
    let inconclusive = wins.is_empty();
    let own = obj!({ "id": "verify:baseline", "values": list(&f.current), "metrics": baseline.clone() });
    let rows: Vec<Value> = wins.into_iter().chain([own]).chain(rest).enumerate().map(|(k, row)| {
        let values: Vec<f64> = row["values"].as_array().into_iter().flatten().map(|v| to_number(Some(v))).collect();
        let deltas = compute_deltas(Some(&row["metrics"]), Some(&baseline), &all_reported_metrics());
        let margin = deltas.get(&f.objective).and_then(|d| finite(&d["pct"]));
        let is_baseline = values == f.current;
        let triggers: Vec<Value> = f.params.iter().enumerate().map(|(i, param)| {
            let own = |key: &str| param.get(key).cloned().unwrap_or_else(|| "@undefined".into());
            obj!({
                "playerIndex": own("playerIndex"), "slotKind": own("slotKind"), "slotIndex": own("slotIndex"), "triggerIndex": own("triggerIndex"), "playerHrid": own("playerHrid"),
                "playerName": given(param.get("playerName")).cloned(), "slotHrid": own("slotHrid"), "dependencyName": own("dependencyName"), "conditionName": own("conditionName"),
                "comparatorName": own("comparatorName"), "kind": own("kind"), "maxValue": own("maxValue"), "initialValue": own("initialValue"), "unreachable": truthy(param.get("unreachable")),
                "value": num(values[i]), "changed": values[i] != f.current[i], "insensitiveValues": bands[i].clone(),
            })
        }).collect();
        obj!({
            "rank": k + 1,
            "id": row["id"].clone(),
            "isBaseline": is_baseline,
            // False: these two cannot be told apart, which the page has to say rather than show +0.4% as a finding.
            "significant": !is_baseline && row["significantFamilywise"] == true,
            "statistics": row["statistics"].clone(),
            "marginPct": num_or_null(margin),
            "changedCount": values.iter().zip(&f.current).filter(|(a, b)| a != b).count(),
            "values": list(&values),
            "triggers": triggers,
            "metrics": row["metrics"].clone(),
            "deltas": deltas,
        })
    }).collect();
    screening.insert("final".into(), rows.len().into());

    let by_stage: Map<String, Value> = [initial, coarse, fine, verify].into_iter().map(|stage| {
        let e = epsilons_at(stage);
        (stage.name.to_string(), obj!({ "rank": num(e.rank), "insensitivity": num(e.insensitivity), "cvAtStage": num(e.cv_at_stage) }))
    }).collect();
    let shown: Vec<Value> = f.params.iter().zip(&bands).map(|(param, band)| super::tools::merged(param.clone(), Map::from_iter([("insensitiveValues".to_string(), band.clone())]))).collect();
    let saturated = saturation(&f.objective, &baseline, &rows);
    let measured = |of: fn(&Noise) -> f64| num(noise.as_ref().map_or(0.0, of));
    Ok(obj!({
        "objective": f.objective.as_str(),
        "baseline": baseline,
        "rows": rows,
        "params": shown,
        "screening": screening,
        "stageBaselines": baselines,
        "stages": stages.to_json(),
        "seedBase": num(seed_base),
        "verifyHours": num(verify.hours),
        "verifyReplicates": num(replicates),
        // The page sets the winner's margin beside this.
        "noise": obj!({
            "calibrated": calibrated.is_some(), "samples": noise.as_ref().map_or(0, |noise| noise.samples), "measuredAtHours": noise.as_ref().map(|_| num(stages.initial_hours)),
            "coefficientOfVariation": measured(|noise| noise.cv), "standardDeviation": measured(|noise| noise.sd), "mean": measured(|noise| noise.mean),
        }),
        "epsilons": obj!({ "floors": obj!({ "rank": num(floors.0), "insensitivity": num(floors.1) }), "byStage": by_stage }),
        // Nothing beat the current set-up: the advice is to change nothing. `saturated` says that nothing could have.
        "inconclusive": inconclusive,
        "saturated": saturated,
        "simulationsRun": num(f.completed),
        "estimatedSimulations": num(f.total),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::optimizer::exec::{drive, Evaluator, Event, Planned, Search};
    use crate::optimizer::params::{collect, enumerate, tests::trigger, Rules};
    use crate::test_support::catalog;
    use serde_json::json;

    fn heal(value: f64) -> Value {
        json!({ "hrid": "/abilities/heal", "level": 1, "triggers": [trigger("all_allies", "lowest_hp_percentage", "less_than_equal", value)] })
    }

    fn player(abilities: Vec<Value>) -> Value {
        json!({ "hrid": "player1", "name": "Alice", "abilities": abilities, "food": [], "drinks": [] })
    }

    /// Every threshold of `players` that can be swept, over stages without noise runs.
    fn request(players: Vec<Value>, objective: &str) -> Request {
        let rules = Rules::of(catalog()).unwrap();
        let bounds = json!({ "players": [{ "maxHitpoints": 3000, "maxManapoints": 1000 }], "party": { "size": 1 }, "enemies": { "maxSpawnCount": 4 } });
        let (params, rejected) = collect(&rules, &players, &enumerate(&rules, &players, false), &bounds, false);
        assert!(rejected.is_empty(), "{rejected:?}");
        let stages = Stages { repeats: 0.0, initial_hours: 1.0, keep_per_param: 3.0, coarse_hours: 2.0, beam_width: 4.0, fine_hours: 3.0, keep: 3.0, verify_hours: 4.0 };
        Request { players: Rc::new(players), params, objective: objective.into(), stages, seed_base: 7.0, epsilons: Value::Null }
    }

    fn one(initial: f64) -> Request {
        request(vec![player(vec![heal(initial)])], "encountersPerHour")
    }

    fn planned(request: Request) -> Planned {
        let evaluator = Evaluator { zone: Value::Null, labyrinth: Value::Null, extra_buffs: vec![], consumable_costs: Value::Null, drop_credit_costs: Value::Null, cancelled: "Stopped".into() };
        Planned { start: Value::Null, evaluator, run: Box::new(move |io| Box::pin(optimise(io, request))) }
    }

    fn value_of(job: &Job) -> f64 {
        job.players[0]["abilities"][0]["triggers"][0]["value"].as_f64().unwrap()
    }

    /// The search over simulations that `score` stands in for: its frames and its result.
    fn run(request: Request, mut score: impl FnMut(&Job) -> Result<Value, String>) -> (Vec<Value>, Result<Value, Failure>) {
        drive(planned(request), |jobs| jobs.into_iter().map(|job| JobResult { outcome: score(&job), id: job.id }).collect())
    }

    fn found(request: Request, score: impl FnMut(&Job) -> Result<Value, String>) -> Value {
        run(request, score).1.unwrap()
    }

    /// Best at `optimum`, and no luck.
    fn peak(optimum: f64) -> impl FnMut(&Job) -> Result<Value, String> {
        move |job| Ok(json!({ "encountersPerHour": 1000.0 - (value_of(job) - optimum).abs(), "deathsPerHour": 0 }))
    }

    fn error(result: Result<Value, Failure>) -> String {
        match result {
            Err(Failure::Error(message)) => message,
            Err(other) => panic!("{other:?}"),
            Ok(result) => panic!("{result}"),
        }
    }

    fn verifies(job: &Job) -> bool {
        job.id.contains('#')
    }

    // estimateWorkload is an upper bound that accounts for every stage
    #[test]
    fn the_estimate_counts_every_stage() {
        let params = [json!({ "kind": "percentage", "maxValue": 100, "initialValue": 50 }), json!({ "kind": "count", "maxValue": 4, "initialValue": 2 })];
        let w = Workload::of(&params, &DEFAULT_STAGES);
        assert_eq!(w.total(), w.calibration + w.initial + w.coarse + w.fine + w.verify);
        assert!(w.initial > 0.0 && w.coarse > 0.0 && w.fine > 0.0);
        assert_eq!(Workload::of(&[], &DEFAULT_STAGES).verify, 1.0, "one baseline to report");
        assert_eq!(Workload::of(&params, &Stages { repeats: 0.0, ..DEFAULT_STAGES }).calibration, 0.0);
    }

    // the funnel finds a known optimum
    // the funnel finds an optimum that is off the coarse grid
    #[test]
    fn it_finds_a_known_optimum() {
        let result = found(one(0.0), peak(60.0));
        let best = &result["rows"][0];
        assert_eq!((&best["triggers"][0]["value"], &best["isBaseline"], &best["significant"], &result["inconclusive"]), (&json!(60.0), &json!(false), &json!(true), &json!(false)));
        let (ran, estimate) = (result["simulationsRun"].as_f64().unwrap(), result["estimatedSimulations"].as_f64().unwrap());
        assert!(ran > 0.0 && ran <= estimate);

        // Only the fine grid, in steps of 5, has a value near 63.
        let near = found(one(0.0), peak(63.0))["rows"][0]["triggers"][0]["value"].as_f64().unwrap();
        assert!((near - 63.0).abs() <= 2.0, "{near}");
    }

    // the funnel recommends no change when the incumbent is already optimal
    #[test]
    fn the_best_set_up_already_is_kept() {
        let result = found(one(60.0), peak(60.0));
        assert_eq!((&result["rows"][0]["isBaseline"], &result["rows"][0]["changedCount"], &result["inconclusive"]), (&json!(true), &json!(0), &json!(true)));
    }

    // verification pairs every finalist with the baseline on DEFAULT_SCAN.replicates seeds and reports the family-wise verdict
    // the reported band and per-stage epsilons reach the caller
    #[test]
    fn finalists_meet_the_current_set_up_on_every_seed() {
        let mut met = Vec::new();
        let mut score = peak(60.0);
        let result = found(one(0.0), |job| {
            if verifies(job) {
                met.push((job.seed, job.time_limit));
            }
            score(job)
        });
        let seeds: HashSet<u64> = met.iter().map(|(seed, _)| *seed as u64).collect();
        assert_eq!(seeds, (10..16).collect());
        assert!(met.iter().all(|(_, limit)| *limit == 4.0 / 6.0 * ONE_HOUR_NS));
        let others: Vec<&Value> = result["rows"].as_array().unwrap().iter().filter(|row| row["isBaseline"] == false).collect();
        assert!(!others.is_empty() && others.iter().all(|row| row["significant"] == row["statistics"]["significantFamilywise"]));
        assert_eq!(result["verifyReplicates"], 6.0);
        assert!(result["rows"][0]["triggers"][0]["insensitiveValues"].is_array());
        assert!(["initial", "coarse", "fine", "verify"].iter().all(|stage| result["epsilons"]["byStage"][stage]["rank"].as_f64().unwrap() > 0.0));
        assert_eq!(result["noise"]["calibrated"], false);
    }

    // progress is monotonic and bounded
    #[test]
    fn progress_never_goes_back() {
        let frames = run(one(0.0), peak(60.0)).0;
        let seen: Vec<f64> = frames.iter().map(|f| f["progress"].as_f64().unwrap()).collect();
        assert!(!seen.is_empty() && seen.iter().all(|p| (0.0..=1.0).contains(p)) && seen.is_sorted(), "{seen:?}");
    }

    // an abort signal stops the funnel
    #[test]
    fn a_cancelled_search_ends_wherever_it_is() {
        for batches in [0, 1, 4, 12] {
            let planned = planned(one(0.0));
            let mut search = Search::new(planned.evaluator, planned.run);
            let (mut score, mut done) = (peak(60.0), Vec::new());
            for _ in 0..batches {
                let step = search.step(std::mem::take(&mut done), false).unwrap();
                assert!(step.finished.is_none());
                done.extend(step.events.into_iter().filter_map(|event| match event {
                    Event::Batch(batch, jobs) => Some((batch, jobs.into_iter().map(|job| JobResult { outcome: score(&job), id: job.id }).collect())),
                    Event::Progress(_) => None,
                }));
            }
            assert!(matches!(search.step(done, true).unwrap().finished, Some(Err(Failure::Abort(m))) if m == "Stopped"), "after {batches}");
        }
    }

    // a candidate whose simulation fails does not sink the run
    #[test]
    fn a_failed_simulation_does_not_compete() {
        let result = found(one(0.0), |job| if value_of(job) > 80.0 { Err("MAX_TICKS exceeded".into()) } else { peak(60.0)(job) });
        assert_eq!(result["rows"][0]["triggers"][0]["value"], 60.0);
    }

    // audit3-5: a search where every simulation fails throws, naming the first error
    // a failed verification does not claim that no run ever completes
    // an unmeasured baseline is not a zero to be rescued from
    // a rescue needs the baseline measured at verification, not an earlier stage
    #[test]
    fn a_search_with_nothing_to_compare_is_an_error() {
        assert_eq!(error(run(one(0.0), |job| Err(format!("bogus {}", job.id))).1), "Every simulation failed: bogus initial-baseline:0");
        let mut none = one(0.0);
        none.params.clear();
        assert_eq!(error(run(none, |_| Err("bogus".into())).1), "Every simulation failed: bogus");
        assert_eq!(error(run(one(0.0), |_| Ok(Value::Null)).1), "Every simulation failed: no result");

        let dungeon = || request(vec![player(vec![heal(50.0)])], "completionsPerHour");
        let runs = |rate: f64| Ok(json!({ "completionsPerHour": rate, "deathsPerHour": 0 }));
        assert_eq!(error(run(dungeon(), |job| if verifies(job) { Err("worker".into()) } else { runs(0.0) }).1), "Every simulation failed: worker");
        // Where a finalist was measured but the current set-up was not, no gain may be claimed.
        let refused = "Every baseline simulation failed; nothing to compare against";
        assert_eq!(error(run(dungeon(), |job| if value_of(job) == 50.0 { Err("worker".into()) } else { runs(0.5) }).1), refused);
        let late = |job: &Job| match value_of(job) {
            v if v == 50.0 => if verifies(job) { Err("worker".into()) } else { runs(0.0) },
            v => runs(if v <= 20.0 { 0.5 } else { 0.0 }),
        };
        assert_eq!(error(run(dungeon(), late).1), refused);
    }

    // no searchable parameters still yields a baseline row
    #[test]
    fn nothing_to_sweep_still_reports_the_current_set_up() {
        let mut none = one(0.0);
        none.params.clear();
        let mut ran = Vec::new();
        let result = found(none, |job| {
            ran.push((job.id.clone(), job.time_limit / ONE_HOUR_NS));
            Ok(json!({ "encountersPerHour": 1.0 }))
        });
        let rows = result["rows"].as_array().unwrap();
        assert_eq!((rows.len(), &rows[0]["isBaseline"], &result["inconclusive"], &result["verifyReplicates"]), (1, &json!(true), &json!(true), &json!(1.0)));
        assert_eq!(ran, [("initial-baseline:0".to_string(), 1.0), ("verify-baseline:0".to_string(), 4.0)]);
        assert_eq!((&result["screening"], &result["simulationsRun"]), (&json!({ "final": 1 }), &json!(2.0)));
    }

    // noise calibration widens the epsilons it derives
    #[test]
    fn measured_noise_widens_the_epsilons() {
        let mut noisy = one(0.0);
        noisy.stages.repeats = 6.0;
        let mut seeds = Vec::new();
        let result = found(noisy, |job| {
            if job.id.starts_with("calibrate-") {
                seeds.push(job.seed);
            }
            let jitter = crate::rng::Mulberry32::new(job.seed as u32).next_f64() * 200.0;
            Ok(json!({ "encountersPerHour": 1000.0 - (value_of(job) - 60.0).abs() + jitter, "deathsPerHour": 0 }))
        });
        assert_eq!(seeds, [6.0, 5.0, 4.0, 3.0, 2.0, 1.0]);
        assert_eq!((&result["noise"]["calibrated"], &result["noise"]["samples"]), (&json!(true), &json!(6)));
        assert!(result["noise"]["coefficientOfVariation"].as_f64().unwrap() > 0.0);
        assert!(result["epsilons"]["byStage"]["verify"]["rank"].as_f64().unwrap() > DEFAULT_RANK_EPSILON);
    }

    // audit2-8: optimizeTriggers never simulates the same (hours, seed, vector) twice
    #[test]
    fn nothing_is_simulated_twice() {
        let ability = |condition: &str, value: f64| json!({ "hrid": "/abilities/heal", "triggers": [trigger(if condition == "number_of_active_units" { "all_enemies" } else { "self" }, condition, "greater_than_equal", value)] });
        let players = vec![player(vec![ability("missing_hp", 400.0), ability("number_of_active_units", 2.0), heal(30.0)])];
        let mut three = request(players, "encountersPerHour");
        three.stages = DEFAULT_STAGES;
        assert_eq!(three.params.len(), 3);
        let (params, mut seen) = (three.params.clone(), HashMap::new());
        let result = found(three, |job| {
            let v = read(&job.players, &params);
            *seen.entry(format!("{}|{}|{}", job.time_limit, job.seed, key_of(&v))).or_insert(0) += 1;
            let luck = (job.seed * 9301.0 + 49297.0) % 233280.0 / 233280.0 * 0.01;
            Ok(json!({ "encountersPerHour": 100.0 - (v[0] - 1200.0).abs() / 100.0 - (v[1] - 1.0).abs() - (v[2] - 60.0).abs() / 20.0 + luck }))
        });
        assert!(seen.values().all(|n| *n == 1), "{seen:?}");
        assert_eq!(result["simulationsRun"], seen.len() as f64);
    }

    // audit2-19: caller epsilon floors are clamped to [0, MAX_DERIVED_EPSILON]
    #[test]
    fn posted_floors_are_clamped() {
        for (posted, want) in [
            (json!({ "rank": -1, "insensitivity": 7 }), json!({ "rank": 0.0, "insensitivity": MAX_DERIVED_EPSILON })),
            (json!({ "rank": "0.1", "insensitivity": null }), json!({ "rank": DEFAULT_RANK_EPSILON, "insensitivity": DEFAULT_INSENSITIVITY_EPSILON })),
            (json!("junk"), json!({ "rank": DEFAULT_RANK_EPSILON, "insensitivity": DEFAULT_INSENSITIVITY_EPSILON })),
        ] {
            let mut request = one(2.0);
            request.epsilons = posted;
            assert_eq!(found(request, |_| Ok(json!({ "encountersPerHour": 100 })))["epsilons"]["floors"], want);
        }
    }

    // collectSearchParams and the finished rows carry the player name through
    #[test]
    fn a_row_says_whose_trigger_it_is() {
        let mut nameless = player(vec![heal(40.0)]);
        nameless.as_object_mut().unwrap().shift_remove("name");
        let result = found(request(vec![player(vec![heal(50.0)]), nameless], "completionsPerHour"), |_| Ok(json!({ "completionsPerHour": 3, "deathsPerHour": 0 })));
        let names = |rows: &Value| rows.as_array().unwrap().iter().map(|row| row["playerName"].clone()).collect::<Vec<_>>();
        assert_eq!((names(&result["params"]), names(&result["rows"][0]["triggers"])), (vec![json!("Alice"), Value::Null], vec![json!("Alice"), Value::Null]));
    }

    // the search ranks a dungeon on completions even when encounters disagree
    // the floor is not claimed when some candidate did finish a run
    #[test]
    fn a_dungeon_is_ranked_on_finished_runs() {
        let dungeon = || request(vec![player(vec![heal(50.0)])], "completionsPerHour");
        let result = found(dungeon(), |job| {
            let v = value_of(job);
            Ok(json!({ "encountersPerHour": 1000.0 - (v - 20.0).abs(), "completionsPerHour": 1000.0 - (v - 70.0).abs(), "deathsPerHour": 0 }))
        });
        assert_eq!((&result["objective"], &result["rows"][0]["triggers"][0]["value"]), (&json!("completionsPerHour"), &json!(70.0)));

        assert_eq!(found(dungeon(), |_| Ok(json!({ "completionsPerHour": 0 })))["saturated"], "floor");
        // The current 50 finishes nothing; a lower threshold does.
        let rescued = found(dungeon(), |job| Ok(json!({ "completionsPerHour": if value_of(job) <= 20.0 { 0.5 } else { 0.0 } })));
        assert_eq!((&rescued["saturated"], &rescued["inconclusive"]), (&Value::Null, &json!(false)));
    }

    /// Unlike in the paired tools (scan.rs), a room's clear rate too.
    #[test]
    fn no_floor_is_claimed_that_a_finalist_left() {
        let lab = |rate: fn(f64) -> f64| {
            let request = request(vec![player(vec![heal(50.0)])], "clearRatePercent");
            found(request, move |job| Ok(json!({ "clearRatePercent": rate(value_of(job)) })))["saturated"].clone()
        };
        assert_eq!((lab(|_| 0.0), lab(|_| 100.0), lab(|v| if v <= 20.0 { 3.0 } else { 0.0 })), (json!("floor"), json!("ceiling"), Value::Null));
    }
}
