//! Paired-difference statistics for the equipment scan. What it measures is small and noisy: encounters per hour over 24 simulated
//! hours spread by 0.077% on `fly` and 2.942% on `enchanted_fortress` (TRIGGER-OPTIMIZER.md), so one +1 on a glove will not clear
//! the latter and six levels only just might. Three decisions carry it:
//!
//! 1. Paired. Every candidate runs on the baseline's seeds and the statistic is the mean of the per-seed differences. If the two
//!    runs correlate, var(d) < var(a) + var(b) and the test gains power; if not, it is exactly the unpaired test. The streams slide
//!    apart once the stronger build kills something faster, so `pairing_efficiency`, the variance removed, is measured and reported.
//! 2. Student-t, not normal. With six replicates 1.96 standard errors is nearer an 88% interval than 95%; t at 5 degrees of freedom
//!    is 2.571. The quantile is computed, so the replicate count is free.
//! 3. A family-wise flag beside the per-slot one. Fourteen slots at 95% give about a 51% chance that one looks significant under a
//!    true null, and ranking puts that accident on top. "Spend your next levels here" is a family-wise claim.
//!
//! The t distribution is the regularised incomplete beta function by continued fraction (Lentz), its quantile by bisection.

use crate::api::num;
use crate::js;
use serde_json::{json, Value};

const BETACF_MAX_ITERATIONS: u32 = 300;
const BETACF_EPSILON: f64 = 1e-14;
const BETACF_TINY: f64 = 1e-300;

/// Log-gamma, Lanczos approximation (g=7, n=9). Accurate to about 15 digits.
#[allow(clippy::excessive_precision)] // as published
const LANCZOS: [f64; 9] = [
    0.99999999999980993, 676.5203681218851, -1259.1392167224028, 771.32342877765313, -176.61502916214059,
    12.507343278686905, -0.13857109526572012, 9.9843695780195716e-6, 1.5056327351493116e-7,
];

fn log_gamma(x: f64) -> f64 {
    use std::f64::consts::PI;
    if x < 0.5 {
        return js::ln(PI / js::sin(PI * x)) - log_gamma(1.0 - x); // G(x)G(1-x) = pi / sin(pi x)
    }
    let z = x - 1.0;
    let t = z + 7.5;
    let a = (1..9).fold(LANCZOS[0], |a, i| a + LANCZOS[i] / (z + i as f64));
    0.5 * js::ln(2.0 * PI) + (z + 0.5) * js::ln(t) - t + js::ln(a)
}

/// Continued-fraction core of the incomplete beta, by Lentz's method.
fn betacf(a: f64, b: f64, x: f64) -> f64 {
    let not_zero = |v: f64| if v.abs() < BETACF_TINY { BETACF_TINY } else { v };
    let (qab, qap, qam) = (a + b, a + 1.0, a - 1.0);
    let mut c = 1.0;
    let mut d = 1.0 / not_zero(1.0 - (qab * x) / qap);
    let mut h = d;
    for m in 1..=BETACF_MAX_ITERATIONS {
        let m = f64::from(m);
        let m2 = 2.0 * m;
        let aa = (m * (b - m) * x) / ((qam + m2) * (a + m2));
        d = 1.0 / not_zero(1.0 + aa * d);
        c = not_zero(1.0 + aa / c);
        h *= d * c;

        let aa = (-(a + m) * (qab + m) * x) / ((a + m2) * (qap + m2));
        d = 1.0 / not_zero(1.0 + aa * d);
        c = not_zero(1.0 + aa / c);
        let del = d * c;
        h *= del;
        if (del - 1.0).abs() < BETACF_EPSILON {
            break;
        }
    }
    h
}

/// Regularised incomplete beta function I_x(a, b), x in 0..=1.
pub fn incomplete_beta(a: f64, b: f64, x: f64) -> f64 {
    if x.is_nan() || x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let front = js::exp(log_gamma(a + b) - log_gamma(a) - log_gamma(b) + a * js::ln(x) + b * js::ln(1.0 - x));
    // The fraction converges quickly only here; elsewhere I_x(a,b) = 1 - I_{1-x}(b,a).
    if x < (a + 1.0) / (a + b + 2.0) { (front * betacf(a, b, x)) / a } else { 1.0 - (front * betacf(b, a, 1.0 - x)) / b }
}

fn positive(x: f64) -> bool {
    x > 0.0
}

/// Two-sided Student-t tail probability, P(|T| >= |t|) with `df` degrees of freedom.
pub fn student_t_two_sided_p(t: f64, df: f64) -> f64 {
    if !t.is_finite() || !positive(df) {
        return 1.0;
    }
    incomplete_beta(df / 2.0, 0.5, df / (df + t * t))
}

/// Critical t for a two-sided test at significance `alpha`, by bisection. The upper bound doubles until it brackets the answer
/// (df=1 at alpha=1e-4 needs about 6366); 200 halvings then resolve it.
pub fn student_t_critical(alpha: f64, df: f64) -> f64 {
    if !positive(df) || alpha.is_nan() || !(f64::EPSILON..1.0).contains(&alpha) {
        return f64::INFINITY;
    }
    let (mut low, mut high) = (0.0, 1e3);
    while student_t_two_sided_p(high, df) > alpha {
        high *= 2.0;
    }
    for _ in 0..200 {
        let mid = (low + high) / 2.0;
        if student_t_two_sided_p(mid, df) > alpha {
            low = mid;
        } else {
            high = mid;
        }
    }
    (low + high) / 2.0
}

/// The per-comparison alpha that holds the family-wise error rate at `alpha` across `count` independent tests (Sidak). The scan's
/// are near enough independent: they share only the baseline.
pub fn sidak_alpha(alpha: f64, count: f64) -> f64 {
    let n = if js::truthy(count.floor()) { js::max(1.0, count.floor()) } else { 1.0 };
    if n == 1.0 { alpha } else { 1.0 - js::pow(1.0 - alpha, 1.0 / n) }
}

pub fn mean(finite: &[f64]) -> f64 {
    if finite.is_empty() { 0.0 } else { finite.iter().fold(0.0, |sum, x| sum + x) / finite.len() as f64 }
}

/// Sample variance with Bessel's correction; 0 for fewer than two samples.
pub fn variance(finite: &[f64]) -> f64 {
    if finite.len() < 2 {
        return 0.0;
    }
    let m = mean(finite);
    finite.iter().fold(0.0, |sum, x| sum + (x - m) * (x - m)) / (finite.len() - 1) as f64
}

/// A candidate against the baseline over shared seeds. The options are none where one replicate gives a difference but no error bar.
#[derive(Clone, Debug, Default)]
pub struct Comparison {
    pub samples: usize,
    pub candidate_mean: f64,
    pub baseline_mean: f64,
    pub delta_mean: f64,
    pub delta_sd: f64,
    pub delta_se: f64,
    pub t_statistic: Option<f64>,
    pub p_value: Option<f64>,
    pub t_critical: Option<f64>,
    pub t_critical_familywise: Option<f64>,
    pub margin_of_error: Option<f64>,
    pub margin_of_error_familywise: Option<f64>,
    pub significant: bool,
    pub significant_familywise: bool,
    /// The part of an unpaired comparison's variance that sharing seeds removed, -1 to 1.
    pub pairing_efficiency: Option<f64>,
}

/// `candidate[i]` and `baseline[i]` ran on the same seed. A failed simulation is NaN and costs its partner too. `alpha` is per
/// comparison, `family_size` the number of candidates tested together.
pub fn paired_comparison(candidate: &[f64], baseline: &[f64], alpha: f64, family_size: f64) -> Comparison {
    let (a, b): (Vec<f64>, Vec<f64>) = candidate.iter().zip(baseline).filter(|(a, b)| a.is_finite() && b.is_finite()).unzip();
    let differences: Vec<f64> = a.iter().zip(&b).map(|(a, b)| a - b).filter(|d| d.is_finite()).collect();
    let n = a.len();
    let base = Comparison { samples: n, candidate_mean: mean(&a), baseline_mean: mean(&b), delta_mean: mean(&differences), ..Default::default() };
    if n < 2 {
        return base;
    }
    let delta_variance = variance(&differences);
    let delta_sd = delta_variance.sqrt();
    let delta_se = delta_sd / (n as f64).sqrt();
    let df = (n - 1) as f64;
    let t_critical = student_t_critical(alpha, df);
    let t_critical_familywise = student_t_critical(sidak_alpha(alpha, family_size), df);
    let (margin, margin_familywise) = (t_critical * delta_se, t_critical_familywise * delta_se);
    // No spread at all: every replicate agreed exactly, so any difference is real.
    let t_statistic = positive(delta_se).then(|| base.delta_mean / delta_se);
    let beyond = |margin: f64| base.delta_mean.abs() > if t_statistic.is_some() { margin } else { 0.0 };
    let unpaired = variance(&a) + variance(&b);
    Comparison {
        delta_sd,
        delta_se,
        t_statistic,
        p_value: t_statistic.map(|t| student_t_two_sided_p(t, df)),
        t_critical: Some(t_critical),
        t_critical_familywise: Some(t_critical_familywise),
        margin_of_error: Some(margin),
        margin_of_error_familywise: Some(margin_familywise),
        significant: beyond(margin),
        significant_familywise: beyond(margin_familywise),
        pairing_efficiency: positive(unpaired).then(|| js::max(-1.0, js::min(1.0, 1.0 - delta_variance / unpaired))),
        ..base
    }
}

impl Comparison {
    pub fn to_json(&self) -> Value {
        let or_null = |x: Option<f64>| x.map_or(Value::Null, num);
        json!({
            "samples": self.samples,
            "candidateMean": num(self.candidate_mean),
            "baselineMean": num(self.baseline_mean),
            "deltaMean": num(self.delta_mean),
            "deltaSd": num(self.delta_sd),
            "deltaSe": num(self.delta_se),
            "df": self.samples.saturating_sub(1),
            "tStatistic": or_null(self.t_statistic),
            "pValue": or_null(self.p_value),
            "tCritical": or_null(self.t_critical),
            "tCriticalFamilywise": or_null(self.t_critical_familywise),
            "marginOfError": or_null(self.margin_of_error),
            "marginOfErrorFamilywise": or_null(self.margin_of_error_familywise),
            "confidenceLow": or_null(self.margin_of_error.map(|margin| self.delta_mean - margin)),
            "confidenceHigh": or_null(self.margin_of_error.map(|margin| self.delta_mean + margin)),
            "significant": self.significant,
            "significantFamilywise": self.significant_familywise,
            "pairingEfficiency": or_null(self.pairing_efficiency),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASELINE: [f64; 6] = [10.0, 12.0, 9.0, 11.0, 13.0, 10.0];
    const NOISY: [f64; 6] = [11.0, 12.5, 10.0, 11.4, 13.9, 10.6];

    fn compare(candidate: &[f64], baseline: &[f64], family_size: f64) -> Comparison {
        paired_comparison(candidate, baseline, 0.05, family_size)
    }

    // incompleteBeta obeys the reflection identity across the branch boundary
    #[test]
    fn the_beta_function_obeys_the_reflection_identity() {
        for (a, b) in [(0.5, 3.0), (2.0, 5.0), (7.0, 0.5), (1.0, 1.0)] {
            for x in [0.05, 0.2, 0.5, 0.8, 0.95] {
                assert!((incomplete_beta(a, b, x) - (1.0 - incomplete_beta(b, a, 1.0 - x))).abs() < 1e-10, "I_{x}({a},{b})");
            }
        }
        assert_eq!((incomplete_beta(2.0, 3.0, 0.0), incomplete_beta(2.0, 3.0, 1.0)), (0.0, 1.0));
    }

    /// Lentz's method divides by each term, so one that is exactly 0 becomes [`BETACF_TINY`]. No golden meets one. For whole a and b
    /// the value is known: I_x(a,b) is a binomial tail, and the fraction is I a B(a,b) / (x^a (1-x)^b).
    /// (The fourth guard, c in the even step, met no zero for a < 25, b < 60.)
    #[test]
    fn a_term_of_exactly_zero_does_not_break_the_continued_fraction() {
        assert_eq!(1.0 - (4.0 * 0.5) / 2.0, 0.0, "the first d");
        assert_eq!(1.0 + (1.0 * 3.0 * 0.5) / (2.0 * 3.0) * (1.0 / (1.0 - (5.0 * 0.5) / 2.0)), 0.0, "d in the even step");
        // The first two, d in the odd step (m = 2), and c in the odd step (m = 1), where the two huge terms cost some digits.
        for (a, b, x, want, within) in [(1.0, 3.0, 0.5, 14.0 / 3.0, 1e-14), (1.0, 4.0, 0.5, 7.5, 1e-14), (1.0, 7.0, 0.5, 254.0 / 7.0, 1e-14), (2.0, 12.0, 0.75, 4971024.0 / 13.0, 1e-9)] {
            let got = betacf(a, b, x);
            assert!((got / want - 1.0).abs() < within, "betacf({a}, {b}, {x}) = {got}, want {want}");
        }
    }

    // audit-9: studentTCritical is not capped at 1000
    #[test]
    fn the_critical_t_is_not_capped_at_1000() {
        // df = 1 is the Cauchy distribution: tan(pi/2 (1 - alpha)).
        for alpha in [1e-4, 1e-3, 0.05] {
            let exact = (std::f64::consts::FRAC_PI_2 * (1.0 - alpha)).tan();
            assert!((student_t_critical(alpha, 1.0) - exact).abs() / exact < 1e-6, "alpha {alpha}");
        }
        assert!(student_t_critical(0.05, 1e-6) > 1e150, "and the doubling ends even here");
    }

    // studentTCritical matches published two-sided 95% quantiles; … at other confidence levels
    #[test]
    fn the_critical_t_matches_published_tables() {
        for (alpha, df, want) in [
            (0.05, 1.0, 12.706), (0.05, 2.0, 4.303), (0.05, 5.0, 2.571), (0.05, 10.0, 2.228), (0.05, 20.0, 2.086), (0.05, 30.0, 2.042),
            (0.05, 1e5, 1.95996), // the normal quantile
            (0.01, 5.0, 4.032), (0.1, 5.0, 2.015),
        ] {
            assert!((student_t_critical(alpha, df) - want).abs() < 0.001, "t({alpha}, {df})");
        }
        assert!(student_t_critical(0.001, 5.0) > student_t_critical(0.01, 5.0) && student_t_critical(0.01, 5.0) > student_t_critical(0.05, 5.0));
    }

    // studentTTwoSidedP is 1 at zero and falls monotonically
    #[test]
    fn the_tail_probability_is_1_at_zero_and_falls() {
        let p = |t| student_t_two_sided_p(t, 5.0);
        assert!((p(0.0) - 1.0).abs() < 1e-12);
        assert!(p(1.0) > p(2.0) && p(2.0) > p(4.0));
        assert!((student_t_two_sided_p(student_t_critical(0.05, 9.0), 9.0) - 0.05).abs() < 1e-9);
    }

    // sidakAlpha tightens with the number of comparisons
    #[test]
    fn sidak_tightens_with_the_number_of_comparisons() {
        let per_test = sidak_alpha(0.05, 14.0);
        assert_eq!(sidak_alpha(0.05, 1.0), 0.05);
        assert!((per_test - 0.003657).abs() < 1e-5 && per_test < sidak_alpha(0.05, 5.0));
        assert!((1.0 - (1.0 - per_test).powi(14) - 0.05).abs() < 1e-12, "the family-wise rate is held at alpha");
    }

    // mean and variance use Bessel correction and tolerate short input
    #[test]
    fn mean_and_variance_with_bessels_correction() {
        assert_eq!((mean(&[]), variance(&[]), variance(&[5.0])), (0.0, 0.0, 0.0));
        assert_eq!((mean(&[1.0, 2.0, 3.0]), variance(&[1.0, 2.0, 3.0])), (2.0, 1.0));
    }

    // pairedComparison with one replicate reports the difference but claims nothing
    #[test]
    fn one_replicate_claims_nothing() {
        let one = compare(&[12.0], &[10.0], 1.0);
        assert_eq!((one.samples, one.delta_mean, one.significant, one.margin_of_error), (1, 2.0, false, None));
    }

    // pairedComparison detects a constant offset as significant
    #[test]
    fn a_constant_offset_is_significant() {
        // Seed noise cancels exactly, so the standard error is zero: a real gain measured with no spread.
        let got = compare(&BASELINE.map(|x| x + 2.0), &BASELINE, 10.0);
        assert_eq!((got.samples, got.delta_sd, got.significant, got.significant_familywise), (6, 0.0, true, true));
        assert!((got.delta_mean - 2.0).abs() < 1e-12 && got.pairing_efficiency.unwrap() > 0.99);
    }

    // pairedComparison calls a zero-mean difference insignificant
    #[test]
    fn a_zero_mean_difference_is_not_significant() {
        let got = compare(&[11.0, 11.0, 10.0, 10.0, 12.0, 11.0], &BASELINE, 1.0);
        assert!(got.delta_mean.abs() < 1e-9 && !got.significant);
    }

    // pairedComparison holds the family-wise bar above the per-comparison one
    #[test]
    fn the_family_wise_bar_is_the_higher() {
        let (single, family) = (compare(&NOISY, &BASELINE, 1.0), compare(&NOISY, &BASELINE, 14.0));
        assert_eq!(single.margin_of_error, family.margin_of_error);
        assert!(family.margin_of_error_familywise > single.margin_of_error);
        assert!(!family.significant_familywise || family.significant);
    }

    // pairedComparison drops a failed simulation pairwise, not unilaterally
    #[test]
    fn a_failed_simulation_costs_its_partner() {
        let got = compare(&[12.0, 14.0, 13.0, f64::NAN], &[10.0, 12.0, f64::NAN, 11.0], 1.0);
        assert_eq!((got.samples, got.delta_mean), (2, 2.0));
    }

    // pairedComparison reports the pairing efficiency it actually achieved
    #[test]
    fn a_pairing_that_bought_nothing_says_so() {
        let got = compare(&[13.0, 9.0, 14.0, 8.0, 13.0, 10.0], &[10.0, 14.0, 9.0, 13.0, 8.0, 12.0], 1.0);
        assert!((-1.0..0.5).contains(&got.pairing_efficiency.unwrap()));
    }

    // pairedComparison confidence interval brackets the mean symmetrically
    #[test]
    fn the_confidence_interval_is_symmetric_and_agrees_with_the_test() {
        let got = compare(&NOISY, &BASELINE, 1.0);
        let row = got.to_json();
        let (low, high) = (row["confidenceLow"].as_f64().unwrap(), row["confidenceHigh"].as_f64().unwrap());
        assert!(low < got.delta_mean && high > got.delta_mean);
        assert!((high - low - 2.0 * got.margin_of_error.unwrap()).abs() < 1e-12);
        assert_eq!(got.significant, low > 0.0 || high < 0.0);
    }
}
