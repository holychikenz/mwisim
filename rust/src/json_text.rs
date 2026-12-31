//! JSON as JavaScript writes and walks it: number text, and integer keys first. crates/csim-gen compiles this file too (it cannot depend on
//! this crate, see there), so it uses nothing of the crate.

use serde_json::Value;

/// JS `String(x)`.
pub fn num_str(x: f64) -> String {
    if x.is_nan() { return "NaN".into(); }
    if x.is_infinite() { return if x > 0.0 { "Infinity" } else { "-Infinity" }.into(); }
    if x == 0.0 { return "0".into(); }
    let e = format!("{:e}", x.abs());
    let (m, exp) = e.split_once('e').unwrap();
    let mut digits: String = m.chars().filter(|c| *c != '.').collect();
    // Two shortest forms equally near x (…5 exactly): V8 takes the even last digit, Rust the upper.
    let k = digits.len();
    if digits.as_bytes()[k - 1] % 2 == 1 {
        let exact: String = format!("{:.60e}", x.abs()).split('e').next().unwrap().chars().filter(|c| *c != '.').collect();
        if exact.as_bytes()[k] == b'5' && exact.as_bytes()[k + 1..].iter().all(|b| *b == b'0') {
            let even = &exact[..k];
            if format!("{}.{}e{exp}", &even[..1], &even[1..]).parse() == Ok(x.abs()) { digits = even.into(); }
        }
    }
    let (k, n) = (digits.len() as i32, exp.parse::<i32>().unwrap() + 1);
    let body = if k <= n && n <= 21 { format!("{digits}{}", "0".repeat((n - k) as usize)) }
        else if 0 < n && n <= 21 { format!("{}.{}", &digits[..n as usize], &digits[n as usize..]) }
        else if -6 < n && n <= 0 { format!("0.{}{digits}", "0".repeat(-n as usize)) }
        else { let s = if n > 0 { '+' } else { '-' }; let m = if k == 1 { digits.clone() } else { format!("{}.{}", &digits[..1], &digits[1..]) }; format!("{m}e{s}{}", (n - 1).abs()) };
    if x < 0.0 { format!("-{body}") } else { body }
}

/// A JS array index key ("0", "1", ... below 2^32 - 1). Such keys enumerate
/// first, ascending, in every JS object regardless of insertion order.
pub fn is_array_index(k: &str) -> bool {
    let b = k.as_bytes();
    if b.is_empty() || b.len() > 10 {
        return false;
    }
    if b == b"0" {
        return true;
    }
    if b[0] == b'0' || !b.iter().all(|c| c.is_ascii_digit()) {
        return false;
    }
    k.parse::<u64>().map(|n| n < 4294967295).unwrap_or(false)
}

/// `Object.entries(v || {})`, in the order JS walks an object: integer keys first, by value.
#[inline(never)]
pub fn entries(v: Option<&Value>) -> Vec<(&String, &Value)> {
    let mut all: Vec<_> = v.and_then(Value::as_object).into_iter().flatten().collect();
    if all.iter().any(|(k, _)| is_array_index(k)) {
        all.sort_by_key(|(k, _)| if is_array_index(k) { k.parse().unwrap_or(0) } else { u64::MAX });
    }
    all
}

/// `JSON.stringify(v, null, step)`.
pub fn json(v: &Value, step: Option<usize>) -> String {
    let mut out = String::new();
    write(v, step, 0, &mut out);
    out
}

fn write(v: &Value, step: Option<usize>, depth: usize, out: &mut String) {
    let line = |depth: usize, out: &mut String| {
        if let Some(step) = step {
            out.push('\n');
            out.extend(std::iter::repeat_n(' ', step * depth));
        }
    };
    match v {
        Value::Number(n) => out.push_str(&num_str(n.as_f64().unwrap_or(f64::NAN))),
        Value::Array(all) if !all.is_empty() => {
            for (i, v) in all.iter().enumerate() {
                out.push(if i == 0 { '[' } else { ',' });
                line(depth + 1, out);
                write(v, step, depth + 1, out);
            }
            line(depth, out);
            out.push(']');
        }
        Value::Object(fields) if !fields.is_empty() => {
            for (i, (k, v)) in entries(Some(v)).into_iter().enumerate() {
                out.push(if i == 0 { '{' } else { ',' });
                line(depth + 1, out);
                out.push_str(&Value::from(k.as_str()).to_string());
                out.push_str(if step.is_some() { ": " } else { ":" });
                write(v, step, depth + 1, out);
            }
            line(depth, out);
            out.push('}');
        }
        _ => out.push_str(&v.to_string()),
    }
}
