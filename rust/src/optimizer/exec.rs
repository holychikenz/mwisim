//! Runs a search whose simulations happen elsewhere: a pool of Web Workers in the page, a closure in a test. The search is a future.
//! It asks [`Io`] to evaluate a batch and waits; the caller takes the batch from [`Search::step`], simulates it, and hands the
//! results to the next step. No runtime and no waker: a step polls once, after what could have changed did.

use crate::api::{num, obj, Failure};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::future::{poll_fn, Future};
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

/// One simulation of a batch. `labyrinth`: the room it fights in, when that is not the run's.
pub struct Job {
    pub id: String,
    pub players: Rc<Vec<Value>>,
    pub labyrinth: Option<Value>,
    pub time_limit: f64,
    pub seed: f64,
}

/// A job's metrics, or why it failed.
pub struct JobResult {
    pub id: String,
    pub outcome: Result<Value, String>,
}

/// What every job of a run shares, and what the run says when it is cancelled.
pub struct Evaluator {
    pub zone: Value,
    pub labyrinth: Value,
    pub extra_buffs: Vec<Value>,
    pub consumable_costs: Value,
    pub drop_credit_costs: Value,
    pub cancelled: String,
}

impl Evaluator {
    /// `job` as job.rs run_job reads it.
    pub fn job_json(&self, job: &Job) -> Value {
        obj!({
            "id": job.id.as_str(), "playersData": job.players.as_slice(), "zoneConfig": self.zone.clone(), "labyrinthConfig": job.labyrinth.as_ref().unwrap_or(&self.labyrinth).clone(),
            "extraBuffs": self.extra_buffs.as_slice(), "consumableCosts": self.consumable_costs.clone(), "dropCreditCosts": self.drop_credit_costs.clone(),
            "simulationTimeLimit": num(job.time_limit), "seed": num(job.seed),
        })
    }
}

/// What a search did in a step. One list, because a batch may be asked for between two frames.
pub enum Event {
    /// `{ stage, label, completed, total, progress }`.
    Progress(Value),
    Batch(u32, Vec<Job>),
}

#[derive(Default)]
struct Shared {
    events: Vec<Event>,
    batches: u32,
    /// By batch: None until its results are here.
    waiting: BTreeMap<u32, Option<Vec<JobResult>>>,
    aborted: bool,
}

type Evaluated = Pin<Box<dyn Future<Output = Result<Vec<JobResult>, Failure>>>>;

/// A search's only way out. Never hold a borrow of it across an await.
#[derive(Clone)]
pub struct Io {
    shared: Rc<RefCell<Shared>>,
    cancelled: Rc<str>,
    /// What a frame becomes on its way out; None, and it stays in.
    frame: Option<Rc<dyn Fn(Value) -> Option<Value>>>,
    /// What evaluates a batch instead of the pool.
    through: Option<Rc<dyn Fn(Vec<Job>) -> Evaluated>>,
}

impl Io {
    /// The same way out for one part of a search, whose frames say where in the whole it is.
    pub fn framed(&self, frame: impl Fn(Value) -> Value + 'static) -> Io {
        Io { frame: Some(Rc::new(move |f| Some(frame(f)))), ..self.clone() }
    }

    /// The same way out for a part whose own frames mean nothing outside it, and whose batches `evaluate` passes on in its own terms.
    pub fn through(&self, evaluate: impl Fn(Vec<Job>) -> Evaluated + 'static) -> Io {
        Io { frame: Some(Rc::new(|_| None)), through: Some(Rc::new(evaluate)), ..self.clone() }
    }

    pub fn progress(&self, frame: Value) {
        let frame = match &self.frame {
            Some(of) => of(frame),
            None => Some(frame),
        };
        if let Some(frame) = frame {
            self.shared.borrow_mut().events.push(Event::Progress(frame));
        }
    }

    /// The jobs' results, in the order the pool gives them. An Abort once the run is cancelled, before the batch or during it.
    pub async fn evaluate(&self, jobs: Vec<Job>) -> Result<Vec<JobResult>, Failure> {
        if let Some(through) = &self.through {
            return through(jobs).await;
        }
        let mut jobs = Some(jobs);
        let mut batch = 0;
        poll_fn(|_| {
            let mut shared = self.shared.borrow_mut();
            if shared.aborted {
                return Poll::Ready(Err(Failure::Abort(self.cancelled.to_string())));
            }
            if let Some(jobs) = jobs.take() {
                shared.batches += 1;
                batch = shared.batches;
                shared.waiting.insert(batch, None);
                shared.events.push(Event::Batch(batch, jobs));
                return Poll::Pending;
            }
            match shared.waiting.get_mut(&batch).and_then(Option::take) {
                None => Poll::Pending,
                Some(results) => {
                    shared.waiting.remove(&batch);
                    Poll::Ready(Ok(results))
                }
            }
        })
        .await
    }
}

/// Runs all of them side by side until each has ended, or one has failed.
pub async fn join_all(running: Vec<impl Future<Output = Result<(), Failure>>>) -> Result<(), Failure> {
    let mut running: Vec<_> = running.into_iter().map(Box::pin).collect();
    poll_fn(|cx| {
        let mut failed = None;
        running.retain_mut(|one| {
            if failed.is_some() {
                return true;
            }
            let Poll::Ready(end) = one.as_mut().poll(cx) else { return true };
            failed = end.err();
            false
        });
        match failed {
            Some(failure) => Poll::Ready(Err(failure)),
            None if running.is_empty() => Poll::Ready(Ok(())),
            None => Poll::Pending,
        }
    })
    .await
}

pub type Running = Pin<Box<dyn Future<Output = Result<Value, Failure>>>>;

/// A run ready to start.
pub struct Planned {
    /// The fields of the `start` frame.
    pub start: Value,
    pub evaluator: Evaluator,
    pub run: Box<dyn FnOnce(Io) -> Running>,
}

pub struct Search {
    io: Io,
    running: Running,
    evaluator: Evaluator,
}

pub struct Step {
    pub events: Vec<Event>,
    /// The result, once there is one. The search must not be stepped again.
    pub finished: Option<Result<Value, Failure>>,
}

impl Search {
    pub fn new(evaluator: Evaluator, run: Box<dyn FnOnce(Io) -> Running>) -> Search {
        let io = Io { shared: Rc::default(), cancelled: evaluator.cancelled.as_str().into(), frame: None, through: None };
        Search { running: run(io.clone()), io, evaluator }
    }

    pub fn evaluator(&self) -> &Evaluator {
        &self.evaluator
    }

    /// Hands over the batches that are done and runs the search until it needs another. An error: a batch it is not waiting for.
    /// One at a time: of several searches side by side, the one whose batch came back first goes on first.
    pub fn step(&mut self, done: Vec<(u32, Vec<JobResult>)>, abort: bool) -> Result<Step, Failure> {
        self.io.shared.borrow_mut().aborted |= abort;
        let mut finished = None;
        if done.is_empty() || abort {
            finished = self.poll();
        } else {
            for (batch, results) in done {
                match self.io.shared.borrow_mut().waiting.get_mut(&batch) {
                    Some(slot @ None) => *slot = Some(results),
                    _ => return Err(Failure::Error(format!("csim search: batch {batch} is not awaited"))),
                }
                finished = self.poll();
                if finished.is_some() {
                    break;
                }
            }
        }
        Ok(Step { events: std::mem::take(&mut self.io.shared.borrow_mut().events), finished })
    }

    fn poll(&mut self) -> Option<Result<Value, Failure>> {
        match self.running.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(result) => Some(result),
            Poll::Pending => None,
        }
    }
}

/// Runs a search to its end, one batch at a time: its progress and its result.
/// shortcut: serial, as only tests search natively; give it threads when something else does.
#[cfg(test)]
pub fn drive(planned: Planned, mut evaluate: impl FnMut(Vec<Job>) -> Vec<JobResult>) -> (Vec<Value>, Result<Value, Failure>) {
    let mut search = Search::new(planned.evaluator, planned.run);
    let (mut frames, mut done) = (Vec::new(), Vec::new());
    loop {
        let step = search.step(std::mem::take(&mut done), false).unwrap();
        for event in step.events {
            match event {
                Event::Progress(frame) => frames.push(frame),
                Event::Batch(batch, jobs) => done.push((batch, evaluate(jobs))),
            }
        }
        if let Some(result) = step.finished {
            return (frames, result);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn evaluator() -> Evaluator {
        Evaluator { zone: json!({ "zoneHrid": "z" }), labyrinth: Value::Null, extra_buffs: vec![], consumable_costs: Value::Null, drop_credit_costs: Value::Null, cancelled: "Stopped".into() }
    }

    fn job(id: &str) -> Job {
        Job { id: id.into(), players: Rc::default(), labyrinth: None, time_limit: 1.0, seed: 1.0 }
    }

    fn done(batch: u32, id: &str) -> (u32, Vec<JobResult>) {
        (batch, vec![JobResult { id: id.into(), outcome: Ok(json!({})) }])
    }

    /// Two loops side by side, each of two batches.
    fn two_loops() -> Search {
        Search::new(evaluator(), Box::new(|io| {
            Box::pin(async move {
                let side = |name: &'static str| {
                    let io = io.clone();
                    Box::pin(async move {
                        let mut seen = Vec::new();
                        for _ in 0..2 {
                            seen.push(io.evaluate(vec![job(name)]).await?.remove(0).id);
                            io.progress(json!(name));
                        }
                        Ok::<_, Failure>(seen)
                    })
                };
                let got = RefCell::new(Vec::new());
                let keep = async |name| -> Result<(), Failure> {
                    let seen = side(name).await?;
                    got.borrow_mut().push(seen);
                    Ok(())
                };
                join_all(vec![keep("a"), keep("b")]).await?;
                Ok(json!(got.take()))
            })
        }))
    }

    fn shape(step: &Step) -> Vec<String> {
        step.events.iter().map(|e| match e { Event::Progress(p) => p.as_str().unwrap().into(), Event::Batch(n, jobs) => format!("{n}:{}", jobs[0].id) }).collect()
    }

    #[test]
    fn several_batches_may_be_out_and_come_back_in_any_order() {
        let mut search = two_loops();
        assert_eq!(shape(&search.step(vec![], false).unwrap()), ["1:a", "2:b"]);
        assert_eq!(shape(&search.step(vec![], false).unwrap()), [""; 0], "nothing came back, so nothing moves");
        assert_eq!(shape(&search.step(vec![done(2, "b")], false).unwrap()), ["b", "3:b"]);
        assert_eq!(shape(&search.step(vec![done(3, "b"), done(1, "a")], false).unwrap()), ["b", "a", "4:a"], "in the order they came back");
        let last = search.step(vec![done(4, "a")], false).unwrap();
        assert_eq!((shape(&last), last.finished.unwrap().unwrap()), (vec!["a".to_string()], json!([["b", "b"], ["a", "a"]])));
    }

    #[test]
    fn one_that_fails_ends_all_that_run_beside_it() {
        let mut search = Search::new(evaluator(), Box::new(|io| {
            Box::pin(async move {
                let side = async |name: &str| match io.evaluate(vec![job(name)]).await?.remove(0).outcome {
                    Ok(_) => io.evaluate(vec![job(name)]).await.map(|_| ()),
                    Err(why) => Err(Failure::Error(why)),
                };
                join_all(vec![side("a"), side("b"), side("c")]).await?;
                Ok(Value::Null)
            })
        }));
        search.step(vec![], false).unwrap();
        assert!(search.step(vec![done(1, "a")], false).unwrap().finished.is_none());
        let step = search.step(vec![(2, vec![JobResult { id: "b".into(), outcome: Err("boom".into()) }])], false).unwrap();
        assert!(matches!(step.finished, Some(Err(Failure::Error(why))) if why == "boom"));
    }

    #[test]
    fn a_part_may_send_its_batches_in_other_terms_and_keep_its_frames() {
        let mut search = Search::new(evaluator(), Box::new(|io| {
            Box::pin(async move {
                let whole = io.clone();
                let part = io.through(move |mut jobs| {
                    let io = whole.clone();
                    Box::pin(async move {
                        jobs[0].id.insert_str(0, "part|");
                        io.evaluate(jobs).await
                    })
                });
                part.progress(json!("inside"));
                io.progress(json!("outside"));
                Ok(part.evaluate(vec![job("a")]).await?.remove(0).id.into())
            })
        }));
        assert_eq!(shape(&search.step(vec![], false).unwrap()), ["outside", "1:part|a"]);
        assert_eq!(search.step(vec![done(1, "part|a")], false).unwrap().finished.unwrap().unwrap(), "part|a");
    }

    #[test]
    fn a_batch_nobody_awaits_is_an_error() {
        let mut search = two_loops();
        assert!(search.step(vec![done(1, "a")], false).is_err(), "not asked for yet");
        search.step(vec![], false).unwrap();
        search.step(vec![done(1, "a")], false).unwrap();
        assert!(search.step(vec![done(1, "a")], false).is_err(), "twice");
    }

    #[test]
    fn an_abort_ends_a_search_that_waits_and_one_that_has_not_begun() {
        let mut waiting = two_loops();
        waiting.step(vec![], false).unwrap();
        for mut search in [waiting, two_loops()] {
            let step = search.step(vec![], true).unwrap();
            assert!(step.events.is_empty() && matches!(step.finished, Some(Err(Failure::Abort(m))) if m == "Stopped"));
        }
    }

    #[test]
    fn a_search_dropped_before_its_end_frees_what_it_held() {
        let held = Rc::new(());
        let inside = held.clone();
        let mut search = Search::new(evaluator(), Box::new(move |io| {
            Box::pin(async move {
                let _inside = inside;
                io.evaluate(vec![job("a")]).await?;
                Ok(Value::Null)
            })
        }));
        search.step(vec![], false).unwrap();
        assert_eq!(Rc::strong_count(&held), 2);
        drop(search);
        assert_eq!(Rc::strong_count(&held), 1);
    }

    #[test]
    fn a_job_names_its_own_room_or_the_runs() {
        let shared = Evaluator { labyrinth: json!({ "roomLevel": 1 }), ..evaluator() };
        assert_eq!(shared.job_json(&job("a"))["labyrinthConfig"]["roomLevel"], 1);
        assert_eq!(shared.job_json(&Job { labyrinth: Some(json!({ "roomLevel": 2 })), ..job("a") })["labyrinthConfig"]["roomLevel"], 2);
    }
}
