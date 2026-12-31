//! When does an enhancement level pay for itself?
//!
//! The equipment scan measures a gain in effective encounters per hour, the enhancement simulator (mwi-econ) the cost of a level
//! in seconds. Enhancing time is real time paid once, so C seconds and then T hours of combat give `E_new T / (T + C/3600)`;
//! setting that to E_old gives the combat hours before the level has repaid itself, `T = (C/3600) E_old / (E_new - E_old)`.
//! That can invert the ranking by gain: 0.18% for four minutes beats 1.3% for a week.

use crate::api::to_number;
use crate::js;
use serde_json::{json, Value};

const SECONDS_PER_HOUR: f64 = 3600.0;

/// Protects any piece, and is craftable: the one protection a player can reliably put a time to.
pub const MIRROR_OF_PROTECTION: &str = "/items/mirror_of_protection";

/// How a protect is priced: the cheapest priced candidate the item admits,
pub const CHEAPEST: &str = "cheapest";
/// always a mirror, at whatever it costs,
pub const MIRROR: &str = "mirror";
/// or a mirror at zero, because the player holds a stack.
pub const FREE: &str = "free";

/// The protection to cost an enhancement against, of `{ hrid, effective: seconds or null }`; None when there is none.
/// `MIRROR` holds even when the mirror has no price: "always a mirror" must not sometimes be something else. `FREE` marks its
/// zero `assumedFree`: the player's claim, not a hole in the data. Neither puts another item in a missing mirror's place.
/// The cheapest is of the priced ones: an unpriced one must not win by default.
pub fn choose_protection(candidates: &[Value], pricing: &str) -> Option<Value> {
    let list: Vec<&Value> = candidates.iter().filter(|c| c.is_object()).collect();
    let mirror = || list.iter().find(|c| c["hrid"] == MIRROR_OF_PROTECTION).map(|c| (*c).clone());
    match pricing {
        FREE => mirror().map(|mut m| {
            m["effective"] = json!(0);
            m["assumedFree"] = json!(true);
            m
        }),
        MIRROR => mirror(),
        _ => {
            let priced = list.iter().filter_map(|c| c["effective"].as_f64().map(|seconds| (*c, seconds)));
            priced.reduce(|best, c| if c.1 < best.1 { c } else { best }).map(|c| c.0).or(list.first().copied()).cloned()
        }
    }
}

/// The level to protect from whatever it costs, None to let the solver minimise. Only free protections force one: with a price,
/// cost and count trade off; without one the minimum is always the earliest level, which spends 59 mirrors on one hood's +8,
/// and a forced level is how a stack that is free but finite is said.
pub fn forced_protect_level(pricing: Option<&Value>, protect_at: Option<&Value>) -> Option<f64> {
    let level = js::round(to_number(protect_at));
    (pricing.is_some_and(|p| p == FREE) && level.is_finite() && level >= 1.0).then_some(level)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProtectionRow {
    pub protect_at: f64,
    pub total_cost: f64,
    pub protects: Option<f64>,
    pub requested_protect_at: Option<f64>,
    pub clamped: bool,
}

/// Which row of an enhance answer to believe, one per level at which protecting starts: the cheapest, or the player's own policy
/// `protect_at`, clamped to the levels there are. That is no fudge: attempts run from +0 to target - 1, so the top row, protecting
/// from the target itself, is "never protect", which is what a level past it means. It also holds both sides of a marginal cost
/// to one policy, so that the difference is positive.
pub fn pick_protection_row(rows: &[Value], protect_at: Option<&Value>) -> Option<ProtectionRow> {
    let usable: Vec<ProtectionRow> = rows
        .iter()
        .map(|row| ProtectionRow {
            protect_at: to_number(row.get("protect_at")),
            total_cost: to_number(row.get("total_cost")),
            protects: Some(to_number(row.get("protects"))).filter(|n| n.is_finite()),
            requested_protect_at: None,
            clamped: false,
        })
        .filter(|row| row.protect_at.is_finite() && row.total_cost.is_finite())
        .collect();
    let least = |key: &dyn Fn(&ProtectionRow) -> f64| usable.iter().copied().reduce(|best, row| if key(&row) < key(&best) { row } else { best });
    // Null and '' are no policy, though Number() reads both as 0: from +0, the dearest wrong answer there is.
    let requested = js::round(if is_missing(protect_at) { f64::NAN } else { to_number(protect_at) });
    if !requested.is_finite() {
        return least(&|row| row.total_cost);
    }
    let levels = || usable.iter().map(|row| row.protect_at);
    let wanted = js::min(js::max(requested, levels().fold(f64::INFINITY, js::min)), levels().fold(f64::NEG_INFINITY, js::max));
    least(&|row| (row.protect_at - wanted).abs()).map(|row| ProtectionRow { requested_protect_at: Some(requested), clamped: row.protect_at != requested, ..row })
}

/// Undefined, null or an empty field.
pub fn is_missing(v: Option<&Value>) -> bool {
    v.is_none_or(|v| v.is_null() || v == "" || v == "@undefined")
}

/// A level's cost in seconds, if it is one. Stricter than `costs::known_cost`, which takes 0: a player can say that food is free,
/// but this comes from a walker that answers 0 for what it cannot resolve, and free would be an instant, infinite return.
pub fn usable_cost(v: Option<&Value>) -> Option<f64> {
    v.filter(|v| v.is_number() || v.is_string()).map(|v| to_number(Some(v))).filter(|n| n.is_finite() && *n > 0.0)
}

/// Combat hours before a level repays its cost; `gain_per_hour` is what it adds to `baseline_rate`. None is "never", or no answer:
/// an infinity would become NaN further on.
pub fn break_even_hours(cost_seconds: Option<&Value>, baseline_rate: f64, gain_per_hour: f64) -> Option<f64> {
    let cost = usable_cost(cost_seconds)?;
    let positive = |x: f64| x.is_finite() && x > 0.0;
    (positive(baseline_rate) && positive(gain_per_hour)).then(|| cost / SECONDS_PER_HOUR * (baseline_rate / gain_per_hour))
}

/// Enhancing hours that buy one unit of an objective that is no rate, such as a clear chance's percentage point. With the relative
/// gain it is `break_even_hours`, so a caller may swap one for the other.
pub fn enhancing_hours_per_unit(cost_seconds: Option<&Value>, gain_per_level: f64) -> Option<f64> {
    let cost = usable_cost(cost_seconds)?;
    (gain_per_level.is_finite() && gain_per_level > 0.0).then(|| cost / SECONDS_PER_HOUR / gain_per_level)
}

/// What one more level costs: the whole programme from +0 to it, less the one to the level before. The item's own cost is in both
/// and cancels. None when either is not there, or the difference is not positive: a higher level cannot be cheaper to reach.
pub fn marginal_cost_from_targets(to_target: Option<&Value>, to_current: Option<&Value>) -> Option<f64> {
    if is_missing(to_target) || is_missing(to_current) {
        return None;
    }
    let (to, from) = (to_number(to_target), to_number(to_current));
    (to.is_finite() && from.is_finite() && to - from > 0.0).then(|| to - from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mirror(effective: Value) -> Value {
        json!({ "hrid": MIRROR_OF_PROTECTION, "effective": effective })
    }

    fn chain(effective: Value) -> Value {
        json!({ "hrid": "/items/chaotic_chain", "effective": effective })
    }

    fn even(cost: f64, base: f64, gain: f64) -> Option<f64> {
        break_even_hours(Some(&json!(cost)), base, gain)
    }

    fn per_unit(cost: Value, gain: f64) -> Option<f64> {
        enhancing_hours_per_unit(Some(&cost), gain)
    }

    fn marginal(to: Value, from: Value) -> Option<f64> {
        marginal_cost_from_targets(Some(&to), Some(&from))
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    // equipmentScan: isUsableEnhancementCost is stricter than the consumable rule and rejects zero
    #[test]
    fn a_usable_cost_is_a_positive_number() {
        assert_eq!(usable_cost(Some(&json!(204.8))), Some(204.8));
        assert_eq!(usable_cost(Some(&json!("204.8"))), Some(204.8));
        for v in [json!(0), json!(-1), json!(null), json!("@undefined"), json!(""), json!([]), json!(false), json!({}), json!("@NaN"), json!("@Infinity")] {
            assert_eq!(usable_cost(Some(&v)), None, "{v}");
        }
        assert_eq!(usable_cost(None), None);
    }

    // equipmentScan: marginalCostFromTargets differences two whole programmes; marginalCostFromTargets refuses a non-positive or unavailable difference
    #[test]
    fn a_level_costs_the_difference_of_two_programmes() {
        assert!(close(marginal(json!(505.8), json!(301.0)).unwrap(), 204.8)); // measured on a Gobo Slasher, +5 and +6
        for (to, from) in [(json!(300), json!(400)), (json!(300), json!(300)), (json!(null), json!(300)), (json!(300), json!("@undefined")), (json!(300), json!(null)), (json!(300), json!("")), (json!(""), json!(300))] {
            assert_eq!(marginal(to.clone(), from.clone()), None, "{to} {from}");
        }
    }

    // equipmentScan: breakEvenHours solves the amortisation identity
    #[test]
    fn at_break_even_the_rate_that_pays_for_the_level_is_the_old_one() {
        let hours = even(3600.0, 100.0, 1.0).unwrap();
        assert!(close(hours, 100.0));
        let amortised = |t: f64| 101.0 * t / (t + 1.0);
        assert!(close(amortised(hours), 100.0) && amortised(hours / 2.0) < 100.0 && amortised(hours * 2.0) > 100.0);
    }

    // equipmentScan: breakEvenHours ranks a cheap small gain above a dear large one; breakEvenHours returns null for a level that never repays
    #[test]
    fn a_cheap_small_gain_repays_first_and_no_gain_never() {
        assert!(even(240.0, 610.0, 1.1) < even(600_000.0, 610.0, 8.0));
        for (cost, base, gain) in [(5000.0, 610.0, -0.12), (5000.0, 610.0, 0.0), (0.0, 610.0, 1.0), (5000.0, 0.0, 1.0)] {
            assert_eq!(even(cost, base, gain), None, "{cost} {base} {gain}");
        }
    }

    // equipmentScan: chooseProtection takes the cheapest priced candidate by default; chooseProtection never lets an UNPRICED candidate win by default;
    // chooseProtection returns something when nothing is priced at all
    #[test]
    fn the_cheapest_priced_protection_wins() {
        let pick = |list: &[Value]| choose_protection(list, CHEAPEST).unwrap();
        assert_eq!(pick(&[mirror(json!(14000)), chain(json!(25000))])["hrid"], MIRROR_OF_PROTECTION);
        assert_eq!(pick(&[mirror(json!(30000)), chain(json!(25000))])["hrid"], "/items/chaotic_chain");
        assert_eq!(pick(&[mirror(json!(14000)), chain(json!(null))])["hrid"], MIRROR_OF_PROTECTION);
        assert_eq!(pick(&[json!({ "hrid": "/items/a", "effective": null }), chain(json!(null))]), json!({ "hrid": "/items/a", "effective": null }));
    }

    // equipmentScan: mirror pricing picks the mirror even when it is dearer; mirror pricing is honoured even when the mirror has no price;
    // free pricing zeroes the mirror and says that it did so
    #[test]
    fn always_a_mirror_means_always() {
        for price in [json!(99999), json!(null)] {
            assert_eq!(choose_protection(&[mirror(price.clone()), chain(json!(25000))], MIRROR), Some(mirror(price)));
        }
        assert_eq!(choose_protection(&[mirror(json!(14000)), chain(json!(25000))], FREE), Some(json!({ "hrid": MIRROR_OF_PROTECTION, "effective": 0, "assumedFree": true })));
    }

    // equipmentScan: chooseProtection tolerates an empty or holey candidate list
    #[test]
    fn no_protection_to_choose_is_none() {
        for pricing in [CHEAPEST, MIRROR, FREE] {
            assert_eq!(choose_protection(&[], pricing), None);
            assert_eq!(choose_protection(&[json!(null), json!("@undefined")], pricing), None);
        }
        assert_eq!(choose_protection(&[chain(json!(25000))], MIRROR), None);
        assert_eq!(choose_protection(&[chain(json!(25000))], FREE), None);
    }

    // equipmentScan: only free protections force a protect level; a forced protect level must be a usable integer
    #[test]
    fn only_free_protections_force_a_level() {
        let forced = |pricing: &str, at: Value| forced_protect_level(Some(&json!(pricing)), Some(&at));
        assert_eq!((forced(FREE, json!(7)), forced(MIRROR, json!(7)), forced(CHEAPEST, json!(7)), forced_protect_level(None, None)), (Some(7.0), None, None, None));
        assert_eq!((forced(FREE, json!(7.4)), forced(FREE, json!("9"))), (Some(7.0), Some(9.0)));
        for at in [json!(0), json!(-3), json!(null), json!("soon")] {
            assert_eq!(forced(FREE, at.clone()), None, "{at}");
        }
    }

    /// Measured: an Acrobatic Hood to `target` with free protections, `(protect_at, total_cost, protects)`.
    fn hood(target: u32) -> Vec<Value> {
        let rows: &[(u32, f64, f64)] = match target {
            3 => &[(2, 636.93, 1.08), (3, 738.33, 0.0)],
            4 => &[(2, 1200.2, 3.85), (3, 1437.81, 1.33), (4, 1837.14, 0.0)],
            7 => &[(2, 5657.94, 32.23), (3, 6734.69, 20.81), (4, 9594.31, 11.29), (5, 14022.58, 5.2), (6, 20443.68, 1.65), (7, 27601.84, 0.0)],
            _ => &[(2, 9618.75, 59.29), (3, 11380.92, 40.59), (4, 16250.08, 24.39), (5, 24295.35, 13.32), (6, 37423.55, 6.06), (7, 56536.14, 1.65), (8, 73344.02, 0.0)],
        };
        rows.iter().map(|(at, cost, protects)| json!({ "protect_at": at, "total_cost": cost, "protects": protects })).collect()
    }

    fn pick(rows: &[Value], at: Value) -> ProtectionRow {
        pick_protection_row(rows, Some(&at)).unwrap()
    }

    // equipmentScan: pickProtectionRow minimises when no level is forced; an absent policy minimises even when the cheapest is not the first row
    #[test]
    fn no_policy_is_the_cheapest_row() {
        let cheapest = ProtectionRow { protect_at: 2.0, total_cost: 9618.75, protects: Some(59.29), requested_protect_at: None, clamped: false };
        for nothing in [json!("@undefined"), json!(null), json!(""), json!("later")] {
            assert_eq!(pick(&hood(8), nothing), cheapest);
        }
        assert_eq!(pick_protection_row(&hood(8), None), Some(cheapest));
        let priced = [json!({ "protect_at": 2, "total_cost": 1491753, "protects": 59.29 }), json!({ "protect_at": 6, "total_cost": 188989, "protects": 6.06 }), json!({ "protect_at": 8, "total_cost": 73344, "protects": 0 })];
        assert_eq!(pick(&priced, json!(null)).protect_at, 8.0);
        assert_eq!(pick(&priced, json!(2)).protect_at, 2.0);
    }

    // equipmentScan: pickProtectionRow takes the forced level, dear though it is; a forced level above the target clamps to "never protect";
    // a forced level below the first row clamps up to it
    #[test]
    fn a_policy_costs_what_it_costs() {
        let row = |protect_at, total_cost, protects, requested, clamped| ProtectionRow { protect_at, total_cost, protects: Some(protects), requested_protect_at: Some(requested), clamped };
        assert_eq!(pick(&hood(8), json!(7)), row(7.0, 56536.14, 1.65, 7.0, false));
        assert_eq!(pick(&hood(4), json!(7)), row(4.0, 1837.14, 0.0, 7.0, true));
        assert_eq!(pick(&hood(8), json!(1)), row(2.0, 9618.75, 59.29, 1.0, true));
    }

    // equipmentScan: a forced level keeps the marginal cost of a level positive
    #[test]
    fn one_policy_on_both_sides_keeps_a_level_dearer_than_the_last() {
        let at = |target| pick(&hood(target), json!(7));
        let next = |to, from| marginal(json!(at(to).total_cost), json!(at(from).total_cost)).unwrap();
        assert!((next(8, 7) / 3600.0 - 8.04).abs() < 0.01); // 1.10 h when the solver minimises
        assert!((at(8).protects.unwrap() - at(7).protects.unwrap() - 1.65).abs() < 0.01);
        assert!(next(4, 3) > 0.0);
    }

    // equipmentScan: pickProtectionRow refuses rows it cannot read
    #[test]
    fn rows_that_cannot_be_read_are_none() {
        assert_eq!(pick_protection_row(&[], None), None); // target 1: nothing to protect
        assert_eq!(pick_protection_row(&[json!({ "protect_at": 2 })], None), None);
        assert_eq!(pick_protection_row(&[json!({ "protect_at": "x", "total_cost": 5 })], None), None);
        let row = pick_protection_row(&[json!({ "protect_at": 2, "total_cost": 100 })], None).unwrap();
        assert_eq!((row.total_cost, row.protects), (100.0, None));
    }

    // labyrinthTarget: enhancingHoursPerUnit prices one unit of a bounded objective; enhancingHoursPerUnit and breakEvenHours agree when the gain is relative
    #[test]
    fn a_unit_costs_break_even_hours_at_the_relative_gain() {
        assert_eq!((per_unit(json!(7200), 0.5), per_unit(json!(3600), 2.0)), (Some(4.0), Some(0.5)));
        assert!(close(even(12_345.0, 610.44, 1.117).unwrap(), per_unit(json!(12_345), 1.117 / 610.44).unwrap()));
    }

    // labyrinthTarget: a level that buys nothing has no price per unit, and says so with null; an unusable cost yields no figure rather than a free one;
    // cheaper-per-point beats bigger-per-level, which is the entire point
    #[test]
    fn a_unit_needs_a_gain_and_a_cost() {
        for (cost, gain) in [(json!(3600), 0.0), (json!(3600), -0.4), (json!(3600), f64::NAN), (json!(0), 1.0), (json!(null), 1.0), (json!(-50), 1.0)] {
            assert_eq!(per_unit(cost.clone(), gain), None, "{cost} {gain}");
        }
        assert!(per_unit(json!(3540), 0.084) > per_unit(json!(62), 0.043));
    }
}
