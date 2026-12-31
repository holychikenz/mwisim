//! sim:check and sim:record: bit-identical SimResult output across engine changes.
//!
//! The engine draws from one random stream, so two runs of the same input already differ, and "the numbers look similar" proves nothing about
//! a performance change. Started from a seed, a run is a pure function of (inputs, seed). A fixture therefore pins the EXACT SimResult, and any
//! drift in behaviour (a dropped stat, a stale buff index, a reordered heap scan) shows up as a diff rather than as noise.
//!
//! The three scenarios exercise the engine differently on purpose:
//!   bare-solo    no equipment at all: the equipment sum has nothing to sum
//!   geared-solo  full kit, consumables and abilities: sums and buff churn
//!   geared-party 5 players in a dungeon: the heap is deep and stat recomputes are the dominant cost
//!
//! RE-RECORDING is correct when the GAME DATA or a combat RULE changes; it is NOT correct as a way to make a failing optimisation pass. If
//! sim:check fails after a performance change, the change altered behaviour.

use crate::cli::levels;
use crate::digest::{canonical, digest, first_diffs, headline, pretty, stringify};
use crate::engine::{base_name, game_data, json_files, read_json, root, Engine};
use csim_twin::{api, js};
use serde_json::{json, Map, Value};
use std::io::Write;
use std::path::PathBuf;

fn fixtures() -> PathBuf {
    root().join("fixtures/sim")
}

// ---- scenarios

// Built from the shipped game data so the fixture request is reproducible, then FROZEN INTO the fixture file: a recorded fixture never
// re-derives its input.
const GEARED_KIT: [&str; 14] = [
    "/items/acrobatic_hood", "/items/master_attack_charm", "/items/expert_task_badge", "/items/anchorbound_plate_body", "/items/anchorbound_plate_legs",
    "/items/cursed_bow", "/items/bishops_codex", "/items/pathbreaker_boots", "/items/dodocamel_gauntlets", "/items/chimerical_quiver_refined",
    "/items/philosophers_earrings", "/items/philosophers_necklace", "/items/philosophers_ring", "/items/small_pouch",
];
const GEARED_ABILITIES: [&str; 5] = ["/abilities/aqua_arrow", "/abilities/berserk", "/abilities/cleave", "/abilities/crippling_slash", "/abilities/critical_aura"];

pub fn triggers_of(detail: &Value) -> Value {
    let keys = ["dependencyHrid", "conditionHrid", "comparatorHrid", "value"];
    let trigger = |t: &Value| keys.iter().filter_map(|k| Some((k.to_string(), t.get(k)?.clone()))).collect::<Map<_, _>>();
    detail["defaultCombatTriggers"].as_array().into_iter().flatten().map(|t| Value::from(trigger(t))).collect()
}

fn player(hrid: &str, level: f64, geared: bool) -> Result<Value, String> {
    let (mut equipment, mut food, mut drinks, mut abilities) = (Map::new(), Vec::new(), Vec::new(), Vec::new());
    if geared {
        let (items, known) = (game_data("itemDetailMap")?, game_data("abilityDetailMap")?);
        for hrid in GEARED_KIT {
            let slot = items[hrid]["equipmentDetail"]["type"].as_str().filter(|t| !t.is_empty()).ok_or_else(|| format!("Unknown or non-equippable item: {hrid}"))?;
            equipment.insert(slot.into(), json!({ "hrid": hrid, "enhancementLevel": 5 }));
        }
        abilities = GEARED_ABILITIES.iter().map(|h| json!({ "hrid": h, "level": 10, "triggers": triggers_of(&known[h]) })).collect();
        // Highest item level first, hrid as the tiebreak, so the choice never depends on the order of the file.
        let item_level = |i: &Value| api::number_or_zero(i.get("itemLevel"));
        let pick = |category: &str| -> Vec<Value> {
            let usable = |i: &&Value| i["categoryHrid"] == category && item_level(i) <= level && api::truthy(i["consumableDetail"]["usableInActionTypeMap"].get("/action_types/combat"));
            let mut found: Vec<&Value> = items.as_object().into_iter().flatten().map(|(_, i)| i).filter(usable).collect();
            let hrid = |i: &Value| i["hrid"].as_str().unwrap_or("").to_string();
            js::sort_js(&mut found, |a, b| { let by_level = item_level(b) - item_level(a); if by_level != 0.0 { by_level } else { f64::from(js::locale_compare(&hrid(a), &hrid(b)) as i8) } });
            found.iter().take(3).map(|i| json!({ "hrid": i["hrid"], "triggers": triggers_of(&i["consumableDetail"]) })).collect()
        };
        (food, drinks) = (pick("/item_categories/food"), pick("/item_categories/drink"));
    }
    let mut dto = Map::from_iter([("hrid".to_string(), Value::from(hrid))]);
    dto.extend(levels(level));
    let rest = json!({ "equipment": equipment, "food": food, "drinks": drinks, "abilities": abilities, "houseRooms": {}, "achievements": {}, "debuffOnLevelGap": 0 });
    dto.extend(rest.as_object().cloned().unwrap_or_default());
    Ok(dto.into())
}

struct Scenario {
    name: &'static str,
    label: &'static str,
    seed: u32,
    zone: &'static str,
    players: usize,
    level: f64,
    geared: bool,
}

// Short on purpose, 10 minutes each: long enough that every scenario resolves many encounters (and, for the party, several dungeon runs),
// short enough that a fixture stays a few tens of KB.
const SCENARIOS: [Scenario; 3] = [
    Scenario { name: "bare-solo", label: "bare solo player — no equipment, fly T0 L40", seed: 12345, zone: "fly", players: 1, level: 40.0, geared: false },
    // A zone that actually hurts: on an easy zone the player is never touched, so defensive stats never reach the result and the fixture
    // would be blind to a dropped armor/evasion/resistance term.
    Scenario { name: "geared-solo", label: "geared solo player — infernal_abyss T0 L100", seed: 23456, zone: "infernal_abyss", players: 1, level: 100.0, geared: true },
    Scenario { name: "geared-party", label: "geared 5-player party — chimerical_den dungeon T0 L600", seed: 34567, zone: "chimerical_den", players: 5, level: 600.0, geared: true },
];

// ---- run

fn run_fixture(engine: &mut Engine, fixture: &Value) -> Result<Value, String> {
    engine.run_simulation(&fixture["request"], js::to_u32(api::to_number(fixture.get("seed"))))
}

fn check(open: impl FnOnce() -> Result<Engine, String>, files: &[PathBuf], out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, String> {
    if files.is_empty() {
        say!(err, "No fixtures in {}. Record them first:  npm run sim:record", fixtures().display());
        return Ok(2);
    }
    let mut engine = open()?;
    let mut failures = 0;
    for file in files {
        let (fixture, name) = (read_json(file)?, base_name(file));
        let result = run_fixture(&mut engine, &fixture).map_err(|e| format!("{name}: {e}"))?;
        let got = canonical(&result);
        let (sha, expected, label) = (digest(&got), &fixture["expected"], js::to_text(fixture.get("label")));
        let want = expected["sha256"].as_str().unwrap_or("");
        if sha == want {
            say!(out, "  ok    {name}  {label}");
            continue;
        }
        failures += 1;
        say!(out, "  DRIFT {name}  {label}");
        say!(out, "        sha256 expected {}  got {}", start(want, 16), start(&sha, 16));
        say!(out, "        headline expected {}", stringify(&expected["headline"]));
        say!(out, "        headline got      {}", stringify(&headline(&result)));
        for d in first_diffs(&expected["result"], &got) {
            let text = |side: &Option<String>| start(side.as_deref().unwrap_or("undefined"), 80);
            say!(out, "        {}: expected {} got {}", d.path, text(&d.expected), text(&d.got));
        }
    }
    say!(out, "\n{}", "=".repeat(60));
    say!(out, "Checked {} fixture(s); {failures} drifted.", files.len());
    if failures > 0 {
        say!(out, "A drift means the engine no longer reproduces the recorded run bit for bit.");
        say!(out, "That is a BEHAVIOUR change, not noise — the run is seeded.");
    }
    Ok(i32::from(failures > 0))
}

/// The first `n` characters.
pub fn start(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn record(only: Option<&String>, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, String> {
    let wanted: Vec<&Scenario> = SCENARIOS.iter().filter(|s| only.is_none_or(|only| only == s.name)).collect();
    if let (true, Some(only)) = (wanted.is_empty(), only) {
        say!(err, "Unknown scenario \"{only}\". Known: {}", SCENARIOS.map(|s| s.name).join(", "));
        return Ok(2);
    }
    std::fs::create_dir_all(fixtures()).map_err(|e| e.to_string())?;
    let mut engine = Engine::from_env()?;
    for s in wanted {
        let players = (1..=s.players).map(|i| player(&format!("player{i}"), s.level, s.geared)).collect::<Result<Vec<_>, _>>()?;
        let request = json!({ "players": players, "zone": { "zoneHrid": format!("/actions/combat/{}", s.zone), "difficultyTier": 0 }, "simulationTimeLimit": 600e9, "extra": {} });
        let mut fixture = json!({ "name": s.name, "label": s.label, "seed": s.seed, "request": request });
        let result = run_fixture(&mut engine, &fixture)?;
        let tree = canonical(&result);
        let (sha, headline) = (digest(&tree), headline(&result));
        let path = fixtures().join(format!("{}.json", s.name));
        fixture["expected"] = json!({ "sha256": sha, "headline": headline, "result": tree });
        std::fs::write(&path, pretty(&fixture) + "\n").map_err(|e| format!("{}: {e}", path.display()))?;
        say!(out, "Wrote {}  sha256={}  {}", path.display(), start(&sha, 16), stringify(&headline));
    }
    Ok(0)
}

pub fn run(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let done = match args.first().map(String::as_str) {
        Some("check") => check(Engine::from_env, &json_files(&fixtures()), out, err),
        Some("record") => record(args.get(1), out, err),
        other => {
            say!(out, "Usage:");
            say!(out, "  npm run sim:check              # bit-identical replay of every fixture");
            say!(out, "  npm run sim:record [scenario]  # (re-)record goldens from the current engine");
            return if other.is_some() { 2 } else { 0 };
        }
    };
    done.unwrap_or_else(|message| {
        say!(err, "sim: {message}");
        1
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The check's exit code and report on one fixture, after `change`.
    fn checked(name: &str, change: impl FnOnce(&mut Value)) -> (i32, String) {
        let mut fixture = read_json(&fixtures().join(name)).unwrap();
        change(&mut fixture);
        let file = std::env::temp_dir().join(format!("csim-sim-{}-{name}", std::process::id()));
        std::fs::write(&file, fixture.to_string()).unwrap();
        let mut out = Vec::new();
        let code = check(Engine::native, &[file.clone()], &mut out, &mut Vec::new()).unwrap();
        std::fs::remove_file(file).unwrap();
        (code, String::from_utf8(out).unwrap())
    }

    #[test]
    fn the_check_passes_as_recorded_and_fails_on_one_number() {
        assert_eq!(checked("bare-solo.json", |_| ()).0, 0);
        let (code, report) = checked("bare-solo.json", |f| f["seed"] = 12346.into());
        assert_eq!(code, 1);
        assert!(report.contains("  DRIFT ") && report.contains("1 drifted.") && report.contains(": expected "), "{report}");
        // The digest alone decides, not the tree beside it.
        assert_eq!(checked("bare-solo.json", |f| f["expected"]["sha256"] = "0".repeat(64).into()).0, 1);
    }

    #[test]
    fn nothing_to_check_is_an_error() {
        assert_eq!(check(Engine::native, &[], &mut Vec::new(), &mut Vec::new()), Ok(2));
    }

    #[test]
    fn the_scenarios_are_the_recorded_ones() {
        for s in SCENARIOS {
            let recorded = read_json(&fixtures().join(format!("{}.json", s.name))).unwrap();
            assert_eq!((recorded["label"].as_str(), recorded["seed"].as_u64()), (Some(s.label), Some(s.seed.into())));
            assert_eq!(recorded["request"]["players"].as_array().unwrap().len(), s.players);
        }
    }
}
