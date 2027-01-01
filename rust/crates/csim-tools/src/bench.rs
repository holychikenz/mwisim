//! The standard candle: how fast the engine is, case by case. api/bench/README.md says what the number means and what it does not.
//!   npm run bench -- [--only=a,b] [--reps=3] [--json=file] [--baseline=file]
//!
//! The headline is the slope between two simulated lengths, (ms@h1 - ms@h0) / (h1 - h0): every cost that does not depend on simulated time
//! (start-up, parsing, a cold cache) cancels, and with it most of what differs between machines. Each point is the median of the runs after
//! one untimed run, because the failure here is an occasional long sample, which drags a mean and does not move a median.
//!
//! CSIM_ENGINE picks the engine. enc/h, encounters per simulated hour, is the control and not a score.

use crate::cases::{all_cases, builds, request, validate};
use crate::digest::pretty;
use crate::engine::{random_state, read_json, Engine};
use crate::eval::{arg, here, now};
use csim_twin::{api, js};
use serde_json::{json, Map, Value};
use std::io::Write;
use std::path::Path;
use std::time::Instant;

/// The two lengths of a case, chosen so that the slow ones do not dominate the wall clock. ms per simulated hour is comparable across pairs.
fn hours(id: &str) -> [f64; 2] {
    if id.starts_with("party") || id.starts_with("dungeon") { [1.0, 5.0] } else { [2.0, 10.0] }
}

fn median(mut xs: Vec<f64>) -> f64 {
    xs.sort_by(f64::total_cmp);
    let m = xs.len() / 2;
    match xs.len() {
        0 => f64::NAN,
        n if n % 2 == 1 => xs[m],
        _ => (xs[m - 1] + xs[m]) / 2.0,
    }
}

fn measure(engine: &mut Engine, builds: &Value, case: &Value, reps: usize) -> Result<Value, String> {
    let request = request(builds, case)?;
    let mut run = |hours: f64| -> Result<(f64, f64), String> {
        let mut asked = request.clone();
        asked["simulationTimeLimit"] = (hours * 3600e9).into();
        let started = Instant::now();
        let result = engine.run(asked, random_state())?;
        Ok((started.elapsed().as_secs_f64() * 1000.0, api::number_or_zero(result.get("encounters"))))
    };
    let [h0, h1] = hours(&js::to_text(case.get("id")));
    run(h0)?; // untimed
    let mut at = |hours: f64| -> Result<(f64, f64, Value), String> {
        let samples = (0..reps).map(|_| run(hours)).collect::<Result<Vec<_>, _>>()?;
        let encounters = samples.last().ok_or("--reps must be at least 1")?.1;
        let ms = median(samples.into_iter().map(|(ms, _)| ms).collect());
        Ok((ms, encounters, json!({ "ms": ms, "encounters": encounters, "hours": hours })))
    };
    let ((ms0, _, p0), (ms1, encounters, p1)) = (at(h0)?, at(h1)?);
    Ok(json!({ "msPerSimHour": (ms1 - ms0) / (h1 - h0), "encPerHour": encounters / h1, "points": [p0, p1] }))
}

fn table(cases: &[&Value], results: &Map<String, Value>, baseline: Option<&Value>) -> String {
    let id = |c: &Value| js::to_text(c.get("id"));
    let scene = |c: &Value| format!("{} T{} L{} ×{}", js::to_text(c.get("zone")), c["tier"], c["level"], c["n"]);
    let wide = |least: usize, of: &dyn Fn(&Value) -> String| cases.iter().map(|c| of(c).chars().count()).max().unwrap_or(0).max(least);
    let (id_width, scene_width) = (wide(12, &id), wide(28, &scene));
    let row = |[name, what, ms, enc, base]: [&str; 5]| {
        let line = format!("{name:<id_width$} | {what:<scene_width$} | {ms:>10} | {enc:>8}");
        if baseline.is_some() { format!("{line} | {base:>9}") } else { line }
    };
    let head = row(["case", "scenario", "ms/sim-h", "enc/h", "vs base"]);
    let mut lines = vec![head.chars().map(|c| if c == '|' { '|' } else { '-' }).collect(), head];
    lines.reverse();
    for case in cases {
        let measured = results.get(&id(case)).map(|r| &r["csim"]);
        let ms = measured.and_then(|m| m["msPerSimHour"].as_f64());
        let encounters = measured.and_then(|m| m["encPerHour"].as_f64()).map_or("—".into(), |n| js::to_fixed(n, 0));
        let before = baseline.and_then(|b| b["results"][id(case)]["csim"]["msPerSimHour"].as_f64()).filter(|b| *b != 0.0);
        let change = ms.zip(before).map_or("—".into(), |(ms, before)| js::to_fixed((ms / before - 1.0) * 100.0, 1) + "%");
        let ms = ms.map_or(if measured.is_some() { "ERR" } else { "—" }.into(), |ms| js::to_fixed(ms, 1));
        lines.push(row([&id(case), &scene(case), &ms, &encounters, &change]));
    }
    lines.join("\n")
}

fn bench(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, String> {
    let reps = arg(args, "reps").map_or(3.0, js::string_to_number);
    let given = |name: &str| arg(args, name).filter(|v| !v.is_empty());
    let (builds, mut all) = (builds()?, all_cases());
    all.retain(|c| c["kind"] == "zone");
    validate(&builds, &all)?;
    let cases: Vec<&Value> = all.iter().filter(|c| given("only").is_none_or(|only| only.split(',').any(|id| c["id"] == id))).collect();
    if cases.is_empty() {
        say!(err, "bench: --only matched no case. Known ids:\n  {}", all.iter().map(|c| js::to_text(c.get("id"))).collect::<Vec<_>>().join("\n  "));
        return Ok(1);
    }
    if let Some(other) = arg(args, "engines").unwrap_or("csim").split(',').find(|name| *name != "csim") {
        return Err(format!("unknown engine \"{other}\""));
    }
    let mut engine = Engine::from_env()?;

    let (started, mut results) = (Instant::now(), Map::new());
    for case in &cases {
        let id = js::to_text(case.get("id"));
        let _ = write!(err, "  csim/{id} … ");
        let measured = measure(&mut engine, &builds, case, reps.ceil() as usize).unwrap_or_else(|e| json!({ "error": e }));
        match measured["error"].as_str() {
            Some(e) => { say!(err, "FAILED: {e}"); }
            None => { say!(err, "{} ms/h, {} enc/h", js::to_fixed(api::to_number(measured.get("msPerSimHour")), 1), js::to_fixed(api::to_number(measured.get("encPerHour")), 0)); }
        }
        results.insert(id, json!({ "csim": measured }));
    }
    let elapsed = started.elapsed().as_secs_f64();

    let baseline = given("baseline").map(|path| read_json(Path::new(path))).transpose()?;
    say!(out, "\n{}\n", table(&cases, &results, baseline.as_ref()));
    say!(out, "{} cases × 1 engine(s), {} reps + warm-up — {}s wall", cases.len(), js::num_str(reps), js::to_fixed(elapsed, 1));
    if let Some(path) = given("json") {
        let (node, platform) = here()?;
        let report = json!({ "recordedAt": now(), "node": node, "platform": platform, "reps": api::num(reps), "engines": ["csim"], "results": results });
        std::fs::write(path, pretty(&report)).map_err(|e| format!("{path}: {e}"))?;
        say!(err, "wrote {path}");
    }
    Ok(0)
}

pub fn run(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    bench(args, out, err).unwrap_or_else(|message| {
        say!(err, "bench: {message}");
        1
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_shows_the_slope_and_the_change() {
        assert_eq!((median(vec![9.0, 1.0, 2.0]), median(vec![4.0, 1.0, 2.0, 100.0])), (2.0, 3.0));
        let all = all_cases();
        let cases: Vec<&Value> = all.iter().filter(|c| ["floor-party", "dungeon-den-600", "fly"].iter().any(|id| c["id"] == *id)).collect();
        assert_eq!(cases.iter().map(|c| hours(c["id"].as_str().unwrap())).collect::<Vec<_>>(), [[2.0, 10.0], [1.0, 5.0]]);
        let results = |ms: f64| Map::from_iter([("floor-party".to_string(), json!({ "csim": { "msPerSimHour": ms, "encPerHour": 198.4 } })), ("dungeon-den-600".to_string(), json!({ "csim": { "error": "x" } }))]);
        assert_eq!(table(&cases, &results(3.0), Some(&json!({ "results": results(2.0) }))), "\
case            | scenario                     |   ms/sim-h |    enc/h |   vs base
----------------|------------------------------|------------|----------|----------
floor-party     | smelly_planet T0 L50 ×3      |        3.0 |      198 |     50.0%
dungeon-den-600 | chimerical_den T0 L600 ×5    |        ERR |        — |         —");
    }

    #[test]
    fn a_case_is_measured_on_the_engine() {
        let case = all_cases().remove(0);
        let r = measure(&mut Engine::native().unwrap(), &builds().unwrap(), &case, 1).unwrap();
        assert!((50.0..300.0).contains(&r["encPerHour"].as_f64().unwrap()), "{r}");
        assert_eq!((r["points"][0]["hours"].as_f64(), r["points"][1]["hours"].as_f64()), (Some(2.0), Some(10.0)));
    }
}
