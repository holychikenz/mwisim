//! The paired run: a baseline and every candidate on the same seeds, and what each candidate gains. Not a search: every candidate
//! gets the same fidelity and is reported, because "this slot is not worth it" is an answer too.
//!
//! Replicates are the outer loop. So every candidate meets seed N before any meets seed N + 1, which pairs them: what a seed did to
//! both cancels (stats.rs). And a batch is one seed's work, more jobs than a pool has workers, so the pool stays busy and each
//! finished batch is a step of progress.

use super::exec::{Io, Job, JobResult};
use super::score::{all_reported_metrics, coefficient_of_variation, compute_deltas, objective_saturation, Noise, COMPLETION_OBJECTIVES, ONE_HOUR_NS};
use super::stats::{mean, paired_comparison, Comparison};
use super::tool::{Fidelity, DEFAULT_FIDELITY};
use crate::api::{given, num, obj, num_or_null, number_or_zero, to_number, truthy, Failure};
use crate::{js, optimizer::candidates::DEFAULT_STEP};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::rc::Rc;

/// The seed a run starts from when the request names none.
pub const DEFAULT_SEED_BASE: f64 = 20260812.0;

/// `body.seedBase`; 0 and junk are the default.
pub fn seed_base(body: &Value) -> f64 {
    let n = number_or_zero(body.get("seedBase"));
    if n == 0.0 { DEFAULT_SEED_BASE } else { n }
}

/// How many simulations a run is, and how many simulated hours.
#[derive(Clone, Copy)]
pub struct Workload {
    pub candidates: f64,
    pub replicates: f64,
    pub total: f64,
    hours: f64,
}

impl Workload {
    /// The baseline runs again at every seed: it is the reference and, by its own spread, the measure of the noise.
    pub fn of(candidates: f64, hours: f64, replicates: f64) -> Workload {
        let or = |n: f64, fallback: f64| if js::truthy(n) { n } else { fallback };
        let candidates = js::max(0.0, or(candidates, 0.0).floor());
        let replicates = js::max(1.0, or(replicates, DEFAULT_FIDELITY.replicates).floor());
        Workload { candidates, replicates, total: (candidates + 1.0) * replicates, hours: or(hours, DEFAULT_FIDELITY.hours) }
    }

    pub fn to_json(self) -> Value {
        obj!({ "candidates": num(self.candidates), "replicates": num(self.replicates), "perReplicate": num(self.candidates + 1.0), "total": num(self.total), "simulatedHours": num(self.total * self.hours) })
    }
}

/// A candidate: its row in the answer, whose `id` has no '#' (job ids are split on it), and the party that fights.
pub type Candidate = (Value, Rc<Vec<Value>>);

pub struct Run {
    pub players: Rc<Vec<Value>>,
    pub candidates: Vec<Candidate>,
    pub objective: String,
    pub fidelity: Fidelity,
    pub seed_base: f64,
}

struct Compared {
    row: Map<String, Value>,
    id: String,
    samples: Vec<f64>,
    metrics: Value,
    comparison: Comparison,
}

struct Paired {
    workload: Workload,
    samples: Vec<f64>,
    usable: usize,
    metrics: Value,
    noise: Noise,
    compared: Vec<Compared>,
}

/// The mean of each reported metric over the runs that did not fail. A metric no run has stays out: a labyrinth has no food bill, and
/// a zero would read as a measurement.
fn average_metrics(runs: &[Value]) -> Value {
    let runs: Vec<&Value> = runs.iter().filter(|m| truthy(Some(m))).collect();
    let mut out = Map::new();
    let Some(first) = runs.first() else { return out.into() };
    for key in all_reported_metrics() {
        let values: Vec<f64> = runs.iter().map(|m| to_number(m.get(key))).filter(|n| n.is_finite()).collect();
        if !values.is_empty() {
            out.insert(key.into(), num(mean(&values)));
        }
    }
    let any = |key: &str| runs.iter().any(|m| truthy(m.get(key)));
    out.insert("consumableCostsKnown".into(), truthy(first.get("consumableCostsKnown")).into());
    out.insert("ranOutOfMana".into(), any("ranOutOfMana").into());
    if any("dropCreditFloored") {
        out.insert("dropCreditFloored".into(), true.into());
    }
    out.into()
}

/// One objective value per replicate; NaN where the simulation failed, which drops the pair and is not a score of nothing.
fn samples(runs: &[Value], objective: &str) -> Vec<f64> {
    runs.iter().map(|m| if truthy(Some(m)) { to_number(m.get(objective)) } else { f64::NAN }).collect()
}

/// Why there is no comparison.
pub enum Stopped {
    Failed(Failure),
    /// The baseline failed on every seed. `measured`: some candidate did not. `error`: the first simulation's to fail.
    NoBaseline { measured: bool, error: Option<String> },
}

impl From<Failure> for Stopped {
    fn from(failure: Failure) -> Stopped {
        Stopped::Failed(failure)
    }
}

impl From<Stopped> for Failure {
    fn from(stopped: Stopped) -> Failure {
        match stopped {
            Stopped::Failed(failure) => failure,
            Stopped::NoBaseline { .. } => Failure::Error("Every baseline simulation failed; nothing to compare against".into()),
        }
    }
}

async fn run_paired(io: &Io, run: Run) -> Result<Paired, Stopped> {
    let Run { players, candidates, objective, fidelity, seed_base } = run;
    let workload = Workload::of(candidates.len() as f64, fidelity.hours, fidelity.replicates);
    let replicates = workload.replicates as usize;
    let ids: Vec<String> = candidates.iter().map(|(row, _)| js::to_text(row.get("id"))).collect();
    // The baseline's runs, then each candidate's.
    let mut runs = vec![vec![Value::Null; replicates]; candidates.len() + 1];
    let place: HashMap<&str, usize> = ids.iter().enumerate().map(|(i, id)| (id.as_str(), i + 1)).chain([("baseline", 0)]).collect();
    let (mut completed, mut error) = (0.0, None);
    let report = |label: &str, completed: f64| io.progress(obj!({ "stage": "scan", "label": label, "completed": num(completed), "total": num(workload.total), "progress": num(completed / workload.total) }));
    report("preparing", completed);
    for replicate in 0..replicates {
        let job = |id: &str, players: &Rc<Vec<Value>>| Job { id: format!("{id}#{replicate}"), players: players.clone(), labyrinth: None, time_limit: fidelity.hours * ONE_HOUR_NS, seed: seed_base + replicate as f64 };
        let jobs: Vec<Job> = [job("baseline", &players)].into_iter().chain(ids.iter().zip(&candidates).map(|(id, (_, players))| job(id, players))).collect();
        completed += jobs.len() as f64;
        let label = format!("replicate {} of {replicates}", replicate + 1);
        report(&label, completed - jobs.len() as f64);
        for JobResult { id, outcome } in io.evaluate(jobs).await? {
            let known = id.split('#').next().and_then(|id| place.get(id));
            let slot = known.ok_or_else(|| Failure::Error(format!("No candidate for the result {id}")))?;
            runs[*slot][replicate] = outcome.unwrap_or_else(|why| { error.get_or_insert(why); Value::Null });
        }
        report(&label, completed);
    }

    let baseline = samples(&runs[0], &objective);
    let usable: Vec<f64> = baseline.iter().copied().filter(|n| n.is_finite()).collect();
    if usable.is_empty() {
        return Err(Stopped::NoBaseline { measured: runs.iter().flatten().any(|m| truthy(Some(m))), error });
    }
    let family = candidates.len() as f64;
    let compared = candidates.into_iter().zip(ids.iter().cloned()).zip(&runs[1..]).map(|(((row, _), id), runs)| {
        let samples = samples(runs, &objective);
        let row = if let Value::Object(row) = row { row } else { Map::new() };
        Compared { row, id, comparison: paired_comparison(&samples, &baseline, fidelity.alpha, family), metrics: average_metrics(runs), samples }
    });
    Ok(Paired { workload, usable: usable.len(), metrics: average_metrics(&runs[0]), noise: coefficient_of_variation(&usable), compared: compared.collect(), samples: baseline })
}

/// Whether the baseline sits at an end of its scale, `ceiling` or `floor`: not "we could not tell", but every attempt already succeeds
/// or none ever will, and the two want opposite advice. Not at a dungeon's floor when some candidate completes
/// runs: "no run ever completes" is then false, and a party that never finishes turned into one that does is the best news there is.
fn saturation(objective: &str, baseline: f64, rows: &[Value]) -> Option<&'static str> {
    let end = objective_saturation(objective, baseline)?;
    let moved = || rows.iter().any(|row| number_or_zero(row["metrics"].get(objective)) > 1e-9);
    (end != "floor" || !COMPLETION_OBJECTIVES.contains(&objective) || !moved()).then_some(end)
}

/// What percentages are of: the baseline's mean, unless it is nothing.
fn scale_of(comparison: &Comparison) -> Option<f64> {
    Some(comparison.baseline_mean.abs()).filter(|m| *m > 1e-9)
}

fn deltas(metrics: &Value, baseline: &Value) -> Value {
    compute_deltas(Some(metrics), Some(baseline), &all_reported_metrics()).into()
}

fn sample_list(samples: &[f64]) -> Value {
    samples.iter().map(|n| num(*n)).collect()
}

/// `{ ...row, ...more }`.
fn extend(mut row: Map<String, Value>, more: Value) -> Map<String, Value> {
    if let Value::Object(more) = more {
        row.extend(more);
    }
    row
}

fn baseline_json(p: &Paired) -> Value {
    obj!({
        "metrics": p.metrics.clone(), "samples": sample_list(&p.samples), "mean": num(p.noise.mean), "standardDeviation": num(p.noise.sd),
        "coefficientOfVariation": num(p.noise.cv), "usableSamples": p.usable,
    })
}

/// What one more level is worth, for each row that is `scannable`: the gain of its probe over the levels it probed, best first.
pub async fn scan(io: &Io, mut run: Run) -> Result<Value, Failure> {
    run.candidates.retain(|(row, _)| truthy(row.get("scannable")));
    if run.candidates.is_empty() {
        return Err(Failure::Error("No scannable equipment in the selection".into()));
    }
    let (objective, fidelity, seed_base) = (run.objective.clone(), run.fidelity, run.seed_base);
    let mut p = run_paired(io, run).await?;

    struct Row {
        value: Map<String, Value>,
        id: String,
        per_level: f64,
        pct: Option<f64>,
        margin: Option<f64>,
        efficiency: Option<f64>,
    }
    let row = |Compared { row, id, samples, metrics, comparison: c }: Compared| {
        // The step the row got, not the one asked for: a piece at +17 is probed three levels, and a sixth of that gain would halve its worth.
        let step = Some(to_number(row.get("step"))).filter(|n| js::truthy(*n)).unwrap_or(1.0);
        let scale = scale_of(&c);
        let per_level = c.delta_mean / step;
        let over = |n: Option<f64>| Some(n? / scale?);
        let margin = c.margin_of_error.map(|m| m / step);
        let deltas = deltas(&metrics, &p.metrics);
        let value = extend(row, obj!({
            "objective": objective.as_str(),
            "metrics": metrics,
            "deltas": deltas,
            "samples": sample_list(&samples),
            // What the whole probe gained, then what one level of it did.
            "probeDelta": num(c.delta_mean),
            "probeDeltaPct": num_or_null(over(Some(c.delta_mean))),
            "perLevel": num(per_level),
            "perLevelPct": num_or_null(over(Some(per_level))),
            "perLevelMargin": num_or_null(margin),
            "perLevelMarginPct": num_or_null(over(margin)),
            "perLevelMarginFamilywisePct": num_or_null(over(c.margin_of_error_familywise.map(|m| m / step))),
            "statistics": c.to_json(),
            "significant": c.significant,
            "significantFamilywise": c.significant_familywise,
        }));
        Row { value, id, per_level, pct: over(Some(per_level)), margin: over(margin), efficiency: c.pairing_efficiency }
    };
    let mut rows: Vec<Row> = std::mem::take(&mut p.compared).into_iter().map(row).collect();
    // By the share gained, which compares between slots; then the tighter interval, the safer advice; then the id. A dungeon whose
    // baseline finishes no run has no share to rank by, and only there the gain itself stands in.
    let absolute = COMPLETION_OBJECTIVES.contains(&objective.as_str());
    let or_zero = |n: f64| if n.is_nan() { 0.0 } else { n };
    js::sort_js(&mut rows, |left, right| {
        if absolute && left.pct.is_none() && right.pct.is_none() {
            let gap = or_zero(right.per_level) - or_zero(left.per_level);
            if gap != 0.0 {
                return gap;
            }
        }
        let (a, b) = (left.pct.unwrap_or(f64::NEG_INFINITY), right.pct.unwrap_or(f64::NEG_INFINITY));
        if a != b {
            return b - a;
        }
        let (a, b) = (left.margin.unwrap_or(f64::INFINITY), right.margin.unwrap_or(f64::INFINITY));
        if a != b {
            return a - b;
        }
        js::locale_compare(&left.id, &right.id) as i32 as f64
    });
    let efficiencies: Vec<f64> = rows.iter().filter_map(|r| r.efficiency).filter(|n| n.is_finite()).collect();
    // Only a gain that holds for the whole family concludes anything (stats.rs): a level that measurably hurts is no answer to "which
    // slot is worth the next level".
    let concluded = rows.iter().any(|r| r.value["significantFamilywise"] == true && r.per_level > 0.0);
    let rows: Vec<Value> = rows.into_iter().enumerate().map(|(i, r)| extend(r.value, obj!({ "rank": i + 1 })).into()).collect();
    let step = given(rows[0].get("requestedStep")).cloned();
    let (family, saturated) = (rows.len(), saturation(&objective, p.noise.mean, &rows));
    Ok(obj!({
        "objective": objective,
        "hours": num(fidelity.hours),
        "replicates": num(p.workload.replicates),
        "seedBase": num(seed_base),
        "alpha": num(fidelity.alpha),
        "step": step.unwrap_or_else(|| num(DEFAULT_STEP)),
        "baseline": baseline_json(&p),
        "rows": rows,
        "noise": obj!({
            "calibrated": p.usable >= 2, "samples": p.usable, "measuredAtHours": num(fidelity.hours), "coefficientOfVariation": num(p.noise.cv),
            "standardDeviation": num(p.noise.sd), "mean": num(p.noise.mean),
        }),
        // How much variance the shared seeds removed: near zero, and the run was as good as unpaired.
        "pairingEfficiency": if efficiencies.is_empty() { Value::Null } else { num(mean(&efficiencies)) },
        "familySize": family,
        "simulationsRun": num(p.workload.total),
        "estimatedSimulations": num(p.workload.total),
        "inconclusive": !concluded,
        "saturated": saturated,
    }))
}

/// Whole alternatives against the baseline, best first. One that no pair measured is `unmeasured`: no gain, no rank, and last.
pub async fn rank(io: &Io, run: Run) -> Result<Value, Failure> {
    Ok(rank_or_why(io, run).await?)
}

/// [`rank`], for a caller that has more to say about a baseline that failed.
pub async fn rank_or_why(io: &Io, run: Run) -> Result<Value, Stopped> {
    if run.candidates.is_empty() {
        return Err(Failure::Error("Nothing to rank".into()).into());
    }
    let (objective, fidelity, seed_base) = (run.objective.clone(), run.fidelity, run.seed_base);
    let mut p = run_paired(io, run).await?;
    let row = |Compared { row, id, samples, metrics, comparison: c }: Compared| {
        let (scale, unmeasured) = (scale_of(&c), c.samples == 0);
        let over = |n: Option<f64>| num_or_null(n.and_then(|n| Some(n / scale?)));
        let deltas = deltas(&metrics, &p.metrics);
        let value = extend(row, obj!({
            "metrics": metrics,
            "samples": sample_list(&samples),
            "unmeasured": unmeasured,
            "deltas": deltas,
            "statistics": c.to_json(),
            "delta": if unmeasured { Value::Null } else { num(c.delta_mean) },
            "deltaPct": over(Some(c.delta_mean)),
            "marginPct": over(c.margin_of_error),
            "significant": c.significant,
            "significantFamilywise": c.significant_familywise,
        }));
        (value, id, if unmeasured { None } else { Some(c.delta_mean) }, c.significant_familywise)
    };
    let mut rows: Vec<_> = std::mem::take(&mut p.compared).into_iter().map(row).collect();
    js::sort_js(&mut rows, |a, b| {
        let last = a.2.is_none() as i32 - b.2.is_none() as i32;
        let gap = b.2.unwrap_or(0.0) - a.2.unwrap_or(0.0);
        if last != 0 { last.into() } else if js::truthy(gap) { gap } else { js::locale_compare(&a.1, &b.1) as i32 as f64 }
    });
    let concluded = rows.iter().any(|(_, _, delta, sure)| *sure && delta.is_some_and(|d| d > 0.0));
    let rows: Vec<Value> = rows.into_iter().enumerate().map(|(i, (value, _, delta, _))| extend(value, obj!({ "rank": delta.map(|_| i + 1) })).into()).collect();
    let (family, saturated) = (rows.len(), saturation(&objective, p.noise.mean, &rows));
    Ok(obj!({
        "objective": objective,
        "hours": num(fidelity.hours),
        "replicates": num(p.workload.replicates),
        "seedBase": num(seed_base),
        "alpha": num(fidelity.alpha),
        "baseline": baseline_json(&p),
        "rows": rows,
        "familySize": family,
        "simulationsRun": num(p.workload.total),
        "estimatedSimulations": num(p.workload.total),
        "inconclusive": !concluded,
        "saturated": saturated,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::optimizer::candidates::{apply_enhancement, enumerate_equipment, Multipliers};
    use crate::optimizer::exec::{drive, Evaluator, Planned, Search};
    use crate::test_support::{catalog, two_slot_build};
    use serde_json::json;

    const HEAD: &str = "/equipment_types/head";
    const HAND: &str = "/equipment_types/main_hand";

    /// Seedable noise in [-1, 1): FNV-1a of the parts.
    fn noise(text: &str) -> f64 {
        let hash = text.bytes().fold(2166136261u32, |h, b| (h ^ u32::from(b)).wrapping_mul(16777619));
        f64::from(hash) / 4294967296.0 * 2.0 - 1.0
    }

    fn run_of(candidates: Vec<Candidate>, players: Vec<Value>, objective: &str, replicates: f64) -> Run {
        Run { players: Rc::new(players), candidates, objective: objective.into(), fidelity: Fidelity { hours: 1.0, replicates, alpha: 0.05 }, seed_base: DEFAULT_SEED_BASE }
    }

    fn planned(run: Run, ranks: bool) -> Planned {
        let evaluator = Evaluator { zone: Value::Null, labyrinth: Value::Null, extra_buffs: vec![], consumable_costs: Value::Null, drop_credit_costs: Value::Null, cancelled: "Stopped".into() };
        Planned { start: json!({}), evaluator, run: Box::new(move |io| Box::pin(async move { if ranks { rank(&io, run).await } else { scan(&io, run).await } })) }
    }

    fn with(run: Run, ranks: bool, mut value: impl FnMut(&Job) -> Result<Value, String>) -> (Vec<Value>, Result<Value, Failure>) {
        drive(planned(run, ranks), |jobs| jobs.iter().map(|job| JobResult { id: job.id.clone(), outcome: value(job) }).collect())
    }

    /// Every piece `players` wear, probed.
    fn probes(players: &[Value]) -> Vec<Candidate> {
        let max = Multipliers::of(catalog()).unwrap().max_level();
        enumerate_equipment(catalog(), players, f64::NAN).unwrap().into_iter().map(|row| (row.clone(), Rc::new(apply_enhancement(max, players, &row).unwrap()))).collect()
    }

    /// An objective that is exactly linear in the levels of two pieces, with noise of the seed alone (which pairing cancels) or of the job.
    fn gear(players: Vec<Value>, weights: (f64, f64), seed_noise: f64, job_noise: f64, replicates: f64) -> Value {
        let value = |job: &Job| {
            let level = |slot: &str| to_number(job.players[0]["equipment"].get(slot).and_then(|w| w.get("enhancementLevel")).or(Some(&json!(0))));
            let eph = 100.0 + level(HEAD) * weights.0 + level(HAND) * weights.1 + seed_noise * noise(&format!("seed|{}", job.seed)) + job_noise * noise(&format!("job|{}|{}", job.id, job.seed));
            Ok(json!({ "encountersPerHour": eph, "effectiveEncountersPerHour": eph, "deathsPerHour": 0, "consumableCostsKnown": false, "ranOutOfMana": false }))
        };
        with(run_of(probes(&players), players, "encountersPerHour", replicates), false, value).1.unwrap()
    }

    fn near(v: &Value, want: f64) -> bool {
        (v.as_f64().unwrap() - want).abs() < 1e-9
    }

    fn row<'a>(result: &'a Value, slot: &str) -> &'a Value {
        result["rows"].as_array().unwrap().iter().find(|r| r["slotKey"] == slot).unwrap()
    }

    // estimateWorkload counts the baseline once per replicate
    // estimateWorkload floors the replicate count at one
    #[test]
    fn a_workload_has_the_baseline_at_every_seed() {
        assert_eq!(Workload::of(14.0, 24.0, 6.0).to_json(), json!({ "candidates": 14.0, "replicates": 6.0, "perReplicate": 15.0, "total": 90.0, "simulatedHours": 2160.0 }));
        assert_eq!(Workload::of(3.0, 10.0, 0.0).replicates, DEFAULT_FIDELITY.replicates);
    }

    // scanEquipment recovers a known per-level value and ranks by it
    #[test]
    fn a_known_value_per_level_comes_back_and_ranks() {
        let result = gear(two_slot_build(), (2.0, 1.0), 5.0, 0.0, 4.0);
        let rows = result["rows"].as_array().unwrap();
        assert_eq!((rows.len(), &rows[0]["slotKey"], &rows[1]["slotKey"]), (2, &json!(HEAD), &json!(HAND)));
        assert!(near(&rows[0]["perLevel"], 2.0) && near(&rows[1]["perLevel"], 1.0) && near(&rows[0]["probeDelta"], 12.0));
        // Of the baseline this run measured, which the seeds move off 100.
        assert!((rows[0]["perLevelPct"].as_f64().unwrap() - 2.0 / rows[0]["statistics"]["baselineMean"].as_f64().unwrap()).abs() < 1e-12);
        assert!(rows.iter().all(|r| r["significant"] == true), "noise of the seed cancels in the pairing");
        assert_eq!((&result["inconclusive"], &result["simulationsRun"]), (&json!(false), &json!(12.0)));
    }

    // scanEquipment divides by the step actually used, not the one requested
    #[test]
    fn the_gain_is_over_the_levels_that_were_probed() {
        let players = vec![json!({ "hrid": "player1", "equipment": { HEAD: { "hrid": "/items/cheese_helmet", "enhancementLevel": 17 } } })];
        let result = gear(players, (2.0, 0.0), 0.0, 0.0, 3.0);
        let head = row(&result, HEAD);
        assert_eq!(head["step"], 3.0);
        assert!(near(&head["probeDelta"], 6.0) && near(&head["perLevel"], 2.0));
    }

    // audit-8: a run whose only significant row is a LOSS is inconclusive
    #[test]
    fn a_loss_alone_concludes_nothing() {
        let result = gear(two_slot_build(), (-2.0, 0.0), 5.0, 0.0, 4.0);
        let head = row(&result, HEAD);
        assert!(head["significant"] == true && head["perLevel"].as_f64().unwrap() < 0.0);
        assert_eq!(result["inconclusive"], true);
    }

    // scanEquipment calls a run inconclusive when nothing clears the noise
    #[test]
    fn nothing_above_the_noise_is_inconclusive_and_the_noise_is_reported() {
        let result = gear(two_slot_build(), (0.0, 0.0), 0.0, 20.0, 6.0);
        assert_eq!(result["inconclusive"], true);
        assert!(result["rows"].as_array().unwrap().iter().all(|r| r["significant"] == false));
        assert!(result["noise"]["calibrated"] == true && result["noise"]["coefficientOfVariation"].as_f64().unwrap() > 0.0);
    }

    // audit3-10: a gain significant per slot but not family-wise is inconclusive
    #[test]
    fn a_gain_that_does_not_hold_for_the_family_is_inconclusive() {
        let result = gear(two_slot_build(), (2.0, 0.0), 0.0, 5.0, 3.0);
        let head = row(&result, HEAD);
        assert!(head["significant"] == true && head["significantFamilywise"] == false && head["perLevel"].as_f64().unwrap() > 0.0, "the borderline case");
        assert_eq!(result["inconclusive"], true);
    }

    // scanEquipment carries the per-slot metadata a UI needs to render a row
    #[test]
    fn a_row_keeps_what_it_was_probed_with() {
        let result = gear(two_slot_build(), (2.0, 1.0), 0.0, 0.0, 3.0);
        let first = &result["rows"][0];
        for key in ["rank", "slotName", "itemName", "itemHrid", "currentLevel", "targetLevel", "step"] {
            assert!(!first[key].is_null(), "{key}");
        }
        assert!(first["metrics"]["encountersPerHour"].as_f64().unwrap() > 0.0 && first["deltas"]["encountersPerHour"].is_object());
        assert_eq!((&result["familySize"], &result["baseline"]["usableSamples"]), (&json!(2), &json!(3)));
    }

    // scanEquipment reports progress monotonically and bounded
    #[test]
    fn progress_rises_to_one() {
        let (frames, _) = with(run_of(probes(&two_slot_build()), two_slot_build(), "encountersPerHour", 3.0), false, |_| Ok(json!({ "encountersPerHour": 1 })));
        let seen: Vec<f64> = frames.iter().map(|f| f["progress"].as_f64().unwrap()).collect();
        assert!(seen.windows(2).all(|w| w[1] >= w[0]) && seen[0] == 0.0 && *seen.last().unwrap() == 1.0, "{seen:?}");
    }

    // scanEquipment survives individual simulation failures
    #[test]
    fn a_failed_simulation_drops_its_pair() {
        let mut calls = 0;
        let (_, result) = with(run_of(probes(&two_slot_build()), two_slot_build(), "encountersPerHour", 3.0), false, |job| {
            calls += 1;
            if calls == 2 { Err("worker died".into()) } else { Ok(json!({ "encountersPerHour": 100.0 + to_number(job.players[0]["equipment"][HEAD].get("enhancementLevel")) })) }
        });
        let result = result.unwrap();
        assert_eq!(row(&result, HEAD)["statistics"]["samples"], 2, "dropped, not a zero");
        assert!(near(&row(&result, HEAD)["perLevel"], 1.0));
    }

    // scanEquipment refuses a selection with nothing to scan
    // scanEquipment throws when every baseline simulation fails
    #[test]
    fn nothing_to_scan_or_to_compare_with_is_an_error() {
        let fails = |candidates, ranks| with(run_of(candidates, two_slot_build(), "encountersPerHour", 2.0), ranks, |job| if job.id.starts_with("baseline") { Err("boom".into()) } else { Ok(json!({ "encountersPerHour": 100 })) }).1.unwrap_err().message().0;
        assert_eq!(fails(vec![], false), "No scannable equipment in the selection");
        assert_eq!(fails(vec![], true), "Nothing to rank");
        for ranks in [false, true] {
            assert_eq!(fails(probes(&two_slot_build()), ranks), "Every baseline simulation failed; nothing to compare against");
        }
    }

    // scanEquipment aborts promptly when signalled
    // rankCandidates rejects with the caller's cancel message; scanEquipment keeps its own (tools/equipment.rs)
    #[test]
    fn a_cancelled_run_says_so_before_and_during_a_batch() {
        for ranks in [false, true] {
            for steps in [0, 1] {
                let Planned { evaluator, run, .. } = planned(run_of(probes(&two_slot_build()), two_slot_build(), "encountersPerHour", 3.0), ranks);
                let mut search = Search::new(evaluator, run);
                for _ in 0..steps {
                    assert!(search.step(vec![], false).unwrap().finished.is_none());
                }
                assert!(matches!(search.step(vec![], true).unwrap().finished, Some(Err(Failure::Abort(m))) if m == "Stopped"));
            }
        }
    }

    /// Two pieces by id whose runs score `rate(id)` on `objective`.
    fn flat(objective: &str, rate: impl Fn(&str) -> f64) -> Value {
        let rows = [HEAD, "/equipment_types/body"].map(|slot| (json!({ "id": format!("0:{slot}"), "scannable": true, "step": 6, "requestedStep": 6 }), Rc::default()));
        with(run_of(rows.into(), vec![], objective, 3.0), false, |job| Ok(json!({ objective: rate(job.id.split('#').next().unwrap()), "deathsPerHour": 0 }))).1.unwrap()
    }

    // a scan that clears every attempt reports saturation, not inconclusiveness
    // a scan in the measurable band is neither saturated nor inconclusive
    #[test]
    fn a_labyrinth_that_always_clears_is_at_its_ceiling() {
        let all = flat("clearRatePercent", |_| 100.0);
        assert_eq!((&all["saturated"], &all["inconclusive"]), (&json!("ceiling"), &json!(true)));
        assert!(all["rows"].as_array().unwrap().iter().all(|r| r["perLevel"] == 0.0));
        let some = flat("clearRatePercent", |id| if id.ends_with("head") { 76.0 } else { 70.0 });
        assert_eq!((&some["saturated"], &some["inconclusive"], &some["rows"][0]["id"]), (&Value::Null, &json!(false), &json!(format!("0:{HEAD}"))));
        assert_eq!((&some["rows"][0]["perLevel"], &some["rows"][1]["perLevel"]), (&json!(1.0), &json!(0.0)));
    }

    // a dungeon nobody finishes, with or without the upgrade, is pinned at the floor
    // the floor is not claimed when an upgrade does finish runs
    // a dungeon with completions is ranked in the ordinary way
    #[test]
    fn a_dungeon_is_at_its_floor_only_when_no_upgrade_finishes_it() {
        let head = |yes: f64, no: f64| flat("completionsPerHour", move |id| if id.ends_with("head") { yes } else { no });
        assert_eq!(head(0.0, 0.0)["saturated"], "floor");
        assert_eq!(head(0.5, 0.0)["saturated"], Value::Null);
        let plain = head(3.6, 3.0);
        assert_eq!((&plain["saturated"], &plain["rows"][0]["id"]), (&Value::Null, &json!(format!("0:{HEAD}"))));
        assert!(near(&plain["rows"][0]["perLevel"], 0.1), "0.6 runs/h over six levels");
    }

    // from a baseline that finishes nothing, upgrades rank on their absolute gain
    #[test]
    fn upgrades_that_rescue_a_dungeon_rank_by_what_they_gain() {
        // The bigger rescue comes second by id, so the id order alone would be wrong.
        let result = flat("completionsPerHour", |id| if id.ends_with("head") { 0.6 } else if id.ends_with("body") { 0.3 } else { 0.0 });
        assert_eq!((&result["rows"][0]["perLevelPct"], &result["rows"][0]["id"], &result["inconclusive"]), (&Value::Null, &json!(format!("0:{HEAD}")), &json!(false)));
    }

    /// Whole candidates c, a and b, worth -3, 5 and 0 more than the baseline's 100.
    fn ranked(ids: &[&str], replicates: f64, value: impl Fn(&Job, f64) -> Result<Value, String>) -> Value {
        let worth = |id: &str| match id { "a" => 5.0, "c" => -3.0, _ => 0.0 };
        let candidates = ids.iter().map(|id| (json!({ "id": id, "label": id.to_uppercase(), "abilities": [id] }), Rc::new(vec![json!({ "value": worth(id) })]))).collect();
        with(run_of(candidates, vec![json!({ "value": 0 })], "encountersPerHour", replicates), true, |job| value(job, 100.0 + job.players[0]["value"].as_f64().unwrap())).1.unwrap()
    }

    fn eph(value: f64) -> Result<Value, String> {
        Ok(json!({ "encountersPerHour": value }))
    }

    fn column(result: &Value, key: &str) -> Vec<Value> {
        result["rows"].as_array().unwrap().iter().map(|r| r[key].clone()).collect()
    }

    // rankCandidates ranks whole candidates best first with exact paired deltas
    #[test]
    fn whole_candidates_rank_best_first() {
        let result = ranked(&["c", "a", "b"], 4.0, |_, v| eph(v));
        assert_eq!(column(&result, "id"), ["a", "b", "c"]);
        assert_eq!(column(&result, "rank"), [1, 2, 3]);
        assert_eq!(column(&result, "delta"), [5.0, 0.0, -3.0]);
        assert_eq!(column(&result, "deltaPct"), [0.05, 0.0, -0.03]);
        assert_eq!(column(&result, "significantFamilywise")[..2], [true, false]);
        assert_eq!((&result["familySize"], &result["simulationsRun"], &result["inconclusive"], &result["baseline"]["metrics"]["encountersPerHour"]), (&json!(3), &json!(16.0), &json!(false), &json!(100.0)));
        assert_eq!((&result["rows"][0]["label"], &result["rows"][0]["abilities"]), (&json!("A"), &json!(["a"])));
    }

    // rankCandidates: nothing better is inconclusive; a clear rate pinned at 100 is the ceiling
    // rankCandidates: seed-only noise cancels in the pairing
    #[test]
    fn ranking_concludes_only_a_gain_and_pairs_the_seeds() {
        assert_eq!(ranked(&["c", "b"], 3.0, |_, v| eph(v))["inconclusive"], true);
        let noisy = ranked(&["c", "a", "b"], 6.0, |job, v| eph(v + 20.0 * noise(&format!("seed|{}", job.seed))));
        assert!(column(&noisy, "delta").iter().zip([5.0, 0.0, -3.0]).all(|(got, want)| near(got, want)));
        let run = run_of(vec![(json!({ "id": "a" }), Rc::default())], vec![], "clearRatePercent", 3.0);
        assert_eq!(with(run, true, |_| Ok(json!({ "clearRatePercent": 100 }))).1.unwrap()["saturated"], "ceiling");
    }

    // rankCandidates: a candidate whose every simulation failed is unmeasured — no delta, no rank, listed last
    #[test]
    fn a_candidate_that_never_ran_is_unmeasured_and_last() {
        let result = ranked(&["c", "a", "b"], 3.0, |job, v| if job.id.starts_with("b#") { Err("boom".into()) } else { eph(v) });
        assert_eq!(column(&result, "id"), ["a", "c", "b"]);
        assert_eq!(column(&result, "rank"), [json!(1), json!(2), Value::Null]);
        assert_eq!(column(&result, "delta"), [json!(5.0), json!(-3.0), Value::Null]);
        assert_eq!(column(&result, "unmeasured"), [false, false, true]);
        assert_eq!(result["inconclusive"], false);
    }
}
