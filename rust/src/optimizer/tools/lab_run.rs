//! "Full Run" of the labyrinth: for every room, the highest level its loadout still meets the target at (average clear time, or share of
//! attempts cleared), and how deep those limits carry a run on its torches and shrouds, what it finds, and the experience. Monsters are
//! simulated (lab.rs `find_limits`); skilling rooms are exact (labyrinth.rs), from the stats the page resolved for each skill.

use crate::api::{engine, floor_json, given, num, number_or_zero, obj, put, Failure};
use crate::catalog::Catalog;
use crate::data::GameData;
use crate::js;
use crate::labyrinth::{floor_levels, highest_level, run_depth, rush_that_lasts, short_share, skilling_room, FloorReport, RunOptions, SkillStats, LAB_MONSTERS, LAB_SKILLS, SHORT_RUNS, XP_PER_ROOM_LEVEL};
use crate::optimizer::exec::{Io, Planned};
use crate::optimizer::lab::{depth_ranges, find_limits, DepthRange, Fill, Look, Range, Setup};
use crate::optimizer::scan::seed_base;
use crate::optimizer::score::finite;
use crate::optimizer::target::MAX_ROOM_LEVEL;
use crate::optimizer::tool::refusal;
use crate::unit::LEVEL_NAMES;
use serde_json::{Map, Value};
use std::collections::HashMap;

/// Experience by skill for each 1 a combat room gives.
type Shares = Vec<(String, f64)>;

struct Skill {
    hrid: &'static str,
    name: Value,
    stats: SkillStats,
    /// What multiplies its rooms' experience.
    xp: f64,
}

/// A level range of a monster, with its loadout by index.
struct Fought {
    monster: &'static str,
    range: DepthRange,
    kit: usize,
}

struct Prepared {
    setup: Setup,
    fought: Vec<Fought>,
    skills: Vec<Skill>,
    missing: Vec<&'static str>,
}

impl Prepared {
    fn of(catalog: &Catalog, body: &Value) -> Result<Prepared, Failure> {
        let setup = Setup::of(catalog, body)?;
        let fought = LAB_MONSTERS.iter().zip(&setup.rooms).flat_map(|(monster, [shallow, deep])| {
            // One loadout for both depths is one range: nothing changes at the swap floor.
            let split = depth_ranges(setup.swap_floor.filter(|_| deep.is_some() && shallow != deep));
            split.into_iter().filter_map(move |range| Some(Fought { monster, range, kit: (if range.depth > 0 { *deep } else { *shallow })? }))
        });
        let skill = |hrid: &&'static str| {
            let posted = body.get("skills")?.get(*hrid)?;
            let stat = |key: &str| finite(posted.get(key)?);
            let stats = SkillStats { level: stat("level")?, efficiency: stat("efficiency")?, speed: stat("speed")?, success: stat("success")?, double: stat("double")? };
            let xp = number_or_zero(posted.get("xp"));
            (stats.speed > -1.0).then(|| Skill { hrid: *hrid, name: given(posted.get("name")).cloned().unwrap_or_default(), stats, xp: if xp == 0.0 { 1.0 } else { xp } })
        };
        let skills: Vec<Skill> = LAB_SKILLS.iter().filter_map(skill).collect();
        let missing = LAB_SKILLS.iter().filter(|hrid| !skills.iter().any(|s| s.hrid == **hrid));
        let missing = missing.chain(LAB_MONSTERS.iter().zip(&setup.rooms).filter(|(_, rooms)| rooms[0].is_none()).map(|(monster, _)| monster)).copied().collect();
        Ok(Prepared { fought: fought.collect(), skills, missing, setup })
    }

    fn rooms(&self) -> usize {
        self.fought.len() + self.skills.len()
    }

    fn echo(&self) -> Map<String, Value> {
        let supplies = &self.setup.supplies;
        let mut echo = self.setup.echo();
        put(&mut echo, "missing", self.missing.as_slice().into());
        put(&mut echo, "supplies", obj!({ "rushFloor": supplies.rush_floor, "torches": num(supplies.torches), "shrouds": num(supplies.shrouds), "torch": supplies.torch.as_str() }));
        put(&mut echo, "rooms", self.rooms().into());
        put(&mut echo, "workload", obj!({ "total": self.fought.len() * 9 })); // about nine levels a range
        echo
    }
}

pub fn preview(catalog: &Catalog, body: &Value) -> Result<Map<String, Value>, Failure> {
    Ok(Prepared::of(catalog, body)?.echo())
}

pub fn plan(data: Option<&GameData>, catalog: &Catalog, body: &Value) -> Result<Planned, Failure> {
    let prepared = Prepared::of(catalog, body)?;
    if prepared.rooms() == 0 {
        return Err(refusal("Assign a loadout to at least one room", Map::new()));
    }
    // Each loadout's shares now, as the run cannot hold the engine's data; one that has none says so only if the run asks for it.
    let shares = match body.get("combatXpBonus").and_then(finite) {
        Some(bonus) => {
            let data = engine(data)?;
            Some(prepared.setup.kits.iter().map(|kit| combat_xp(data, &kit.party[0], bonus)).collect())
        }
        None => None,
    };
    let (start, evaluator, seed) = (prepared.echo().into(), prepared.setup.evaluator("Full run cancelled"), seed_base(body));
    Ok(Planned { start, evaluator, run: Box::new(move |io| Box::pin(run(io, prepared, shares, seed))) })
}

/// 30% to the weapon's skill and 70% to the charm's, or spread over the style's. `bonus` is everything but gear (the page's labPayload).
/// Fits the captured clears.
pub fn combat_xp(data: &GameData, player: &Value, bonus: f64) -> Result<Shares, String> {
    let mut bare = player.as_object().cloned().unwrap_or_default();
    for (key, none) in [("extraBuffs", Value::Array(Vec::new())), ("houseRooms", Value::Object(Map::new())), ("achievements", Value::Object(Map::new()))] {
        put(&mut bare, key, none);
    }
    let unit = crate::player_unit(data, &bare.into(), 0, &[], &[], false)?;
    let stats = &unit.cd.cs;
    let skills = data.combat_styles.get(&*stats.combat_style_hrid).and_then(|style| style.skill_exp_map.as_ref());
    let trained: Vec<&str> = skills.into_iter().flat_map(|all| all.0.iter()).map(|(skill, _)| skill.as_str()).collect();
    let focus: Vec<&str> = match trained.iter().find(|skill| Some(**skill) == stats.focus_training.as_deref()) {
        Some(skill) => vec![skill],
        None => trained,
    };
    let mut shares: Shares = Vec::new();
    for (skill, share) in [(stats.primary_training.as_deref().unwrap_or_default(), 0.3)].into_iter().chain(focus.iter().map(|skill| (*skill, 0.7 / focus.len() as f64))) {
        match shares.iter_mut().find(|(known, _)| known == skill) {
            Some((_, sum)) => *sum += share,
            None => shares.push((skill.into(), share)),
        }
    }
    let own = |skill: &str| LEVEL_NAMES.iter().position(|name| skill.rsplit('/').next() == Some(*name)).map_or(0.0, |i| unit.skill_experience(i));
    Ok(shares.into_iter().map(|(skill, share)| { let worn = own(&skill); (skill, share * (1.0 + bonus + stats.combat_experience) * (1.0 + worn)) }).collect())
}

/// Average experience a run, by skill.
fn run_xp(floors: &[FloorReport], prepared: &Prepared, shares: &[Result<Shares, String>]) -> Result<Value, Failure> {
    let mut xp: Vec<(&str, f64)> = Vec::new();
    let mut add = |skill, amount: f64| {
        if amount > 0.0 {
            match xp.iter_mut().find(|(known, _)| *known == skill) {
                Some((_, sum)) => *sum += amount,
                None => xp.push((skill, amount)),
            }
        }
    };
    for FloorReport { levels, arrive, cleared, .. } in floors {
        for (room, cleared) in cleared {
            let base = XP_PER_ROOM_LEVEL * arrive * cleared;
            if let Some(skill) = prepared.skills.iter().find(|s| s.hrid == room) {
                add(skill.hrid, base * skill.xp);
                continue;
            }
            let here = |f: &&Fought| f.monster == room && (f.range.low..=f.range.high).contains(&levels.0.into());
            let Some(fought) = prepared.fought.iter().find(here).filter(|_| base > 0.0) else { continue };
            for (skill, share) in shares[fought.kit].as_ref().map_err(|why| Failure::Error(why.clone()))? {
                add(skill, base * share);
            }
        }
    }
    Ok(xp.into_iter().map(|(skill, amount)| (skill.to_string(), num(amount))).collect())
}

/// `shares`: of each loadout. None: the page knows no game snapshot to take the bonuses from.
async fn run(io: Io, prepared: Prepared, shares: Option<Vec<Result<Shares, String>>>, seed: f64) -> Result<Value, Failure> {
    let Prepared { setup, fought, skills, .. } = &prepared;
    let of = |f: &Fought| Range { id: format!("{}:{}", f.monster, f.range.depth), monster: f.monster, party: setup.kits[f.kit].party.clone(), low: f.range.low, high: f.range.high, hint: Some(f.range.high.min(200) as f64) };
    let ranges: Vec<Range> = fought.iter().map(of).collect();
    let look = Look { target: setup.target, attempts: setup.attempts * 5.0, crates: &setup.crates, seed, fill: Fill::Steps };
    let found = find_limits(&io, &ranges, look, |round, done, total| {
        let progress = js::min(0.95, js::max(f64::from(round) / 12.0, done as f64 / total as f64));
        io.progress(obj!({ "stage": "levels", "label": format!("round {round} · {done}/{total} loadouts settled"), "progress": num(progress) }));
    })
    .await?;

    let (lowest, highest) = (i64::from(floor_levels(1).0), MAX_ROOM_LEVEL as i64);
    let mut rows: Vec<Value> = Vec::new();
    // Every room at every level once: the runs ask for millions. A room with nothing assigned is left out of the draw (and named in
    // `missing`), not counted as closed.
    let mut rooms: Vec<String> = Vec::new();
    let mut tables: HashMap<&str, Vec<f64>> = HashMap::new();
    let mut table = |room: &'static str, low: i64, high: i64, seconds_at: &dyn Fn(i64) -> f64| {
        let cells = tables.entry(room).or_insert_with(|| {
            rooms.push(room.into());
            vec![f64::INFINITY; highest as usize + 1]
        });
        for level in low..=high {
            cells[level as usize] = seconds_at(level);
        }
    };
    for Skill { hrid, name, stats, .. } in skills {
        let at = |level: i64| skilling_room(hrid, level as f64, stats);
        let limit = highest_level(lowest, highest, |level| setup.target.met(&at(level)));
        table(hrid, lowest, highest, &|level| if level > limit { f64::INFINITY } else { at(level).seconds });
        let (level, odds) = (limit.max(lowest), at(limit.max(lowest)));
        rows.push(obj!({
            "hrid": *hrid, "kind": "skilling", "depth": 0, "low": lowest, "high": highest, "kit": name.clone(), "limit": limit,
            "at": obj!({ "level": level, "chance": num(odds.chance), "seconds": num(odds.seconds) }),
        }));
    }
    for (Fought { monster, range: DepthRange { depth, low, high, .. }, kit }, found) in fought.iter().zip(&found) {
        table(monster, *low, *high, &|level| found.seconds_at(level));
        let at = found.samples.iter().rfind(|s| s.level <= found.limit.max(*low));
        rows.push(obj!({
            "hrid": *monster, "kind": "combat", "depth": *depth, "low": *low, "high": *high, "kit": setup.kits[*kit].name.as_str(), "limit": found.limit,
            "at": at.map_or("@undefined".into(), |s| s.to_json()), "samples": found.samples.iter().map(|s| s.to_json()).collect::<Vec<_>>(),
        }));
    }
    let seconds_at = |room: &str, level: u32| tables.get(room).and_then(|cells| cells.get(level as usize)).copied().unwrap_or(f64::INFINITY);
    let maze = RunOptions { rooms, ..setup.supplies.clone() };
    let floors = run_depth(seconds_at, &maze);
    let short = short_share(&floors);
    let mut result = Map::new();
    put(&mut result, "rows", rows.into());
    put(&mut result, "floors", floors.iter().map(floor_json).collect());
    put(&mut result, "torchesShort", (short > SHORT_RUNS).then(|| obj!({ "share": num(short), "rushFloor": rush_that_lasts(seconds_at, &maze) })).into());
    put(&mut result, "xp", shares.map(|shares| run_xp(&floors, &prepared, &shares)).transpose()?.into());
    // The last floor any run gets to, as the game counts its highest floor: arriving is enough.
    put(&mut result, "deepest", floors.last().map_or(0, |f| f.floor).into());
    result.extend(prepared.echo());
    Ok(result.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::optimizer::exec::Search;
    use crate::test_support::{answer, catalog, data, lab_player as player, room_clears, room_level};
    use serde_json::json;

    const SWORD: &str = "/items/cheese_sword";

    fn body(more: Value) -> Value {
        let mut rooms: Map<String, Value> = LAB_MONSTERS.iter().map(|m| (m.to_string(), json!(["A", "B"]))).collect();
        rooms["/monsters/mimic"] = json!(["A", "A"]);
        rooms["/monsters/siren"] = json!(["gone", null]);
        let mut body = json!({ "kits": { "A": { "player": player(SWORD) }, "B": { "player": player("/items/azure_sword") } }, "rooms": rooms, "swapFloor": 10,
            "skills": { "/skills/milking": { "name": "M", "level": 300, "efficiency": 0.5, "speed": 1, "success": 0.2, "double": 0 } } });
        body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        body
    }

    fn result(more: Value, seconds: impl Fn(f64) -> f64) -> Value {
        let planned = plan(Some(data()), catalog(), &body(more)).unwrap();
        answer(Search::new(planned.evaluator, planned.run), |job| Ok(room_clears(seconds(room_level(job))))).unwrap()
    }

    // Full Run: one range per loadout, split only where the two differ, and unknown rooms are named
    #[test]
    fn a_range_per_loadout_split_only_where_the_two_differ() {
        let echo = preview(catalog(), &body(json!({}))).unwrap();
        assert_eq!((&echo["rooms"], &echo["workload"]), (&json!(8 * 2 + 1 + 1), &json!({ "total": 17 * 9 })));
        let missing = echo["missing"].as_array().unwrap();
        assert!(missing.len() == 9 + 1 && missing.contains(&json!("/monsters/siren")));

        let to_230 = |level: f64| if level <= 230.0 { 60.0 } else { 500.0 };
        let run = result(json!({}), to_230);
        let cyclops: Vec<&Value> = run["rows"].as_array().unwrap().iter().filter(|r| r["hrid"] == "/monsters/cyclops").collect();
        assert_eq!(cyclops.iter().map(|r| json!([r["kit"], r["low"], r["high"]])).collect::<Vec<_>>(), [json!(["A", 20, 199]), json!(["B", 200, 500])]);
        assert_eq!(cyclops[0]["limit"], 199);
        assert!((229..=230).contains(&cyclops[1]["limit"].as_i64().unwrap()));
        let floors = run["floors"].as_array().unwrap();
        assert!(run["deepest"].as_u64().unwrap() >= 12, "every room to 230 and twelve shrouds: past floor 11");
        assert_eq!(run["deepest"], floors.iter().rfind(|f| f["arrive"].as_f64().unwrap() > 0.0).unwrap()["floor"], "the last floor any run gets to");
        assert_eq!(run["supplies"], json!({ "rushFloor": 4, "torches": 400.0, "shrouds": 12.0, "torch": "/items/expert_torch" }));
        assert!(run["torchesShort"].is_null());
        let few = result(json!({ "supplies": { "torches": 250 } }), to_230);
        assert!(few["torchesShort"]["share"].as_f64().unwrap() > SHORT_RUNS && few["torchesShort"]["rushFloor"].as_u64() > few["supplies"]["rushFloor"].as_u64());

        // No snapshot, no experience; with one, milking to its limit and the sword's style, bonuses applied to every room.
        assert!(run["xp"].is_null());
        let [plain, half] = [0.0, 0.5].map(|bonus| result(json!({ "combatXpBonus": bonus }), |_| 60.0)["xp"].take());
        assert!((half["/skills/melee"].as_f64().unwrap() / plain["/skills/melee"].as_f64().unwrap() - 1.5).abs() < 1e-9);
        assert_eq!(half["/skills/milking"], plain["/skills/milking"]);
    }

    #[test]
    fn supplies_are_taken_from_the_request_and_no_loadout_or_room_is_refused() {
        assert_eq!(preview(catalog(), &body(json!({ "supplies": { "rushFloor": 6, "torch": "x" } }))).unwrap()["supplies"]["rushFloor"], 6);
        let refused = |more| plan(Some(data()), catalog(), &body(more)).err().map(|f| f.message().0.to_string());
        assert_eq!(refused(json!({ "kits": {} })).unwrap(), "This character has no combat loadout");
        assert_eq!(refused(json!({ "rooms": {}, "skills": {} })).unwrap(), "Assign a loadout to at least one room");
    }

    // experience: standing buffs, the right crate for each kind of room, and the 30/70 split (the combat half; the rest: ui/tests/labPlan.test.mjs)
    #[test]
    fn combat_experience_is_split_30_to_70() {
        let mut archer = player(SWORD);
        archer["equipment"] = json!({ "/equipment_types/two_hand": { "hrid": "/items/cursed_bow", "enhancementLevel": 0 }, "/equipment_types/charm": { "hrid": "/items/expert_ranged_charm", "enhancementLevel": 0 } });
        let ranged = combat_xp(data(), &archer, 0.65).unwrap();
        assert!(ranged.len() == 1 && ranged[0].0 == "/skills/ranged" && (ranged[0].1 - 1.65 * 1.05).abs() < 1e-9, "{ranged:?}");
        let xp = combat_xp(data(), &player(SWORD), 0.65).unwrap();
        assert!((xp.iter().map(|(_, x)| x).sum::<f64>() - 1.65).abs() < 1e-9);
        let of = |skill: &str| xp.iter().find(|(s, _)| s == skill).map_or(0.0, |(_, x)| x / 1.65);
        assert!(["/skills/melee", "/skills/attack"].iter().any(|s| (of(s) - (0.3 + 0.14)).abs() < 1e-9), "no charm: the rest is spread over five skills");
    }
}
