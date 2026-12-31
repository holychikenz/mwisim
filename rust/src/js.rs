//! JavaScript number semantics the port must reproduce exactly (hazards H2, H3, H17).
//! Never call `f64::min`, `f64::max` or `f64::round` from engine code: they
//! disagree with `Math.min`/`Math.max`/`Math.round` on NaN, signed zero and ties.

use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use std::fmt;
use std::rc::Rc;

/// Interned-ish string: cheap to clone, compared by content.
pub type S = Rc<str>;

pub fn s(v: &str) -> S {
    Rc::from(v)
}

pub const MIN_SAFE_INTEGER: f64 = -9007199254740991.0;

/// `Math.pow`. Native `powf` matches V8 on macOS (ResearchPack A) and on linux
/// amd64/aarch64 (rust 1.92, node 26); the native backend's pow guard re-checks;
/// the wasm build imports the host `Math.pow` instead.
#[cfg(not(target_arch = "wasm32"))]
fn pow_uncached(x: f64, y: f64) -> f64 {
    x.powf(y)
}

#[cfg(target_arch = "wasm32")]
fn pow_uncached(x: f64, y: f64) -> f64 {
    crate::wasm::host_pow(x, y)
}

/// `Math.pow`, remembered by argument bits: every attack raises the same few accuracy and
/// evasion ratings to 1.4, and in wasm each miss here is a call out to JS.
pub fn pow(x: f64, y: f64) -> f64 {
    thread_local! {
        // Starts as pow(NaN, NaN) = NaN in every slot, which is true.
        static MEMO: std::cell::RefCell<[(u64, u64, f64); 256]> = const { std::cell::RefCell::new([(u64::MAX, u64::MAX, f64::NAN); 256]) };
    }
    let (xb, yb) = (x.to_bits(), y.to_bits());
    let i = ((xb ^ yb.rotate_left(32)).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56) as usize;
    MEMO.with(|m| {
        let mut m = m.borrow_mut();
        if m[i].0 != xb || m[i].1 != yb {
            m[i] = (xb, yb, pow_uncached(x, y));
        }
        m[i].2
    })
}

/// `Math.round`: ties go towards +Infinity, and a zero result keeps the sign of x.
pub fn round(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let f = x.floor();
    let r = if x - f >= 0.5 { f + 1.0 } else { f };
    if r == 0.0 {
        r.copysign(x)
    } else {
        r
    }
}

/// `Math.min(a, b)`: NaN if either is NaN; -0 is smaller than +0.
pub fn min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a < b {
        a
    } else if b < a {
        b
    } else if a == 0.0 && (a.is_sign_negative() || b.is_sign_negative()) {
        -0.0
    } else {
        a
    }
}

/// `Math.max(a, b)`: NaN if either is NaN; +0 is larger than -0.
pub fn max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a > b {
        a
    } else if b > a {
        b
    } else if a == 0.0 && (a.is_sign_positive() || b.is_sign_positive()) {
        0.0
    } else {
        a
    }
}

/// `x >>> 0`.
pub fn to_u32(x: f64) -> u32 {
    if x.is_finite() { x.trunc().rem_euclid(4294967296.0) as u32 } else { 0 }
}

/// JS truthiness of a number.
pub fn truthy(v: f64) -> bool {
    v != 0.0 && !v.is_nan()
}

/// `String(n)` for the keys the engine forms from numbers (hit damage, tiers).
/// Exact for integers below 1e21; anything else falls back to shortest round-trip.
pub fn num_key(v: f64) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if v == v.trunc() && v.abs() < 1e21 {
        if v == 0.0 {
            return "0".into();
        }
        return format!("{}", v as i128);
    }
    serde_json::to_string(&v).unwrap_or_else(|_| "NaN".into())
}

/// `Math.exp`, `Math.log`, `Math.log10`, `Math.sin`: the host's own on wasm; natively std, which can differ in the last bits.
#[cfg(not(target_arch = "wasm32"))]
mod host {
    pub fn exp(x: f64) -> f64 { x.exp() }
    pub fn ln(x: f64) -> f64 { x.ln() }
    pub fn log10(x: f64) -> f64 { x.log10() }
    pub fn sin(x: f64) -> f64 { x.sin() }
}
#[cfg(not(target_arch = "wasm32"))]
pub use host::{exp, ln, log10, sin};
#[cfg(target_arch = "wasm32")]
pub use crate::wasm::{host_exp as exp, host_log as ln, host_log10 as log10, host_sin as sin};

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
/// JS x.toFixed(d): exact decimal, ties away from zero (Rust's format! rounds exact ties to even).
pub fn to_fixed(x: f64, d: usize) -> String {
    if !(x.abs() < 1e21) { return num_str(x); }
    let full = format!("{:.1100}", x.abs());
    let dot = full.find('.').unwrap();
    let cut = dot + 1 + d;
    let up = full.as_bytes()[cut] >= b'5';
    let mut v: Vec<u8> = full.as_bytes()[..cut].to_vec();
    if up { let mut i = v.len(); loop { if i == 0 { v.insert(0, b'1'); break; } i -= 1; if v[i] == b'.' { continue; } if v[i] == b'9' { v[i] = b'0'; } else { v[i] += 1; break; } } }
    if d == 0 { v.pop(); }
    let s = String::from_utf8(v).unwrap();
    if x < 0.0 { format!("-{s}") } else { s }
}

/// Punctuation and digits in ICU order; letters follow.
const ICU_ASCII: &str = " _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$0123456789";

/// `a.localeCompare(b)` for printable ASCII: letters without case first, then lower case before upper.
/// shortcut: any other character compares by UTF-16 code unit; every id is ASCII, so revisit if names are ever sorted.
pub fn locale_compare(a: &str, b: &str) -> std::cmp::Ordering {
    let printable = |s: &str| s.bytes().all(|c| (b' '..=b'~').contains(&c));
    if !printable(a) || !printable(b) {
        return a.encode_utf16().cmp(b.encode_utf16());
    }
    let rank = |c: u8| ICU_ASCII.bytes().position(|x| x == c).unwrap_or(1000 + c.to_ascii_lowercase() as usize);
    // At the first case difference the lower-case one, the larger byte, comes first.
    a.bytes().map(rank).cmp(b.bytes().map(rank)).then_with(|| b.cmp(a))
}

/// `v.sort(cmp)`, NaN from `cmp` being 0. V8's TimSort step for step (third_party/v8/builtins/array-sort.tq), because several
/// comparators are inconsistent on NaN or null keys and the order then depends on which pairs are compared. Never panics on them.
pub fn sort_js<T>(v: &mut Vec<T>, mut cmp: impl FnMut(&T, &T) -> f64) {
    let order = {
        let mut less = |a: usize, b: usize| cmp(&v[a], &v[b]) < 0.0;
        tim_sort(v.len(), &mut less)
    };
    let mut items: Vec<Option<T>> = v.drain(..).map(Some).collect();
    v.extend(order.into_iter().filter_map(|i| items[i].take()));
}

type Less<'a> = &'a mut dyn FnMut(usize, usize) -> bool;

/// The sorted order of `0..n`, as indexes.
fn tim_sort(n: usize, less: Less) -> Vec<usize> {
    let mut a: Vec<usize> = (0..n).collect();
    let (mut min_run, mut odd) = (n, 0);
    while min_run >= 64 {
        odd |= min_run & 1;
        min_run >>= 1;
    }
    min_run += odd;
    let mut min_gallop = 7;
    let mut runs: Vec<(usize, usize)> = Vec::new(); // (start, length)
    let mut low = 0;
    while low < n {
        let mut len = count_run(&mut a[low..], less);
        let forced = min_run.min(n - low);
        if len < forced {
            insert_rest(&mut a[low..low + forced], len, less);
            len = forced;
        }
        runs.push((low, len));
        low += len;
        // Keep each run longer than the two after it together.
        while runs.len() > 1 {
            let len_at = |i: usize| runs[i].1;
            let mut i = runs.len() - 2;
            let short = |i: usize| i >= 2 && len_at(i - 2) <= len_at(i - 1) + len_at(i);
            if short(i + 1) || short(i) {
                if len_at(i - 1) < len_at(i + 1) {
                    i -= 1;
                }
            } else if len_at(i) > len_at(i + 1) {
                break;
            }
            merge_at(&mut a, &mut runs, i, &mut min_gallop, less);
        }
    }
    while runs.len() > 1 {
        let mut i = runs.len() - 2;
        if i > 0 && runs[i - 1].1 < runs[i + 1].1 {
            i -= 1;
        }
        merge_at(&mut a, &mut runs, i, &mut min_gallop, less);
    }
    a
}

/// The length of the run `a` starts with; a strictly descending one is reversed.
fn count_run(a: &mut [usize], less: Less) -> usize {
    if a.len() < 2 {
        return a.len();
    }
    let descending = less(a[1], a[0]);
    let mut len = 2;
    while len < a.len() && less(a[len], a[len - 1]) == descending {
        len += 1;
    }
    if descending {
        a[..len].reverse();
    }
    len
}

/// Binary insertion of `a[sorted..]` into the sorted `a[..sorted]`.
fn insert_rest(a: &mut [usize], sorted: usize, less: Less) {
    for i in sorted..a.len() {
        let (mut left, mut right) = (0, i);
        while left < right {
            let mid = left + ((right - left) >> 1);
            if less(a[i], a[mid]) { right = mid } else { left = mid + 1 }
        }
        a[left..=i].rotate_right(1);
    }
}

/// Where in the sorted `a` a key belongs, looked for from `hint` outwards: `before(x)` says that x stays before the key.
fn gallop(a: &[usize], hint: usize, mut before: impl FnMut(usize) -> bool) -> usize {
    let (mut last, mut offset) = (0, 1);
    let (mut low, mut high);
    if before(a[hint]) {
        let max = a.len() - hint;
        while offset < max && before(a[hint + offset]) {
            last = offset;
            offset = offset * 2 + 1;
        }
        (low, high) = (hint + last + 1, hint + offset.min(max));
    } else {
        let max = hint + 1;
        while offset < max && !before(a[hint - offset]) {
            last = offset;
            offset = offset * 2 + 1;
        }
        (low, high) = (hint + 1 - offset.min(max), hint - last);
    }
    while low < high {
        let mid = low + ((high - low) >> 1);
        if before(a[mid]) { low = mid + 1 } else { high = mid }
    }
    high
}

/// Before the first element not less than `key`.
fn gallop_left(key: usize, a: &[usize], hint: usize, less: Less) -> usize {
    gallop(a, hint, |x| less(x, key))
}

/// After the last element not greater than `key`.
fn gallop_right(key: usize, a: &[usize], hint: usize, less: Less) -> usize {
    gallop(a, hint, |x| !less(key, x))
}

fn merge_at(a: &mut [usize], runs: &mut Vec<(usize, usize)>, i: usize, min_gallop: &mut usize, less: Less) {
    let ((start, len), (mid, len_b)) = (runs[i], runs[i + 1]);
    runs[i].1 = len + len_b;
    runs.remove(i + 1);
    let skip = gallop_right(a[mid], &a[start..mid], 0, less); // these are in place already
    if skip == len {
        return;
    }
    let len_b = gallop_left(a[mid - 1], &a[mid..mid + len_b], len_b - 1, less);
    if len_b == 0 {
        return;
    }
    let a = &mut a[start + skip..mid + len_b];
    if len - skip <= len_b { merge_low(a, len - skip, min_gallop, less) } else { merge_high(a, len - skip, min_gallop, less) }
}

/// Merge `a[..mid]` and `a[mid..]` from the left, with the left run moved out.
fn merge_low(a: &mut [usize], mid: usize, min_gallop: &mut usize, less: Less) {
    let left = a[..mid].to_vec();
    let (mut i, mut j, mut dest) = (0, mid, 0); // next of the left, of the right, and to write
    a[dest] = a[j];
    (dest, j) = (dest + 1, j + 1);
    'merge: while j < a.len() && left.len() - i > 1 {
        let (mut wins_left, mut wins_right) = (0, 0);
        while wins_left < *min_gallop && wins_right < *min_gallop {
            if less(a[j], left[i]) {
                a[dest] = a[j];
                (dest, j) = (dest + 1, j + 1);
                (wins_left, wins_right) = (0, wins_right + 1);
                if j == a.len() { break 'merge; }
            } else {
                a[dest] = left[i];
                (dest, i) = (dest + 1, i + 1);
                (wins_left, wins_right) = (wins_left + 1, 0);
                if left.len() - i == 1 { break 'merge; }
            }
        }
        *min_gallop += 1;
        loop {
            *min_gallop = (*min_gallop - 1).max(1);
            wins_left = gallop_right(a[j], &left[i..], 0, less);
            a[dest..dest + wins_left].copy_from_slice(&left[i..i + wins_left]);
            (dest, i) = (dest + wins_left, i + wins_left);
            if wins_left > 0 && left.len() - i <= 1 { break 'merge; }
            a[dest] = a[j];
            (dest, j) = (dest + 1, j + 1);
            if j == a.len() { break 'merge; }
            wins_right = gallop_left(left[i], &a[j..], 0, less);
            a.copy_within(j..j + wins_right, dest);
            (dest, j) = (dest + wins_right, j + wins_right);
            if j == a.len() { break 'merge; }
            a[dest] = left[i];
            (dest, i) = (dest + 1, i + 1);
            if left.len() - i == 1 { break 'merge; }
            if wins_left < 7 && wins_right < 7 { break; }
        }
        *min_gallop += 1;
    }
    // One left element, if any, belongs after all of the right; otherwise the right is used up.
    let rest = a.len() - j;
    a.copy_within(j.., dest);
    a[dest + rest..].copy_from_slice(&left[i..]);
}

/// Merge `a[..mid]` and `a[mid..]` from the right, with the right run moved out.
fn merge_high(a: &mut [usize], mid: usize, min_gallop: &mut usize, less: Less) {
    let right = a[mid..].to_vec();
    let (mut i, mut j, mut dest) = (mid, right.len(), a.len()); // one past the next of the left, of the right, and to write
    a[dest - 1] = a[i - 1];
    (dest, i) = (dest - 1, i - 1);
    'merge: while i > 0 && j > 1 {
        let (mut wins_left, mut wins_right) = (0, 0);
        while wins_left < *min_gallop && wins_right < *min_gallop {
            if less(right[j - 1], a[i - 1]) {
                a[dest - 1] = a[i - 1];
                (dest, i) = (dest - 1, i - 1);
                (wins_left, wins_right) = (wins_left + 1, 0);
                if i == 0 { break 'merge; }
            } else {
                a[dest - 1] = right[j - 1];
                (dest, j) = (dest - 1, j - 1);
                (wins_left, wins_right) = (0, wins_right + 1);
                if j == 1 { break 'merge; }
            }
        }
        *min_gallop += 1;
        loop {
            *min_gallop = (*min_gallop - 1).max(1);
            wins_left = i - gallop_right(right[j - 1], &a[..i], i - 1, less);
            a.copy_within(i - wins_left..i, dest - wins_left);
            (dest, i) = (dest - wins_left, i - wins_left);
            if i == 0 { break 'merge; }
            a[dest - 1] = right[j - 1];
            (dest, j) = (dest - 1, j - 1);
            if j == 1 { break 'merge; }
            wins_right = j - gallop_left(a[i - 1], &right[..j], j - 1, less);
            a[dest - wins_right..dest].copy_from_slice(&right[j - wins_right..j]);
            (dest, j) = (dest - wins_right, j - wins_right);
            if wins_right > 0 && j <= 1 { break 'merge; }
            a[dest - 1] = a[i - 1];
            (dest, i) = (dest - 1, i - 1);
            if i == 0 { break 'merge; }
            if wins_left < 7 && wins_right < 7 { break; }
        }
        *min_gallop += 1;
    }
    // One right element, if any, belongs before all of the left; otherwise the left is used up.
    a.copy_within(..i, dest - i);
    a[..j].copy_from_slice(&right[..j]);
}

/// `Number(v)` (ECMAScript ToNumber) for a JSON value: null 0, booleans 1/0,
/// strings by StringToNumber, arrays via their `String()` join, objects NaN.
pub fn number(v: &serde_json::Value) -> f64 {
    use serde_json::Value;
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(st) => string_to_number(st),
        Value::Array(_) => string_to_number(&to_js_string(v, false)),
        Value::Object(_) => f64::NAN,
    }
}

/// `String(v)` for a JSON value, as far as ToNumber can tell (numbers render to a
/// round-trip form, not JS's exact digits). Inside an array join null is "".
fn to_js_string(v: &serde_json::Value, in_array: bool) -> String {
    use serde_json::Value;
    match v {
        Value::Null => if in_array { String::new() } else { "null".into() },
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => {
            let f = n.as_f64().unwrap_or(f64::NAN);
            if f == 0.0 { "0".into() } else { format!("{f:e}") }
        }
        Value::String(st) => st.clone(),
        Value::Array(a) => a.iter().map(|x| to_js_string(x, true)).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// `${v}` for an argument as api.rs takes it, None and "@undefined" being undefined.
pub fn to_text(v: Option<&serde_json::Value>) -> String {
    use serde_json::Value;
    match v {
        None => "undefined".into(),
        Some(Value::Number(n)) => num_str(n.as_f64().unwrap_or(f64::NAN)),
        Some(Value::String(s)) if s == "@-0" => "0".into(),
        Some(Value::String(s)) if matches!(s.as_str(), "@undefined" | "@NaN" | "@Infinity" | "@-Infinity") => s[1..].into(),
        Some(v) => to_js_string(v, false),
    }
}

/// ECMAScript WhiteSpace and LineTerminator (what `String.prototype.trim` strips; not Rust's `trim`, which takes U+0085 and leaves U+FEFF).
fn js_space(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\u{B}' | '\u{C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}' | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}' | '\u{FEFF}')
}

/// `s.trim()`.
pub fn trim(s: &str) -> &str {
    s.trim_matches(js_space)
}

/// `s.trim() === ''`.
pub fn is_blank(s: &str) -> bool {
    s.chars().all(js_space)
}

/// StringToNumber: decimal (with sign, `Infinity`), or unsigned 0x/0o/0b; anything else NaN.
pub fn string_to_number(s: &str) -> f64 {
    let t = s.trim_matches(js_space);
    if t.is_empty() {
        return 0.0;
    }
    let b = t.as_bytes();
    if b.len() > 2 && b[0] == b'0' {
        let radix = match b[1] {
            b'x' | b'X' => 16,
            b'o' | b'O' => 8,
            b'b' | b'B' => 2,
            _ => 0,
        };
        if radix != 0 {
            return radix_to_number(&t[2..], radix);
        }
    }
    let (sign, body) = match b[0] {
        b'-' => (-1.0, &t[1..]),
        b'+' => (1.0, &t[1..]),
        _ => (1.0, t),
    };
    if body == "Infinity" {
        return sign * f64::INFINITY;
    }
    // StrUnsignedDecimalLiteral: digits [. digits] | . digits, then [eE [+-] digits].
    let bb = body.as_bytes();
    let mut i = 0;
    let digits = |i: &mut usize| {
        let s = *i;
        while *i < bb.len() && bb[*i].is_ascii_digit() {
            *i += 1;
        }
        *i - s
    };
    let mut n = digits(&mut i);
    if i < bb.len() && bb[i] == b'.' {
        i += 1;
        n += digits(&mut i);
    }
    if n == 0 {
        return f64::NAN;
    }
    if i < bb.len() && (bb[i] == b'e' || bb[i] == b'E') {
        i += 1;
        if i < bb.len() && (bb[i] == b'+' || bb[i] == b'-') {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return f64::NAN;
        }
    }
    if i != bb.len() {
        return f64::NAN;
    }
    // The grammar is checked; Rust's parse is correctly rounded on it.
    sign * body.parse::<f64>().unwrap_or(f64::NAN)
}

/// Digits in a power-of-two radix, correctly rounded: the top 128 bits, a sticky bit, then a scale.
fn radix_to_number(d: &str, radix: u32) -> f64 {
    let bits = radix.trailing_zeros();
    let (mut acc, mut sticky, mut shift) = (0u128, false, 0i32);
    for c in d.chars() {
        let Some(v) = c.to_digit(radix) else { return f64::NAN };
        if acc >> (128 - bits) != 0 {
            sticky |= v != 0;
            shift += bits as i32;
        } else {
            acc = (acc << bits) | v as u128;
        }
    }
    // Past 128 bits the lowest bit is far below f64 precision, so it only breaks ties: it can carry the sticky bit.
    ((acc | sticky as u128) as f64) * 2f64.powi(shift)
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

/// An object parsed from JSON with JS key order: document order for string
/// keys, array-index keys moved to the front in ascending numeric order (H17).
#[derive(Clone, Debug)]
pub struct OrderedMap<V>(pub Vec<(String, V)>);

impl<V> Default for OrderedMap<V> {
    fn default() -> Self {
        OrderedMap(Vec::new())
    }
}

impl<V> OrderedMap<V> {
    pub fn get(&self, k: &str) -> Option<&V> {
        self.0.iter().find(|(kk, _)| kk == k).map(|(_, v)| v)
    }
    pub fn iter(&self) -> impl Iterator<Item = (&String, &V)> {
        self.0.iter().map(|(k, v)| (k, v))
    }
    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.0.iter().map(|(_, v)| v)
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// Insert in JS order: an existing key keeps its position.
    pub fn insert(&mut self, k: String, v: V) {
        if let Some(slot) = self.0.iter_mut().find(|(kk, _)| *kk == k) {
            slot.1 = v;
        } else {
            self.0.push((k, v));
        }
    }
    /// Apply the JS enumeration rule after a build in insertion order.
    pub fn js_order(&mut self) {
        let mut idx: Vec<(String, V)> = Vec::new();
        let mut rest: Vec<(String, V)> = Vec::new();
        for (k, v) in self.0.drain(..) {
            if is_array_index(&k) {
                idx.push((k, v));
            } else {
                rest.push((k, v));
            }
        }
        idx.sort_by_key(|(k, _)| k.parse::<u64>().unwrap_or(0));
        idx.extend(rest);
        self.0 = idx;
    }
}

impl<'de, V: Deserialize<'de>> Deserialize<'de> for OrderedMap<V> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Vis<V>(std::marker::PhantomData<V>);
        impl<'de, V: Deserialize<'de>> Visitor<'de> for Vis<V> {
            type Value = OrderedMap<V>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<Self::Value, A::Error> {
                let mut out = OrderedMap(Vec::new());
                while let Some((k, v)) = m.next_entry::<String, V>()? {
                    out.insert(k, v);
                }
                out.js_order();
                Ok(out)
            }
        }
        d.deserialize_map(Vis(std::marker::PhantomData))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_u32_wraps_as_js_does() {
        for (x, want) in [(0.0, 0), (5.9, 5), (-3.0, 4294967293), (-0.5, 0), (4294967301.0, 5), (1e21, 3735027712), (f64::NAN, 0), (f64::INFINITY, 0)] {
            assert_eq!(to_u32(x), want, "{x}");
        }
    }

    #[test]
    fn pow_remembered_is_pow() {
        // 4000 distinct arguments through 256 slots, twice: evictions, hits and misses all agree.
        for _ in 0..2 {
            for k in 0..4000 {
                let x = 0.37 * k as f64;
                assert_eq!(pow(x, 1.4).to_bits(), pow_uncached(x, 1.4).to_bits());
                assert_eq!(pow(1.05, k as f64).to_bits(), pow_uncached(1.05, k as f64).to_bits());
            }
        }
        assert!(pow(f64::NAN, f64::NAN).is_nan());
        assert_eq!(pow(-0.0, 3.0).to_bits(), pow_uncached(-0.0, 3.0).to_bits());
    }

    #[test]
    fn sort_js_loses_nothing_to_a_senseless_comparator() {
        let mut r = crate::rng::Mulberry32::new(1);
        for n in 0..400 {
            let mut v: Vec<usize> = (0..n).collect();
            // Long runs one way, then the other, so that both merges gallop; now and then nonsense.
            sort_js(&mut v, |a, b| if r.next_f64() < 0.05 { r.next_f64() - 0.5 } else { (a / 40 % 3) as f64 - (b / 40 % 3) as f64 });
            v.sort();
            assert!(v.into_iter().eq(0..n));
        }
    }

    #[test]
    fn round_matches_js() {
        assert_eq!(round(0.5), 1.0);
        assert_eq!(round(1.5), 2.0);
        assert_eq!(round(2.5), 3.0);
        assert_eq!(round(-0.5).to_bits(), (-0.0f64).to_bits());
        assert_eq!(round(-1.5), -1.0);
        assert_eq!(round(-2.5), -2.0);
        assert_eq!(round(0.49999999999999994), 0.0);
        assert_eq!(round(-0.2).to_bits(), (-0.0f64).to_bits());
    }

    #[test]
    fn min_max_nan_and_zero() {
        assert!(min(f64::NAN, 1.0).is_nan());
        assert!(min(1.0, f64::NAN).is_nan());
        assert!(max(f64::NAN, 1.0).is_nan());
        assert!(max(1.0, f64::NAN).is_nan());
        assert!(min(0.0, -0.0).is_sign_negative());
        assert!(max(-0.0, 0.0).is_sign_positive());
        assert_eq!(min(2.0, 3.0), 2.0);
        assert_eq!(max(2.0, 3.0), 3.0);
    }

    #[test]
    fn ordered_map_integer_keys_first() {
        let m: OrderedMap<u32> =
            serde_json::from_str(r#"{"b":1,"10":2,"a":3,"2":4,"01":5,"0":6}"#).unwrap();
        let keys: Vec<&str> = m.0.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, vec!["0", "2", "10", "b", "a", "01"]);
    }

    #[test]
    fn number_is_js_to_number() {
        let nan = f64::NAN;
        let table: &[(&str, f64)] = &[
            ("null", 0.0), ("true", 1.0), ("false", 0.0), ("1.5", 1.5), ("-0", -0.0), ("{}", nan),
            (r#""""#, 0.0), (r#"" \t\n ""#, 0.0), (r#"" 12 ""#, 12.0), (r#"" 12﻿""#, 12.0), (r#""\u008512""#, nan),
            (r#""1.""#, 1.0), (r#"".5""#, 0.5), (r#"".""#, nan), (r#""+.5e1""#, 5.0), (r#""-1e-2""#, -0.01), (r#""1e""#, nan),
            (r#""1_000""#, nan), (r#""Infinity""#, f64::INFINITY), (r#""-Infinity""#, f64::NEG_INFINITY), (r#""infinity""#, nan),
            (r#""inf""#, nan), (r#""NaN""#, nan), (r#""-0""#, -0.0), (r#""0x1F""#, 31.0), (r#""0X1f""#, 31.0), (r#""-0x1""#, nan),
            (r#""0x""#, nan), (r#""0o17""#, 15.0), (r#""0b101""#, 5.0), (r#""0b2""#, nan), (r#""0x1p3""#, nan), (r#""1 2""#, nan),
            (r#""0x20000000000001""#, 9007199254740992.0), (r#""0x20000000000003""#, 9007199254740996.0),
            ("[]", 0.0), ("[5]", 5.0), (r#"["7"]"#, 7.0), ("[null]", 0.0), ("[[]]", 0.0), ("[[3]]", 3.0), ("[-0]", 0.0),
            ("[1,2]", nan), ("[true]", nan), ("[{}]", nan), ("[1e300]", 1e300),
        ];
        for (src, want) in table {
            let got = number(&serde_json::from_str(src).unwrap());
            assert!(got.to_bits() == want.to_bits() || (got.is_nan() && want.is_nan()), "Number({src}) = {got}, want {want}");
        }
        let long = format!("0x{}", "f".repeat(300));
        assert_eq!(string_to_number(&long), f64::INFINITY);
        assert_eq!(string_to_number(&format!("0x{}", "f".repeat(40))), 2f64.powi(160));
    }

    #[test]
    fn num_key_integers() {
        assert_eq!(num_key(12.0), "12");
        assert_eq!(num_key(0.0), "0");
        assert_eq!(num_key(f64::NAN), "NaN");
    }
}

/// FxHash (rustc's hasher): far cheaper than the default SipHash, which matters most on
/// wasm. No DoS resistance needed — every key is game data or an engine value.
/// Iteration order differs from SipHash's; nothing emitted depends on map order.
#[derive(Default, Clone, Copy)]
pub struct Fx(u64);

impl Fx {
    #[inline]
    fn mix(&mut self, w: u64) {
        self.0 = (self.0.rotate_left(5) ^ w).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl std::hash::Hasher for Fx {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut c = bytes.chunks_exact(8);
        for w in &mut c {
            self.mix(u64::from_le_bytes(w.try_into().unwrap()));
        }
        let r = c.remainder();
        if !r.is_empty() {
            let mut b = [0u8; 8];
            b[..r.len()].copy_from_slice(r);
            self.mix(u64::from_le_bytes(b));
        }
    }
    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.mix(i as u64);
    }
    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.mix(i);
    }
    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.mix(i as u64);
    }
    #[inline]
    fn finish(&self) -> u64 {
        // A final fold: a bare Fx product keeps the key's trailing zeros, and an f64's
        // bits (HitCounts' damage keys) have many, which piles them into a few buckets.
        let h = self.0 ^ (self.0 >> 32);
        h.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (h >> 29)
    }
}

pub type FastMap<K, V> = std::collections::HashMap<K, V, std::hash::BuildHasherDefault<Fx>>;
