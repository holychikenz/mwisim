//! eval:check and eval:record: does the engine still behave the same across a whole catalogue (cases.rs)? The reasoning is in
//! api/eval/README.md.
//!
//! Two tiers, kept strictly apart:
//!   strict       per (case, seed), the SHA-256 of the canonical SimResult must match exactly. The day-to-day gate: it fails on any
//!                behaviour change, including ones too small to see in a mean.
//!   statistical  the mean of the case's metric over the seeds. It survives a refactor that reorders random draws without changing the
//!                distribution, which the strict tier cannot tell from a bug.
//!
//! The tolerance is computed, not chosen. From the mean and sd over the S_rec recorded seeds:
//!     band = max(4 * sd_rec * sqrt(1/S_rec + 1/S_new), 0.0025 * |mean_rec|);  pass <=> |mean_new - mean_rec| <= band
//! The root is the standard error of the difference of two sample means when the draws are independent, the conservative case. k = 4 gives about
//! 6e-5 two-sided per test, over 29 cases one spurious red per 550 clean runs. The floor is for discrete quantities, whose sd can be 0.
//!
//! Re-recording is not how a failing optimisation is made to pass: fixtures/eval/README.md.

use crate::cases::{all_cases, builds, request, seeds_for, validate, DEFAULT_SEEDS, EVAL_HOURS};
use crate::digest::{canonical, digest, headline, plain, pretty, stringify};
use crate::engine::{json_files, read_json, root, Engine};
use crate::sim::start;
use csim_twin::{api, js};
use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn fixtures() -> PathBuf {
    root().join("fixtures/eval")
}

// ---- tolerance

const BAND_K: f64 = 4.0;
const BAND_FLOOR_FRAC: f64 = 0.0025;

fn mean_of(xs: &[f64]) -> f64 {
    xs.iter().fold(0.0, |a, x| a + x) / xs.len() as f64
}

/// Sample standard deviation (n-1). Zero for a single sample.
fn sd_of(xs: &[f64]) -> f64 {
    if xs.len() < 2 {
        return 0.0;
    }
    let mean = mean_of(xs);
    (xs.iter().fold(0.0, |a, x| a + (x - mean) * (x - mean)) / (xs.len() - 1) as f64).sqrt()
}

// ---- the measurement

struct Measured {
    runs: Vec<Value>,
    values: Vec<f64>,
    first_headline: Value,
}

/// One case at the first `seeds` of its seeds. A run keeps its deaths and dungeons, the two numbers that orient a reader looking at a drifted
/// hash, and not the whole headline: 464 of those cost 45 % of the corpus to say nothing.
fn measure(engine: &mut Engine, builds: &Value, case: &Value, seeds: f64) -> Result<Measured, String> {
    let request = request(builds, case)?;
    let metric = js::to_text(case.get("metric"));
    let mut out = Measured { runs: Vec::new(), values: Vec::new(), first_headline: Value::Null };
    for seed in seeds_for(&js::to_text(case.get("id")), seeds) {
        let result = engine.run(request.clone(), seed)?;
        let value = api::given(result.get(&metric)).map_or(0.0, |v| api::to_number(Some(v)));
        let deaths = api::entries(result.get("deaths")).into_iter().fold(0.0, |a, (_, n)| a + api::to_number(Some(n)));
        if out.runs.is_empty() {
            out.first_headline = headline(&result);
        }
        out.runs.push(json!({ "seed": seed, "sha256": digest(&canonical(&result)), "value": api::num(value), "deaths": api::num(deaths), "dungeons": api::given(result.get("dungeonsCompleted")).unwrap_or(&json!(0)) }));
        out.values.push(value);
    }
    Ok(out)
}

// ---- fixture i/o

/// One line per run: sixteen lines are a diff that a reviewer reads, the same pretty-printed is 130 that nobody reads twice.
fn serialise(mut fixture: Value) -> String {
    let runs = fixture.as_object_mut().and_then(|f| f.shift_remove("runs"));
    let lines: Vec<String> = runs.iter().filter_map(Value::as_array).flatten().map(|r| format!("    {}", stringify(&plain(r)))).collect();
    let head = pretty(&plain(&fixture));
    format!("{},\n  \"runs\": [\n{}\n  ]\n}}\n", head.strip_suffix("\n}").unwrap_or(&head), lines.join(",\n"))
}

/// Where this runs, as Node names it: its version, and platform/arch.
pub fn here() -> Result<(String, String), String> {
    let node = Command::new("node").arg("--version").output().map_err(|e| format!("cannot start node: {e}"))?;
    let platform = match std::env::consts::OS { "macos" => "darwin", "windows" => "win32", os => os };
    let arch = match std::env::consts::ARCH { "aarch64" => "arm64", "x86_64" => "x64", arch => arch };
    Ok((String::from_utf8_lossy(&node.stdout).trim().into(), format!("{platform}/{arch}")))
}

/// `new Date(ms).toISOString()`.
fn iso(ms: u128) -> String {
    let (days, ms) = ((ms / 86_400_000) as i64, ms % 86_400_000);
    // Civil from days, in years that begin in March: https://howardhinnant.github.io/date_algorithms.html
    let z = days + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let (year, day) = (yoe + era * 400 + i64::from(month <= 2), doy - (153 * mp + 2) / 5 + 1);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

pub fn now() -> String {
    iso(SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis())
}

// ---- commands

/// The value of `--name=value`.
pub fn arg<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().find_map(|a| a.strip_prefix("--")?.strip_prefix(name)?.strip_prefix('='))
}

fn wanted(args: &[String]) -> impl Fn(&Value) -> bool + '_ {
    let only = arg(args, "only").filter(|only| !only.is_empty());
    move |v| only.is_none_or(|only| only.split(',').any(|id| v["id"] == id))
}

fn record(open: impl FnOnce() -> Result<Engine, String>, args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, String> {
    let seeds = arg(args, "seeds").map_or(DEFAULT_SEEDS, js::string_to_number);
    let mut engine = open()?;
    let (all, builds) = (all_cases(), builds()?);
    validate(&builds, &all)?;
    let is_wanted = wanted(args);
    let cases: Vec<&Value> = all.iter().filter(|c| is_wanted(c)).collect();
    let text = |v: &Value, key: &str| js::to_text(v.get(key));
    if cases.is_empty() {
        say!(err, "eval: --only matched no case. Known ids:\n  {}", all.iter().map(|c| text(c, "id")).collect::<Vec<_>>().join("\n  "));
        return Ok(2);
    }
    // A corpus of no runs would match anything.
    if !(1.0..=1e6).contains(&seeds) {
        say!(err, "eval: --seeds must be at least 1 to record (got \"{}\")", js::num_str(seeds));
        return Ok(2);
    }
    let (node, platform) = here()?;
    std::fs::create_dir_all(fixtures()).map_err(|e| e.to_string())?;
    for case in &cases {
        let started = Instant::now();
        let measured = measure(&mut engine, &builds, case, seeds)?;
        let (mean, sd) = (mean_of(&measured.values), sd_of(&measured.values));
        let se = sd * (2.0 / seeds).sqrt();
        let (statistical, floor) = (BAND_K * se, BAND_FLOOR_FRAC * mean.abs());
        let (band, bound_by) = (js::max(statistical, floor), if statistical >= floor { "statistical" } else { "floor" });
        let id = text(case, "id");
        let fixture = json!({
            "id": id, "kind": case["kind"], "metric": case["metric"], "evalHours": EVAL_HOURS, "case": case, "recordedAt": now(),
            // So that a check elsewhere can say so rather than blame the engine for a float difference: "Cross-platform" in api/eval/README.md.
            "node": node, "platform": platform,
            "seeds": seeds, "headlineFirstSeed": measured.first_headline,
            "stats": { "mean": api::num(mean), "sd": api::num(sd), "standardErrorOfDifference": api::num(se), "bandStatistical": api::num(statistical), "bandFloor": api::num(floor), "band": api::num(band), "boundBy": bound_by },
            "runs": measured.runs,
        });
        let path = fixtures().join(format!("{id}.json"));
        std::fs::write(&path, serialise(fixture)).map_err(|e| format!("{}: {e}", path.display()))?;
        say!(out, "  wrote {id:<22} {}: mean {} sd {} band ±{} ({bound_by})  {}s", text(case, "metric"), js::to_fixed(mean, 2), js::to_fixed(sd, 2), js::to_fixed(band, 3), js::to_fixed(started.elapsed().as_secs_f64(), 1));
    }
    say!(out, "\nRecorded {} case(s) at {} seeds into {}", cases.len(), js::num_str(seeds), fixtures().display());
    Ok(0)
}

struct Row {
    id: String,
    metric: String,
    seeds: usize,
    /// `{ seed, expected, got }` of each run whose digest is not the recorded one.
    mismatches: Vec<Value>,
    mean_recorded: f64,
    mean_fresh: f64,
    delta: f64,
    delta_pct: f64,
    band: f64,
    z: Option<f64>,
    stats_pass: bool,
}

impl Row {
    fn matched(&self) -> usize {
        self.seeds - self.mismatches.len()
    }

    fn json(&self) -> Value {
        json!({
            "id": self.id, "metric": self.metric, "seeds": self.seeds, "strictMatched": self.matched(), "strictPass": self.mismatches.is_empty(), "mismatches": self.mismatches,
            "meanRecorded": api::num(self.mean_recorded), "meanFresh": api::num(self.mean_fresh), "delta": api::num(self.delta), "deltaPct": api::num(self.delta_pct),
            "band": api::num(self.band), "z": self.z.map(api::num), "statsPass": self.stats_pass,
        })
    }
}

/// A fresh measurement against a fixture.
fn compare(fixture: &Value, fresh: &Measured) -> Result<Row, String> {
    let (Some(recorded), Some(stats)) = (fixture["runs"].as_array(), fixture["stats"].as_object()) else { return Err("no runs or no stats in it".into()) };
    let mut mismatches = Vec::new();
    for run in &fresh.runs {
        let expected = recorded.iter().rev().find(|r| r["seed"].as_f64() == run["seed"].as_f64()).map_or(Value::Null, |r| r["sha256"].clone());
        if expected != run["sha256"] {
            mismatches.push(json!({ "seed": run["seed"], "expected": expected, "got": run["sha256"] }));
        }
    }
    let stat = |key: &str| api::to_number(stats.get(key));
    let (mean_recorded, mean_fresh) = (stat("mean"), mean_of(&fresh.values));
    // The band is for these two sample sizes: --seeds=4 is a weaker check, so a wider band.
    let se = stat("sd") * (1.0 / api::to_number(fixture.get("seeds")) + 1.0 / fresh.runs.len() as f64).sqrt();
    let band = js::max(BAND_K * se, stat("bandFloor"));
    let delta = mean_fresh - mean_recorded;
    Ok(Row {
        id: js::to_text(fixture.get("id")),
        metric: js::to_text(fixture.get("metric")),
        seeds: fresh.runs.len(),
        mismatches,
        mean_recorded,
        mean_fresh,
        delta,
        delta_pct: if mean_recorded != 0.0 { delta / mean_recorded * 100.0 } else { 0.0 },
        band,
        z: (se > 0.0).then(|| delta / se),
        stats_pass: delta.abs() <= band,
    })
}

fn check(open: impl FnOnce() -> Result<Engine, String>, files: &[PathBuf], args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, String> {
    if files.is_empty() {
        say!(err, "No fixtures in {} — record them first:  npm run eval:record", fixtures().display());
        return Ok(2);
    }
    let tier = arg(args, "tier").unwrap_or("both");
    if !["strict", "stats", "both"].contains(&tier) {
        say!(err, "eval: --tier must be strict, stats or both (got \"{tier}\")");
        return Ok(2);
    }
    // A check of no runs would pass.
    if let Some(asked) = arg(args, "seeds").map(js::string_to_number).filter(|n| n.is_nan() || *n < 1.0) {
        say!(err, "eval: --seeds must be at least 1 to check (got \"{}\")", js::num_str(asked));
        return Ok(2);
    }
    let mut engine = open()?;
    let builds = builds()?;
    validate(&builds, &all_cases())?;
    let (node, platform) = here()?;
    let is_wanted = wanted(args);

    let (mut rows, mut platform_warned) = (Vec::new(), false);
    for file in files {
        let fixture = read_json(file)?;
        if !is_wanted(&fixture) {
            continue;
        }
        let major = |v: &str| v.split('.').next().map(String::from);
        let (its_node, its_platform) = (js::to_text(fixture.get("node")), js::to_text(fixture.get("platform")));
        if !platform_warned && (its_platform != platform || major(&its_node) != major(&node)) {
            platform_warned = true;
            say!(err, "\n  ⚠ PLATFORM MISMATCH — corpus recorded on {its_node} {its_platform}, running on {node} {platform}.\n    \
                Math.random is overridden, so that source of divergence is neutralised, but float\n    \
                formatting and structuredClone behaviour across engines/platforms are not guaranteed.\n    \
                A strict-tier failure here may be a PLATFORM difference, not an engine change.\n    \
                See \"Cross-platform\" in api/eval/README.md before re-recording anything.\n");
        }
        // Seeds past the recorded ones have no hash to match.
        let recorded = api::to_number(fixture.get("seeds"));
        let seeds = arg(args, "seeds").map_or(recorded, |s| { let n = js::string_to_number(s); if n < recorded || n.is_nan() { n } else { recorded } });
        let row = measure(&mut engine, &builds, &fixture["case"], seeds).and_then(|fresh| compare(&fixture, &fresh)).map_err(|e| format!("{}: {e}", file.display()))?;
        rows.push(row);
    }
    if rows.is_empty() {
        say!(err, "eval: --only matched no fixture.");
        return Ok(2);
    }
    print_table(&rows, out);

    let drifted: Vec<&Row> = rows.iter().filter(|r| tier != "stats" && !r.mismatches.is_empty()).collect();
    if !drifted.is_empty() {
        say!(out, "\n{} case(s) DRIFTED on the strict tier. A mismatch proves only that RNG\n\
            consumption order or the result tree changed — it is NOT by itself proof of a bug.\n\
            Read the Tier B column: agreement there makes the change CONSISTENT WITH behaviour\n\
            preservation, which is weaker than the strict tier's evidence and must be named as such.", drifted.len());
        for r in &drifted {
            let first = |key: &str| js::to_text(r.mismatches[0].get(key));
            say!(out, "  {}: {} seed(s) differ, first seed {} expected {} got {}", r.id, r.mismatches.len(), first("seed"), start(&first("expected"), 12), start(&first("got"), 12));
        }
    }
    let moved = rows.iter().filter(|r| tier != "strict" && !r.stats_pass).count();
    if moved > 0 {
        say!(out, "\n{moved} case(s) FAILED the statistical tier — the ensemble mean moved beyond the recorded band.");
    }

    if let Some(path) = arg(args, "json").filter(|path| !path.is_empty()) {
        let report = json!({ "checkedAt": now(), "node": node, "platform": platform, "tier": tier, "rows": rows.iter().map(Row::json).collect::<Vec<_>>() });
        std::fs::write(path, pretty(&plain(&report))).map_err(|e| format!("{path}: {e}"))?;
        say!(err, "wrote {path}");
    }
    Ok(i32::from(!drifted.is_empty() || moved > 0))
}

fn print_table(rows: &[Row], out: &mut dyn Write) {
    let width = rows.iter().map(|r| r.id.encode_utf16().count()).max().unwrap_or(0).max(6);
    let line = |[id, strict, metric, mean, pct, z, band, stats]: [&str; 8]| format!("{id:<width$} | {strict:>7} | {metric:<20} | {mean:<22} | {pct:>8} | {z:>7} | {band:>9} | {stats:>6}");
    let head = line(["case", "strict", "metric", "mean (rec → new)", "Δ%", "z", "band", "stats"]);
    say!(out, "\n{head}\n{}", head.chars().map(|c| if c == '|' { '|' } else { '-' }).collect::<String>());
    for r in rows {
        say!(out, "{}", line([
            &r.id,
            &format!("{}/{}", r.matched(), r.seeds),
            &r.metric,
            &format!("{} → {}", js::to_fixed(r.mean_recorded, 3), js::to_fixed(r.mean_fresh, 3)),
            &format!("{}%", js::to_fixed(r.delta_pct, 2)),
            &r.z.map_or("sd=0".into(), |z| js::to_fixed(z, 2)),
            &format!("±{}", js::to_fixed(r.band, 3)),
            if r.stats_pass { "ok" } else { "FAIL" },
        ]));
    }
    let (matched, runs) = rows.iter().fold((0, 0), |(m, n), r| (m + r.matched(), n + r.seeds));
    say!(out, "\n{}", "=".repeat(60));
    say!(out, "Tier A (strict):      {matched}/{runs} hashes matched across {} case(s).", rows.len());
    say!(out, "Tier B (statistical): {}/{} case means within band.", rows.iter().filter(|r| r.stats_pass).count(), rows.len());
}

pub fn run(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    // Back-runs against another checkout's JavaScript engine died with that engine; a silently ignored flag would measure this one.
    if args.iter().any(|a| a.starts_with("--engine")) {
        say!(err, "eval: --engine is retired (back-runs needed the JS engine); eval runs this checkout on its twin (CSIM_ENGINE=native|wasm)");
        return 2;
    }
    let done = match args.iter().find(|a| !a.starts_with("--")).map(String::as_str) {
        Some("check") => check(Engine::from_env, &json_files(&fixtures()), args, out, err),
        Some("record") => record(Engine::from_env, args, out, err),
        other => {
            say!(out, "Usage:");
            say!(out, "  npm run eval:check  [-- --only= --seeds= --tier=strict|stats|both --json=]");
            say!(out, "  npm run eval:record [-- --only= --seeds=]");
            return if other.is_some() { 2 } else { 0 };
        }
    };
    done.unwrap_or_else(|message| {
        say!(err, "eval: {message}");
        1
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh(n: usize) -> Measured {
        Measured { runs: (0..n).map(|seed| json!({ "seed": seed, "sha256": "a" })).collect(), values: vec![100.0; n], first_headline: Value::Null }
    }

    // audit3-a: the statistical band widens when fewer seeds are checked than were recorded
    #[test]
    fn the_band_widens_with_fewer_seeds() {
        let fixture = |sd: f64| json!({ "id": "x", "metric": "m", "seeds": 16, "runs": [], "stats": { "mean": 100, "sd": sd, "bandFloor": 0.25 } });
        let band = |sd: f64, n: usize| compare(&fixture(sd), &fresh(n)).unwrap().band;
        assert!((band(10.0, 16) - 4.0 * 10.0 * (2.0f64 / 16.0).sqrt()).abs() < 1e-12);
        assert!((band(10.0, 4) - 4.0 * 10.0 * (1.0f64 / 16.0 + 1.0 / 4.0).sqrt()).abs() < 1e-12);
        assert_eq!(band(0.0, 4), 0.25, "the floor still binds");
    }

    #[test]
    fn each_tier_fails_on_its_own_number() {
        let fixture = |sha: &str, mean: f64| json!({ "id": "x", "metric": "m", "seeds": 2, "runs": [{ "seed": 0, "sha256": "a" }, { "seed": 1, "sha256": sha }], "stats": { "mean": mean, "sd": 0, "bandFloor": 0.25 } });
        let row = |sha: &str, mean: f64, n: usize| { let r = compare(&fixture(sha, mean), &fresh(n)).unwrap(); (r.matched(), r.stats_pass) };
        assert_eq!(row("a", 100.0, 2), (2, true));
        assert_eq!(row("b", 100.0, 2), (1, true));
        assert_eq!(row("a", 100.3, 2), (2, false));
        assert_eq!(row("a", 100.0, 3), (2, true), "a seed that was not recorded is no match");
        assert!(!compare(&json!({ "seeds": 2, "runs": [], "stats": {} }), &fresh(2)).unwrap().stats_pass, "nothing recorded is no pass");
        assert!(compare(&json!({ "seeds": 2 }), &fresh(2)).is_err());
    }

    /// The exit code of the real check on one case, after `change` to its fixture.
    fn checked(args: &[&str], change: impl FnOnce(&mut Value)) -> i32 {
        let mut fixture = read_json(&fixtures().join("trial-badger-3.json")).unwrap();
        change(&mut fixture);
        let file = std::env::temp_dir().join(format!("csim-eval-{}-{:?}.json", std::process::id(), std::thread::current().id()));
        std::fs::write(&file, fixture.to_string()).unwrap();
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let code = check(Engine::native, &[file.clone()], &args, &mut Vec::new(), &mut Vec::new()).unwrap();
        std::fs::remove_file(file).unwrap();
        code
    }

    #[test]
    fn the_check_bites_in_both_tiers() {
        let one_digest = |f: &mut Value| f["runs"][1]["sha256"] = "0".repeat(64).into();
        let the_mean = |f: &mut Value| f["stats"]["mean"] = 200.into();
        assert_eq!(checked(&[], |_| ()), 0);
        assert_eq!([checked(&[], one_digest), checked(&["--tier=strict"], one_digest), checked(&["--tier=stats"], one_digest), checked(&["--seeds=1"], one_digest)], [1, 1, 0, 0]);
        assert_eq!([checked(&[], the_mean), checked(&["--tier=stats"], the_mean), checked(&["--tier=strict"], the_mean)], [1, 1, 0]);
        assert_eq!([checked(&["--tier=x"], |_| ()), checked(&["--only=nope"], |_| ())], [2, 2]);
        assert_eq!(["--seeds=0", "--seeds=0.5", "--seeds=x"].map(|seeds| checked(&["--tier=strict", seeds], |_| ())), [2; 3]);
    }

    // evalHarness: eval/engine.mjs reproduces runSimulation() bit for bit. Here: the corpus is fed as the product feeds the engine, for a solo and a dungeon party.
    #[test]
    fn a_case_runs_as_the_product_runs_it() {
        let (mut engine, builds) = (Engine::native().unwrap(), builds().unwrap());
        for id in ["melee-solo", "dungeon-den-600"] {
            let (case, seed) = (all_cases().into_iter().find(|c| c["id"] == id).unwrap(), seeds_for(id, 1.0)[0]);
            let request = request(&builds, &case).unwrap();
            let options = json!({ "players": request["players"], "zone": request["zone"], "simulationTimeLimit": request["simulationTimeLimit"], "extra": {} });
            assert_eq!(digest(&canonical(&engine.run_simulation(&options, seed).unwrap())), digest(&canonical(&engine.run(request, seed).unwrap())), "{id}");
        }
    }

    // audit3-c: headline() reports simulated time and the total of deaths
    #[test]
    fn the_headline_counts_player_deaths() {
        let h = headline(&json!({ "simulatedTime": 3600e9, "deaths": { "player1": 2, "player2": 3, "/monsters/fly": 900 } }));
        assert_eq!((h["simulatedTime"].as_f64(), h["deathCount"].as_f64()), (Some(3600e9), Some(5.0)));
    }

    // canonical() drops wipeEvents and timeSeriesData, and nothing else
    #[test]
    fn only_what_older_engines_wrote_is_dropped() {
        let of = |v: Value| digest(&canonical(&v));
        let current = of(json!({ "deaths": { "player1": 2 }, "timestamp": "t" }));
        assert_eq!(of(json!({ "deaths": { "player1": 2 }, "timestamp": "t", "wipeEvents": [{ "wave": 3, "timestamp": "x" }], "timeSeriesData": { "timestamps": [] } })), current);
        assert_ne!(of(json!({ "deaths": { "player1": 2 }, "timestamp": "u" })), current);
    }

    // Values: node -e 'new Date(ms).toISOString()'.
    #[test]
    fn iso_is_javascripts() {
        for (ms, want) in [(0, "1970-01-01T00:00:00.000Z"), (951_782_400_000, "2000-02-29T00:00:00.000Z"), (1_798_761_599_999, "2026-12-31T23:59:59.999Z"), (4_107_542_400_001, "2100-03-01T00:00:00.001Z")] {
            assert_eq!(iso(ms), want);
        }
    }
}
