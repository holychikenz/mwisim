//! The values swept for one trigger threshold. Three scales, because the seven conditions with a number do not share one:
//! a percentage of hitpoints (0 to 100), points of HP or MP (1 to a ceiling), and a count of units (0 to a ceiling).
//!
//! The step of a points grid follows from its ceiling. A fixed step would give a weak zone two points and a strong one two hundred,
//! and an estimate of the work that nobody could believe.

use crate::api::to_number;
use crate::js;
use serde_json::Value;

/// Aimed at in a coarse points grid.
pub const COARSE_POINTS: f64 = 12.0;
/// In a fine points grid.
pub const FINE_POINTS: f64 = 11.0;
pub const COARSE_PERCENT_STEP: f64 = 10.0;
pub const FINE_PERCENT_STEP: f64 = 5.0;
/// How far a fine percentage grid reaches to either side.
pub const FINE_PERCENT_WINDOW: f64 = 10.0;

/// Ascending, each value once.
fn sorted(mut values: Vec<f64>) -> Vec<f64> {
    js::sort_js(&mut values, |a, b| a - b);
    values.dedup();
    values
}

fn ceiling(max_value: f64) -> f64 {
    js::max(1.0, max_value.floor())
}

/// `raw` rounded up to 1, 2 or 5 times a power of ten, and at least 1: the player types the winning value into the game by hand.
/// log10 may be a bit off next to a power of ten. That does not matter: either exponent gives the same step there.
pub fn nice_step(raw: f64) -> f64 {
    if !(raw > 0.0 && raw.is_finite()) {
        return 1.0;
    }
    let magnitude = js::pow(10.0, js::log10(raw).floor());
    let normalised = raw / magnitude;
    let multiplier = if normalised <= 1.0 { 1.0 } else if normalised <= 2.0 { 2.0 } else if normalised <= 5.0 { 5.0 } else { 10.0 };
    js::max(1.0, js::round(multiplier * magnitude))
}

pub fn coarse_absolute_step(max_value: f64, target_points: f64) -> f64 {
    nice_step(ceiling(max_value) / js::max(1.0, target_points))
}

/// 1, every step up to the ceiling, and the ceiling. From 1, not 0: `current_hp >= 0` is always true, a simulation wasted, while
/// `>= 1` is "the target is alive", the game's own default.
pub fn coarse_absolute(max_value: f64, target_points: f64) -> Vec<f64> {
    let ceiling = ceiling(max_value);
    let step = coarse_absolute_step(ceiling, target_points);
    let mut values = vec![1.0, ceiling];
    let mut value = step;
    while value <= ceiling && ceiling.is_finite() {
        values.push(value);
        value += step;
    }
    sorted(values)
}

/// Around `current` in fifths of the coarse step, `current` always among them, so that a fine pass cannot end worse than it began.
/// The ends of the window are added after clamping: from 2000 in steps of 40 under a ceiling of 2025, no step lands on the ceiling,
/// and "only when all hitpoints are missing" is a value worth trying.
pub fn fine_absolute(current: f64, max_value: f64, step: f64) -> Vec<f64> {
    let ceiling = ceiling(max_value);
    let rounded = js::round(current);
    let centre = js::max(1.0, js::min(ceiling, if js::truthy(rounded) { rounded } else { 1.0 }));
    let (fine_step, half) = (js::max(1.0, js::round(step / 5.0)), (FINE_POINTS / 2.0).floor());
    let mut values = vec![centre, js::max(1.0, centre - half * fine_step), js::min(ceiling, centre + half * fine_step)];
    values.extend((-half as i32..=half as i32).map(|i| centre + f64::from(i) * fine_step).filter(|value| *value >= 1.0 && *value <= ceiling));
    sorted(values)
}

/// 0, 10 … 100. 0 is kept: `lowest_hp_percentage <= 0` says that an ally is dead.
pub fn coarse_percent(step: f64) -> Vec<f64> {
    let step = js::max(1.0, step.floor());
    let mut values = vec![100.0];
    let mut value = 0.0;
    while value <= 100.0 {
        values.push(value);
        value += step;
    }
    sorted(values)
}

/// `current` and what is around it, clamped, with the ends of the window: 98 in fives steps past 100, the game's default for Bloom.
pub fn fine_percent(current: f64, window: f64, step: f64) -> Vec<f64> {
    let rounded = js::round(current);
    let centre = js::max(0.0, js::min(100.0, if js::truthy(rounded) { rounded } else { 0.0 }));
    let step = js::max(1.0, step.floor());
    let (low, high) = (js::max(0.0, centre - window), js::min(100.0, centre + window));
    let mut values = vec![centre, low, high];
    let mut value = low;
    while value <= high {
        values.push(value);
        value += step;
    }
    sorted(values)
}

/// Every count from 0 to the ceiling, so there is nothing finer. And `current`, even above the ceiling: "2 or more enemies" where one
/// spawns at a time has to be measured too, to have a place in its own band of equal values.
pub fn counts(max_value: f64, current: Option<f64>) -> Vec<f64> {
    let ceiling = js::max(1.0, js::min(64.0, max_value.floor()));
    let mut values: Vec<f64> = (0..=64).map(f64::from).take_while(|value| *value <= ceiling).collect();
    values.extend(current.filter(|value| (0.0..=64.0).contains(value)).map(f64::floor));
    sorted(values)
}

/// The grid of a threshold of `kind`: around `current` when `fine`, else the whole range.
pub fn grid_for(kind: &str, max_value: f64, fine: bool, current: f64) -> Vec<f64> {
    match (kind, fine) {
        ("percentage", true) => fine_percent(current, FINE_PERCENT_WINDOW, FINE_PERCENT_STEP),
        ("percentage", false) => coarse_percent(COARSE_PERCENT_STEP),
        ("count", _) => counts(max_value, Some(current)),
        (_, true) => fine_absolute(current, max_value, coarse_absolute_step(max_value, COARSE_POINTS)),
        (_, false) => coarse_absolute(max_value, COARSE_POINTS),
    }
}

/// The grid of a searched trigger, a row of params.rs [`collect`](super::params::collect).
pub fn of_param(param: &Value, fine: bool, current: f64) -> Vec<f64> {
    grid_for(param.get("kind").and_then(Value::as_str).unwrap_or(""), to_number(param.get("maxValue")), fine, current)
}

/// What sweeping each of `params` alone costs, in simulations.
pub fn coarse_size(params: &[Value]) -> usize {
    params.iter().map(|param| of_param(param, false, 0.0).len()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // niceStep rounds up to 1, 2 or 5 times a power of ten
    #[test]
    fn a_nice_step_is_1_2_or_5_times_a_power_of_ten() {
        for (raw, want) in [(1.0, 1.0), (1.5, 2.0), (4166.0, 5000.0), (168.75, 200.0), (0.0, 1.0), (-5.0, 1.0), (f64::NAN, 1.0)] {
            assert_eq!(nice_step(raw), want, "{raw}");
        }
    }

    // The same table on wasm: api/tests/goldenWasm.test.mjs
    #[test]
    fn a_step_next_to_a_power_of_ten_does_not_depend_on_the_last_bit_of_log10() {
        for k in 0..=22 {
            let ten = js::string_to_number(&format!("1e{k}"));
            for (raw, want) in [(ten.next_down(), ten), (ten, ten), (ten.next_up(), 2.0 * ten)] {
                assert_eq!(nice_step(raw), want, "{raw:?}");
            }
        }
    }

    // coarsePercentGrid spans 0..100 inclusive
    #[test]
    fn a_coarse_percentage_grid_spans_0_to_100() {
        assert_eq!(coarse_percent(10.0), [0.0, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 90.0, 100.0]);
        assert_eq!(coarse_percent(25.0).last(), Some(&100.0));
        assert_eq!(coarse_percent(30.0), [0.0, 30.0, 60.0, 90.0, 100.0]);
    }

    // finePercentGrid brackets the incumbent and always contains it
    #[test]
    fn a_fine_percentage_grid_holds_the_incumbent_and_its_clamped_ends() {
        let fine = |current| fine_percent(current, FINE_PERCENT_WINDOW, FINE_PERCENT_STEP);
        assert_eq!(fine(47.0), [37.0, 42.0, 47.0, 52.0, 57.0]);
        assert!(fine(3.0).contains(&3.0) && fine(3.0)[0] == 0.0);
        assert!(fine(98.0).contains(&98.0) && fine(98.0).last() == Some(&100.0));
    }

    // coarseAbsoluteGrid starts at 1, not 0
    // coarseAbsoluteGrid copes with a tiny ceiling
    #[test]
    fn a_coarse_points_grid_runs_from_1_to_the_ceiling() {
        let grid = coarse_absolute(50000.0, COARSE_POINTS);
        assert_eq!((grid[0], grid.last()), (1.0, Some(&50000.0)));
        assert!(grid.len() as f64 <= COARSE_POINTS + 2.0 && grid.windows(2).all(|w| w[0] < w[1]), "{grid:?}");
        assert_eq!(coarse_absolute(1.0, COARSE_POINTS), [1.0]);
        let tiny = coarse_absolute(3.0, COARSE_POINTS);
        assert!(tiny.contains(&1.0) && tiny.contains(&3.0));
        assert_eq!(coarse_absolute(f64::INFINITY, COARSE_POINTS).len(), 2, "ends all the same");
    }

    // fineAbsoluteGrid centres on the incumbent and includes it
    // fineAbsoluteGrid step is one fifth of the coarse step
    #[test]
    fn a_fine_points_grid_is_five_times_finer_around_the_incumbent() {
        let coarse = coarse_absolute_step(50000.0, COARSE_POINTS);
        let grid = fine_absolute(20000.0, 50000.0, coarse);
        assert!(grid.contains(&20000.0) && grid[0] >= 1.0 && *grid.last().unwrap() <= 50000.0);
        assert!(grid.windows(2).all(|w| w[1] - w[0] == js::round(coarse / 5.0)), "{grid:?}");
    }

    // countGrid is exhaustive over small integers
    #[test]
    fn a_count_grid_is_every_count_up_to_64() {
        assert_eq!(counts(4.0, None), [0.0, 1.0, 2.0, 3.0, 4.0]);
        assert_eq!(counts(0.0, None)[0], 0.0);
        assert_eq!(counts(1e6, None).len(), 65);
    }

    // gridFor dispatches on kind, and a count grid ignores fine/coarse
    #[test]
    fn a_grid_goes_by_the_kind_of_threshold() {
        assert_eq!(grid_for("percentage", 100.0, false, 0.0), coarse_percent(COARSE_PERCENT_STEP));
        assert_eq!(grid_for("percentage", 100.0, true, 47.0), fine_percent(47.0, FINE_PERCENT_WINDOW, FINE_PERCENT_STEP));
        assert_eq!(grid_for("count", 4.0, false, 0.0), grid_for("count", 4.0, true, 2.0));
    }

    // coarseGridSize sums the coarse grids
    #[test]
    fn a_coarse_sweep_costs_the_sum_of_its_grids() {
        let params = [json!({ "kind": "percentage", "maxValue": 100 }), json!({ "kind": "count", "maxValue": 3 })];
        assert_eq!(coarse_size(&params), 11 + 4);
        assert_eq!(coarse_size(&[]), 0);
    }
}
