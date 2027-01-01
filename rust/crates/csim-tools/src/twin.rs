//! twin:check: the engine, native and wasm, against frozen goldens (fixtures/twin/goldens.json), bit for bit, on one seeded random stream.
//! The goldens were frozen on the retired JavaScript engine and the Rust matched them before that was deleted; an intentional change freezes
//! them again.
//!
//! Each engine is a process of its own, as csim's users run it: `csim-native serve`, and the wasm in V8 (engine.rs `served`).
//!
//! `check` compares, per case and seed, the digest of the canonical result AND the end state of the random stream: equal digests with unequal
//! end states mean that the engine drew a different number of randoms and happened to land on the same tree. Trial cases also compare the digest
//! of the trial's summary, and of the aggregate over three trials on one stream.
//!
//! `trace` takes one record per processed event (time, type, unit, random state, heap size, HPs) on two engines, finds the first that differs,
//! and runs a window around it again with the contents of the heap.
//!
//! `selftest` compares the engine's random numbers, pow and number parsing with V8's own, asked of Node (api/wasm-serve.mjs `expect`). Never with
//! values from Rust: that would compare Rust with itself.

use crate::cases::{all_cases, builds, player, request, seeds_for, EVAL_HOURS};
use crate::digest::{canonical, digest, stringify};
use crate::engine::{base_name, game_data, json_files, read_json, root, Engine};
use crate::eval::arg;
use crate::sim::start;
use csim_twin::rng::Mulberry32;
use csim_twin::{api, js, DATA_DIR};
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};

fn golden_file() -> PathBuf {
    root().join("fixtures/twin/goldens.json")
}

// ---- cases

enum Run {
    /// A request, or for a zone what a caller words it as (engine.rs `zone_request`).
    Request(Value),
    Zone(Value),
    /// One trial, and three on one stream.
    Trial(Value),
    /// The same through a caller's batch: what counts is `{ aggregate, summaries }`.
    TrialBatch(Value),
}

struct Case {
    id: String,
    seeds: Vec<u32>,
    run: Run,
}

/// fixtures/sim, the evaluation corpus, and what neither has.
fn all(seeds: f64) -> Result<Vec<Case>, String> {
    let mut cases = Vec::new();
    for file in json_files(&root().join("fixtures/sim")) {
        let mut fixture = read_json(&file)?;
        let id = base_name(&file).trim_end_matches(".json").to_string();
        cases.push(Case { id, seeds: vec![js::to_u32(api::to_number(fixture.get("seed")))], run: Run::Zone(fixture["request"].take()) });
    }
    let builds = builds()?;
    for case in all_cases() {
        let (id, asked) = (js::to_text(case.get("id")), request(&builds, &case)?);
        cases.push(Case { seeds: seeds_for(&id, seeds), id, run: if case["kind"] == "trial" { Run::Trial(asked) } else { Run::Request(asked) } });
    }
    cases.extend(extras(&builds)?.map(|(id, run)| Case { id: id.into(), seeds: seeds_for(id, seeds), run }));
    Ok(cases)
}

/// What the recorded corpus does not reach.
fn extras(builds: &Value) -> Result<[(&'static str, Run); 5], String> {
    let guild_buff = |unique: &str, kind: &str, ratio: [f64; 2], flat: f64| json!({ "uniqueHrid": format!("/buff_uniques/{unique}"), "typeHrid": format!("/buff_types/{kind}"),
        "ratioBoost": ratio[0], "ratioBoostLevelBonus": ratio[1], "flatBoost": flat, "flatBoostLevelBonus": 0, "startTime": "0001-01-01T00:00:00Z", "duration": 0 });
    let mut houses = player(builds, "melee", 200.0, 1)?;
    houses.insert("houseRooms".into(), json!({ "/house_rooms/dojo": 4, "/house_rooms/gym": 6, "/house_rooms/armory": 3, "/house_rooms/library": 2 }));
    // Every achievement of every tier but the last, so most tier buffs apply and one does not.
    let achievements = game_data("achievementDetailMap")?;
    let earned = api::entries(Some(&achievements)).into_iter().filter(|(_, a)| a["tierHrid"] != "/achievement_tiers/champion");
    houses.insert("achievements".into(), earned.map(|(_, a)| (js::to_text(a.get("hrid")), true.into())).collect::<Map<_, _>>().into());
    houses.insert("extraBuffs".into(), json!([guild_buff("force_combat_guild_buff", "damage", [0.006, 0.003], 0.0)]));
    // A labyrinth with house rooms, achievements and a guild buff, so that buffs come from every source.
    let mut in_the_lab = houses.clone();
    in_the_lab.extend(["food", "drinks"].map(|k| (k.to_string(), json!([null, null, null]))));
    let party = ["tank", "healer", "melee", "ranged", "magic"].iter().enumerate().map(|(i, name)| player(builds, name, 600.0, i + 1)).collect::<Result<Vec<_>, _>>()?;
    let trial = |trial: &str, options: Value, guild_buffs: Value| json!({ "kind": "trial", "players": party, "partyBuffs": guild_buffs, "attackDetail": "summary", "reply": "summaries",
        "guildTrial": { "trialHrid": trial, "startTier": 100, "participantCount": party.len(), "trialOptions": options } });
    Ok([
        ("twin-houses", Run::Zone(json!({ "players": [houses], "zone": { "zoneHrid": "/actions/combat/gobo_planet", "difficultyTier": 0 }, "simulationTimeLimit": EVAL_HOURS * 3600e9, "extra": { "mooPass": true, "comExp": 10, "comDrop": 5 } }))),
        ("twin-lab-houses", Run::Request(json!({ "kind": "labyrinth", "players": [in_the_lab], "partyBuffs": [], "simulationTimeLimit": 1800e9,
            "labyrinth": { "labyrinthHrid": "/monsters/cyclops", "roomLevel": 60, "crates": ["/items/expert_coffee_crate"] } }))),
        ("twin-run-mode", Run::Zone(json!({ "players": party, "zone": { "zoneHrid": "/actions/combat/chimerical_den", "difficultyTier": 0 }, "extra": {}, "maxRuns": 3 }))),
        ("twin-trial-swarm", Run::TrialBatch(trial("/guild_combat/swarm", json!({}), json!([guild_buff("guild_building_dojo", "attack_level", [0.0, 0.0], 4.0), guild_buff("guild_building_gym", "melee_level", [0.0, 0.0], 6.0)])))),
        ("twin-trial-jellyfish", Run::TrialBatch(trial("/guild_combat/jellyfish", json!({ "enemyScale": 0.8 }), json!([])))),
    ])
}

impl Case {
    /// The one request of a run.
    fn request(&self, engine: &mut Engine) -> Result<Value, String> {
        match &self.run {
            Run::Request(asked) | Run::Trial(asked) => Ok(asked.clone()),
            Run::Zone(options) => engine.zone_request(options),
            Run::TrialBatch(asked) => Ok(batch(asked, 1)),
        }
    }

    /// The golden record of one seed.
    fn observe(&self, engine: &mut Engine, seed: u32) -> Result<Value, String> {
        let of = |v: &Value| digest(&canonical(v));
        let (mut state, asked) = (seed, self.request(engine)?);
        match &self.run {
            Run::Request(_) | Run::Zone(_) => {
                let result = engine.reply(asked, &mut state)?["simResult"].take();
                Ok(json!({ "digest": of(&result), "rng": state }))
            }
            Run::Trial(_) => {
                let result = engine.reply(asked.clone(), &mut state)?["simResult"].take();
                let (result_digest, summary) = (of(&result), engine.call("trial.extractTrialSummary", json!({ "simResult": result }))?);
                let (mut agg_state, mut summaries) = (seed, Vec::new());
                for _ in 0..3 {
                    let result = engine.reply(asked.clone(), &mut agg_state)?["simResult"].take();
                    summaries.push(engine.call("trial.extractTrialSummary", json!({ "simResult": result }))?);
                }
                let aggregate = aggregate(engine, &asked, &summaries.into())?;
                Ok(json!({ "digest": result_digest, "rng": state, "summary": of(&summary), "agg": of(&aggregate), "aggRng": agg_state }))
            }
            Run::TrialBatch(spec) => {
                let mut whole = |n: u32| -> Result<(String, u32), String> {
                    let mut state = seed;
                    let summaries = engine.reply(batch(spec, n), &mut state)?["simResults"].take();
                    Ok((of(&json!({ "aggregate": aggregate(engine, spec, &summaries)?, "summaries": summaries })), state))
                };
                let ((one, state), (three, agg_state)) = (whole(1)?, whole(3)?);
                Ok(json!({ "digest": one, "rng": state, "agg": three, "aggRng": agg_state }))
            }
        }
    }
}

fn batch(spec: &Value, iterations: u32) -> Value {
    let mut asked = spec.clone();
    asked["iterations"] = iterations.into();
    asked
}

fn aggregate(engine: &mut Engine, trial: &Value, summaries: &Value) -> Result<Value, String> {
    engine.call("trial.aggregateTrialResults", json!({ "summaries": summaries, "opts": { "startTier": trial["guildTrial"]["startTier"] } }))
}

// ---- commands

/// Why a command ends with an exit code other than its verdict: the code, and what to say.
type Stop = (i32, String);

fn failed(message: String) -> Stop {
    (1, message)
}

/// Opens an engine by its name.
type Open<'a> = &'a dyn Fn(&str) -> Option<Result<Engine, String>>;

fn engine(open: Open, name: &str) -> Result<Engine, Stop> {
    open(name).ok_or_else(|| (2, format!("unknown engine \"{name}\" (known: native, wasm)")))?.map_err(failed)
}

/// The cases --only names, or all.
fn selected(args: &[String], seeds: f64) -> Result<Vec<Case>, Stop> {
    let mut cases = all(seeds).map_err(failed)?;
    if let Some(only) = only(args) {
        let unknown: Vec<&str> = only.iter().filter(|id| !cases.iter().any(|c| c.id == **id)).copied().collect();
        if !unknown.is_empty() {
            return Err((2, format!("unknown case id(s): {}", unknown.join(", "))));
        }
        cases.retain(|c| only.contains(&c.id.as_str()));
    }
    Ok(cases)
}

fn only(args: &[String]) -> Option<Vec<&str>> {
    let mut seen = HashSet::new();
    arg(args, "only").filter(|only| !only.is_empty()).map(|only| only.split(',').filter(|id| seen.insert(*id)).collect())
}

/// At least one: a check of no runs would pass, and a freeze of none would match anything.
fn seeds(args: &[String]) -> Result<f64, Stop> {
    let asked = arg(args, "seeds").map_or(4.0, js::string_to_number);
    if asked >= 1.0 { Ok(asked) } else { Err((2, format!("--seeds must be at least 1 (got \"{}\")", js::num_str(asked)))) }
}

fn read_goldens(file: &Path) -> Result<Value, Stop> {
    if file.exists() { read_json(file).map_err(failed) } else { Ok(json!({})) }
}

/// One case per line, in the order of the ids: a new freeze differs in the cases it changed.
fn goldens_text(goldens: &Value) -> String {
    let mut lines: Vec<_> = goldens.as_object().into_iter().flatten().map(|(id, by_seed)| (id, format!("  {}: {}", Value::from(id.as_str()), stringify(by_seed)))).collect();
    lines.sort();
    format!("{{\n{}\n}}\n", lines.into_iter().map(|(_, line)| line).collect::<Vec<_>>().join(",\n"))
}

fn freeze(open: Open, args: &[String], file: &Path, out: &mut dyn Write) -> Result<i32, Stop> {
    let name = arg(args, "engine").unwrap_or("wasm");
    let cases = selected(args, seeds(args)?)?;
    // --only updates those cases and keeps the rest; a full freeze rewrites the file, dropping retired cases.
    let mut goldens = if only(args).is_some() { read_goldens(file)? } else { json!({}) };
    let mut engine = engine(open, name)?;
    for case in &cases {
        let mut by_seed = Map::new();
        for seed in &case.seeds {
            by_seed.insert(seed.to_string(), case.observe(&mut engine, *seed).map_err(|e| failed(format!("{} seed={seed}: {e}", case.id)))?);
        }
        goldens[&case.id] = by_seed.into();
        say!(out, "  FROZE    {name} {} ({} seeds)", case.id, case.seeds.len());
    }
    std::fs::write(file, goldens_text(&goldens)).map_err(|e| failed(format!("{}: {e}", file.display())))?;
    say!(out, "\ntwin:freeze {name}: {} cases -> {}", cases.len(), file.display());
    Ok(0)
}

const FIELDS: [(&str, &str); 5] = [("digest", "result"), ("rng", "rng end state"), ("summary", "trial summary"), ("agg", "aggregate x3"), ("aggRng", "aggregate x3 rng end state")];

fn check(open: Open, args: &[String], file: &Path, out: &mut dyn Write) -> Result<i32, Stop> {
    let seeds = seeds(args)?;
    let engines = arg(args, "engines").unwrap_or("native");
    let (cases, goldens) = (selected(args, seeds)?, read_goldens(file)?);
    let (mut matched, mut bad) = (0, 0);
    for name in engines.split(',') {
        let mut engine = engine(open, name)?;
        for case in &cases {
            for seed in &case.seeds {
                let run = format!("{name} {} seed={seed}", case.id);
                let Some(want) = goldens.get(&case.id).and_then(|g| g.get(seed.to_string())) else {
                    say!(out, "  MISSING  {run}: no golden (npm run twin:freeze -- --only={} --seeds={})", case.id, js::num_str(seeds));
                    bad += 1;
                    continue;
                };
                let got = match case.observe(&mut engine, *seed) {
                    Ok(got) => got,
                    Err(e) => {
                        say!(out, "  ERROR    {run}: {e}");
                        bad += 1;
                        continue;
                    }
                };
                let text = |v: &Value, key: &str| start(&js::to_text(v.get(key)), 16);
                let problems: Vec<_> = FIELDS.iter().filter(|(key, _)| want.get(key) != got.get(key)).collect();
                if problems.is_empty() {
                    say!(out, "  MATCH    {run} {} rng={}", text(&got, "digest"), got["rng"]);
                    matched += 1;
                    continue;
                }
                bad += 1;
                say!(out, "  MISMATCH {run}");
                for (key, what) in problems {
                    say!(out, "           {what}: golden {} {name} {}", text(want, key), text(&got, key));
                }
            }
        }
    }
    say!(out, "\n{}", "=".repeat(60));
    say!(out, "twin:check {engines} vs golden: {matched} match, {bad} mismatch, 0 skipped");
    Ok(i32::from(bad > 0))
}

/// The records `[n, time, type, unit, rng, heap size, player HPs, enemy HPs | null, (heap)]` of the events from `from` to `to`.
fn traced(engine: &mut Engine, case: &Case, seed: u32, from: usize, to: f64, deep: bool) -> Result<Vec<Value>, Stop> {
    let mut asked = case.request(engine).map_err(failed)?;
    asked["trace"] = json!({ "from": from, "to": to as u64, "deep": deep });
    let mut reply = engine.reply(asked, &mut seed.clone()).map_err(failed)?;
    Ok(reply["trace"].as_array_mut().map(std::mem::take).unwrap_or_default())
}

fn trace(open: Open, args: &[String], out: &mut dyn Write) -> Result<i32, Stop> {
    let id = args.iter().find(|a| !a.starts_with("--") && *a != "trace").map_or("undefined", String::as_str);
    let cases = all(16.0).map_err(failed)?;
    let case = cases.iter().find(|c| c.id == id).ok_or_else(|| (2, format!("no traceable case \"{id}\"")))?;
    let asked = arg(args, "seed").map_or(f64::from(case.seeds[0]), js::string_to_number);
    let (seed, shown) = (js::to_u32(asked), js::num_str(asked));
    let limit = arg(args, "limit").map_or(300_000.0, js::string_to_number);
    let mut names = arg(args, "engines").unwrap_or("native,wasm").split(',');
    let (na, nb) = (names.next().unwrap_or(""), names.next().unwrap_or("undefined"));
    let (mut a, mut b) = (engine(open, na)?, engine(open, nb)?);
    let (ta, tb) = (traced(&mut a, case, seed, 0, limit, false)?, traced(&mut b, case, seed, 0, limit, false)?);
    let differ = |(x, y): (&Value, &Value)| x != y && stringify(x) != stringify(y);
    let k = match ta.iter().zip(&tb).position(differ) {
        Some(k) => k,
        None if ta.len() == tb.len() => {
            say!(out, "twin:trace {id} seed={shown}: {} events, no divergence ({na} vs {nb})", ta.len());
            return Ok(0);
        }
        None => ta.len().min(tb.len()),
    };
    let from = k.saturating_sub(20);
    let (da, db) = (traced(&mut a, case, seed, from, k as f64 + 1.0, true)?, traced(&mut b, case, seed, from, k as f64 + 1.0, true)?);
    say!(out, "twin:trace {id} seed={shown}: first divergence at event {k} ({na} {} events, {nb} {})", ta.len(), tb.len());
    let head = |all: &[Value], i: usize| all.get(i).and_then(Value::as_array).map_or("undefined".into(), |record| stringify(&record[..record.len().min(8)].into()));
    for i in 0..da.len().max(db.len()) {
        let (x, y) = (head(&da, i), head(&db, i));
        say!(out, "{} {na} {x}", if x == y { ' ' } else { '>' });
        if x != y {
            say!(out, "> {nb} {y}");
        }
    }
    let heap = |all: &[Value]| all.last().and_then(|record| record.get(8)).map_or("undefined".into(), stringify);
    say!(out, "heap at {k}:\n  {na} {}\n  {nb} {}", heap(&da), heap(&db));
    Ok(1)
}

/// Every numeric literal in the data files, as written.
fn data_number_literals() -> Result<Vec<String>, String> {
    let (mut seen, mut literals) = (HashSet::new(), Vec::new());
    for file in json_files(Path::new(DATA_DIR)) {
        let text = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let mut i = 0;
        while i < text.len() {
            let from = i;
            i += 1;
            match text[from] {
                b'"' => {
                    while i < text.len() && text[i] != b'"' {
                        i += if text[i] == b'\\' { 2 } else { 1 };
                    }
                    i += 1;
                }
                b'-' | b'0'..=b'9' => {
                    i += text[i..].iter().take_while(|c| matches!(c, b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')).count();
                    let literal = String::from_utf8_lossy(&text[from..i]).into_owned();
                    if seen.insert(literal.clone()) {
                        literals.push(literal);
                    }
                }
                _ => {}
            }
        }
    }
    Ok(literals)
}

fn selftest(open: Open, v8: &mut Engine, args: &[String], out: &mut dyn Write) -> Result<i32, Stop> {
    let mut engine = engine(open, arg(args, "engine").unwrap_or("native"))?;
    let mut jitter = Mulberry32::new(99);
    let xs: Vec<f64> = (0..100_000).map(|i| 10.0 + f64::from(i) * 0.05 + jitter.next_f64() * 0.05).collect();
    let literals = data_number_literals().map_err(failed)?;
    let asked = json!({ "seed": 12345, "draws": 1000, "pow": xs, "numbers": literals });
    let want = v8.ask(&format!("{{\"expect\":{asked}}}")).map_err(failed)?;
    let got = engine.ask(&format!("{{\"selftest\":{asked}}}")).map_err(failed)?;
    let bits = |v: &Value, key: &str, i: usize| v[key].get(i).filter(|x| !x.is_null()).and_then(api::number).map(f64::to_bits);
    let same = |key: &str, n: usize| (0..n).filter(|i| bits(&want, key, *i).is_some_and(|w| bits(&got, key, *i) == Some(w))).count();
    let counts = [("rng", 1000), ("pow", xs.len()), ("numbers", literals.len())].map(|(key, n)| (key, same(key, n), n));
    say!(out, "{}", counts.map(|(key, ok, n)| format!("{key} {ok}/{n}")).join("  "));
    Ok(i32::from(counts.iter().any(|(_, ok, n)| ok != n)))
}

pub fn run(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let done = match args.iter().find(|a| !a.starts_with("--")).map(String::as_str) {
        Some("selftest") => selftest(&Engine::served, &mut Engine::v8(), args, out),
        Some("check") => check(&Engine::served, args, &golden_file(), out),
        Some("freeze") => freeze(&Engine::served, args, &golden_file(), out),
        Some("trace") => trace(&Engine::served, args, out),
        other => {
            say!(out, "Usage:");
            say!(out, "  npm run twin:check -- selftest [--engine=native|wasm]");
            say!(out, "  npm run twin:check -- check [--only=a,b] [--seeds=N] [--engines=native,wasm]");
            say!(out, "  npm run twin:freeze -- [--only=a,b] [--seeds=N] [--engine=native|wasm]");
            say!(out, "  npm run twin:trace -- <caseId> [--seed=N] [--limit=300000] [--engines=native,wasm]");
            return if other.is_some() { 2 } else { 0 };
        }
    };
    done.unwrap_or_else(|(code, message)| {
        say!(err, "twin: {message}");
        code
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(all: &[&str]) -> Vec<String> {
        all.iter().map(|a| a.to_string()).collect()
    }

    /// The engine linked in: the processes are twin:check's own to test.
    fn native(name: &str) -> Option<Result<Engine, String>> {
        (name == "native").then(Engine::native)
    }

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("csim-twin-{}-{name}.json", std::process::id()))
    }

    // One case of each kind of run.
    const KINDS: &str = "--only=bare-solo,floor-solo,trial-badger-3,twin-run-mode,twin-trial-jellyfish";

    fn checked(name: &str, more: &[&str], change: impl FnOnce(&mut Value)) -> (Result<i32, Stop>, String) {
        let (file, mut out) = (temp(name), Vec::new());
        let mut goldens = read_json(&golden_file()).unwrap();
        change(&mut goldens);
        std::fs::write(&file, goldens.to_string()).unwrap();
        let code = check(&native, &args(&[&["check", "--seeds=1"], more].concat()), &file, &mut out);
        std::fs::remove_file(file).unwrap();
        (code, String::from_utf8(out).unwrap())
    }

    #[test]
    fn the_check_bites_on_every_field() {
        let (code, report) = checked("ok", &[KINDS], |_| ());
        assert_eq!(code, Ok(0), "{report}");
        assert!(report.ends_with("twin:check native vs golden: 5 match, 0 mismatch, 0 skipped\n"), "{report}");
        for (key, what) in FIELDS {
            let (code, report) = checked(key, &["--only=trial-badger-3"], |goldens| {
                let record = goldens["trial-badger-3"].as_object_mut().unwrap().values_mut().next().unwrap();
                record[key] = if key.ends_with("ng") { 1.into() } else { "0".repeat(64).into() };
            });
            assert_eq!(code, Ok(1));
            assert!(report.contains(&format!("           {what}: golden ")) && report.contains("0 match, 1 mismatch"), "{report}");
        }
    }

    #[test]
    fn a_missing_golden_an_unknown_case_and_an_unknown_engine_fail() {
        let (code, report) = checked("missing", &["--only=floor-solo"], |goldens| goldens["floor-solo"] = json!({}));
        assert_eq!(code, Ok(1));
        assert!(report.contains(": no golden (npm run twin:freeze -- --only=floor-solo --seeds=1)"), "{report}");
        assert_eq!(checked("case", &["--only=floor-solo,nope,no"], |_| ()).0, Err((2, "unknown case id(s): nope, no".into())));
        assert_eq!(checked("engine", &["--only=floor-solo", "--engines=js"], |_| ()).0, Err((2, "unknown engine \"js\" (known: native, wasm)".into())));
    }

    #[test]
    fn no_seeds_is_refused() {
        for asked in ["--seeds=0", "--seeds=0.5", "--seeds=x"] {
            let (args, file) = (args(&[asked, "--only=melee-solo"]), temp("no-seeds"));
            assert_eq!(check(&native, &args, &golden_file(), &mut Vec::new()).unwrap_err().0, 2);
            assert_eq!(freeze(&native, &args, &file, &mut Vec::new()).unwrap_err().0, 2);
            assert!(!file.exists());
        }
    }

    // freeze writes the committed file, byte for byte, and with --only leaves the other cases alone.
    #[test]
    fn a_freeze_changes_the_cases_it_names() {
        let (file, committed) = (temp("freeze"), std::fs::read_to_string(golden_file()).unwrap());
        std::fs::write(&file, &committed).unwrap();
        let frozen = |more: &str| {
            assert_eq!(freeze(&native, &args(&["freeze", "--engine=native", KINDS, more]), &file, &mut Vec::new()), Ok(0));
            std::fs::read_to_string(&file).unwrap()
        };
        assert!(frozen("--seeds=4") == committed);
        assert!(frozen("--seeds=1").lines().zip(committed.lines()).filter(|(a, b)| a != b).count() == 4, "bare-solo has one seed");
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn the_goldens_are_of_these_cases_and_seeds() {
        let goldens = read_json(&golden_file()).unwrap();
        let mut cases = all(4.0).unwrap();
        cases.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(goldens.as_object().unwrap().keys().collect::<Vec<_>>(), cases.iter().map(|c| &c.id).collect::<Vec<_>>());
        for case in cases {
            let mut seeds = case.seeds.clone();
            seeds.sort();
            assert_eq!(goldens[&case.id].as_object().unwrap().keys().cloned().collect::<Vec<_>>(), seeds.iter().map(u32::to_string).collect::<Vec<_>>(), "{}", case.id);
        }
    }

    #[test]
    fn a_trace_says_whether_two_engines_part() {
        let both = |_: &str| Some(Engine::native());
        let mut out = Vec::new();
        assert_eq!(trace(&both, &args(&["trace", "bare-solo", "--limit=100", "--seed=-1"]), &mut out), Ok(0));
        assert_eq!(String::from_utf8(out).unwrap(), "twin:trace bare-solo seed=-1: 100 events, no divergence (native vs wasm)\n");
        assert_eq!(trace(&both, &args(&["trace", "nope"]), &mut Vec::new()), Err((2, "no traceable case \"nope\"".into())));
    }
}
