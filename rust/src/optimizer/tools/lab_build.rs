//! The best build for each ticked labyrinth monster from what the character owns: one build per monster, or two with a swap floor, the
//! first the fastest on average over the rooms below it, of those that meet the target in all of them, and the second for depth beyond.
//! The search per build is lab.rs `best_build`.

use crate::api::{num, obj, put, to_number, Failure};
use crate::catalog::Catalog;
use crate::js;
use crate::labyrinth::LAB_MONSTERS;
use crate::optimizer::exec::{join_all, Io, Planned};
use crate::optimizer::lab::{best_build, depth_ranges, Means, Setup, Wanted, MAX_ROUNDS};
use crate::optimizer::scan::seed_base;
use crate::optimizer::tool::refusal;
use serde_json::{Map, Value};
use std::cell::{Cell, RefCell};

/// One build's batches are smaller than the pool.
const SIDE_BY_SIDE: usize = 4;
/// Between the seeds of two builds.
const SEED_STEP: f64 = 1_000_000.0;

struct Prepared {
    setup: Setup,
    builds: Vec<Wanted>,
    starts: usize,
}

impl Prepared {
    fn of(catalog: &Catalog, body: &Value) -> Result<Prepared, Failure> {
        let setup = Setup::of(catalog, body)?;
        let asked = super::texts(body, "monsters");
        let starts = to_number(body.get("starts")).floor();
        let wanted = |(monster, rooms): (&&'static str, &[Option<usize>; 2])| {
            let (monster, rooms) = (*monster, *rooms);
            depth_ranges(setup.swap_floor).into_iter().map(move |range| Wanted { id: format!("{monster}:{}", range.depth), monster, range, assigned: rooms[range.depth as usize].or(rooms[0]) })
        };
        let ticked = |(monster, _): &(&&'static str, _)| asked.as_ref().is_none_or(|asked| asked.contains(**monster));
        let builds = LAB_MONSTERS.iter().zip(&setup.rooms).filter(ticked).flat_map(wanted).collect();
        Ok(Prepared { builds, setup, starts: js::min(4.0, js::max(1.0, if js::truthy(starts) { starts } else { 2.0 })) as usize })
    }

    fn echo(&self) -> Map<String, Value> {
        let mut echo = self.setup.echo();
        put(&mut echo, "starts", self.starts.into());
        put(&mut echo, "builds", self.builds.len().into());
        put(&mut echo, "kits", self.setup.kits.len().into());
        echo
    }
}

pub fn preview(catalog: &Catalog, body: &Value) -> Result<Map<String, Value>, Failure> {
    Ok(Prepared::of(catalog, body)?.echo())
}

pub fn plan(catalog: &Catalog, body: &Value) -> Result<Planned, Failure> {
    let prepared = Prepared::of(catalog, body)?;
    if prepared.builds.is_empty() {
        return Err(refusal("Tick at least one monster", Map::new()));
    }
    let of = |key: &str| body.get(key).cloned().unwrap_or_default();
    let means = Means { catalog: catalog.clone(), owned: of("owned"), abilities: of("ownedAbilities"), starts: prepared.starts };
    let (start, evaluator, seed) = (prepared.echo().into(), prepared.setup.evaluator("Lab build search cancelled"), seed_base(body));
    Ok(Planned { start, evaluator, run: Box::new(move |io| Box::pin(run(io, prepared, means, seed))) })
}

/// `io` for one build of several on one pool, whose jobs are told apart by id alone.
fn own(io: &Io, id: &str) -> Io {
    let (pool, prefix) = (io.clone(), format!("{id}|"));
    io.through(move |mut jobs| {
        jobs.iter_mut().for_each(|job| job.id.insert_str(0, &prefix));
        let (pool, prefix) = (pool.clone(), prefix.clone());
        Box::pin(async move {
            let mut results = pool.evaluate(jobs).await?;
            for result in &mut results {
                if let Some(id) = result.id.strip_prefix(&prefix) {
                    result.id = id.into();
                }
            }
            Ok(results)
        })
    })
}

async fn run(io: Io, prepared: Prepared, means: Means, seed: f64) -> Result<Value, Failure> {
    let Prepared { setup, builds, starts } = &prepared;
    // A build's length is not known ahead: its steps count towards the most it can take, and it jumps to whole when it ends.
    let longest = (starts * MAX_ROUNDS * 20) as f64;
    let steps = RefCell::new(vec![0.0; builds.len()]);
    let rows = RefCell::new(vec![Value::Null; builds.len()]);
    let (next, done) = (Cell::new(0), Cell::new(0));
    let report = |label: String| {
        let progress = steps.borrow().iter().fold(0.0, |sum, n| sum + js::min(1.0, n / longest)) / builds.len() as f64;
        io.progress(obj!({ "stage": format!("{}/{} builds", done.get(), builds.len()), "label": label, "progress": num(progress) }));
    };
    let one_by_one = async || {
        while let Some((i, wanted)) = builds.get(next.get()).map(|wanted| (next.replace(next.get() + 1), wanted)) {
            let mut name = wanted.monster.rsplit('/').next().unwrap_or_default().replace('_', " ");
            if let Some(floor) = setup.swap_floor.filter(|_| wanted.range.depth > 0) {
                name.push_str(&format!(" from floor {floor}"));
            }
            let on_step = |label: String| {
                steps.borrow_mut()[i] += 1.0;
                report(format!("{name} · {label}"));
            };
            let best = best_build(&own(&io, &wanted.id), setup, &means, wanted, seed + i as f64 * SEED_STEP, on_step).await?;
            let mut row = Map::new();
            put(&mut row, "id", wanted.id.as_str().into());
            put(&mut row, "monster", wanted.monster.into());
            put(&mut row, "depth", wanted.range.depth.into());
            put(&mut row, "assigned", wanted.assigned.map(|a| setup.kits[a].name.as_str()).into());
            row.extend(best);
            steps.borrow_mut()[i] = longest;
            rows.borrow_mut()[i] = row.into();
            done.set(done.get() + 1);
            report(format!("{name} · done"));
        }
        Ok(())
    };
    join_all((0..SIDE_BY_SIDE).map(|_| one_by_one()).collect()).await?;
    let mut result = Map::new();
    put(&mut result, "rows", rows.take().into());
    result.extend(prepared.echo());
    Ok(result.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::optimizer::exec::Search;
    use crate::test_support::{answer, catalog, lab_player, room_clears, room_level};
    use serde_json::json;

    const SWORD: &str = "/items/cheese_sword";
    const BETTER: &str = "/items/azure_sword";

    // Lab Builds: the request's rush floor weighs the floors, and only below the swap floor
    #[test]
    fn the_rush_floor_weighs_the_floors_and_only_below_the_swap_floor() {
        let rooms: Map<String, Value> = LAB_MONSTERS.iter().map(|m| (m.to_string(), json!(["A", "A"]))).collect();
        let rows = |rush: u32| {
            let body = json!({ "kits": { "A": { "player": lab_player(SWORD) } }, "rooms": rooms, "monsters": ["/monsters/siren"], "swapFloor": 10, "owned": [{ "itemHrid": BETTER, "enhancementLevel": 0 }], "supplies": { "rushFloor": rush } });
            let planned = plan(catalog(), &body).unwrap();
            // Quicker up to floor 5, slower after it: worth it only when the later floors are rushed too.
            let seconds = |job: &crate::optimizer::exec::Job| match job.players[0]["equipment"]["/equipment_types/main_hand"]["hrid"].as_str() {
                Some(SWORD) => 48.0,
                Some(BETTER) => if room_level(job) < 120.0 { 10.0 } else { 70.0 },
                _ => 1000.0,
            };
            answer(Search::new(planned.evaluator, planned.run), |job| Ok(room_clears(seconds(job)))).unwrap()["rows"].take()
        };
        let weapons = |rows: &Value| [0, 1].map(|i| rows[i]["kit"]["equipment"]["/equipment_types/main_hand"]["hrid"].as_str().unwrap().to_string());
        let four = rows(4);
        assert_eq!(weapons(&four), [SWORD, SWORD]);
        assert_eq!(weapons(&rows(9)), [BETTER, SWORD]);
        assert_eq!([0, 1].map(|i| four[i]["after"].get("average").is_some()), [true, false]);
    }

    // Lab Builds refuses with no monster ticked, and previews that as nothing to build
    #[test]
    fn no_monster_ticked_is_refused_and_previewed_as_nothing_to_build() {
        let body = |monsters: Value| json!({ "kits": { "A": { "player": lab_player(SWORD) } }, "monsters": monsters, "swapFloor": 10 });
        assert_eq!(preview(catalog(), &body(json!([]))).unwrap()["builds"], 0);
        assert_eq!(plan(catalog(), &body(json!([]))).err().unwrap().message().0, "Tick at least one monster");
        assert_eq!(preview(catalog(), &body(json!(["/monsters/siren"]))).unwrap()["builds"], 2);
    }
}
