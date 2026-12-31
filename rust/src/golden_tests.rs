//! fixtures/golden against `api::call`, natively. api/tests/goldenWasm.test.mjs does the same on wasm, bit for bit.

use crate::api::{self, Session};
use crate::catalog::Catalog;
use crate::optimizer::exec::{Event, JobResult, Search};
use crate::optimizer::tools;
use crate::test_support::{catalog, data, read};
use serde_json::{json, Value};

/// std's exp, log and sin differ from V8's in the last bits; only what comes from them gets a tolerance.
fn tolerance(name: &str, field: &str) -> f64 {
    const FROM_LOGS: [&str; 5] = ["tCritical", "marginOfError", "confidence", "perLevelMargin", "marginPct"];
    if name.starts_with("math.") {
        1e-14
    } else if field == "pValue" || FROM_LOGS.iter().any(|f| field.starts_with(f)) {
        1e-12
    } else {
        0.0
    }
}

/// The field a bare number is, elsewhere, a value of: these calls answer a comparison's `pValue` and `tCritical` themselves.
fn bare(name: &str) -> &'static str {
    match name {
        "stats.incompleteBeta" | "stats.studentTTwoSidedP" => "pValue",
        "stats.studentTCritical" => "tCritical",
        _ => "",
    }
}

/// The path of the first difference, key order included.
fn differs(name: &str, field: &str, got: &Value, want: &Value) -> Option<String> {
    match (got, want) {
        (Value::Object(g), Value::Object(w)) => {
            if !g.keys().eq(w.keys()) {
                return Some(format!("keys {:?}, want {:?}", g.keys().collect::<Vec<_>>(), w.keys().collect::<Vec<_>>()));
            }
            g.iter().zip(w.values()).find_map(|((k, g), w)| differs(name, k, g, w).map(|d| format!(".{k}{d}")))
        }
        (Value::Array(g), Value::Array(w)) if g.len() == w.len() => g.iter().zip(w).enumerate().find_map(|(i, (g, w))| differs(name, field, g, w).map(|d| format!("[{i}]{d}"))),
        (Value::Number(_), Value::Number(_)) | (Value::Number(_), Value::String(_)) => {
            let (g, w) = (got.as_f64()?, api::number(want).unwrap_or(f64::NAN));
            let scale = if name.starts_with("math.") { w.abs().max(1.0) } else { w.abs() };
            (g.to_bits() != w.to_bits() && !((g - w).abs() <= tolerance(name, field) * scale)).then(|| format!(": {g:?}, want {w:?}"))
        }
        _ => (got != want).then(|| format!(": {got}, want {want}")),
    }
}

/// A recorded call as api.rs takes it: the maze goldens give each room's seconds as a line up to a limit, not level by level.
fn expand(mut args: Value) -> Value {
    if let Some(Value::Object(table)) = args.get_mut("table").map(Value::take) {
        let seconds = |room: &Value| -> Value {
            let of = |key: &str| room[key].as_f64().unwrap();
            (0..=500).map(f64::from).map(|level| api::num(if level <= of("limit") { of("base") + of("slope") * level } else { f64::INFINITY })).collect()
        };
        args["tables"] = table.iter().map(|(room, line)| (room.clone(), seconds(line))).collect::<serde_json::Map<_, _>>().into();
    }
    args
}

/// The engine writes a histogram's keys as it met them; JSON.parse puts integer keys first.
fn as_js_reads(v: &Value) -> Value {
    match v {
        Value::Object(_) => api::entries(Some(v)).into_iter().map(|(k, v)| (k.clone(), as_js_reads(v))).collect(),
        Value::Array(all) => all.iter().map(as_js_reads).collect(),
        _ => v.clone(),
    }
}

/// api/lib/simulator.js runSimulation on a seeded stream: its limits, then the engine.
fn run_simulation(session: &mut Session, args: &Value) -> Value {
    let options = &args["options"];
    let mut ask = |name: &str, args: &Value| -> Value { serde_json::from_str(&api::call(None, session, &json!({ "fn": name, "args": args }).to_string())).unwrap() };
    let limits = ask("dungeon.runLimits", options);
    if limits["ok"] == false {
        return limits;
    }
    let mut buffs = ask("buffs.buildCommunityBuffs", options)["value"].take();
    buffs.as_array_mut().unwrap().extend(options["guildBuffs"].as_array().into_iter().flatten().cloned());
    let mut request = json!({ "kind": "zone", "players": options["players"], "partyBuffs": buffs, "zone": options["zone"], "rngState": args["seed"] });
    request.as_object_mut().unwrap().extend(limits["value"].as_object().unwrap().clone());
    let reply: Value = serde_json::from_str(&crate::run(data(), &request.to_string(), None)).unwrap();
    json!({ "value": as_js_reads(&reply["simResult"]) })
}

/// api/lib/simulator.js runGuildTrialSimulation on a seeded stream. It refuses a count below 1 itself.
fn run_guild_trial(session: &mut Session, args: &Value) -> Option<Value> {
    let options = &args["options"];
    options["iterations"].as_u64().filter(|n| *n > 0)?;
    let mut ask = |name: &str, args: &Value| -> Value { serde_json::from_str::<Value>(&api::call(None, session, &json!({ "fn": name, "args": args }).to_string())).unwrap()["value"].take() };
    let mut trial = json!({ "trialHrid": options["trialHrid"], "participantCount": options.get("participantCount").cloned().unwrap_or_else(|| json!(options["players"].as_array().unwrap().len())) });
    trial.as_object_mut().unwrap().extend(options.get("startTier").map(|tier| ("startTier".to_string(), tier.clone())));
    let request = json!({ "kind": "trial", "players": options["players"], "partyBuffs": ask("buffs.buildCommunityBuffs", options), "guildTrial": trial,
        "iterations": options["iterations"], "attackDetail": "summary", "reply": "summaries", "rngState": args["seed"] });
    let mut reply: Value = serde_json::from_str(&crate::run(data(), &request.to_string(), None)).unwrap();
    if reply["ok"] == false {
        return Some(reply);
    }
    let summaries = reply["simResults"].take();
    let mut opts = options.get("aggregateOptions").cloned().unwrap_or_else(|| json!({}));
    opts["startTier"] = options["startTier"].clone();
    Some(json!({ "value": { "aggregate": ask("trial.aggregateTrialResults", &json!({ "summaries": summaries, "opts": opts })), "summaries": summaries } }))
}

/// api/lib/unitDetails.js checkPlayerDto, which takes any hrid.
fn check_player(dto: &Value) -> Value {
    let mut dto = dto.clone();
    if let Some(dto) = dto.as_object_mut() {
        let hrid = crate::js::to_text(dto.get("hrid"));
        dto.insert("hrid".into(), hrid.into());
    }
    let reply: Value = serde_json::from_str(&crate::run(data(), &json!({ "kind": "player_details", "players": [dto], "bare": true }).to_string(), None)).unwrap();
    let unit = &reply["units"][0];
    json!({ "value": if unit["ok"] == true { json!({ "ok": true }) } else { json!({ "ok": false, "error": unit["error"] }) } })
}

/// A tool's two answers to one body.
fn plan_and_preview(args: &Value) -> Value {
    let path = args["path"].as_str().unwrap();
    let preview = tools::preview(Some(data()), catalog(), path, &args["body"], &args["poolSize"]);
    let plan = match tools::plan(Some(data()), catalog(), path, &args["body"]) {
        Ok(planned) => json!({ "start": planned.start }),
        Err(refused) => json!({ "status": refused.status, "json": refused.json }),
    };
    json!({ "value": { "preview": { "status": preview.status, "json": preview.json }, "plan": plan } })
}

/// What tools/golden/pending.json calls a line: its file, then its function, a tool's path, or the module of its constants. An entry there
/// is the beginning of the lines that are not ported.
fn line_name(file: &str, line: &Value) -> String {
    let (name, args) = (line["fn"].as_str().unwrap_or(""), &line["args"]);
    match name {
        "constants" => format!("{file} constants {}", args["module"].as_str().unwrap()),
        "optimizer.plan" => format!("{file} {}", args["path"].as_str().unwrap()),
        _ => format!("{file} {name}"),
    }
}

#[test]
fn every_ported_golden() {
    let pending: Vec<String> = serde_json::from_str(&read("tools/golden/pending.json")).unwrap();
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../fixtures/golden");
    let mut files: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    files.retain(|f| f.ends_with(".jsonl")); // builds.json is input, tool-*.json are whole runs
    assert!(!files.is_empty());
    let mut session = Session::new(Catalog::from_dir(crate::DATA_DIR).unwrap());
    let mut wrong = Vec::new();
    for file in files {
        for (i, line) in read(&format!("fixtures/golden/{file}")).lines().enumerate() {
            let want: Value = serde_json::from_str(line).unwrap();
            if pending.iter().any(|p| line_name(&file, &want).starts_with(p)) {
                continue;
            }
            let name = want["fn"].as_str().unwrap();
            let reply = if name == "dungeon.runSimulation" {
                run_simulation(&mut session, &want["args"])
            } else if name == "trial.runGuildTrialSimulation" {
                let Some(reply) = run_guild_trial(&mut session, &want["args"]) else { continue };
                reply
            } else if name == "pool.clampPoolSize" {
                continue; // it stays JavaScript (ui/src/workers/poolCore.js)
            } else if name == "cli" {
                continue; // rust/crates/csim-tools/src/cli.rs
            } else if name == "unitDetails.checkPlayerDto" {
                check_player(&want["args"]["dto"])
            } else if name == "optimizer.plan" {
                plan_and_preview(&want["args"])
            } else {
                serde_json::from_str(&api::call(Some(data()), &mut session, &json!({ "fn": name, "args": expand(want["args"].clone()) }).to_string())).unwrap()
            };
            let bad = match want.get("error") {
                None => reply.get("value").map_or(Some(format!(": {reply}")), |got| differs(name, bare(name), got, &want["value"])),
                Some(_) => ["error", "errorKind", "status", "extra"].iter().find_map(|k| (reply.get(k) != want.get(k)).then(|| format!(": {reply}"))),
            };
            wrong.extend(bad.map(|d| format!("{file}:{} {name}{d}", i + 1)));
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong[..wrong.len().min(20)].join("\n"));
}

/// One recorded run of a tool, again: its first difference. Each batch must be the next one recorded, asked for after as many frames,
/// and it is answered with what was recorded, first in, first out.
///
/// lab-build looks for four builds side by side, and which of two went on first hung on how many promises JavaScript had to settle. So
/// there a batch or a frame out of its place must be the next one of its own build, asked for after as many frames of that build. A build
/// takes nothing from another, so the result is the same.
fn replay(path: &str, dtos: &[Value], run: &Value) -> Option<String> {
    let planned = tools::plan(Some(data()), catalog(), path, &run["body"]).unwrap_or_else(|refused| panic!("refused: {}", refused.json));
    if let Some(d) = differs("", "", &planned.start, &run["start"]) {
        return Some(format!("start{d}"));
    }
    let (batches, frames) = (run["batches"].as_array().unwrap(), run["frames"].as_array().unwrap());
    let mut search = Search::new(planned.evaluator, planned.run);
    // `sent` counts the start frame.
    let (mut asked, mut sent, mut answers) = (0, 1, std::collections::VecDeque::new());
    let side_by_side = path == "lab-build";
    let mut labels: Vec<String> = Vec::new();
    let mut taken = vec![false; batches.len()];
    let build = |id: Option<&str>| id.and_then(|id| id.split_once('|')).map(|(build, _)| build.to_string());
    let label = |frame: &Value| frame["label"].as_str().unwrap_or_default().to_string();
    // The frames that build `name` ("siren", "siren from floor 10") has among `all`.
    let of_build = |all: &[String], name: &str| all.iter().filter(|l| l.split(" · ").next() == Some(name)).cloned().collect::<Vec<_>>();
    let recorded_labels: Vec<String> = frames.iter().map(label).collect();
    loop {
        let step = search.step(answers.pop_front().into_iter().collect(), false).unwrap();
        for event in step.events {
            match event {
                Event::Progress(mut frame) => {
                    frame.as_object_mut().unwrap().shift_insert(0, "type".into(), "progress".into());
                    labels.push(label(&frame));
                    if let Some(d) = differs("", "", &frame, frames.get(sent - 1).unwrap_or(&Value::Null)) {
                        let name = labels[sent - 1].split(" · ").next().unwrap();
                        if !side_by_side || !of_build(&recorded_labels, name).starts_with(&of_build(&labels, name)) {
                            return Some(format!("frame {sent}{d}"));
                        }
                    }
                    sent += 1;
                }
                Event::Batch(number, jobs) => {
                    let own = build(jobs.first().map(|job| job.id.as_str()));
                    let at = if side_by_side { (0..batches.len()).find(|i| !taken[*i] && build(batches[*i]["jobs"][0]["id"].as_str()) == own) } else { Some(asked) };
                    let Some(batch) = at.and_then(|at| batches.get(at)) else { return Some(format!("batch {asked} is not in the recording")) };
                    let before = batch["after"].as_u64().unwrap() as usize;
                    let in_place = match &own {
                        Some(id) if side_by_side => {
                            let (monster, depth) = id.rsplit_once(':').unwrap();
                            let monster = monster.rsplit('/').next().unwrap().replace('_', " ");
                            let name = if depth == "0" { monster } else { format!("{monster} from floor {}", run["body"]["swapFloor"]) };
                            of_build(&labels, &name) == of_build(&recorded_labels[..before - 1], &name)
                        }
                        _ => before == sent || side_by_side,
                    };
                    if !in_place {
                        return Some(format!("batch {asked} after {sent} frames, want {before}"));
                    }
                    if let Some(at) = at {
                        taken[at] = true;
                    }
                    let recorded = batch["jobs"].as_array().unwrap();
                    for (i, job) in jobs.iter().enumerate() {
                        let mut want = recorded.get(i).cloned().unwrap_or_default();
                        let label = format!("batch {asked}, job {i} ({})", job.id);
                        if want.is_null() {
                            return Some(format!("{label} is not in the recording"));
                        }
                        let players = want["players"].take();
                        let got = search.evaluator().job_json(job);
                        // A room's common fields, then the job's own.
                        let mut room = run["common"].get("labyrinthConfig").cloned().unwrap_or_default();
                        if let (Some(room), Some(own)) = (room.as_object_mut(), want["labyrinthConfig"].as_object()) {
                            room.extend(own.clone());
                        }
                        let ids: Vec<Value> = players.as_array().unwrap().iter().map(|p| dtos[p.as_u64().unwrap() as usize].clone()).collect();
                        let common = |k: &str| run["common"][k].clone();
                        let want = [
                            ("id", want["id"].clone()), ("playersData", ids.into()), ("zoneConfig", common("zoneConfig")), ("labyrinthConfig", room), ("extraBuffs", common("extraBuffs")),
                            ("consumableCosts", common("consumableCosts")), ("dropCreditCosts", common("dropCreditCosts")), ("simulationTimeLimit", want["simulationTimeLimit"].clone()), ("seed", want["seed"].clone()),
                        ];
                        let bad = want.iter().find_map(|(k, want)| {
                            let mut got = got[k].clone();
                            if let (Value::Object(room), Some(want), "labyrinthConfig") = (&got, want.as_object(), *k) {
                                // Put together from two parts here, so the order of its keys is not compared.
                                let ordered = want.keys().filter_map(|k| Some((k.clone(), room.get(k)?.clone())));
                                got = ordered.chain(room.iter().filter(|(k, _)| !want.contains_key(*k)).map(|(k, v)| (k.clone(), v.clone()))).collect();
                            }
                            differs("", k, &got, want).map(|d| format!(".{k}{d}"))
                        });
                        if let Some(d) = bad {
                            return Some(format!("{label}{d}"));
                        }
                    }
                    if jobs.len() != recorded.len() {
                        return Some(format!("batch {asked} has {} jobs, want {}", jobs.len(), recorded.len()));
                    }
                    let results = batch["results"].as_array().unwrap().iter();
                    let result = |r: &Value| JobResult { id: r["id"].as_str().unwrap().into(), outcome: r.get("error").map_or_else(|| Ok(r["metrics"].clone()), |e| Err(e.as_str().unwrap().into())) };
                    answers.push_back((number, results.map(result).collect()));
                    asked += 1;
                }
            }
        }
        let Some(end) = step.finished else {
            if answers.is_empty() {
                return Some("it waits for a batch it did not ask for".into());
            }
            continue;
        };
        if (asked, sent) != (batches.len(), frames.len()) {
            return Some(format!("{asked} batches and {sent} frames, want {} and {}", batches.len(), frames.len()));
        }
        let last = match end {
            Ok(result) => return differs("", "", &result, &run["result"]).map(|d| format!("result{d}")),
            Err(failure) => json!({ "type": "error", "error": failure.message().0 }),
        };
        return differs("", "", &last, &frames[sent - 1]).map(|d| format!("last frame{d}"));
    }
}

#[test]
fn every_recorded_run_of_a_ported_tool() {
    let mut wrong = Vec::new();
    for tool in ["triggers", "equipment", "loadout", "abilities", "progress", "swaps", "lab-run", "lab-build"] {
        let path = if tool.starts_with("lab-") { tool.to_string() } else { format!("optimize-{tool}") };
        let recorded: Value = serde_json::from_str(&read(&format!("fixtures/golden/tool-{tool}.json"))).unwrap();
        for run in recorded["runs"].as_array().unwrap() {
            wrong.extend(replay(&path, recorded["dtos"].as_array().unwrap(), run).map(|d| format!("{tool}, {}: {d}", run["name"])));
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}
