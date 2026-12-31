//! One synchronous function call as JSON text, for everything that is not a simulation (that is lib.rs `run`):
//!   `{"fn":name,"args":{…}}` -> `{"ok":true,"value":…}` or `{"ok":false,"error","errorKind","status"?,"extra"?}`.
//! undefined, NaN and the infinities travel as "@undefined", "@NaN", "@Infinity" and "@-Infinity", both ways (shared/wasm.js).

use crate::catalog::Catalog;
use crate::data::GameData;
use crate::labyrinth::{self as lab, FloorReport, RoomOdds, RunOptions, SkillStats, Target};
use crate::{guild_trial, js};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

/// What a call throws in JS.
#[derive(Debug)]
pub enum Failure {
    Error(String),
    Type(String),
    Range(String),
    /// An answer to a bad request: an Error with an HTTP status and more fields for the reply.
    Refusal { message: String, status: u16, extra: Map<String, Value> },
    Abort(String),
}

/// What one realm keeps between calls.
#[derive(Default)]
pub struct Session {
    pub catalog: Catalog,
}

/// Never panics on bad input.
pub fn call(_data: Option<&GameData>, session: &mut Session, request: &str) -> String {
    #[derive(serde::Deserialize)]
    struct Call {
        #[serde(rename = "fn")]
        name: String,
        #[serde(default)]
        args: Map<String, Value>,
    }
    let answer = serde_json::from_str::<Call>(request)
        .map_err(|e| Failure::Error(format!("csim call: {e}")))
        .and_then(|c| dispatch(session, &c.name, c.args));
    match answer {
        Ok(value) => json!({ "ok": true, "value": value }),
        Err(Failure::Refusal { message, status, extra }) => json!({ "ok": false, "error": message, "errorKind": "Error", "status": status, "extra": extra }),
        Err(Failure::Type(m)) => json!({ "ok": false, "error": m, "errorKind": "TypeError" }),
        Err(Failure::Range(m)) => json!({ "ok": false, "error": m, "errorKind": "RangeError" }),
        Err(Failure::Error(m) | Failure::Abort(m)) => json!({ "ok": false, "error": m, "errorKind": "Error" }),
    }
    .to_string()
}

fn dispatch(session: &mut Session, name: &str, mut args: Map<String, Value>) -> Result<Value, Failure> {
    let each = |key: &str, f: &dyn Fn(f64) -> Value| Ok(Value::Array(numbers(&args, key)?.into_iter().map(f).collect()));
    match name {
        "constants" => constants(text(&args, "module")?),
        "catalog.load" => match args.remove("maps") {
            Some(Value::Object(maps)) => {
                session.catalog.load(maps);
                Ok(Value::Null)
            }
            _ => Err(wrong("maps", "an object")),
        },
        "lab.gridSize" => Ok(lab::grid_size(float(&args, "floor")? as u32).into()),
        "lab.floorLevels" => Ok(json!(lab::floor_levels(float(&args, "floor")? as u32))),
        "lab.floorCleared" => Ok(num(lab::floor_cleared(float(&args, "level")?))),
        "lab.secondsPerClear" => Ok(num(lab::seconds_per_clear(float(&args, "chance")?, float(&args, "attemptSeconds")?))),
        "lab.meetsTarget" => {
            let odds = object(&args, "options")?;
            Ok(target(&args)?.met(&RoomOdds { chance: float(odds, "chance")?, seconds: float(odds, "seconds")? }).into())
        }
        "lab.skillingRoom" => {
            let odds = lab::skilling_room(text(&args, "skillHrid")?, float(&args, "roomLevel")?, &skill_stats(&args)?);
            Ok(json!({ "chance": num(odds.chance), "seconds": num(odds.seconds) }))
        }
        // The highest level in low..=high at which a skilling room meets the target.
        "lab.skillingLimit" => {
            let (skill, stats, target) = (text(&args, "skillHrid")?, skill_stats(&args)?, target(&args)?);
            Ok(lab::highest_level(float(&args, "low")? as i64, float(&args, "high")? as i64, |level| target.met(&lab::skilling_room(skill, level as f64, &stats))).into())
        }
        "lab.roomsAtLevel" => Ok(num(lab::rooms_at_level(float(&args, "level")?, float(&args, "rushFloor")?))),
        "lab.runDepth" => Ok(lab::run_depth(seconds_at(&args)?, &run_options(&args)?).iter().map(floor_json).collect()),
        "lab.shortShare" => {
            let floor = |f: &Value| f.as_object().ok_or_else(|| wrong("floors", "objects")).and_then(|f| Ok(FloorReport { arrive: float(f, "arrive")?, short: float(f, "short")?, ..Default::default() }));
            Ok(num(lab::short_share(&list(&args, "floors")?.iter().map(floor).collect::<Result<Vec<_>, _>>()?)))
        }
        "lab.rushThatLasts" => Ok(json!(lab::rush_that_lasts(seconds_at(&args)?, &run_options(&args)?))),
        // The JavaScript behaviour later ports lean on, callable so that fixtures/golden can check it on both targets.
        "js.numStr" => each("xs", &|x| js::num_str(x).into()),
        "js.toFixed" => {
            let d = number(args.get("d").unwrap_or(&Value::Null)).filter(|d| (0.0..=100.0).contains(d)).ok_or_else(|| wrong("d", "0 to 100"))?;
            each("xs", &|x| js::to_fixed(x, d as usize).into())
        }
        "js.localeCompare" => {
            let a = text(&args, "a")?;
            list(&args, "bs")?.iter().map(|b| b.as_str().map(|b| json!(js::locale_compare(a, b) as i32)).ok_or_else(|| wrong("bs", "strings"))).collect()
        }
        "js.sort" => sort(&args),
        "lab.highestLevel" => {
            let limit = float(&args, "limit")? as i64;
            Ok(lab::highest_level(float(&args, "low")? as i64, float(&args, "high")? as i64, |level| level <= limit).into())
        }
        "math.exp" => each("xs", &|x| num(js::exp(x))),
        "math.log" => each("xs", &|x| num(js::ln(x))),
        "math.log10" => each("xs", &|x| num(js::log10(x))),
        "math.sin" => each("xs", &|x| num(js::sin(x))),
        "math.pow" => Ok(numbers(&args, "xs")?.into_iter().zip(numbers(&args, "ys")?).map(|(x, y)| num(js::pow(x, y))).collect()),
        _ => Err(Failure::Error(format!("csim call: no function {name:?}"))),
    }
}

/// A JS module's exported constants.
fn constants(module: &str) -> Result<Value, Failure> {
    match module {
        "labyrinth" => {
            let supplies = RunOptions::default();
            Ok(json!({
                "DEFAULT_SUPPLIES": { "rushFloor": supplies.rush_floor, "torches": supplies.torches, "torch": supplies.torch, "shrouds": supplies.shrouds },
                "LAB_MONSTERS": lab::LAB_MONSTERS,
                "LAB_ROOMS": supplies.rooms,
                "LAB_SKILLS": lab::LAB_SKILLS,
                "MAX_FLOOR": lab::MAX_FLOOR,
                "ROOM_SECONDS": lab::ROOM_SECONDS,
                "SHORT_RUNS": lab::SHORT_RUNS,
                "TORCH_PRESERVE": lab::TORCH_PRESERVE.iter().map(|(hrid, keep)| (hrid.to_string(), json!(keep))).collect::<Map<_, _>>(),
                "XP_PER_ROOM_LEVEL": lab::XP_PER_ROOM_LEVEL,
            }))
        }
        "trialLadder" => Ok(json!({
            "TRIAL_DURATION_NS": guild_trial::TRIAL_DURATION_NS,
            "TRIAL_MAX_TIER": guild_trial::MAX_TIER,
            "TRIAL_START_TIER": guild_trial::START_TIER,
            "TRIAL_TIER_STEP": guild_trial::TIER_STEP,
        })),
        _ => Err(Failure::Error(format!("csim call: no constants for {module:?}"))),
    }
}

/// `target`: `{ mode: "time" | "clear", value }`.
fn target(args: &Map<String, Value>) -> Result<Target, Failure> {
    let target = object(args, "target")?;
    let value = float(target, "value")?;
    Ok(if target.get("mode").and_then(Value::as_str) == Some("time") { Target::Time(value) } else { Target::Chance(value) })
}

fn skill_stats(args: &Map<String, Value>) -> Result<SkillStats, Failure> {
    let stats = object(args, "options")?;
    let ratio = |key| float_or(stats, key, 0.0);
    Ok(SkillStats { level: float(stats, "level")?, efficiency: ratio("efficiency")?, speed: ratio("speed")?, success: ratio("success")?, double: ratio("double")? })
}

/// `tables`: `{ room: [seconds at level 0, 1, …] }`, @Infinity for a room that cannot be cleared, as is any level past the end.
fn seconds_at(args: &Map<String, Value>) -> Result<impl Fn(&str, u32) -> f64, Failure> {
    let tables = object(args, "tables")?;
    let tables = tables.keys().map(|room| Ok((room.clone(), numbers(tables, room)?))).collect::<Result<HashMap<_, _>, Failure>>()?;
    Ok(move |room: &str, level: u32| tables.get(room).and_then(|t| t.get(level as usize)).copied().unwrap_or(f64::INFINITY))
}

fn run_options(args: &Map<String, Value>) -> Result<RunOptions, Failure> {
    let (options, d) = (object(args, "options")?, RunOptions::default());
    let whole = |key, default: u32| float_or(options, key, default.into()).map(|n| n as u32);
    Ok(RunOptions {
        rooms: if options.contains_key("rooms") { list(options, "rooms")?.iter().map(|r| r.as_str().map(String::from).ok_or_else(|| wrong("rooms", "strings"))).collect::<Result<_, _>>()? } else { d.rooms },
        runs: whole("runs", d.runs)?,
        max_floor: whole("maxFloor", d.max_floor)?,
        seed: whole("seed", d.seed)?,
        rush_floor: whole("rushFloor", d.rush_floor)?,
        torches: float_or(options, "torches", d.torches)?,
        torch: if options.contains_key("torch") { text(options, "torch")?.into() } else { d.torch },
        shrouds: float_or(options, "shrouds", d.shrouds)?,
    })
}

fn floor_json(f: &FloorReport) -> Value {
    json!({
        "floor": f.floor, "levels": f.levels, "open": num(f.open), "arrive": num(f.arrive), "cross": num(f.cross), "short": num(f.short), "torches": num(f.torches),
        "shrouds": num(f.shrouds), "treasure": num(f.treasure), "chests": num(f.chests), "boxes": num(f.boxes), "combatBoxes": num(f.combat_boxes),
        "tokens": num(f.tokens), "runes": num(f.runes), "minutes": num(f.minutes),
        "cleared": f.cleared.iter().map(|(room, levels)| (room.clone(), num(*levels))).collect::<Map<_, _>>(),
    })
}

/// `items` sorted as `by` says: the order as indexes, or for "utf16" (a bare `.sort()`) the strings themselves.
fn sort(args: &Map<String, Value>) -> Result<Value, Failure> {
    let (by, items) = (text(args, "by")?, list(args, "items")?);
    if matches!(by, "locale" | "utf16") {
        let strings: Vec<&str> = items.iter().map(|v| v.as_str().ok_or_else(|| wrong("items", "strings"))).collect::<Result<_, _>>()?;
        let mut order: Vec<usize> = (0..strings.len()).collect();
        if by == "locale" {
            js::sort_js(&mut order, |a, b| js::locale_compare(strings[*a], strings[*b]) as i32 as f64);
            return Ok(json!(order));
        }
        js::sort_js(&mut order, |a, b| strings[*a].encode_utf16().cmp(strings[*b].encode_utf16()) as i32 as f64);
        return Ok(order.into_iter().map(|i| strings[i]).collect());
    }
    let keys = numbers(args, "items")?;
    let sign = match by {
        "ascending" => 1.0,
        "descending" | "descendingOrZero" => -1.0,
        _ => return Err(wrong("by", "a known order")),
    };
    let mut order: Vec<usize> = (0..keys.len()).collect();
    js::sort_js(&mut order, |a, b| sign * (keys[*a] - keys[*b]));
    Ok(json!(order))
}

/// A number for the reply.
pub fn num(x: f64) -> Value {
    if x.is_finite() { x.into() } else { format!("@{}", js::num_str(x)).into() }
}

/// A number out of the arguments; null is 0, as in JS arithmetic.
pub fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Null => Some(0.0),
        Value::String(s) => match s.as_str() {
            "@NaN" | "@undefined" => Some(f64::NAN),
            "@Infinity" => Some(f64::INFINITY),
            "@-Infinity" => Some(f64::NEG_INFINITY),
            "@-0" => Some(-0.0),
            _ => None,
        },
        _ => None,
    }
}

fn wrong(key: &str, want: &str) -> Failure {
    Failure::Type(format!("csim call: {key} must be {want}"))
}

fn text<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a str, Failure> {
    args.get(key).and_then(Value::as_str).ok_or_else(|| wrong(key, "a string"))
}

fn list<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a Vec<Value>, Failure> {
    args.get(key).and_then(Value::as_array).ok_or_else(|| wrong(key, "an array"))
}

fn object<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a Map<String, Value>, Failure> {
    args.get(key).and_then(Value::as_object).ok_or_else(|| wrong(key, "an object"))
}

fn float(args: &Map<String, Value>, key: &str) -> Result<f64, Failure> {
    args.get(key).and_then(number).ok_or_else(|| wrong(key, "a number"))
}

/// A number, or the default of an argument left out or undefined.
fn float_or(args: &Map<String, Value>, key: &str, default: f64) -> Result<f64, Failure> {
    if args.get(key).is_none_or(|v| v == "@undefined") { Ok(default) } else { float(args, key) }
}

fn numbers(args: &Map<String, Value>, key: &str) -> Result<Vec<f64>, Failure> {
    list(args, key)?.iter().map(|v| number(v).ok_or_else(|| wrong(key, "numbers"))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bad_call_is_answered_not_a_panic() {
        let mut s = Session::default();
        for (request, kind) in [
            ("", "Error"), ("[]", "Error"), ("{\"fn\":\"nope\"}", "Error"), ("{\"fn\":\"constants\",\"args\":{\"module\":\"nope\"}}", "Error"),
            ("{\"fn\":\"js.numStr\"}", "TypeError"), ("{\"fn\":\"js.toFixed\",\"args\":{\"xs\":[1],\"d\":-1}}", "TypeError"), ("{\"fn\":\"catalog.load\",\"args\":{\"maps\":3}}", "TypeError"),
            ("{\"fn\":\"lab.runDepth\",\"args\":{\"tables\":{\"a\":3},\"options\":{}}}", "TypeError"), ("{\"fn\":\"lab.skillingRoom\",\"args\":{\"skillHrid\":\"a\",\"roomLevel\":1,\"options\":{}}}", "TypeError"),
        ] {
            let reply: Value = serde_json::from_str(&call(None, &mut s, request)).unwrap();
            assert_eq!((&reply["ok"], reply["errorKind"].as_str()), (&json!(false), Some(kind)), "{request}: {reply}");
        }
        assert_eq!(call(None, &mut s, "{\"fn\":\"catalog.load\",\"args\":{\"maps\":{\"a\":{}}}}"), "{\"ok\":true,\"value\":null}");
        assert!(s.catalog.get("a").is_ok());
    }
}
