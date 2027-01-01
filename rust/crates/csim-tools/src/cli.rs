//! One simulation from the command line, of a player with no gear: api/cli.js, whose help text this is.

use crate::engine::{game_data, Engine};
use csim_twin::dungeon_runs::ONE_HOUR_NS;
use csim_twin::{api, js};
use serde_json::{json, Map, Value};
use std::io::Write;
use std::time::Instant;

const HELP: &str = r#"
Combat Simulator CLI

Usage:
  node cli.js [options]

Options:
  --zone, -z <hrid>     Zone HRID (default: /actions/combat/fly)
  --tier, -t <number>   Difficulty tier 0-5, dungeons 0-2 (default: 0)
  --time <hours>        Simulation time in hours (default: 100)
  --level, -l <number>  Player level for all skills, 1-200 (default: 50)
  --list-zones          List all available zones
  --help, -h            Show this help message

Examples:
  node cli.js --zone "/actions/combat/fly" --time 100
  node cli.js --zone "/actions/combat/black_bear" --tier 2 --level 80
  node cli.js --list-zones
"#;

struct Zone {
    hrid: String,
    is_dungeon: bool,
    max_difficulty: f64,
    combat_level: f64,
}

/// Every combat zone, the easiest first.
fn zones() -> Result<Vec<Zone>, String> {
    let actions = game_data("actionDetailMap")?;
    let fights = api::entries(Some(&actions)).into_iter().filter(|(_, a)| a["type"] == "/action_types/combat" && api::truthy(a.get("combatZoneInfo")));
    let mut zones: Vec<Zone> = fights
        .map(|(hrid, a)| {
            let level = api::number_or_zero(a["levelRequirement"].get("level"));
            Zone { hrid: hrid.clone(), is_dungeon: a["combatZoneInfo"]["isDungeon"] == true, max_difficulty: api::given(a.get("maxDifficulty")).map_or(5.0, |d| api::to_number(Some(d))), combat_level: if level == 0.0 { 1.0 } else { level } }
        })
        .collect();
    js::sort_js(&mut zones, |a, b| a.combat_level - b.combat_level);
    Ok(zones)
}

/// `parseInt(s, 10)`.
fn parse_int(s: &str) -> f64 {
    let s = js::trim(s);
    let digits = s.trim_start_matches(['+', '-']);
    let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
    if s.len() - digits.len() > 1 || end == 0 {
        return f64::NAN;
    }
    js::string_to_number(&s[..s.len() - digits.len() + end])
}

fn short(n: f64) -> String {
    if n >= 1e6 {
        format!("{}M", js::to_fixed(n / 1e6, 2))
    } else if n >= 1e3 {
        format!("{}K", js::to_fixed(n / 1e3, 2))
    } else {
        js::to_fixed(n, 2)
    }
}

/// Runs the command line `args`; `state` is where the random stream starts. Answers the exit code.
pub fn run(args: &[String], open: impl FnOnce() -> Result<Engine, String>, state: u32, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    match simulate(args, open, state, out, err) {
        Ok(code) => code,
        Err(message) => {
            say!(err, "{message}");
            1
        }
    }
}

fn simulate(args: &[String], open: impl FnOnce() -> Result<Engine, String>, state: u32, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, String> {
    let (mut zone_hrid, mut tier, mut time, mut level) = (Some("/actions/combat/fly".to_string()), 0.0, 100.0, 50.0);
    let (mut list_zones, mut help) = (false, false);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        // A flag with nothing after it has the value undefined.
        match arg.as_str() {
            "--zone" | "-z" => zone_hrid = args.next().cloned(),
            "--tier" | "-t" => tier = args.next().map_or(f64::NAN, |v| parse_int(v)),
            "--time" => time = args.next().map_or(f64::NAN, |v| js::string_to_number(v)),
            "--level" | "-l" => level = args.next().map_or(f64::NAN, |v| parse_int(v)),
            "--list-zones" => list_zones = true,
            "--help" | "-h" => help = true,
            _ => {}
        }
    }
    if help {
        say!(out, "{HELP}");
        return Ok(0);
    }
    let zones = zones()?;
    if list_zones {
        say!(out, "\nAvailable Zones:\n");
        for (title, dungeons) in [("Regular Zones:", false), ("\nDungeons:", true)] {
            say!(out, "{title}");
            for zone in zones.iter().filter(|z| z.is_dungeon == dungeons) {
                say!(out, "  {}", zone.hrid);
            }
        }
        return Ok(0);
    }
    let Some(zone) = zones.iter().find(|z| Some(&z.hrid) == zone_hrid.as_ref()) else {
        say!(err, "Unknown zone: {} (see --list-zones)", zone_hrid.as_deref().unwrap_or("undefined"));
        return Ok(1);
    };
    if ![tier, level, time].iter().all(|n| n.is_finite()) || tier < 0.0 || tier > zone.max_difficulty || !(1.0..=200.0).contains(&level) || time <= 0.0 {
        say!(out, "{HELP}");
        return Ok(1);
    }
    // Opened only now, so --help, --list-zones and bad arguments never start it or warn.
    let mut engine = open()?;

    say!(out, "\nRunning simulation...");
    say!(out, "  Zone: {}", zone.hrid);
    say!(out, "  Tier: T{}", js::num_str(tier));
    say!(out, "  Duration: {} hours", js::num_str(time));
    say!(out, "  Player Level: {}\n", js::num_str(level));

    let mut player = json!({ "hrid": "player1", "equipment": {}, "food": [], "drinks": [], "abilities": [], "houseRooms": {}, "achievements": {}, "debuffOnLevelGap": 0 });
    if let Some(player) = player.as_object_mut() {
        player.extend(levels(level));
    }
    let started = Instant::now();
    let zone = json!({ "zoneHrid": zone.hrid, "difficultyTier": tier });
    let result = match engine.run_simulation(&json!({ "players": [player], "zone": zone, "simulationTimeLimit": api::num(time * ONE_HOUR_NS), "extra": {} }), state) {
        Ok(result) => result,
        Err(message) => {
            say!(err, "Simulation failed: {message}");
            return Ok(1);
        }
    };
    say!(out, "Simulation completed in {}s\n", js::to_fixed(started.elapsed().as_secs_f64(), 2));
    say!(out, "=== Results ===\n");
    let text = |key: &str| js::to_text(result.get(key));
    let hours = api::to_number(result.get("simulatedTime")) / ONE_HOUR_NS;
    say!(out, "Encounters: {} ({}/hr)", text("encounters"), short(api::to_number(result.get("encounters")) / hours));
    if api::truthy(result.get("isDungeon")) {
        say!(out, "Dungeons Completed: {}", text("dungeonsCompleted"));
        say!(out, "Dungeons Failed: {}", text("dungeonsFailed"));
        say!(out, "Max Wave Reached: {}", text("maxWaveReached"));
    }
    if api::to_number(result.get("maxEnrageStack")) > 0.0 {
        say!(out, "Max Enrage Stack: {}", text("maxEnrageStack"));
    }
    say!(out, "\n--- Experience per Hour ---");
    if let Some(gained) = result["experienceGained"].get("player1") {
        for skill in ["Stamina", "Intelligence", "Attack", "Melee", "Defense", "Ranged", "Magic"] {
            say!(out, "  {:<14}{}", format!("{skill}:"), short(api::to_number(gained.get(skill.to_lowercase())) / hours));
        }
    }
    let deaths = api::number_or_zero(result["deaths"].get("player1"));
    if deaths > 0.0 {
        say!(out, "\nPlayer Deaths: {}", js::num_str(deaths));
    }
    say!(out);
    Ok(0)
}

/// A player's seven levels, all `level`.
pub fn levels(level: f64) -> Map<String, Value> {
    ["stamina", "intelligence", "attack", "melee", "defense", "ranged", "magic"].iter().map(|skill| (format!("{skill}Level"), level.into())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::root;

    /// Exit code, stdout, stderr.
    fn cli(args: &[&str]) -> (i32, String, String) {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(&args, Engine::native, 12345, &mut out, &mut err);
        (code, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
    }

    /// The clock's own seconds, as the recorder wrote them.
    fn without_seconds(text: String) -> String {
        let Some((before, after)) = text.split_once("completed in ") else { return text };
        format!("{before}completed in 0.00s{}", after.split_once('s').unwrap().1)
    }

    // The same on wasm, through api/cli.js: api/tests/goldenWasm.test.mjs.
    #[test]
    fn every_recorded_command_line() {
        let text = std::fs::read_to_string(root().join("fixtures/golden/cli.jsonl")).unwrap();
        let mut seen = 0;
        for line in text.lines() {
            let want: Value = serde_json::from_str(line).unwrap();
            assert_eq!(want["args"]["seed"], 12345);
            let args: Vec<&str> = want["args"]["argv"].as_array().unwrap().iter().map(|a| a.as_str().unwrap()).collect();
            let (code, out, err) = cli(&args);
            assert_eq!(json!({ "exitCode": code, "stdout": without_seconds(out), "stderr": err }), want["value"], "{args:?}");
            seen += 1;
        }
        assert_eq!(seen, 23);
    }

    // audit-19: --time 0.01 simulates 0.01 h from the repo root
    #[test]
    fn a_fraction_of_an_hour_is_simulated() {
        let (code, out, err) = cli(&["--zone", "/actions/combat/fly", "--time", "0.01"]);
        assert_eq!(code, 0, "{err}");
        assert!(out.contains("Duration: 0.01 hours"), "{out}");
        let encounters: u32 = out.split_once("Encounters: ").unwrap().1.split(' ').next().unwrap().parse().unwrap();
        assert!(encounters > 0);
    }

    // audit-19: the help text gives the game tier range
    #[test]
    fn the_help_gives_the_tier_range() {
        let (code, out, _) = cli(&["--help"]);
        assert_eq!(code, 0);
        assert!(out.contains("Difficulty tier 0-5"));
    }

    // audit2-19: a non-numeric --tier, --level or --time exits 1 with the help
    #[test]
    fn a_value_that_is_no_number_gets_the_help() {
        for flag in ["--tier", "--level", "--time"] {
            for args in [vec!["--zone", "/actions/combat/fly", flag, "abc"], vec![flag]] {
                let (code, out, _) = cli(&args);
                assert_eq!(code, 1, "{args:?}");
                assert!(out.contains("Usage:"), "{args:?}");
            }
        }
    }

    // audit2-19: a tier above the zone ceiling, a bad level or a non-positive time exits 1 with the help
    #[test]
    fn a_value_out_of_range_gets_the_help() {
        for (zone, flag, value) in [
            ("fly", "--tier", "9"), ("fly", "--tier", "-1"),
            ("chimerical_den", "--tier", "3"), // dungeons stop at T2
            ("fly", "--level", "0"), ("fly", "--level", "201"), ("fly", "--time", "0"), ("fly", "--time", "-5"),
        ] {
            let (code, out, _) = cli(&["--zone", &format!("/actions/combat/{zone}"), flag, value]);
            assert_eq!(code, 1, "{zone} {flag} {value}");
            assert!(out.contains("Usage:"), "{zone} {flag} {value}");
        }
    }

    // audit2-19: a dungeon at its top tier still runs
    #[test]
    fn a_dungeon_runs_at_its_top_tier() {
        let (code, _, err) = cli(&["--zone", "/actions/combat/chimerical_den", "--tier", "2", "--time", "0.01"]);
        assert_eq!(code, 0, "{err}");
    }

    // audit2-19: an unknown --zone exits 1
    #[test]
    fn an_unknown_zone_is_refused_first() {
        let (code, _, err) = cli(&["--zone", "/actions/combat/nope", "--tier", "abc"]);
        assert_eq!(code, 1);
        assert!(err.contains("Unknown zone: /actions/combat/nope"));
    }

    // Values: node -e 'parseInt(s, 10)'.
    #[test]
    fn parse_int_is_javascripts() {
        for (s, want) in [("12", 12.0), (" 2x", 2.0), ("80.9", 80.0), ("-1", -1.0), ("+3", 3.0), ("1e3", 1.0), ("0x10", 0.0)] {
            assert_eq!(parse_int(s), want, "{s}");
        }
        for s in ["", "x", "-", "--1", "+-1", ".5"] {
            assert!(parse_int(s).is_nan(), "{s}");
        }
    }
}
