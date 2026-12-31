//! Shared helpers for the engine's unit tests: the bundled game data and the
//! api/bench/builds.mjs player DTOs (fixtures/twin/builds.json, toCsimPlayer at
//! level 1, index 1; regenerate it from builds.mjs if a build there is renamed).

use crate::buff::Buff;
use crate::api::Failure;
use crate::catalog::Catalog;
use crate::data::GameData;
use crate::request::PlayerDto;
use crate::optimizer::exec::{Event, Job, JobResult, Search};
use crate::unit::{Unit, LEVEL_NAMES};
use crate::zone::Zone;
use serde_json::Value;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");

pub fn read(rel: &str) -> String {
    std::fs::read_to_string(format!("{ROOT}/{rel}")).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// The game data exactly as csim-native loads it.
pub fn load_data() -> GameData {
    let parts: Vec<String> = crate::generated::TWIN_DATA_NAMES
        .iter()
        .map(|n| format!("\"{n}\":{}", read(&format!("src/combatsimulator/data/{n}.json"))))
        .collect();
    GameData::from_json(&format!("{{{}}}", parts.join(","))).expect("bundled game data")
}

/// One leaked copy per test thread: GameData holds `Rc`s, so it cannot be shared across threads.
pub fn data() -> &'static GameData {
    thread_local!(static D: &'static GameData = Box::leak(Box::new(load_data())));
    D.with(|d| *d)
}

/// The game data as api.rs reads it: one leaked copy per test thread, as [`data`].
pub fn catalog() -> &'static Catalog {
    thread_local!(static C: &'static Catalog = Box::leak(Box::new(Catalog::from_dir(crate::DATA_DIR).expect("bundled game data"))));
    C.with(|c| *c)
}

/// A party of one whose helmet and sword can both be enhanced.
pub fn two_slot_build() -> Vec<Value> {
    let worn = |hrid: &str| serde_json::json!({ "hrid": hrid, "enhancementLevel": 0 });
    vec![serde_json::json!({ "hrid": "player1", "equipment": { "/equipment_types/head": worn("/items/cheese_helmet"), "/equipment_types/main_hand": worn("/items/cheese_sword") } })]
}

/// A level-100 player of a labyrinth, with one weapon.
pub fn lab_player(weapon: &str) -> Value {
    let mut player = serde_json::json!({ "hrid": "player1", "equipment": { "/equipment_types/main_hand": { "hrid": weapon, "enhancementLevel": 0 } }, "abilities": [null, null, null, null, null], "food": [], "drinks": [], "houseRooms": {}, "achievements": {} });
    for skill in LEVEL_NAMES {
        player[format!("{skill}Level")] = 100.into();
    }
    player
}

pub fn room_level(job: &Job) -> f64 {
    job.labyrinth.as_ref().and_then(|room| room["roomLevel"].as_f64()).expect("a room level")
}

/// The metrics of a room cleared in `seconds` on average.
pub fn room_clears(seconds: f64) -> Value {
    serde_json::json!({ "clearRatePercent": f64::min(100.0, 6000.0 / seconds), "clearsPerHour": 3600.0 / seconds })
}

/// Runs `search` to its end on a pool that answers at once: `metrics(job)`, or why it failed.
pub fn answer(mut search: Search, mut metrics: impl FnMut(&Job) -> Result<Value, String>) -> Result<Value, Failure> {
    let mut done = Vec::new();
    loop {
        let step = search.step(std::mem::take(&mut done), false)?;
        if let Some(end) = step.finished {
            return end;
        }
        for event in step.events {
            if let Event::Batch(batch, jobs) = event {
                done.push((batch, jobs.iter().map(|job| JobResult { id: job.id.clone(), outcome: metrics(job) }).collect()));
            }
        }
    }
}

/// A bench build's DTO as JSON, at `level` in every skill, named `player<index>`.
pub fn dto_json(build: &str, level: f64, index: u32) -> Value {
    let all: Value = serde_json::from_str(&read("fixtures/twin/builds.json")).expect("builds.json");
    let mut d = all.get(build).unwrap_or_else(|| panic!("no build {build}")).clone();
    d["hrid"] = format!("player{index}").into();
    for k in ["stamina", "intelligence", "attack", "melee", "defense", "ranged", "magic"] {
        d[format!("{k}Level")] = level.into();
    }
    d
}

pub fn player_from(d: &GameData, dto: &Value, index: u32, zone_buffs: Vec<Buff>) -> Unit {
    let dto: PlayerDto = serde_json::from_value(dto.clone()).expect("player DTO");
    crate::player::create_player(d, &dto, index, zone_buffs, Vec::new()).expect("create_player")
}

pub fn player(build: &str, level: f64, index: u32, zone_buffs: Vec<Buff>) -> Unit {
    player_from(data(), &dto_json(build, level, index), index, zone_buffs)
}

pub fn zone_buffs(z: &Zone) -> Vec<Buff> {
    z.buffs.map(|b| b.iter().map(|r| Buff::raw(r).expect("zone buff")).collect()).unwrap_or_default()
}
