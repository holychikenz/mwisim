//! What the Abilities and Swaps tools share: one change at a time, or a coordinate descent to the best combination, which is then
//! confirmed on fresh seeds. What a coordinate offers is the tool's ([`Changes`]: ability.rs, swap.rs); the statistics are scan.rs's.

use super::exec::Io;
use super::progress::whole;
use super::scan::{rank, Candidate, Run};
use super::tool::Fidelity;
use crate::api::{num, obj, put, to_number, truthy, Failure};
use crate::js;
use serde_json::{Map, Value};
use std::cell::Cell;
use std::rc::Rc;

/// One change at a time tries at most this many; a character who owns everything offers some 200. The rest are reported as skipped.
pub const MAX_CANDIDATES: usize = 150;
/// What a pass of the best combination may simulate at each seed: no more than one change at a time can, its candidates and the
/// baseline. A bigger pass is refused, not trimmed, so that the user picks what to drop.
pub const MAX_PASS_SIMULATIONS: f64 = MAX_CANDIDATES as f64 + 1.0;
/// To the seeds a descent's winner is measured on again: on those it was chosen on, it would look better than it is.
pub const CONFIRM_SEED_OFFSET: f64 = 1_000_000.0;

/// What one player can change, by coordinate: a slot, or the order of several.
pub trait Changes {
    fn label(&self, coordinate: &str) -> &'static str;
    /// What a coordinate offers `player`: rows `{ id, label, … }` with what the change leaves. No id has a '#'.
    fn offers(&self, player: &Value, coordinate: &str) -> Vec<Value>;
    /// `player` as a row leaves it.
    fn apply(&self, player: &Value, row: &Value) -> Value;
    /// What the player starts with, as a row.
    fn start(&self) -> Value;
    /// All that `player` changed since the start, as one row; None when that is nothing.
    fn best(&self, player: &Value) -> Option<Value>;
}

/// `player` with fields replaced.
pub fn with_fields<'a>(player: &Value, fields: impl IntoIterator<Item = (&'a String, &'a Value)>) -> Value {
    let mut player = player.as_object().cloned().unwrap_or_default();
    player.extend(fields.into_iter().map(|(key, value)| (key.clone(), value.clone())));
    player.into()
}

/// A run over what one player can change.
pub struct Plan {
    pub changes: Box<dyn Changes>,
    /// Whose changes they are, by index.
    pub subject: usize,
    pub coordinates: Vec<&'static str>,
    /// One change at a time: these. A descent finds its own, and none here means that it has none to begin with.
    pub rows: Vec<Value>,
    /// How many of `rows` are over the limit, and not tried.
    pub skipped: usize,
    pub passes: f64,
    /// The estimate of a descent; None for one change at a time.
    pub descent: Option<Value>,
    pub refusal: Option<String>,
}

impl Plan {
    /// `per_pass`: at most how many setups a pass of a descent simulates at each seed. `untick`: how to make it fit.
    pub fn of(changes: Box<dyn Changes>, subject: usize, coordinates: Vec<&'static str>, mut rows: Vec<Value>, body: &Value, per_pass: f64, untick: &str) -> Plan {
        let best = body.get("search").is_some_and(|s| s == "best");
        let passes = whole(body.get("passes"), 2.0, 3.0);
        let tried = if best { rows.len() } else { rows.len().min(MAX_CANDIDATES) };
        let skipped = rows.len() - tried;
        rows.truncate(tried);
        let too_big = || {
            let (sims, limit) = (js::num_str(per_pass), js::num_str(MAX_PASS_SIMULATIONS));
            format!("One pass of the best-combination search would simulate up to {sims} setups per replicate; the limit is {limit}, as for one change at a time. {untick}")
        };
        let refusal = (best && per_pass > MAX_PASS_SIMULATIONS).then(too_big);
        Plan { changes, subject, coordinates, rows, skipped, passes, descent: best.then(|| workload(per_pass, passes, Fidelity::of(body))), refusal }
    }

    /// The tool's own fields of the echo.
    pub fn echo(&self) -> Map<String, Value> {
        let mut echo = Map::new();
        put(&mut echo, "search", if self.descent.is_some() { "best" } else { "swaps" }.into());
        put(&mut echo, "passes", num(self.passes));
        put(&mut echo, "skipped", self.skipped.into());
        echo
    }
}

/// The shape of scan.rs Workload for a descent: `per_pass` setups at each seed of each pass, the baselines included, and the confirmation's two.
fn workload(per_pass: f64, passes: f64, fidelity: Fidelity) -> Value {
    let per_replicate = per_pass * passes + 2.0;
    let total = per_replicate * fidelity.replicates;
    obj!({ "candidates": num(per_pass), "replicates": num(fidelity.replicates), "perReplicate": num(per_replicate), "total": num(total), "simulatedHours": num(total * fidelity.hours) })
}

/// Each pass visits every coordinate, ranks what it offers against the best player so far, and moves only on a gain that `bar`, a flag
/// of the ranking, is sure of: a descent that followed noise would wander. It ends after a pass that moves nothing, or after `passes`.
/// `rank(player, rows, label)` answers the best of the rows, ranked. Answers the player it ends with and a step for each ranking.
pub async fn descend(
    changes: &dyn Changes,
    mut player: Value,
    coordinates: &[&str],
    passes: f64,
    bar: &str,
    mut rank: impl AsyncFnMut(&Value, Vec<Value>, String) -> Result<Value, Failure>,
) -> Result<(Value, Vec<Value>), Failure> {
    let mut steps = Vec::new();
    for pass in 1..=passes as u32 {
        let mut moved = false;
        for coordinate in coordinates {
            let rows = changes.offers(&player, coordinate);
            if rows.is_empty() {
                continue;
            }
            let (tried, label) = (rows.len(), changes.label(coordinate));
            let best = rank(&player, rows, format!("pass {pass} · {label}")).await?;
            let taken = truthy(best.get(bar)) && to_number(best.get("delta")) > 0.0;
            steps.push(obj!({ "pass": pass, "coordinate": *coordinate, "label": label, "tried": tried, "best": best["label"].clone(), "deltaPct": best["deltaPct"].clone(), "taken": taken }));
            if taken {
                player = changes.apply(&player, &best);
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
    Ok((player, steps))
}

/// Runs a plan on `run`'s party: ranks its rows, or descends and measures all that changed against the start on fresh seeds. The
/// result of a descent counts the whole search; one that ended where it started offers no row.
pub async fn search(io: Io, run: Run, plan: Plan) -> Result<Value, Failure> {
    let Run { players, objective, fidelity, seed_base, .. } = run;
    let changes = &*plan.changes;
    let party = |player: Value| -> Rc<Vec<Value>> {
        let mut players = players.to_vec();
        players[plan.subject] = player;
        Rc::new(players)
    };
    let ranking = |base: Rc<Vec<Value>>, player: &Value, rows: Vec<Value>, seed_base: f64| {
        let candidates: Vec<Candidate> = rows.into_iter().map(|row| (party(changes.apply(player, &row)), row)).map(|(players, row)| (row, players)).collect();
        Run { players: base, candidates, objective: objective.clone(), fidelity, seed_base }
    };
    let subject = &players[plan.subject];
    let Some(workload) = plan.descent else { return rank(&io, ranking(players.clone(), subject, plan.rows, seed_base)).await };

    let total = to_number(workload.get("total"));
    let done = Cell::new(0.0);
    let measure = async |player: &Value, rows: Vec<Value>, label: String, seed_base: f64| {
        let before = done.get();
        let part = io.framed(move |frame| {
            let completed = before + to_number(frame.get("completed"));
            let mut frame = if let Value::Object(frame) = frame { frame } else { Map::new() };
            let label = format!("{label} · {}", js::to_text(frame.get("label")));
            for (key, value) in [("stage", "descent".into()), ("label", label.into()), ("completed", num(completed)), ("total", num(total)), ("progress", num(js::min(1.0, completed / total)))] {
                put(&mut frame, key, value);
            }
            frame.into()
        });
        let result = rank(&part, ranking(party(player.clone()), player, rows, seed_base)).await?;
        done.set(before + to_number(result.get("simulationsRun")));
        Ok::<_, Failure>(result)
    };
    let start = changes.apply(subject, &changes.start());
    let mut last = Value::Null;
    let (end, steps) = descend(changes, start.clone(), &plan.coordinates, plan.passes, "significantFamilywise", async |player, rows, label| {
        last = measure(player, rows, label, seed_base).await?;
        Ok(last["rows"][0].clone())
    })
    .await?;
    let best = changes.best(&end);
    let confirmed = best.is_some();
    // Ended where it started, there is nothing to confirm or apply, and the last ranking measured the start on the run's own seeds.
    let result = if let Some(best) = best { measure(&start, vec![best], "confirming".into(), seed_base + CONFIRM_SEED_OFFSET).await? } else { last };
    let mut result = if let Value::Object(result) = result { result } else { Map::new() };
    if !confirmed {
        put(&mut result, "rows", Vec::<Value>::new().into());
    }
    put(&mut result, "steps", steps.into());
    put(&mut result, "simulationsRun", num(done.get()));
    put(&mut result, "estimatedSimulations", num(total));
    Ok(result.into())
}
