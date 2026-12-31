//! The catalogue of eval:check, twin:check and the bench (its zone cases): what runs, and at which seeds. What each group is for:
//! api/bench/README.md.
//!
//! The gear is fixtures/golden/builds.json, each build as the engine takes it at level 1. Do not change a build or a case to make a number look
//! better: every recorded hash and every earlier reading is of what is here. Adding one is fine; a changed one needs a new name.
//!
//! Every case runs for exactly [`EVAL_HOURS`], not for the bench's own `hours`: retuning the benchmark, which is welcome and changes no
//! behaviour, would otherwise invalidate every recorded hash.
//!
//! seed_i = fnv1a32(case.id) + i * 7919. A case's seeds depend on its own id and nothing else, so adding, removing or reordering a case never
//! renumbers another's, and a re-record of one case is a one-file diff. 7919 is prime and much larger than the number of seeds, which keeps
//! the stride from aliasing with mulberry32's additive constant.

use crate::cli::levels;
use crate::engine::{game_data, read_json, root};
use csim_twin::{api, js};
use serde_json::{json, Map, Value};

/// Simulated hours per run.
pub const EVAL_HOURS: f64 = 1.0;

/// Seeds per case: what the recorded standard errors were computed at.
pub const DEFAULT_SEEDS: f64 = 16.0;

pub fn fnv1a32(s: &str) -> u32 {
    s.encode_utf16().fold(0x811c9dc5, |h, c| (h ^ u32::from(c)).wrapping_mul(0x01000193))
}

/// The seeds of a case, as many as `count` has whole ones.
pub fn seeds_for(id: &str, count: f64) -> Vec<u32> {
    let first = fnv1a32(id);
    (0..count as u32).map(|i| first.wrapping_add(i.wrapping_mul(7919))).collect()
}

/// Every case in the corpus. `metric` names the SimResult field whose ensemble mean the statistical tier asserts.
pub fn all_cases() -> Vec<Value> {
    let mixed = || json!(["tank", "healer", "melee", "ranged", "magic"]);
    let zone = |id: &str, party: Value, n: u32, level: u32, zone: &str, tier: u32| json!({ "id": id, "kind": "zone", "metric": "encounters", "zone": zone, "tier": tier, "level": level, "n": n, "party": party });
    // A labyrinth run reports `encounters: 0`, since the room timer and not the spawn table governs it. Its headline is attempts, the denominator
    // of the clear rate the optimiser ranks on: if attempts move, every clear rate this repo has ever quoted moved with them.
    let lab = |id: &str, build: &str, level: u32, monster: &str, room: u32, crates: Value| json!({ "id": id, "kind": "labyrinth", "build": build, "n": 1, "level": level, "monster": monster, "roomLevel": room, "crates": crates, "metric": "labyAttemptCount" });
    // One trial per seed: the ensemble asserted is the seeds, and many trials under one seed would fold the variance away inside the run.
    let trial = |id: &str, party: Value, n: u32| json!({ "id": id, "kind": "trial", "party": party, "n": n, "level": 600, "trial": "/guild_combat/badger", "startTier": 100, "metric": "trialMaxTierCleared" });
    vec![
        // engine floor
        zone("floor-solo", json!("bare"), 1, 10, "fly", 0),
        zone("floor-party", json!("bare"), 3, 50, "smelly_planet", 0),
        // gear depth
        zone("starter-solo", json!("starter"), 1, 20, "fly", 0),
        zone("mid-solo", json!("mid-melee"), 1, 60, "gobo_planet", 0),
        // endgame styles, one player, one monster
        zone("melee-solo", json!("melee"), 1, 200, "fly", 0),
        zone("ranged-solo", json!("ranged"), 1, 200, "fly", 0),
        zone("magic-solo", json!("magic"), 1, 200, "fly", 0),
        zone("tank-solo", json!("tank"), 1, 200, "fly", 0),
        zone("healer-solo", json!("healer"), 1, 200, "fly", 0),
        zone("buffstack-solo", json!("buffstack"), 1, 200, "fly", 0),
        zone("selfbuff-solo", json!("selfbuff"), 1, 200, "fly", 0),
        // multi-spawn zones: deeper queue, several live monsters
        zone("melee-swarm", json!("melee"), 1, 200, "aqua_planet", 0),
        zone("melee-abyss", json!("melee"), 1, 200, "infernal_abyss", 0),
        zone("magic-abyss-t3", json!("magic"), 1, 600, "infernal_abyss", 3),
        // open-zone parties
        zone("party2-eyes", json!("melee"), 2, 200, "planet_of_the_eyes", 0),
        zone("party3-swarm", mixed(), 3, 200, "aqua_planet", 0),
        zone("party3-sorcerer", mixed(), 3, 600, "sorcerers_tower", 1),
        // dungeons: the load users actually wait on
        zone("dungeon-den-200", mixed(), 5, 200, "chimerical_den", 0),
        zone("dungeon-den-600", mixed(), 5, 600, "chimerical_den", 0),
        zone("dungeon-circus", mixed(), 5, 600, "sinister_circus", 0),
        zone("dungeon-fort-t2", mixed(), 5, 600, "enchanted_fortress", 2),
        zone("dungeon-pirate", mixed(), 5, 600, "pirate_cove", 0),
        // A room the build cannot clear: all 30 attempts time out, so the metric is pinned at ceil(3600 / 120). It pins the room timer, the one
        // place where the engine's clock and not damage decides an attempt's length; the strict tier still hashes the combat inside.
        lab("lab-cyclops-150", "melee", 200, "/monsters/cyclops", 150, json!([])),
        // A room the build clears, with the only path on which zone buffs come from crates. They bear on the metric: about 45 attempts an hour
        // bare and 62 with them, so a crate buff silently dropped fails the statistical tier on its own.
        lab("lab-cyclops-60-crates", "melee", 200, "/monsters/cyclops", 60, json!(["/items/expert_food_crate", "/items/expert_coffee_crate", "/items/expert_tea_crate"])),
        // A caster in a deeper room: the out-of-mana branches, and attempts that end in timeouts as well as kills.
        lab("lab-siren-250", "magic", 200, "/monsters/siren", 250, json!(["/items/basic_coffee_crate"])),
        // The floor, in a labyrinth: no kit and a shallow room, nearly all event loop.
        lab("lab-mimic-80-bare", "bare", 100, "/monsters/mimic", 80, json!([])),
        trial("trial-badger-5", mixed(), 5),
        // A shorter ladder (tier 110 against 140), so the two assert that participant scaling still bites. Not a lower level: a level-200 party of
        // three clears nothing, and a mean of zero with no spread leaves a band of exactly zero.
        trial("trial-badger-3", mixed(), 3),
        // Five tanks climb further, and the buff scan carries the cost rather than damage.
        trial("trial-badger-5-tanks", json!("tank"), 5),
    ]
}

/// One build name per player.
fn builds_of(case: &Value) -> Vec<String> {
    let party = if case["kind"] == "labyrinth" { &case["build"] } else { &case["party"] };
    let named: Vec<&Value> = party.as_array().map_or_else(|| vec![party], |all| all.iter().collect());
    let players = if case["kind"] == "labyrinth" { lab_players(case) } else { api::number_or_zero(case.get("n")) };
    named.iter().cycle().take(players as usize).map(|name| js::to_text(Some(name))).collect()
}

fn lab_players(case: &Value) -> f64 {
    let n = api::number_or_zero(case.get("n"));
    if n == 0.0 { 1.0 } else { n }
}

pub fn builds() -> Result<Value, String> {
    read_json(&root().join("fixtures/golden/builds.json"))
}

/// A build as the player in one place of a party, counted from 1.
pub fn player(builds: &Value, name: &str, level: f64, place: usize) -> Result<Map<String, Value>, String> {
    let mut player = builds.get(name).and_then(Value::as_object).ok_or_else(|| format!("no such build \"{name}\""))?.clone();
    player.insert("hrid".into(), format!("player{place}").into());
    player.extend(levels(level));
    Ok(player)
}

/// What the engine is asked for a case. No community, seal or guild buffs anywhere in the corpus: they are a caller's circumstance, not an
/// engine property. The hours of a trial are the engine's own.
pub fn request(builds: &Value, case: &Value) -> Result<Value, String> {
    let mut players = Vec::new();
    for (i, name) in builds_of(case).iter().enumerate() {
        let mut player = player(builds, name, api::to_number(case.get("level")), i + 1)?;
        if case["kind"] == "labyrinth" {
            // The game confiscates food and drinks at the door; supply crates are the only nutrition inside.
            player.insert("food".into(), json!([null, null, null]));
            player.insert("drinks".into(), json!([null, null, null]));
        }
        players.push(player);
    }
    let limit = EVAL_HOURS * 3600e9;
    match case["kind"].as_str() {
        Some("zone") => Ok(json!({ "kind": "zone", "players": players, "partyBuffs": [], "simulationTimeLimit": limit,
            "zone": { "zoneHrid": format!("/actions/combat/{}", js::to_text(case.get("zone"))), "difficultyTier": case["tier"] } })),
        Some("labyrinth") => Ok(json!({ "kind": "labyrinth", "players": players, "partyBuffs": [], "simulationTimeLimit": limit,
            "labyrinth": { "labyrinthHrid": case["monster"], "roomLevel": case["roomLevel"], "crates": case["crates"] } })),
        Some("trial") => Ok(json!({ "kind": "trial", "partyBuffs": [],
            "guildTrial": { "trialHrid": case["trial"], "startTier": case["startTier"], "participantCount": players.len(), "trialOptions": {} }, "players": players })),
        _ => Err(format!("unknown case kind \"{}\"", js::to_text(case.get("kind")))),
    }
}

/// Every case must be one the game would allow, or its number describes nothing. All violations are reported at once: a run that ends on the
/// first hides the rest, and each costs another fix and rerun.
pub fn validate(builds: &Value, cases: &[Value]) -> Result<(), String> {
    let (actions, monsters, trials) = (game_data("actionDetailMap")?, game_data("combatMonsterDetailMap")?, game_data("guildTrialDetailMap")?);
    let (mut bad, mut seen) = (Vec::new(), Vec::new());
    for case in cases {
        let text = |key: &str| js::to_text(case.get(key));
        let number = |key: &str| api::to_number(case.get(key));
        let id = text("id");
        if seen.contains(&id) {
            bad.push(format!("{id}: duplicate case id"));
        }
        for name in builds_of(case).iter().filter(|name| builds.get(name).is_none()) {
            bad.push(format!("{id}: no such build \"{name}\""));
        }
        match case["kind"].as_str() {
            Some("zone") => {
                let zone = text("zone");
                if let Some(action) = actions.get(format!("/actions/combat/{zone}")) {
                    let (party, tier) = (api::number_or_zero(action.get("maxPartySize")), api::number_or_zero(action.get("maxDifficulty")));
                    if party > 0.0 && number("n") > party {
                        bad.push(format!("{id}: party of {} but {zone} allows {}", text("n"), js::num_str(party)));
                    }
                    if number("tier") < 0.0 || number("tier") > tier {
                        bad.push(format!("{id}: tier {} but {zone} has tiers 0..{}", text("tier"), js::num_str(tier)));
                    }
                } else {
                    bad.push(format!("{id}: no such combat zone \"{zone}\""));
                }
            }
            Some("labyrinth") => {
                match monsters.get(text("monster")) {
                    None => bad.push(format!("{id}: no such monster \"{}\"", text("monster"))),
                    Some(monster) if !api::truthy(monster.get("isLabyrinthMonster")) => bad.push(format!("{id}: \"{}\" is not a labyrinth monster", text("monster"))),
                    _ => {}
                }
                if !(1.0..=500.0).contains(&number("roomLevel")) {
                    bad.push(format!("{id}: roomLevel {} outside 1..500", text("roomLevel")));
                }
                // A labyrinth room is a duel.
                if lab_players(case) != 1.0 {
                    bad.push(format!("{id}: a labyrinth room takes 1 player, not {}", text("n")));
                }
            }
            Some("trial") => {
                if trials.get(text("trial")).is_none() {
                    bad.push(format!("{id}: no such guild trial \"{}\"", text("trial")));
                }
                if number("n") < 1.0 || number("n") > 5.0 {
                    bad.push(format!("{id}: a guild trial takes 1..5 players, not {}", text("n")));
                }
            }
            _ => bad.push(format!("{id}: unknown kind \"{}\"", text("kind"))),
        }
        seen.push(id);
    }
    if bad.is_empty() { Ok(()) } else { Err(format!("invalid case(s)\n  {}", bad.join("\n  "))) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::digest::stringify;
    use crate::engine::json_files;
    use crate::sim::triggers_of;

    // seedsFor() is stable and depends on nothing but the case id. Pinned literals: a change to the hash or the stride renumbers every seed in
    // the corpus and invalidates all 464 digests, which must be a deliberate act that reddens this test first.
    #[test]
    fn seeds_depend_on_the_id_alone() {
        assert_eq!(fnv1a32("melee-solo"), 2849011765);
        assert_eq!(seeds_for("melee-solo", 3.0), [2849011765, 2849019684, 2849027603]);
        assert_eq!(seeds_for("dungeon-fort-t2", 4.0), seeds_for("dungeon-fort-t2", 16.0)[..4], "fewer seeds are the first of the recorded ones");
        assert_eq!((seeds_for("x", f64::NAN).len(), seeds_for("x", -1.0).len(), seeds_for("x", 2.9).len()), (0, 0, 2));
        let mut firsts: Vec<u32> = all_cases().iter().map(|c| seeds_for(c["id"].as_str().unwrap(), 1.0)[0]).collect();
        firsts.sort();
        firsts.dedup();
        assert_eq!(firsts.len(), all_cases().len(), "two cases collide on their first seed");
    }

    // The corpus holds every case of the catalogue and no other, each as it is declared here and at its own seeds.
    #[test]
    fn the_catalogue_is_what_was_recorded() {
        let mut recorded: Vec<Value> = json_files(&root().join("fixtures/eval")).iter().map(|f| read_json(f).unwrap()).collect();
        for fixture in &recorded {
            let seeds: Vec<u64> = fixture["runs"].as_array().unwrap().iter().map(|r| r["seed"].as_u64().unwrap()).collect();
            assert_eq!(seeds, seeds_for(fixture["id"].as_str().unwrap(), 16.0).into_iter().map(u64::from).collect::<Vec<_>>());
        }
        let mut cases = all_cases();
        recorded.sort_by_key(|f| f["id"].to_string());
        cases.sort_by_key(|c| c["id"].to_string());
        assert_eq!(recorded.iter().map(|f| f["case"].to_string()).collect::<Vec<_>>(), cases.iter().map(Value::to_string).collect::<Vec<_>>());
        assert_eq!(cases.len(), 29);
    }

    // evalHarness: eval:check runs the builds of bench/builds.mjs, with the triggers of the current game data. The slots and the triggers are copies of the game's:
    // after a refresh that moves one, correct fixtures/golden/builds.json (and fixtures/twin/builds.json, a part of it) and record again.
    #[test]
    fn the_builds_are_current_game_data() {
        let (builds, items, abilities) = (builds().unwrap(), game_data("itemDetailMap").unwrap(), game_data("abilityDetailMap").unwrap());
        for (name, build) in builds.as_object().unwrap() {
            assert_eq!(stringify(&player(&builds, name, 1.0, 1).unwrap().into()), stringify(build), "{name}: as recorded, player 1 at level 1");
            for (slot, worn) in build["equipment"].as_object().unwrap() {
                assert_eq!(items[worn["hrid"].as_str().unwrap()]["equipmentDetail"]["type"], **slot, "{name}: {}", worn["hrid"]);
            }
            for (key, of, detail) in [("food", &items, "consumableDetail"), ("drinks", &items, "consumableDetail"), ("abilities", &abilities, "")] {
                for used in build[key].as_array().unwrap() {
                    let known = of.get(used["hrid"].as_str().unwrap()).unwrap_or_else(|| panic!("{name}: the game has no {}", used["hrid"]));
                    assert_eq!(used["triggers"], triggers_of(if detail.is_empty() { known } else { &known[detail] }), "{name}: {}", used["hrid"]);
                }
            }
        }
        for (name, build) in read_json(&root().join("fixtures/twin/builds.json")).unwrap().as_object().unwrap() {
            assert_eq!(builds[name], *build, "fixtures/twin/builds.json: {name}");
        }
    }

    // validateEvalCases() reports every violation, not the first
    #[test]
    fn every_violation_is_reported_at_once() {
        let builds = builds().unwrap();
        let zone = |id: &str, zone: &str, n: u32, party: &str| json!({ "id": id, "kind": "zone", "metric": "encounters", "zone": zone, "tier": 0, "level": 10, "n": n, "party": party });
        let bad = [
            zone("too-big", "fly", 5, "bare"),
            zone("no-zone", "not_a_zone", 1, "bare"),
            zone("no-build", "fly", 1, "nope"),
            json!({ "id": "no-labmon", "kind": "labyrinth", "build": "bare", "n": 2, "level": 10, "monster": "/monsters/fly", "roomLevel": 0, "crates": [] }),
            json!({ "id": "no-trial", "kind": "trial", "party": "bare", "n": 6, "level": 10, "trial": "/guild_combat/nope" }),
            json!({ "id": "no-trial", "kind": "zone", "zone": "fly", "tier": 9, "n": 1, "party": "bare" }),
            json!({ "id": "odd", "kind": "raid", "n": 1, "party": "bare" }),
        ];
        assert_eq!(validate(&builds, &bad).unwrap_err().lines().map(str::trim).collect::<Vec<_>>(), [
            "invalid case(s)",
            "too-big: party of 5 but fly allows 1",
            "no-zone: no such combat zone \"not_a_zone\"",
            "no-build: no such build \"nope\"",
            "no-labmon: \"/monsters/fly\" is not a labyrinth monster",
            "no-labmon: roomLevel 0 outside 1..500",
            "no-labmon: a labyrinth room takes 1 player, not 2",
            "no-trial: no such guild trial \"/guild_combat/nope\"",
            "no-trial: a guild trial takes 1..5 players, not 6",
            "no-trial: duplicate case id",
            "no-trial: tier 9 but fly has tiers 0..5",
            "odd: unknown kind \"raid\"",
        ]);
        assert_eq!(validate(&builds, &all_cases()), Ok(()));
    }
}
