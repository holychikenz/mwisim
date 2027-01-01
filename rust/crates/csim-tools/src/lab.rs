//! lab:check and lab:record: the simulator against the live game, for the stats of a labyrinth's monster and player.
//!
//! A fixture (fixtures/lab/*.json; its README has the schema) holds the EXPECTED game numbers and the inputs to compute the simulator's.
//! The MWIX userscript records them through cow-server. `record` seeds `expected` from the simulator (source "sim-baseline"); replace those
//! numbers with the values you read in-game and set source to "game".

use crate::digest::{plain, pretty};
use crate::engine::{base_name, json_files, read_json, root, Engine};
use csim_twin::{api, js};
use serde_json::{json, Map, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    root().join("fixtures/lab")
}

const TOLERANCE: [(&str, f64); 2] = [("abs", 0.5), ("rel", 0.005)];

struct Row {
    stat: String,
    expected: String,
    sim: String,
    delta: String,
    ok: bool,
}

/// A number to four places; anything else as it is.
fn shown(x: f64) -> String {
    js::num_str(if x.fract() == 0.0 { x } else { js::string_to_number(&js::to_fixed(x, 4)) })
}

/// What an hrid ends in.
fn last(hrid: &Value) -> String {
    js::to_text(Some(hrid)).rsplit('/').next().unwrap_or("").into()
}

/// The recorded stats against the computed ones; answers how many drifted.
fn diff_stats(expected: &Value, derived: &Value, tolerance: [f64; 2], rows: &mut Vec<Row>) -> usize {
    let mut drift = 0;
    for (stat, want) in api::entries(Some(expected)).into_iter().filter(|(k, _)| *k != "abilities") {
        let got = derived.get(stat).filter(|v| *v != "@undefined");
        // The engine spells NaN and the infinities; a file has plain numbers only.
        let numbers = (want.as_f64(), got.filter(|v| !v.is_null()).and_then(api::number));
        let ok = match numbers {
            (Some(want), Some(got)) => (got - want).abs() <= js::max(tolerance[0], tolerance[1] * want.abs()),
            (None, None) => got == Some(want) && !want.is_object() && !want.is_array(),
            _ => false,
        };
        drift += usize::from(!ok);
        let text = |v: &Value, n: Option<f64>| n.map_or_else(|| js::to_text(Some(v)), shown);
        rows.push(Row {
            stat: stat.clone(),
            expected: text(want, numbers.0),
            sim: got.map_or("(absent)".into(), |got| text(got, numbers.1)),
            delta: if let (Some(want), Some(got)) = numbers { shown(js::string_to_number(&js::to_fixed(got - want, 4))) } else { String::new() },
            ok,
        });
    }
    drift
}

fn diff_abilities(expected: &Value, got: &Value, rows: &mut Vec<Row>) -> usize {
    let mut drift = 0;
    for ability in expected.as_array().into_iter().flatten() {
        let level = api::given(ability.get("level"));
        let found = got.as_array().into_iter().flatten().rev().find(|g| g.get("hrid") == ability.get("hrid"));
        let ok = found.is_some_and(|g| level.is_none_or(|l| l.is_number() && l.as_f64() == g["level"].as_f64()));
        drift += usize::from(!ok);
        rows.push(Row {
            stat: format!("ability {}", last(&ability["hrid"])),
            expected: format!("lv{}", level.map_or("?".into(), |l| js::to_text(Some(l)))),
            sim: found.map_or("(absent)".into(), |g| format!("lv{}", js::to_text(g.get("level")))),
            delta: String::new(),
            ok,
        });
    }
    drift
}

fn print_table(rows: &[Row], out: &mut dyn Write) {
    let mut line = |stat: &str, expected: &str, sim: &str, delta: &str, status: &str| {
        say!(out, "  {stat:<26}{expected:<14}{sim:<12}{delta:<10}{status}");
    };
    line("stat", "game/expected", "sim", "Δ", "status");
    for r in rows {
        line(&r.stat, &r.expected, &r.sim, &r.delta, if r.ok { "ok" } else { "✗ DRIFT" });
    }
}

// ---- commands

/// The first `|| fallback` of the two that is there.
fn or<'a>(v: &'a Value, fallback: &'a Value) -> &'a Value {
    if api::truthy(Some(v)) { v } else { fallback }
}

fn lab_engine(mut engine: Engine) -> Result<Engine, String> {
    engine.load_catalog(&["abilityDetailMap", "labyrinthCrateDetailMap"])?;
    Ok(engine)
}

fn monster_stats(engine: &mut Engine, hrid: &Value, room_level: Value) -> Result<Value, String> {
    engine.call("labStats.computeLabMonsterStats", json!({ "monsterHrid": hrid, "roomLevel": room_level }))
}

fn check(open: impl FnOnce() -> Result<Engine, String>, target: Option<&String>, max_drift: Option<f64>, out: &mut dyn Write) -> Result<i32, String> {
    let from = target.map_or_else(fixtures, PathBuf::from);
    let files = if from.is_file() { vec![from.clone()] } else { json_files(&from) };
    if files.is_empty() {
        say!(out, "No fixtures found in {}.", from.display());
        say!(out, "Create one with:  npm run lab:record -- /monsters/<name> <roomLevel>");
        return Ok(0);
    }
    let mut engine = lab_engine(open()?)?;
    let (mut total, mut baselines) = (0, 0);
    for file in &files {
        let drift = check_file(&mut engine, file, &mut baselines, out).map_err(|e| format!("{}: {e}", base_name(file)))?;
        total += drift;
    }

    say!(out, "\n{}", "=".repeat(60));
    say!(out, "Checked {} fixture(s); {total} drift(s).", files.len());
    if baselines > 0 {
        say!(out, "Note: {baselines} fixture(s) still hold sim-baseline expectations — paste real game numbers and set \"source\":\"game\" to make them true parity checks.");
    }
    // --max-drift=N is a RATCHET, not a mute. The count is still computed, still printed in full above, and still reported here; N only decides
    // the exit code. It exists so CI can gate on "no NEW sim-vs-game drift" while the ones that are there are worked through, instead of the
    // choice being between a permanently red pipeline and no parity check at all.
    //
    // Lower N as drifts are fixed. Raising it to accommodate a new drift is the same act as re-recording a fixture to make a failing change pass.
    if let Some(max) = max_drift {
        let (count, max_text) = (total as f64, js::num_str(max));
        if count <= max {
            let spare = if count < max { format!("  {} fewer than allowed — lower the ratchet.", js::num_str(max - count)) } else { String::new() };
            say!(out, "Within the --max-drift={max_text} ratchet ({total} ≤ {max_text}).{spare}");
            return Ok(0);
        }
        say!(out, "ABOVE the --max-drift={max_text} ratchet: {total} drift(s).");
        return Ok(1);
    }
    Ok(i32::from(total > 0))
}

fn check_file(engine: &mut Engine, file: &Path, baselines: &mut usize, out: &mut dyn Write) -> Result<usize, String> {
    let fixture = read_json(file)?;
    let (monster, player, expected) = (&fixture["monster"], &fixture["player"], &fixture["expected"]);
    let tolerance = TOLERANCE.map(|(key, default)| fixture["tolerance"].get(key).map_or(default, |v| api::to_number(Some(v))));
    let baseline = expected["source"] != "game";
    *baselines += usize::from(baseline);
    let there = |v: &Value| api::truthy(Some(v));
    let (mut rows, mut drift, mut mismatch) = (Vec::new(), 0, None);

    if there(monster) && there(&expected["monster"]) {
        let got = monster_stats(engine, &monster["hrid"], monster["roomLevel"].clone())?;
        drift += diff_stats(&expected["monster"], &got["derived"], tolerance, &mut rows);
        drift += diff_abilities(&expected["monster"]["abilities"], &got["abilities"], &mut rows);
    }
    if there(player) && there(&player["dto"]) && there(&expected["player"]) {
        let options = json!({ "crates": or(&player["crates"], &json!([])), "labUpgrades": or(&player["labUpgrades"], &json!({})) });
        let got = engine.call("labStats.computeLabPlayerStats", json!({ "dto": player["dto"], "options": options }))?;
        drift += diff_stats(&expected["player"], &got["derived"], tolerance, &mut rows);

        // Loadout-consistency guard: the recorded game sheet and the DTO are captured from independent sources. If their combat styles differ,
        // the fixture was recorded with a mismatched loadout (a ranged sheet against a flail DTO, say) and the drift is spurious, not a sim bug.
        let sheet = &fixture["_gameRaw"]["playerCombatDetails"]["combatStats"];
        let (game, sim) = (or(&sheet["combatStyleHrids"][0], &sheet["combatStyleHrid"]), &got["combatStyleHrid"]);
        if there(game) && there(sim) && game != sim {
            mismatch = Some((last(sim), last(game)));
        }
    }

    let name = base_name(file);
    let tag = if baseline { " [sim-baseline — replace expected with game values]" } else { "" };
    say!(out, "\n■ {}  ({name}){tag}", js::to_text(Some(or(&fixture["label"], &json!(name)))));
    if rows.is_empty() {
        say!(out, "  (nothing to compare — fixture has no expected stats)");
    } else {
        print_table(&rows, out);
    }
    if let Some((sim, game)) = mismatch {
        say!(out, "  ⚠ LOADOUT MISMATCH — sim fights {sim}, game recorded {game}. The DTO and recorded sheet used different loadouts; this drift is spurious. Re-record with the room's loadout assigned (the recorder now refuses such captures).");
    }
    if drift > 0 {
        say!(out, "  → {drift} stat(s) DRIFTED");
    }
    Ok(drift)
}

fn record(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, String> {
    let words: Vec<&String> = args.iter().filter(|a| *a != "--force").collect();
    let (Some(hrid), Some(level)) = (words.first().filter(|w| !w.is_empty()), words.get(1).filter(|w| !w.is_empty())) else {
        say!(err, "Usage: npm run lab:record -- /monsters/<name> <roomLevel> [label]");
        return Ok(2);
    };
    let room_level = js::string_to_number(level);
    let mut got = monster_stats(&mut lab_engine(Engine::from_env()?)?, &json!(hrid), api::num(room_level))?;
    let (slug, room) = (last(&json!(hrid)), js::num_str(room_level));
    let label = words[2..].iter().map(|w| w.as_str()).collect::<Vec<_>>().join(" ");
    let mut stats = got["derived"].as_object().cloned().unwrap_or_default();
    stats.insert("abilities".into(), got["abilities"].take());
    let fixture = json!({
        "label": if label.is_empty() { format!("{slug} — room {room}") } else { label },
        "monster": { "hrid": hrid, "roomLevel": api::num(room_level) },
        "player": null,
        "tolerance": TOLERANCE.iter().map(|(k, v)| (k.to_string(), json!(v))).collect::<Map<_, _>>(),
        "expected": { "source": "sim-baseline", "monster": stats, "player": null },
    });

    let path = fixtures().join(format!("{slug}.room{room}.json"));
    std::fs::create_dir_all(fixtures()).map_err(|e| e.to_string())?;
    if path.exists() && !args.iter().any(|a| a == "--force") {
        say!(err, "Refusing to overwrite {} (pass --force to replace).", path.display());
        return Ok(2);
    }
    std::fs::write(&path, pretty(&plain(&fixture)) + "\n").map_err(|e| format!("{}: {e}", path.display()))?;
    say!(out, "Wrote {}", path.display());
    say!(out, "Now replace expected.monster with the values you read in-game, and set expected.source to \"game\".");
    Ok(0)
}

pub fn run(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let done = match args.first().map(String::as_str) {
        Some("check") => {
            let flag = args[1..].iter().find(|a| a.starts_with("--max-drift="));
            let max = flag.map(|a| js::string_to_number(&a["--max-drift=".len()..]));
            if let (Some(flag), Some(max)) = (flag, max) {
                if !(max.fract() == 0.0 && max >= 0.0) {
                    say!(err, "lab:check: --max-drift must be a non-negative integer (got \"{flag}\")");
                    return 2;
                }
            }
            check(Engine::from_env, args[1..].iter().find(|a| !a.starts_with("--")), max, out)
        }
        Some("record") => record(&args[1..], out, err),
        other => {
            say!(out, "Usage:");
            say!(out, "  npm run lab:check                    # diff fixtures vs simulator");
            say!(out, "  npm run lab:check -- --max-drift=N   # exit 0 while drift count <= N (a ratchet)");
            say!(out, "  npm run lab:record -- /monsters/<name> <roomLevel> [label]");
            return if other.is_some() { 2 } else { 0 };
        }
    };
    done.unwrap_or_else(|message| {
        say!(err, "lab: {message}");
        1
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drifts(expected: Value, derived: Value) -> (usize, Vec<String>) {
        let mut rows = Vec::new();
        let drift = diff_stats(&expected, &derived, [0.5, 0.005], &mut rows);
        (drift, rows.iter().map(|r| format!("{}|{}|{}|{}|{}", r.stat, r.expected, r.sim, r.delta, r.ok)).collect())
    }

    #[test]
    fn a_stat_passes_within_half_a_point_or_half_a_percent() {
        for (want, got, ok) in [(10.0, 10.5, true), (10.0, 10.6, false), (1000.0, 1005.0, true), (1000.0, 1005.1, false), (-1000.0, -1005.0, true)] {
            assert_eq!(drifts(json!({ "a": want }), json!({ "a": got })).0, usize::from(!ok), "{want} {got}");
        }
    }

    #[test]
    fn what_is_missing_or_no_number_drifts() {
        assert_eq!(drifts(json!({ "a": 1, "b": "x", "c": 2, "d": 3, "abilities": [] }), json!({ "b": "x", "c": "@NaN", "d": "3" })),
            (3, vec!["a|1|(absent)||false".into(), "b|x|x||true".into(), "c|2|NaN|NaN|false".into(), "d|3|3||false".into()]));
        let mut rows = Vec::new();
        let (want, got) = (json!([{ "hrid": "/a/x", "level": 2 }, { "hrid": "/a/y", "level": 2 }, { "hrid": "/a/z" }, { "hrid": "/a/w" }]), json!([{ "hrid": "/a/x", "level": 2 }, { "hrid": "/a/y", "level": 3 }, { "hrid": "/a/z", "level": 9 }]));
        assert_eq!(diff_abilities(&want, &got, &mut rows), 2);
        assert_eq!(rows.iter().map(|r| r.ok).collect::<Vec<_>>(), [true, false, true, false]);
    }

    #[test]
    fn the_ratchet_holds_at_the_known_drifts() {
        let code = |max: Option<f64>| check(Engine::native, None, max, &mut Vec::new()).unwrap();
        assert_eq!((code(Some(23.0)), code(Some(22.0)), code(None)), (0, 1, 1));
    }

    #[test]
    fn a_bad_ratchet_is_refused() {
        for bad in ["--max-drift=-1", "--max-drift=x", "--max-drift=1.5", "--max-drift=Infinity"] {
            assert_eq!(run(&["check".into(), bad.into()], &mut Vec::new(), &mut Vec::new()), 2, "{bad}");
        }
    }
}
