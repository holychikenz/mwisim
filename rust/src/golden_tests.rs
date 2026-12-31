//! fixtures/golden against `api::call`, natively. api/tests/goldenWasm.test.mjs does the same on wasm, bit for bit.

use crate::api::{self, Session};
use crate::catalog::Catalog;
use crate::test_support::{data, read};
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
    let mut session = Session { catalog: Catalog::from_dir(crate::DATA_DIR).unwrap() };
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
