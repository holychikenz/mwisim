//! One synchronous function call as JSON text, for everything that is not a simulation (that is lib.rs `run`):
//!   `{"fn":name,"args":{…}}` -> `{"ok":true,"value":…}` or `{"ok":false,"error","errorKind","status"?,"extra"?}`.
//! undefined, NaN and the infinities travel as "@undefined", "@NaN", "@Infinity" and "@-Infinity", both ways (shared/wasm.js).

use crate::catalog::Catalog;
use crate::data::GameData;
use crate::{guild_trial, js};
use serde_json::{json, Map, Value};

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
        "trialLadder" => Ok(json!({
            "TRIAL_DURATION_NS": guild_trial::TRIAL_DURATION_NS,
            "TRIAL_MAX_TIER": guild_trial::MAX_TIER,
            "TRIAL_START_TIER": guild_trial::START_TIER,
            "TRIAL_TIER_STEP": guild_trial::TIER_STEP,
        })),
        _ => Err(Failure::Error(format!("csim call: no constants for {module:?}"))),
    }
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
        ] {
            let reply: Value = serde_json::from_str(&call(None, &mut s, request)).unwrap();
            assert_eq!((&reply["ok"], reply["errorKind"].as_str()), (&json!(false), Some(kind)), "{request}: {reply}");
        }
        assert_eq!(call(None, &mut s, "{\"fn\":\"catalog.load\",\"args\":{\"maps\":{\"a\":{}}}}"), "{\"ok\":true,\"value\":null}");
        assert!(s.catalog.get("a").is_ok());
    }
}
