//! `cow/enhance_sim.py`: Enhancelator Markov model, pricing, Monte Carlo (WP2).
//! Moved from cowstuff's webapp-rs server; csim's wasm and the server share it.
//!
//! Mirrors the Python one-to-one, including float operation order, so the
//! seeded Monte Carlo matches bit for bit. The legacy stub API
//! (enhance_sim.py:1081+) is not ported.

use crate::character_stats::CharacterStats;
use crate::item_value::ItemValueCalculator;
use crate::mt19937::Mt19937;
use crate::transmutation::{DECOMPOSE_BASE_SUCCESS_RATE, decompose_catalyst_multiplier, decompose_success_rate};
use crate::Gdc;
use crate::util::{child, from_hrid, get_or, py_float, py_int, py_round_int, truthy};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// Multiplier on enhancement-bonus stats per level (main.js 6-29).
pub const ENHANCE_BONUS: [f64; 21] = [
    1.000, 1.020, 1.042, 1.066, 1.092, 1.120, 1.150, 1.182, 1.216, 1.252, 1.290, 1.334, 1.384, 1.440, 1.502, 1.570,
    1.644, 1.724, 1.810, 1.902, 2.000,
];

/// Base success rate (%) for the +1..+20 attempt (index 0 = +1).
pub const SUCCESS_RATE_PCT: [f64; 20] =
    [50.0, 45.0, 45.0, 40.0, 40.0, 40.0, 35.0, 35.0, 35.0, 35.0, 30.0, 30.0, 30.0, 30.0, 30.0, 30.0, 30.0, 30.0, 30.0, 30.0];

pub const HRID_GUZZLING_POUCH: &str = "/items/guzzling_pouch";
pub const HRID_ENCHANTED_GLOVES: &str = "/items/enchanted_gloves";
pub const HRID_ENHANCERS_TOP: &str = "/items/enhancers_top";
pub const HRID_ENHANCERS_BOTTOMS: &str = "/items/enhancers_bottoms";
pub const HRID_PHILOSOPHERS_NECKLACE: &str = "/items/philosophers_necklace";
pub const HRID_PHILOSOPHERS_MIRROR: &str = "/items/philosophers_mirror";
pub const HRID_MIRROR_OF_PROTECTION: &str = "/items/mirror_of_protection";
pub const HRID_ENHANCING_ESSENCE: &str = "/items/enhancing_essence";
pub const HRID_COIN: &str = "/items/coin";
pub const CHARM_TIERS: [&str; 6] = ["trainee", "basic", "advanced", "expert", "master", "grandmaster"];
const ENHANCING_TOOL_TYPE: &str = "/equipment_types/enhancing_tool";

/// `DECOMP_CATALYSTS`: (key, hrid, label); the multiplier is `decompose_catalyst_multiplier(key)`.
const DECOMP_CATALYSTS: [(&str, Option<&str>, &str); 3] = [
    ("none", None, "No catalyst"),
    ("decomposition", Some("/items/catalyst_of_decomposition"), "Catalyst of Decomposition"),
    ("prime", Some("/items/prime_catalyst"), "Prime Catalyst"),
];

/// `EnhancementConfig`. Unknown keys are ignored, missing keys take the defaults.
/// The seven table-index levels are `usize` (validated <= 20); the other
/// numeric knobs are `f64` because Python accepts fractional values there.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct EnhancementConfig {
    pub enhancing_level: f64,
    pub observatory_level: f64,
    pub enhancer_hrid: String,
    pub enhancer_level: usize,
    pub use_enchanted: bool,
    pub enchanted_level: usize,
    pub use_guzzling: bool,
    pub guzzling_level: usize,
    pub use_enhancer_top: bool,
    pub enhancer_top_level: usize,
    pub use_enhancer_bot: bool,
    pub enhancer_bot_level: usize,
    pub use_philo_neck: bool,
    pub philo_neck_level: usize,
    pub use_charm: bool,
    pub charm_tier: String,
    pub charm_level: usize,
    pub use_enhancing_buff: bool,
    pub enhancing_buff_level: f64,
    pub use_experience_buff: bool,
    pub experience_buff_level: f64,
    pub use_achievement_success: bool,
    pub tea_enhancing: bool,
    pub tea_super_enhancing: bool,
    pub tea_ultra_enhancing: bool,
    pub tea_blessed: bool,
    pub tea_wisdom: bool,
    pub hourly_rate: f64,
    pub percent_rate: f64,
    /// Speed (percentage points) and XP bonus from enhancing pieces no named field covers, plus house/achievement wisdom.
    pub extra_speed: f64,
    pub extra_xp: f64,
}

impl Default for EnhancementConfig {
    fn default() -> Self {
        EnhancementConfig {
            enhancing_level: 100.0,
            observatory_level: 0.0,
            enhancer_hrid: "/items/cheese_enhancer".into(),
            enhancer_level: 0,
            use_enchanted: false,
            enchanted_level: 0,
            use_guzzling: false,
            guzzling_level: 0,
            use_enhancer_top: false,
            enhancer_top_level: 0,
            use_enhancer_bot: false,
            enhancer_bot_level: 0,
            use_philo_neck: false,
            philo_neck_level: 0,
            use_charm: false,
            charm_tier: "trainee".into(),
            charm_level: 0,
            use_enhancing_buff: false,
            enhancing_buff_level: 1.0,
            use_experience_buff: false,
            experience_buff_level: 1.0,
            use_achievement_success: false,
            tea_enhancing: false,
            tea_super_enhancing: false,
            tea_ultra_enhancing: false,
            tea_blessed: false,
            tea_wisdom: false,
            hourly_rate: 5_000_000.0,
            percent_rate: 2.0,
            extra_speed: 0.0,
            extra_xp: 0.0,
        }
    }
}

impl EnhancementConfig {
    /// Flask's `EnhancementConfig(**known_keys)`; Err is the 400 message.
    pub fn from_json(v: &Value) -> Result<Self, String> {
        let cfg: Self = serde_json::from_value(v.clone()).map_err(|e| format!("invalid config: {e}"))?;
        let levels = [
            cfg.enhancer_level,
            cfg.enchanted_level,
            cfg.guzzling_level,
            cfg.enhancer_top_level,
            cfg.enhancer_bot_level,
            cfg.philo_neck_level,
            cfg.charm_level,
        ];
        if levels.iter().any(|&l| l > 20) {
            return Err("invalid config: enhancement level above 20".into());
        }
        Ok(cfg)
    }
}

/// One (target, protect_at) cell of the Markov solver.
#[derive(Clone, Debug, Default, Serialize)]
pub struct ExpectedOutcome {
    pub actions: f64,
    pub protects: f64,
    pub xp: f64,
    pub attempt_time: f64,
    pub mat_cost: f64,
    pub total_cost: f64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct MirrorPlan {
    pub triggered: bool,
    pub mirror_at: usize,
    pub num_lower_fodder: u64,
    pub num_upper_fodder: u64,
    pub num_mirrors: u64,
    pub cost_lower_fodder: f64,
    pub cost_upper_fodder: f64,
    pub cost_mirror_each: f64,
    pub grand_total: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct SimulationResult {
    pub n_samples: usize,
    /// Keys `"25".."99"` (Flask's jsonify stringifies the int keys).
    pub percentiles: Map<String, Value>,
    pub attempt_time: f64,
    pub success_rate_with_coins: Option<f64>,
    pub money_i_have: f64,
}

/// Python list indexing: negative indices wrap; None where Python raises IndexError.
fn py_index(len: usize, i: i64) -> Option<usize> {
    let j = if i < 0 { i + len as i64 } else { i };
    (0..len as i64).contains(&j).then_some(j as usize)
}

fn fib(k: usize) -> u64 {
    if k <= 1 {
        return 1;
    }
    let (mut a, mut b) = (1u64, 1u64);
    for _ in 0..k - 1 {
        (a, b) = (b, a + b);
    }
    b
}

fn mirror_fib(k: usize) -> u64 {
    match k {
        0 => 1,
        1 => 2,
        _ => {
            let (mut a, mut b) = (1u64, 2u64);
            for _ in 0..k - 1 {
                (a, b) = (b, a + b + 1);
            }
            b
        }
    }
}

/// Solve `a x = b` by Gaussian elimination with partial pivoting; None if exactly singular.
#[allow(clippy::needless_range_loop)]
pub fn solve(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for col in 0..n {
        let piv = (col..n).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()))?;
        if a[piv][col] == 0.0 {
            return None;
        }
        a.swap(col, piv);
        b.swap(col, piv);
        for r in col + 1..n {
            let f = a[r][col] / a[col][col];
            if f != 0.0 {
                for c in col..n {
                    a[r][c] -= f * a[col][c];
                }
                b[r] -= f * b[col];
            }
        }
    }
    let mut x = vec![0.0; n];
    for r in (0..n).rev() {
        let s: f64 = (r + 1..n).map(|c| a[r][c] * x[c]).sum();
        x[r] = (b[r] - s) / a[r][r];
    }
    Some(x)
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// `d.get(key) or []`.
fn list_or_empty(v: &Value, key: &str) -> Value {
    let x = child(v, key);
    if truthy(x) { x.clone() } else { json!([]) }
}

/// `float(d.get(key) or 0.0)`.
fn float_or_zero(v: &Value, key: &str) -> f64 {
    let x = child(v, key);
    if truthy(x) { py_float(x).unwrap_or(0.0) } else { 0.0 }
}

fn str_of<'v>(v: &'v Value, key: &str) -> &'v str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

/// `int(item.get('itemLevel') or 1)`.
pub fn item_level(item: &Value) -> i64 {
    let v = child(item, "itemLevel");
    if truthy(v) { py_int(v) } else { 1 }
}

pub struct EnhanceSim<'a> {
    pub gdc: &'a Gdc,
    /// Title-Case item name -> market ask (the server's market; empty in the browser).
    pub market: &'a HashMap<String, f64>,
    pub iron_cow: bool,
    price_cache: HashMap<String, f64>,
    bootstraps: IndexMap<String, f64>,
    iv_calc: Option<ItemValueCalculator<'a>>,
}

impl<'a> EnhanceSim<'a> {
    pub fn new(gdc: &'a Gdc, market: &'a HashMap<String, f64>, iron_cow: bool, bootstraps: Option<IndexMap<String, f64>>) -> Self {
        EnhanceSim { gdc, market, iron_cow, price_cache: HashMap::new(), bootstraps: bootstraps.unwrap_or_default(), iv_calc: None }
    }

    fn item_map(&self) -> impl Iterator<Item = (&'a String, &'a Value)> + use<'a> {
        let gdc: &'a Gdc = self.gdc;
        gdc.data.get("itemDetailMap").and_then(Value::as_object).into_iter().flatten()
    }

    /// `enhancable_items`: every item with `enhancementCosts`, stable-sorted by sortIndex.
    pub fn enhancable_items(&self) -> Vec<Value> {
        let mut out: Vec<Value> = self
            .item_map()
            .filter(|(_, info)| !info.get("enhancementCosts").is_none_or(Value::is_null))
            .map(|(hrid, info)| {
                json!({
                    "hrid": hrid,
                    "name": get_or(info, "name", json!(from_hrid(hrid))),
                    "itemLevel": get_or(info, "itemLevel", json!(1)),
                    "sortIndex": get_or(info, "sortIndex", json!(0)),
                    "categoryHrid": get_or(info, "categoryHrid", json!("")),
                    "enhancementCosts": info["enhancementCosts"],
                    "protectionItemHrids": list_or_empty(info, "protectionItemHrids"),
                })
            })
            .collect();
        sort_by_index(&mut out);
        out
    }

    /// `enhancing_tools`: items whose equipment type is the enhancing tool.
    pub fn enhancing_tools(&self) -> Vec<Value> {
        let mut tools: Vec<Value> = self
            .item_map()
            .filter_map(|(hrid, info)| {
                let equip = child(info, "equipmentDetail");
                if equip.get("type").and_then(Value::as_str) != Some(ENHANCING_TOOL_TYPE) {
                    return None;
                }
                let stats = get_or(equip, "noncombatStats", json!({}));
                Some(json!({
                    "hrid": hrid,
                    "name": get_or(info, "name", json!(from_hrid(hrid))),
                    "enhancingSuccess": get_or(&stats, "enhancingSuccess", json!(0.0)),
                    "enhancingSpeed": get_or(&stats, "enhancingSpeed", json!(0.0)),
                    "enhancingExperience": get_or(&stats, "enhancingExperience", json!(0.0)),
                    "sortIndex": get_or(info, "sortIndex", json!(0)),
                }))
            })
            .collect();
        sort_by_index(&mut tools);
        tools
    }

    // ------------------------------------------------------------ bonus formulas

    fn stat(&self, hrid: &str, stat: &str) -> f64 {
        let Some(item) = self.gdc.get_item(hrid).filter(|i| truthy(i)) else { return 0.0 };
        float_or_zero(child(child(item, "equipmentDetail"), "noncombatStats"), stat)
    }

    fn enhancement_bonus(&self, hrid: &str, stat: &str) -> f64 {
        let Some(item) = self.gdc.get_item(hrid).filter(|i| truthy(i)) else { return 0.0 };
        float_or_zero(child(child(item, "equipmentDetail"), "noncombatEnhancementBonuses"), stat)
    }

    pub fn compute_guzzling_bonus(&self, cfg: &EnhancementConfig) -> f64 {
        if !cfg.use_guzzling {
            return 1.0;
        }
        let base = self.stat(HRID_GUZZLING_POUCH, "drinkConcentration");
        let temp = base * 100.0 * ENHANCE_BONUS[cfg.guzzling_level];
        1.0 + temp / 100.0
    }

    pub fn compute_enhancer_bonus(&self, cfg: &EnhancementConfig) -> f64 {
        self.stat(&cfg.enhancer_hrid, "enhancingSuccess") * 100.0 * ENHANCE_BONUS[cfg.enhancer_level]
    }

    /// Sum of the character's achievement `enhancing_success` buffs, in percentage points.
    pub fn compute_achievement_success_bonus(&self, cfg: &EnhancementConfig) -> f64 {
        if !cfg.use_achievement_success {
            return 0.0;
        }
        let mut pct = 0.0;
        for b in achievement_buffs(&self.gdc.character) {
            if str_of(b, "typeHrid") == "/buff_types/enhancing_success" {
                pct += float_or_zero(b, "ratioBoost") * 100.0;
            }
        }
        pct
    }

    fn effective_level(cfg: &EnhancementConfig, g: f64) -> f64 {
        let boost = if cfg.tea_enhancing {
            3.0 * g
        } else if cfg.tea_super_enhancing {
            6.0 * g
        } else if cfg.tea_ultra_enhancing {
            8.0 * g
        } else {
            0.0
        };
        cfg.enhancing_level + boost
    }

    pub fn compute_total_bonus(&self, cfg: &EnhancementConfig, item_level: i64) -> f64 {
        let il = item_level as f64;
        let g = self.compute_guzzling_bonus(cfg);
        let eff = Self::effective_level(cfg, g);
        let enh_pct = self.compute_enhancer_bonus(cfg);
        let ach_pct = self.compute_achievement_success_bonus(cfg);
        if eff >= il {
            1.0 + (0.05 * (eff + cfg.observatory_level - il) + enh_pct + ach_pct) / 100.0
        } else {
            (1.0 - 0.5 * (1.0 - eff / il)) + (0.05 * cfg.observatory_level + enh_pct + ach_pct) / 100.0
        }
    }

    pub fn compute_attempt_time(&self, cfg: &EnhancementConfig, item_level: i64) -> f64 {
        let il = item_level as f64;
        let g = self.compute_guzzling_bonus(cfg);
        let eff = Self::effective_level(cfg, g);
        let speed = |hrid: &str, level: usize, philo: bool| -> f64 {
            if philo {
                // philosopher's necklace gets 5x scaling on the enhancement bonus
                self.stat(hrid, "skillingSpeed") * 100.0 * (((ENHANCE_BONUS[level] - 1.0) * 5.0) + 1.0)
            } else {
                self.stat(hrid, "enhancingSpeed") * 100.0 * ENHANCE_BONUS[level]
            }
        };
        let mut item_bonus = 0.0;
        if cfg.use_enchanted {
            item_bonus += speed(HRID_ENCHANTED_GLOVES, cfg.enchanted_level, false);
        }
        if cfg.use_enhancer_top {
            item_bonus += speed(HRID_ENHANCERS_TOP, cfg.enhancer_top_level, false);
        }
        if cfg.use_enhancer_bot {
            item_bonus += speed(HRID_ENHANCERS_BOTTOMS, cfg.enhancer_bot_level, false);
        }
        if cfg.use_philo_neck {
            item_bonus += speed(HRID_PHILOSOPHERS_NECKLACE, cfg.philo_neck_level, true);
        }
        item_bonus += cfg.extra_speed;
        if cfg.use_enhancing_buff {
            item_bonus += 19.5 + cfg.enhancing_buff_level * 0.5;
        }
        let tea_speed = if cfg.tea_enhancing {
            2.0 * g
        } else if cfg.tea_super_enhancing {
            4.0 * g
        } else if cfg.tea_ultra_enhancing {
            6.0 * g
        } else {
            0.0
        };
        let term = if cfg.enhancing_level > il {
            (eff + cfg.observatory_level - il + item_bonus + tea_speed) / 100.0
        } else {
            (cfg.observatory_level + item_bonus + tea_speed) / 100.0
        };
        12.0 / (1.0 + term)
    }

    pub fn compute_xp_bonus(&self, cfg: &EnhancementConfig) -> f64 {
        let g = self.compute_guzzling_bonus(cfg);
        let mut bonus = 0.0;
        if cfg.tea_wisdom {
            bonus += 0.12 * g;
        }
        bonus += self.stat(&cfg.enhancer_hrid, "enhancingExperience") * ENHANCE_BONUS[cfg.enhancer_level];
        if cfg.use_enhancer_bot {
            bonus += self.stat(HRID_ENHANCERS_BOTTOMS, "enhancingExperience") * ENHANCE_BONUS[cfg.enhancer_bot_level];
        }
        if cfg.use_philo_neck {
            bonus += self.stat(HRID_PHILOSOPHERS_NECKLACE, "skillingExperience")
                * (((ENHANCE_BONUS[cfg.philo_neck_level] - 1.0) * 5.0) + 1.0);
        }
        if cfg.use_charm {
            let charm = format!("/items/{}_enhancing_charm", cfg.charm_tier);
            bonus += self.stat(&charm, "enhancingExperience") * (((ENHANCE_BONUS[cfg.charm_level] - 1.0) * 5.0) + 1.0);
        }
        if cfg.use_experience_buff {
            bonus += 0.195 + cfg.experience_buff_level * 0.005;
        }
        bonus + cfg.extra_xp
    }

    /// XP per attempt at a given pre-attempt level.
    pub fn cal_exp(item_level: i64, enhance_level: usize) -> f64 {
        1.4 * (1 + enhance_level) as f64 * (10 + item_level) as f64
    }

    // ------------------------------------------------------------ Markov solver

    fn success_chances(total_bonus: f64, target: usize) -> Vec<f64> {
        (0..target).map(|i| SUCCESS_RATE_PCT[i] / 100.0 * total_bonus).collect()
    }

    /// (target+1)^2 transition matrix and the per-level success chances; index -1 wraps like numpy.
    pub fn build_markov(&self, cfg: &EnhancementConfig, total_bonus: f64, target: usize, protect_at: i64) -> (Vec<Vec<f64>>, Vec<f64>) {
        let g = self.compute_guzzling_bonus(cfg);
        let n = target + 1;
        let mut p = vec![vec![0.0; n]; n];
        let sc = Self::success_chances(total_bonus, target);
        for (i, &s) in sc.iter().enumerate() {
            let mut rs = s;
            let rf = 1.0 - s;
            let dest = if i as i64 >= protect_at { py_index(n, i as i64 - 1).unwrap_or(0) } else { 0 };
            if cfg.tea_blessed && i + 2 < n {
                p[i][i + 2] = s * 0.01 * g;
                rs = s * (1.0 - 0.01 * g);
            }
            p[i][i + 1] = rs;
            p[i][dest] += rf;
        }
        p[target][target] = 1.0;
        (p, sc)
    }

    /// Closed-form expectation. Only row 0 of `(I-Q)^-1` is used, so solve `(I-Q)^T x = e0`.
    /// Err when `I-Q` is singular (Python falls back to `pinv`; the twin answers 500).
    pub fn expected_outcome(&self, cfg: &EnhancementConfig, item: &Value, target: usize, protect_at: i64) -> Result<ExpectedOutcome, String> {
        let il = item_level(item);
        let total_bonus = self.compute_total_bonus(cfg, il);
        let attempt_time = self.compute_attempt_time(cfg, il);
        let xp_bonus = self.compute_xp_bonus(cfg);
        let (p, sc) = self.build_markov(cfg, total_bonus, target, protect_at);
        let a: Vec<Vec<f64>> =
            (0..target).map(|r| (0..target).map(|c| if r == c { 1.0 } else { 0.0 } - p[c][r]).collect()).collect();
        let mut e0 = vec![0.0; target];
        if target > 0 {
            e0[0] = 1.0;
        }
        let visits = solve(a, e0).ok_or("singular Markov matrix")?;
        let actions: f64 = visits.iter().sum();
        let mut protects = 0.0;
        for i in protect_at.max(0) as usize..target {
            protects += visits[i] * p[i][py_index(target + 1, i as i64 - 1).unwrap_or(0)];
        }
        let mut xp = 0.0;
        for (i, &s) in sc.iter().enumerate() {
            xp += visits[i] * (s + 0.1 * (1.0 - s)) * (1.0 + xp_bonus) * Self::cal_exp(il, i);
        }
        Ok(ExpectedOutcome { actions, protects, xp, attempt_time, mat_cost: 0.0, total_cost: 0.0 })
    }

    // ------------------------------------------------------------ cost layer

    /// Per-step material (counts, unit prices) and coin count; `material_unit_costs` wins positionally.
    fn step_materials(&mut self, item: &Value, material_unit_costs: Option<&[f64]>) -> (Vec<f64>, Vec<f64>, f64) {
        let mut coin_per_step = 0.0;
        let mut counts = Vec::new();
        let mut units: Vec<f64> = Vec::new();
        for c in list(child(item, "enhancementCosts")) {
            let count = c.get("count").and_then(Value::as_f64).unwrap_or(0.0);
            let hrid = str_of(c, "itemHrid");
            if hrid == HRID_COIN {
                coin_per_step += count;
            } else {
                counts.push(count);
                match material_unit_costs {
                    Some(m) if units.len() < m.len() => units.push(m[units.len()]),
                    _ => units.push(self.full_item_price(hrid)),
                }
            }
        }
        (counts, units, coin_per_step)
    }

    pub fn attach_costs(
        &mut self,
        outcome: &mut ExpectedOutcome,
        item: &Value,
        cfg: &EnhancementConfig,
        protect_price: f64,
        base_price: f64,
        material_unit_costs: Option<&[f64]>,
    ) {
        let (counts, units, coin_per_step) = self.step_materials(item, material_unit_costs);
        let actions = outcome.actions;
        let coin_unit_value = self.full_item_price(HRID_COIN);
        let mut mat = 0.0;
        for (cnt, pr) in counts.iter().zip(&units) {
            mat += cnt * actions * pr;
        }
        mat += protect_price * outcome.protects;
        mat += coin_per_step * actions * coin_unit_value;
        outcome.mat_cost = mat;
        outcome.total_cost = if self.iron_cow {
            // Iron Cow: the unit is time, so the enhancing seconds themselves are cost.
            base_price + mat + outcome.attempt_time * actions
        } else {
            (base_price + mat + cfg.hourly_rate * outcome.attempt_time * actions / 3600.0) * (cfg.percent_rate / 100.0 + 1.0)
        };
    }

    /// Philosopher's-Mirror Fibonacci plan. Flask always resolves the mirror price first.
    #[allow(clippy::too_many_arguments, clippy::needless_range_loop)]
    pub fn mirror_plan(
        &mut self,
        cfg: &EnhancementConfig,
        item: &Value,
        target_max: usize,
        protect_price: f64,
        base_price: f64,
        material_unit_costs: Option<&[f64]>,
        mirror_cost: f64,
    ) -> Result<MirrorPlan, String> {
        if target_max < 3 {
            return Ok(MirrorPlan::default());
        }
        let mut target_costs = vec![0.0; target_max + 1];
        for n in 2..=target_max {
            let mut best = f64::INFINITY;
            for prot in 2..=n {
                let mut o = self.expected_outcome(cfg, item, n, prot as i64)?;
                self.attach_costs(&mut o, item, cfg, protect_price, base_price, material_unit_costs);
                if o.total_cost < best {
                    best = o.total_cost;
                }
            }
            target_costs[n] = best;
        }
        // Cheaper rungs feed later ones, exactly as the JS updates in place.
        let mut mirror_at: Option<usize> = None;
        for n in 4..=target_max {
            let mirrored = target_costs[n - 2] + target_costs[n - 1] + mirror_cost;
            if mirrored < target_costs[n] {
                if mirror_at.is_none_or(|m| n < m) {
                    mirror_at = Some(n);
                }
                target_costs[n] = mirrored;
            }
        }
        let Some(m) = mirror_at else { return Ok(MirrorPlan::default()) };
        let depth = target_max - m;
        let (lower, upper, mirrors) = (fib(depth), fib(depth + 1), mirror_fib(depth));
        Ok(MirrorPlan {
            triggered: true,
            mirror_at: m,
            num_lower_fodder: lower,
            num_upper_fodder: upper,
            num_mirrors: mirrors,
            cost_lower_fodder: target_costs[m - 2],
            cost_upper_fodder: target_costs[m - 1],
            cost_mirror_each: mirror_cost,
            grand_total: target_costs[m - 2] * lower as f64 + target_costs[m - 1] * upper as f64 + mirror_cost * mirrors as f64,
        })
    }

    /// Essence yield when decomposing a +target item (an unknown catalyst means `none`).
    pub fn decomposition_value(&mut self, item_level: i64, target: usize, catalyst: &str) -> Value {
        let (key, hrid, label) = DECOMP_CATALYSTS.iter().copied().find(|c| c.0 == catalyst).unwrap_or(DECOMP_CATALYSTS[0]);
        let mult = decompose_catalyst_multiplier(key);
        let bonus = CharacterStats::new(self.gdc).get_alchemy_success_bonus().0;
        let idealised = py_round_int(2.0 * (0.5 + 0.1 * 1.05f64.powf(item_level as f64)) * 2f64.powi(target as i32));
        let raw_rate = decompose_success_rate(mult, bonus);
        let effective = raw_rate.min(1.0);
        let realised = (idealised as f64 * effective).floor() as i64;
        let essence_price = self.full_item_price(HRID_ENHANCING_ESSENCE);
        let catalyst_price = hrid.map_or(0.0, |h| self.full_item_price(h));
        json!({
            "essence_count_idealised": idealised,
            "essence_count": realised,
            "base_success_rate": DECOMPOSE_BASE_SUCCESS_RATE,
            "alchemy_bonus": bonus,
            "catalyst_multiplier": mult,
            "effective_success_rate": effective,
            "cap_hit": raw_rate > 1.0,
            "catalyst": key,
            "catalyst_label": label,
            "catalyst_hrid": hrid,
            "catalyst_price": catalyst_price,
            "essence_price": essence_price,
        })
    }

    /// Recursive item cost: coin price in market mode, seconds in Iron Cow (coin = 0).
    pub fn full_item_price(&mut self, hrid: &str) -> f64 {
        if hrid.is_empty() {
            return 0.0;
        }
        if self.iron_cow {
            if hrid == HRID_COIN {
                return 0.0;
            }
            if let Some(&v) = self.price_cache.get(hrid) {
                return v;
            }
            let gdc = self.gdc;
            let boots = &self.bootstraps;
            let calc = self.iv_calc.get_or_insert_with(|| ItemValueCalculator::new(gdc, Some(boots).filter(|b| !b.is_empty())));
            let value = calc.value(hrid);
            self.price_cache.insert(hrid.to_string(), value);
            return value;
        }
        if hrid == HRID_COIN {
            return 1.0;
        }
        if let Some(&v) = self.price_cache.get(hrid) {
            return v;
        }
        let gdc: &'a Gdc = self.gdc;
        let Some(item) = gdc.get_item(hrid) else { return 0.0 };
        // Python would hit RecursionError (500) on a recipe cycle; this placeholder makes a cycle finite.
        self.price_cache.insert(hrid.to_string(), 0.0);
        let is_equipment = str_of(item, "categoryHrid") == "/item_categories/equipment";
        let mut final_cost = 0.0;
        let mut is_base = true;
        if is_equipment || hrid == HRID_PHILOSOPHERS_MIRROR {
            let actions = gdc.data.get("actionDetailMap").and_then(Value::as_object).into_iter().flatten();
            for (_, action) in actions {
                if str_of(action, "function") != "/action_functions/production" || !truthy(child(action, "outputItems")) {
                    continue;
                }
                if list(&action["outputItems"]).first().map(|o| str_of(o, "itemHrid")) != Some(hrid) {
                    continue;
                }
                is_base = false;
                for input in list(child(action, "inputItems")) {
                    let count = input.get("count").and_then(Value::as_f64).unwrap_or(0.0);
                    let mut sub_cost = count * self.full_item_price(str_of(input, "itemHrid"));
                    if hrid.contains("charm") {
                        sub_cost *= 0.90; // cheaper for charms (main.js 222)
                    }
                    final_cost += sub_cost;
                }
                let up = str_of(action, "upgradeItemHrid");
                if !up.is_empty() {
                    final_cost += self.full_item_price(up);
                }
                break;
            }
        }
        if is_base {
            if hrid.contains("trainee") && hrid.contains("charm") {
                self.price_cache.insert(hrid.to_string(), 250000.0);
                return 250000.0;
            }
            let vendor = float_or_zero(item, "sellPrice");
            // Market ask by Title-Case name, else -1.0 (as Flask).
            let ask = self.market.get(&from_hrid(hrid)).copied().unwrap_or(-1.0);
            final_cost = if ask <= 0.0 { vendor } else { ask };
        }
        self.price_cache.insert(hrid.to_string(), final_cost);
        final_cost
    }

    /// Default protection price: the mirror of protection, or a cheaper non-refined
    /// `protectionItemHrids` entry (a zero price never wins).
    pub fn cheapest_protection(&mut self, item: &Value) -> f64 {
        let mut min_cost = self.full_item_price(HRID_MIRROR_OF_PROTECTION);
        for ph in list(child(item, "protectionItemHrids")) {
            let ph = ph.as_str().unwrap_or("");
            if ph.contains("_refined") {
                continue;
            }
            let pc = self.full_item_price(ph);
            if pc != 0.0 && pc < min_cost {
                min_cost = pc;
            }
        }
        min_cost
    }

    // ------------------------------------------------------------ Monte Carlo

    /// Independently sorted per-metric percentiles over `n` sampled runs. Err only
    /// where Python raises IndexError (`protect_at` 0 lets the level go negative).
    #[allow(clippy::too_many_arguments)]
    pub fn monte_carlo(
        &mut self,
        cfg: &EnhancementConfig,
        item: &Value,
        target: usize,
        protect_at: i64,
        n: usize,
        material_unit_costs: Option<&[f64]>,
        protect_price: Option<f64>,
        base_price: Option<f64>,
        money_i_have: f64,
        rng: &mut Mt19937,
    ) -> Result<SimulationResult, String> {
        let il = item_level(item);
        let total_bonus = self.compute_total_bonus(cfg, il);
        let attempt_time = self.compute_attempt_time(cfg, il);
        let g = self.compute_guzzling_bonus(cfg);
        let xp_bonus = self.compute_xp_bonus(cfg);
        let sc = Self::success_chances(total_bonus, target);
        let xp_per_attempt: Vec<f64> = (0..target).map(|i| (1.0 + xp_bonus) * Self::cal_exp(il, i)).collect();

        let (counts, units, coin_per_step) = self.step_materials(item, material_unit_costs);
        let coin_unit_value = self.full_item_price(HRID_COIN);
        let mut step_price = 0.0;
        for (cnt, pr) in counts.iter().zip(&units) {
            step_price += cnt * pr;
        }
        step_price += coin_per_step * coin_unit_value;

        let protect_price = match protect_price {
            Some(p) => p,
            None => self.cheapest_protection(item),
        };
        let base_price = match base_price {
            Some(b) => b,
            None => self.full_item_price(str_of(item, "hrid")),
        };

        let mut s_cost = Vec::with_capacity(n);
        let mut s_actions = Vec::with_capacity(n);
        let mut s_protects = Vec::with_capacity(n);
        let mut s_xp = Vec::with_capacity(n);
        let target_i = target as i64;
        for _ in 0..n {
            let (mut level, mut actions, mut protects, mut cost, mut xp) = (0i64, 0i64, 0i64, 0.0f64, 0.0f64);
            while level < target_i {
                let idx = py_index(target, level).ok_or("list index out of range")?;
                cost += step_price;
                let step_xp = xp_per_attempt[idx];
                if rng.random() < sc[idx] {
                    xp += step_xp;
                    if cfg.tea_blessed && rng.random() < 0.01 * g && level + 2 <= target_i {
                        level += 2;
                    } else {
                        level += 1;
                    }
                } else {
                    xp += 0.1 * step_xp;
                    if level >= protect_at {
                        cost += protect_price;
                        level -= 1;
                        protects += 1;
                    } else {
                        level = 0;
                    }
                }
                actions += 1;
            }
            s_cost.push(cost);
            s_actions.push(actions);
            s_protects.push(protects);
            s_xp.push(xp);
        }
        s_cost.sort_by(f64::total_cmp);
        s_actions.sort_unstable();
        s_protects.sort_unstable();
        s_xp.sort_by(f64::total_cmp);

        let at = |p: f64| ((n as f64 * p).floor() as usize).min(n.saturating_sub(1));
        let mut percentiles = Map::new();
        for pct in [25, 50, 75, 90, 95, 99] {
            let i = at(pct as f64 / 100.0);
            let (cost_p, actions_p, protects_p, xp_p) = (s_cost[i], s_actions[i], s_protects[i], s_xp[i]);
            let time_seconds = attempt_time * actions_p as f64;
            let ttl = if self.iron_cow {
                base_price + cost_p + time_seconds
            } else {
                (base_price + cost_p + cfg.hourly_rate * time_seconds / 3600.0) * (cfg.percent_rate / 100.0 + 1.0)
            };
            percentiles.insert(
                pct.to_string(),
                json!({
                    "cost": cost_p,
                    "mat_cost": cost_p,
                    "actions": actions_p,
                    "protects": protects_p,
                    "xp": xp_p,
                    "time_seconds": time_seconds,
                    "exp_per_hour": if time_seconds > 0.0 { xp_p / (time_seconds / 3600.0) } else { 0.0 },
                    "total_cost": ttl,
                }),
            );
        }

        // np.searchsorted(side='right'): the first index whose cost exceeds the budget.
        let success_rate_with_coins = (money_i_have > 0.0).then(|| {
            let mat_coins = money_i_have - base_price;
            let idx = s_cost.partition_point(|c| *c <= mat_coins);
            if idx >= s_cost.len() { 100.0 } else { idx as f64 / s_cost.len() as f64 * 100.0 }
        });

        Ok(SimulationResult { n_samples: n, percentiles, attempt_time, success_rate_with_coins, money_i_have })
    }

    // ------------------------------------------------------------ from character

    /// `config_from_character`: skill, observatory, equipped buff gear, teas, community and achievement buffs.
    pub fn config_from_character(&self) -> EnhancementConfig {
        let mut cfg = EnhancementConfig::default();
        let ch: &Value = &self.gdc.character;
        let int_of = |v: Option<&Value>, d: i64| v.map_or(d, py_int);

        if let Some(s) = list(child(ch, "characterSkills")).iter().find(|s| str_of(s, "skillHrid") == "/skills/enhancing") {
            cfg.enhancing_level = int_of(s.get("level"), 1) as f64;
        }
        let room = child(child(ch, "characterHouseRoomMap"), "/house_rooms/observatory");
        cfg.observatory_level = int_of(room.get("level"), 0).clamp(0, 8) as f64;

        // The default enhancing loadout's pieces when there is one, else what is worn now;
        // hrid -> (location, level). For worn items the last per hrid wins, at the first one's position.
        // shortcut: levels clamp to the 0..20 table; Python would index (or IndexError) past it.
        let mut detected: IndexMap<String, (String, usize)> = IndexMap::new();
        let stats = CharacterStats::new(self.gdc);
        if let Some(lo) = stats.loadout_for_action("/action_types/enhancing") {
            for (slot, h, l) in stats.resolve_loadout_items(lo) {
                detected.insert(h, (slot, l.clamp(0, 20) as usize));
            }
        } else {
            for it in list(child(ch, "characterItems")) {
                let loc = str_of(it, "itemLocationHrid");
                if !loc.starts_with("/item_locations/inventory") {
                    detected.insert(str_of(it, "itemHrid").to_string(), (loc.to_string(), int_of(it.get("enhancementLevel"), 0).clamp(0, 20) as usize));
                }
            }
        }

        let mut counted: Vec<&str> = vec![HRID_GUZZLING_POUCH, HRID_ENCHANTED_GLOVES, HRID_ENHANCERS_TOP, HRID_ENHANCERS_BOTTOMS, HRID_PHILOSOPHERS_NECKLACE];
        if let Some((h, (_, l))) = detected.iter().find(|(_, (loc, _))| loc == "/item_locations/enhancing_tool") {
            cfg.enhancer_hrid = h.clone();
            cfg.enhancer_level = *l;
            counted.push(h);
        }
        let check = |hrid: &str| detected.get(hrid).map(|(_, l)| *l);
        if let Some(l) = check(HRID_GUZZLING_POUCH) {
            (cfg.use_guzzling, cfg.guzzling_level) = (true, l);
        }
        if let Some(l) = check(HRID_ENCHANTED_GLOVES) {
            (cfg.use_enchanted, cfg.enchanted_level) = (true, l);
        }
        if let Some(l) = check(HRID_ENHANCERS_TOP) {
            (cfg.use_enhancer_top, cfg.enhancer_top_level) = (true, l);
        }
        if let Some(l) = check(HRID_ENHANCERS_BOTTOMS) {
            (cfg.use_enhancer_bot, cfg.enhancer_bot_level) = (true, l);
        }
        if let Some(l) = check(HRID_PHILOSOPHERS_NECKLACE) {
            (cfg.use_philo_neck, cfg.philo_neck_level) = (true, l);
        }

        for (ih, (_, l)) in detected.iter().filter(|(_, (loc, _))| loc == "/item_locations/charm") {
            if let Some(tier) = CHARM_TIERS.iter().find(|t| *ih == format!("/items/{t}_enhancing_charm")) {
                cfg.use_charm = true;
                cfg.charm_tier = tier.to_string();
                cfg.charm_level = *l;
                counted.push(ih);
            }
        }

        // Every other piece (a cape, say): base + its own per-level bonus x the game's T[level].
        for (h, (_, l)) in detected.iter().filter(|(h, _)| !counted.contains(&h.as_str())) {
            let t = (ENHANCE_BONUS[*l] - 1.0) / 0.02;
            let at = |k: &str| self.stat(h, k) + self.enhancement_bonus(h, k) * t;
            cfg.extra_speed += at("enhancingSpeed") * 100.0;
            cfg.extra_xp += at("enhancingExperience");
        }
        // House and achievement (and MooPass) wisdom; the community one is use_experience_buff.
        for m in ["houseActionTypeBuffsMap", "achievementActionTypeBuffsMap", "mooPassActionTypeBuffsMap"] {
            for b in list(child(child(ch, m), "/action_types/enhancing")) {
                if str_of(b, "typeHrid") == "/buff_types/wisdom" {
                    cfg.extra_xp += b.get("flatBoost").and_then(py_float).unwrap_or(0.0);
                }
            }
        }

        for slot in list(child(child(ch, "actionTypeDrinkSlotsMap"), "/action_types/enhancing")) {
            if !truthy(slot) || !truthy(child(slot, "isActive")) {
                continue;
            }
            match str_of(slot, "itemHrid") {
                "/items/enhancing_tea" => cfg.tea_enhancing = true,
                "/items/super_enhancing_tea" => cfg.tea_super_enhancing = true,
                "/items/ultra_enhancing_tea" => cfg.tea_ultra_enhancing = true,
                "/items/blessed_tea" => cfg.tea_blessed = true,
                "/items/wisdom_tea" => cfg.tea_wisdom = true,
                _ => {}
            }
        }

        for b in list(child(child(ch, "communityActionTypeBuffsMap"), "/action_types/enhancing")) {
            let uniq = str_of(b, "uniqueHrid");
            let flat = b.get("flatBoost").and_then(py_float).unwrap_or(0.0);
            if uniq == "/buff_uniques/enhancing_community_buff" && flat > 0.0 {
                cfg.use_enhancing_buff = true;
                cfg.enhancing_buff_level = py_round_int((flat * 100.0 - 19.5) / 0.5).clamp(1, 20) as f64;
            } else if uniq == "/buff_uniques/experience_community_buff" && flat > 0.0 {
                cfg.use_experience_buff = true;
                cfg.experience_buff_level = py_round_int((flat - 0.195) / 0.005).clamp(1, 20) as f64;
            }
        }

        if achievement_buffs(ch).iter().any(|b| str_of(b, "typeHrid") == "/buff_types/enhancing_success") {
            cfg.use_achievement_success = true;
        }
        cfg
    }
}

fn achievement_buffs(ch: &Value) -> &[Value] {
    list(child(child(ch, "achievementActionTypeBuffsMap"), "/action_types/enhancing"))
}

/// Python's stable `sort(key=lambda x: x['sortIndex'])`.
fn sort_by_index(v: &mut [Value]) {
    v.sort_by(|a, b| a["sortIndex"].as_f64().unwrap_or(0.0).total_cmp(&b["sortIndex"].as_f64().unwrap_or(0.0)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, LazyLock};

    static NO_MARKET: LazyLock<HashMap<String, f64>> = LazyLock::new(HashMap::new);

    fn gdc() -> Gdc {
        let data = json!({"itemDetailMap": {
            "/items/enhancing_essence": {"hrid": "/items/enhancing_essence", "sellPrice": 40},
            "/items/milk": {"hrid": "/items/milk", "sellPrice": 3},
        }});
        Gdc::new(Arc::new(data), Arc::new(json!({})))
    }

    fn cfg(level: f64) -> EnhancementConfig {
        EnhancementConfig { enhancing_level: level, ..Default::default() }
    }

    #[test]
    fn total_bonus_above_and_below_item_level() {
        let g = gdc();
        let sim = EnhanceSim::new(&g, &NO_MARKET, false, None);
        assert!((sim.compute_total_bonus(&cfg(50.0), 10) - 1.020).abs() < 1e-12);
        assert!((sim.compute_total_bonus(&cfg(10.0), 20) - 0.75).abs() < 1e-12);
    }

    #[test]
    fn attempt_time_and_xp_bonus() {
        let g = gdc();
        let sim = EnhanceSim::new(&g, &NO_MARKET, false, None);
        assert_eq!(sim.compute_attempt_time(&cfg(10.0), 10), 12.0);
        // 20 levels over the item -> 12 / 1.2
        assert!((sim.compute_attempt_time(&cfg(30.0), 10) - 10.0).abs() < 1e-12);
        let c = EnhancementConfig { tea_wisdom: true, use_experience_buff: true, experience_buff_level: 20.0, ..Default::default() };
        assert!((sim.compute_xp_bonus(&c) - (0.12 + 0.295)).abs() < 1e-12);
    }

    #[test]
    fn cal_exp_formula() {
        assert!((EnhanceSim::cal_exp(90, 0) - 140.0).abs() < 1e-12);
        assert!((EnhanceSim::cal_exp(90, 4) - 700.0).abs() < 1e-9);
    }

    #[test]
    fn mirror_fib_counts() {
        assert_eq!((0..6).map(fib).collect::<Vec<_>>(), [1, 1, 2, 3, 5, 8]);
        assert_eq!((0..5).map(mirror_fib).collect::<Vec<_>>(), [1, 2, 4, 7, 12]);
        // A mirror joins two items, so a plan with lower + upper fodder needs one fewer mirror.
        for d in 0..8 {
            assert_eq!(mirror_fib(d), fib(d) + fib(d + 1) - 1);
        }
    }

    #[test]
    fn decomposition_value_uses_the_alchemy_rule() {
        // The enhance page and the alchemy page now share one rule, with the character's own tea bonus.
        use crate::character_stats::tests::sample_gdc;
        let g = sample_gdc(true);
        let mut sim = EnhanceSim::new(&g, &NO_MARKET, false, None);
        for c in ["default", "prime"] {
            let key = if c == "default" { "none" } else { c };
            let d = sim.decomposition_value(100, 20, key);
            assert_eq!(d["effective_success_rate"].as_f64(), Some(crate::alchemy::DecomposeParams::new(&g, c, None).pvalue), "{c}");
        }
        let g = sample_gdc(false);
        let mut sim = EnhanceSim::new(&g, &NO_MARKET, false, None);
        let d = sim.decomposition_value(100, 20, "none");
        let idealised = (2.0 * (0.5 + 0.1 * 1.05f64.powf(100.0)) * 2f64.powi(20)).round_ties_even() as i64;
        assert_eq!(d["essence_count_idealised"], json!(idealised));
        assert_eq!(d["effective_success_rate"], json!(0.6));
        assert_eq!(d["essence_count"], json!((idealised as f64 * 0.6).floor() as i64));
        assert_eq!(d["catalyst_hrid"], Value::Null);
        assert_eq!(sim.decomposition_value(100, 20, "bogus")["catalyst"], "none");
    }

    #[test]
    fn markov_rows_sum_to_one() {
        let g = gdc();
        let sim = EnhanceSim::new(&g, &NO_MARKET, false, None);
        let c = EnhancementConfig { tea_blessed: true, ..Default::default() };
        for prot in [1, 2, 5] {
            let (p, _) = sim.build_markov(&c, 1.1, 10, prot);
            for row in &p {
                assert!((row.iter().sum::<f64>() - 1.0).abs() < 1e-12);
            }
        }
    }

    #[test]
    fn solve_two_by_two() {
        // 2x + y = 5, x + 3y = 10 -> x = 1, y = 3
        let x = solve(vec![vec![2.0, 1.0], vec![1.0, 3.0]], vec![5.0, 10.0]).unwrap();
        assert!((x[0] - 1.0).abs() < 1e-12 && (x[1] - 3.0).abs() < 1e-12);
        assert!(solve(vec![vec![1.0, 2.0], vec![2.0, 4.0]], vec![1.0, 1.0]).is_none());
    }

    #[test]
    fn expected_outcome_single_step() {
        // target 1 at 50% x 1.0: geometric, 2 expected actions, no protects.
        let g = gdc();
        let sim = EnhanceSim::new(&g, &NO_MARKET, false, None);
        let o = sim.expected_outcome(&cfg(100.0), &json!({"itemLevel": 100}), 1, 1).unwrap();
        assert!((o.actions - 2.0).abs() < 1e-12);
        assert_eq!(o.protects, 0.0);
    }

    #[test]
    fn attach_costs_includes_protect_and_coin() {
        let g = gdc();
        let mut sim = EnhanceSim::new(&g, &NO_MARKET, false, None);
        let c = EnhancementConfig { hourly_rate: 0.0, percent_rate: 0.0, ..Default::default() };
        let item = json!({"enhancementCosts": [{"itemHrid": "/items/milk", "count": 2}, {"itemHrid": "/items/coin", "count": 10}]});
        let mut o = ExpectedOutcome { actions: 100.0, protects: 5.0, xp: 50.0, attempt_time: 12.0, ..Default::default() };
        sim.attach_costs(&mut o, &item, &c, 20.0, 0.0, Some(&[3.0]));
        assert_eq!(o.mat_cost, 1700.0);
        assert_eq!(o.total_cost, 1700.0);
    }

    #[test]
    fn coin_price_by_mode() {
        let g = gdc();
        assert_eq!(EnhanceSim::new(&g, &NO_MARKET, false, None).full_item_price(HRID_COIN), 1.0);
        assert_eq!(EnhanceSim::new(&g, &NO_MARKET, true, None).full_item_price(HRID_COIN), 0.0);
    }

    #[test]
    fn config_parsing() {
        assert!(EnhancementConfig::from_json(&json!({"guzzling_level": 21})).is_err());
        let c = EnhancementConfig::from_json(&json!({"enhancing_level": 120.5, "junk": 1})).unwrap();
        assert_eq!(c.enhancing_level, 120.5);
        assert_eq!(c.hourly_rate, 5_000_000.0);
    }

    /// audit-17: the Monte Carlo is reproducible under a seed and agrees with the Markov mean.
    #[test]
    fn monte_carlo_is_seeded_and_agrees_with_the_markov_mean() {
        let g = gdc();
        let item = json!({"itemLevel": 100, "enhancementCosts": []});
        let run = || {
            let mut sim = EnhanceSim::new(&g, &NO_MARKET, false, None);
            sim.monte_carlo(&cfg(100.0), &item, 5, 2, 20_000, None, Some(0.0), Some(0.0), 0.0, &mut Mt19937::new(1)).unwrap()
        };
        let (a, b) = (run(), run());
        assert_eq!(a.percentiles, b.percentiles);
        let actions = |p: &str| a.percentiles[p]["actions"].as_f64().unwrap();
        let ps = ["25", "50", "75", "90", "95", "99"].map(actions);
        assert!(ps.windows(2).all(|w| w[0] <= w[1]), "{ps:?}");
        let mean = EnhanceSim::new(&g, &NO_MARKET, false, None).expected_outcome(&cfg(100.0), &item, 5, 2).unwrap().actions;
        assert!((0.5 * mean..=1.5 * mean).contains(&ps[1]), "p50 {} vs mean {mean}", ps[1]);
        assert_eq!(ps[1], 39.0, "pinned p50 actions under seed 1");
    }

    /// The parity fixture's market asks, by Title-Case name.
    static PARITY_MARKET: LazyLock<HashMap<String, f64>> = LazyLock::new(|| serde_json::from_str(r#"{"Milk": 10, "Cheese": 25, "Cheese Sword Refined": 1}"#).unwrap());

    /// `dataclasses.asdict(cfg)`: Python has no `extra_speed` / `extra_xp`, so they must be 0 and are dropped.
    fn python_cfg(c: &EnhancementConfig) -> Value {
        let mut v = serde_json::to_value(c).unwrap();
        let o = v.as_object_mut().unwrap();
        assert_eq!(o.remove("extra_speed"), Some(json!(0.0)), "extra_speed (Python has none)");
        assert_eq!(o.remove("extra_xp"), Some(json!(0.0)), "extra_xp (Python has none)");
        v
    }

    // Python: cow/enhance_sim.py::ENHANCE_BONUS, ::SUCCESS_RATE_PCT, ::EnhancementConfig, ::DECOMP_CATALYSTS on the parity fixture (Phase 1, cowstuff 1fb1e20)
    #[test]
    fn enhance_tables_and_defaults_match_python() {
        use crate::character_stats::tests::close;
        let want: Value = serde_json::from_str(r#"{"ENHANCE_BONUS": [1.0, 1.02, 1.042, 1.066, 1.092, 1.12, 1.15, 1.182, 1.216, 1.252, 1.29, 1.334, 1.384, 1.44, 1.502, 1.57, 1.644, 1.724, 1.81, 1.902, 2.0], "SUCCESS_RATE_PCT": [50, 45, 45, 40, 40, 40, 35, 35, 35, 35, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30], "default_config": {"enhancing_level": 100, "observatory_level": 0, "enhancer_hrid": "/items/cheese_enhancer", "enhancer_level": 0, "use_enchanted": false, "enchanted_level": 0, "use_guzzling": false, "guzzling_level": 0, "use_enhancer_top": false, "enhancer_top_level": 0, "use_enhancer_bot": false, "enhancer_bot_level": 0, "use_philo_neck": false, "philo_neck_level": 0, "use_charm": false, "charm_tier": "trainee", "charm_level": 0, "use_enhancing_buff": false, "enhancing_buff_level": 1, "use_experience_buff": false, "experience_buff_level": 1, "use_achievement_success": false, "tea_enhancing": false, "tea_super_enhancing": false, "tea_ultra_enhancing": false, "tea_blessed": false, "tea_wisdom": false, "hourly_rate": 5000000, "percent_rate": 2.0}, "decomp_catalyst_hrids": {"none": null, "decomposition": "/items/catalyst_of_decomposition", "prime": "/items/prime_catalyst"}}"#).unwrap();
        let got = json!({
            "ENHANCE_BONUS": ENHANCE_BONUS,
            "SUCCESS_RATE_PCT": SUCCESS_RATE_PCT,
            "default_config": python_cfg(&EnhancementConfig::default()),
            "decomp_catalyst_hrids": DECOMP_CATALYSTS.iter().map(|(k, h, _)| (k.to_string(), json!(h))).collect::<Map<_, _>>(),
        });
        for (k, w) in want.as_object().unwrap() {
            assert!(close(&got[k], w), "{k}:\n got  {}\n want {w}", got[k]);
        }
    }

    // Python: cow/enhance_sim.py::config_from_character and the bonus formulas on the parity fixture (Phase 1, cowstuff 1fb1e20)
    #[test]
    fn config_and_bonuses_match_python() {
        use crate::character_stats::tests::{close, parity_gdc};
        let g = parity_gdc();
        let want: Value = serde_json::from_str(r#"{"config_from_character": {"enhancing_level": 45, "observatory_level": 3, "enhancer_hrid": "/items/holy_enhancer", "enhancer_level": 4, "use_enchanted": true, "enchanted_level": 3, "use_guzzling": true, "guzzling_level": 5, "use_enhancer_top": true, "enhancer_top_level": 1, "use_enhancer_bot": true, "enhancer_bot_level": 6, "use_philo_neck": true, "philo_neck_level": 2, "use_charm": true, "charm_tier": "advanced", "charm_level": 2, "use_enhancing_buff": true, "enhancing_buff_level": 10, "use_experience_buff": true, "experience_buff_level": 5, "use_achievement_success": true, "tea_enhancing": false, "tea_super_enhancing": false, "tea_ultra_enhancing": true, "tea_blessed": true, "tea_wisdom": false, "hourly_rate": 5000000, "percent_rate": 2.0}, "enhancable_items": [{"hrid": "/items/verdant_sword", "name": "Verdant Sword", "itemLevel": 30, "sortIndex": 10, "categoryHrid": "/item_categories/equipment", "enhancementCosts": [{"itemHrid": "/items/cheese", "count": 2}, {"itemHrid": "/items/coin", "count": 10}], "protectionItemHrids": []}, {"hrid": "/items/cheese_sword", "name": "Cheese Sword", "itemLevel": 5, "sortIndex": 20, "categoryHrid": "/item_categories/equipment", "enhancementCosts": [{"itemHrid": "/items/cheese", "count": 2}, {"itemHrid": "/items/coin", "count": 10}], "protectionItemHrids": ["/items/cheese_sword", "/items/cheese_sword_refined", "/items/egg"]}], "enhancing_tools": [{"hrid": "/items/holy_enhancer", "name": "Holy Enhancer", "enhancingSuccess": 0.036, "enhancingSpeed": 0.0, "enhancingExperience": 0.02, "sortIndex": 1}, {"hrid": "/items/cheese_enhancer", "name": "Cheese Enhancer", "enhancingSuccess": 0.006, "enhancingSpeed": 0.0, "enhancingExperience": 0.0, "sortIndex": 2}], "stat": {"holy_success": 0.036, "missing_item": 0.0, "missing_stat": 0.0, "gloves_speed": 0.1}, "guzzling": {"character": 1.112, "default": 1.0}, "enhancer": {"character": 3.9312, "default": 0.6}, "achievement": {"character": 0.2, "toggle_off": 0.0}, "effective_level": {"ultra": 53.896, "super": 51.672, "basic": 48.336, "none": 100.0}, "total_bonus": {"5": 1.06726, "30": 1.05476, "90": 0.8422342222222222}, "attempt_time": {"5": 5.730166461335703, "30": 6.506957021548873, "90": 7.475610819700727}, "xp_bonus": 0.36044}"#).unwrap();
        let sim = EnhanceSim::new(&g, &PARITY_MARKET, false, None);
        let cfg = sim.config_from_character();
        let off = EnhancementConfig::default();
        let gz = sim.compute_guzzling_bonus(&cfg);
        let no_ach = EnhancementConfig { use_achievement_success: false, ..cfg.clone() };
        let sup = EnhancementConfig { tea_ultra_enhancing: false, tea_super_enhancing: true, ..cfg.clone() };
        let basic = EnhancementConfig { tea_ultra_enhancing: false, tea_enhancing: true, ..cfg.clone() };
        let by_level = |f: &dyn Fn(i64) -> f64| -> Value { [5, 30, 90].iter().map(|&il| (il.to_string(), json!(f(il)))).collect() };
        let got = json!({
            "config_from_character": python_cfg(&cfg),
            "enhancable_items": sim.enhancable_items(),
            "enhancing_tools": sim.enhancing_tools(),
            "stat": {"holy_success": sim.stat("/items/holy_enhancer", "enhancingSuccess"),
                     "missing_item": sim.stat("/items/nope", "enhancingSuccess"),
                     "missing_stat": sim.stat("/items/milk", "enhancingSuccess"),
                     "gloves_speed": sim.stat("/items/enchanted_gloves", "enhancingSpeed")},
            "guzzling": {"character": gz, "default": sim.compute_guzzling_bonus(&off)},
            "enhancer": {"character": sim.compute_enhancer_bonus(&cfg), "default": sim.compute_enhancer_bonus(&off)},
            "achievement": {"character": sim.compute_achievement_success_bonus(&cfg),
                            "toggle_off": sim.compute_achievement_success_bonus(&no_ach)},
            "effective_level": {"ultra": EnhanceSim::effective_level(&cfg, gz), "super": EnhanceSim::effective_level(&sup, gz),
                                "basic": EnhanceSim::effective_level(&basic, gz), "none": EnhanceSim::effective_level(&off, 1.0)},
            "total_bonus": by_level(&|il| sim.compute_total_bonus(&cfg, il)),
            "attempt_time": by_level(&|il| sim.compute_attempt_time(&cfg, il)),
            "xp_bonus": sim.compute_xp_bonus(&cfg),
        });
        for (k, w) in want.as_object().unwrap() {
            assert!(close(&got[k], w), "{k}:\n got  {}\n want {w}", got[k]);
        }
    }

    // Python: cow/enhance_sim.py::config_from_character on the parity fixture plus an enhancing loadout (Phase 1, cowstuff 1fb1e20)
    // Python ignores the loadout and has no extra_speed / extra_xp; Rust reads both (inventory disagreement 3).
    #[test]
    #[ignore = "Phase 2: inventory disagreement config_from_character (Python value pinned; Phase 2 picks the winner, then inverts or deletes this test)"]
    fn config_from_character_uses_worn_gear_like_python() {
        use crate::character_stats::tests::{close, parity_gdc};
        let base = parity_gdc();
        let want: Value = serde_json::from_str(r#"{"character_patch": {"characterLoadoutMap": {"11": {"actionTypeHrid": "/action_types/milking", "isDefault": false, "wearableMap": {"/item_locations/milking_tool": "1::/item_locations/inventory::/items/cheese_brush::0"}}, "22": {"actionTypeHrid": "/action_types/milking", "isDefault": true, "useExactEnhancement": false, "wearableMap": {"/item_locations/milking_tool": "1::/item_locations/inventory::/items/cheese_brush::1", "/item_locations/body": "1::/item_locations/inventory::/items/dairy_top::0", "/item_locations/neck": "1::/item_locations/inventory::/items/philosophers_necklace::0", "/item_locations/feet": "", "/item_locations/charm": "1::/item_locations/inventory::/items/trainee_milking_charm::2", "/item_locations/ring": "1::/item_locations/inventory::/items/no_such_ring::4"}}, "33": {"actionTypeHrid": "/action_types/cooking", "isDefault": false, "useExactEnhancement": true, "wearableMap": {"/item_locations/head": "1::/item_locations/inventory::/items/chef_hat::1"}}, "44": {"actionTypeHrid": "/action_types/enhancing", "isDefault": true, "wearableMap": {"/item_locations/enhancing_tool": "1::/item_locations/inventory::/items/cheese_enhancer::0", "/item_locations/back": "1::/item_locations/inventory::/items/enhancing_cape::0"}}}, "houseActionTypeBuffsMap": {"/action_types/milking": [{"typeHrid": "/buff_types/efficiency", "uniqueHrid": "/buff_uniques/dairy_barn", "flatBoost": 0.06, "ratioBoost": 0}, {"typeHrid": "/buff_types/rare_find", "uniqueHrid": "", "flatBoost": 0.008, "ratioBoost": 0}, {"typeHrid": "/buff_types/wisdom", "uniqueHrid": "", "flatBoost": 0.002, "ratioBoost": 0}], "/action_types/enhancing": [{"typeHrid": "/buff_types/wisdom", "uniqueHrid": "", "flatBoost": 0.004, "ratioBoost": 0}]}}, "extra_items": [{"itemHrid": "/items/cheese_enhancer", "itemLocationHrid": "/item_locations/inventory", "enhancementLevel": 0, "count": 1}, {"itemHrid": "/items/enhancing_cape", "itemLocationHrid": "/item_locations/inventory", "enhancementLevel": 2, "count": 1}], "config": {"enhancing_level": 45, "observatory_level": 3, "enhancer_hrid": "/items/holy_enhancer", "enhancer_level": 4, "use_enchanted": true, "enchanted_level": 3, "use_guzzling": true, "guzzling_level": 5, "use_enhancer_top": true, "enhancer_top_level": 1, "use_enhancer_bot": true, "enhancer_bot_level": 6, "use_philo_neck": true, "philo_neck_level": 2, "use_charm": true, "charm_tier": "advanced", "charm_level": 2, "use_enhancing_buff": true, "enhancing_buff_level": 10, "use_experience_buff": true, "experience_buff_level": 5, "use_achievement_success": true, "tea_enhancing": false, "tea_super_enhancing": false, "tea_ultra_enhancing": true, "tea_blessed": true, "tea_wisdom": false, "hourly_rate": 5000000, "percent_rate": 2.0}, "attempt_time_il30": 6.506957021548873, "xp_bonus": 0.36044, "total_bonus_il30": 1.05476}"#).unwrap();
        let mut ch = (*base.character).clone();
        for k in ["characterLoadoutMap", "houseActionTypeBuffsMap"] {
            ch[k] = want["character_patch"][k].clone();
        }
        ch["characterItems"].as_array_mut().unwrap().extend(want["extra_items"].as_array().unwrap().iter().cloned());
        let g = Gdc::new(base.data.clone(), Arc::new(ch));
        let sim = EnhanceSim::new(&g, &PARITY_MARKET, false, None);
        let cfg = sim.config_from_character();
        let mut got = serde_json::to_value(&cfg).unwrap();
        let o = got.as_object_mut().unwrap();
        let extras = (o.remove("extra_speed"), o.remove("extra_xp"));
        let got = json!({
            "character_patch": want["character_patch"],
            "extra_items": want["extra_items"],
            "config": got,
            "attempt_time_il30": sim.compute_attempt_time(&cfg, 30),
            "xp_bonus": sim.compute_xp_bonus(&cfg),
            "total_bonus_il30": sim.compute_total_bonus(&cfg, 30),
        });
        for (k, w) in want.as_object().unwrap() {
            assert!(close(&got[k], w), "{k}:\n got  {}\n want {w}", got[k]);
        }
        assert_eq!(extras, (Some(json!(0.0)), Some(json!(0.0))), "extra_speed / extra_xp (Python has none)");
    }

    // Python: cow/enhance_sim.py::expected_outcome and ::expected_grid on the parity fixture (Phase 1, cowstuff 1fb1e20)
    #[test]
    fn expected_outcomes_match_python() {
        use crate::character_stats::tests::{close, parity_gdc};
        let g = parity_gdc();
        let want: Value = serde_json::from_str(r#"{"default_il1_t3_p2": {"actions": 12.842522203752111, "protects": 1.1053739670508973, "xp": 179.14455212910914, "attempt_time": 6.030150753768845, "mat_cost": 0.0, "total_cost": 0.0}, "default_il1_t5_p2": {"actions": 42.69384932866414, "protects": 9.298411666545658, "xp": 787.8681863305475, "attempt_time": 6.030150753768845, "mat_cost": 0.0, "total_cost": 0.0}, "default_il5_t4_p2": {"actions": 24.590034858717097, "protects": 4.005626198706693, "xp": 546.2320044423705, "attempt_time": 6.153846153846154, "mat_cost": 0.0, "total_cost": 0.0}, "expected_grid_character_cheese_sword_tmax4": {"2,2": {"actions": 5.890049651068087, "protects": 0.0, "xp": 125.78900600658204, "attempt_time": 5.730166461335703, "mat_cost": 0.0, "total_cost": 0.0}, "3,2": {"actions": 12.22154780437537, "protects": 1.057838216749454, "xp": 319.96405756952396, "attempt_time": 5.730166461335703, "mat_cost": 0.0, "total_cost": 0.0}, "3,3": {"actions": 14.157198881994494, "protects": 0.0, "xp": 351.7296871779054, "attempt_time": 5.730166461335703, "mat_cost": 0.0, "total_cost": 0.0}, "4,2": {"actions": 22.880942457358007, "protects": 3.7658285918102394, "xp": 703.1881829803183, "attempt_time": 5.730166461335703, "mat_cost": 0.0, "total_cost": 0.0}, "4,3": {"actions": 27.37726979564566, "protects": 1.3085458442107607, "xp": 776.9759257188184, "attempt_time": 5.730166461335703, "mat_cost": 0.0, "total_cost": 0.0}, "4,4": {"actions": 34.96912320837004, "protects": 0.0, "xp": 938.4215542807406, "attempt_time": 5.730166461335703, "mat_cost": 0.0, "total_cost": 0.0}}}"#).unwrap();
        let sim = EnhanceSim::new(&g, &PARITY_MARKET, false, None);
        let d = EnhancementConfig::default();
        let cfg = sim.config_from_character(); // blessed + guzzling: exercises the +2 jump edge
        let sword = g.get_item("/items/cheese_sword").unwrap();
        let out = |c: &EnhancementConfig, item: &Value, t: usize, p: i64| serde_json::to_value(sim.expected_outcome(c, item, t, p).unwrap()).unwrap();
        let il = |l: i64| json!({"itemLevel": l, "enhancementCosts": []});
        // expected_grid has no twin: the same (target 2..=tmax, protect 2..=target) loop over expected_outcome.
        let mut grid = Map::new();
        for t in 2..=4 {
            for p in 2..=t {
                grid.insert(format!("{t},{p}"), out(&cfg, sword, t, p as i64));
            }
        }
        let got = json!({
            "default_il1_t3_p2": out(&d, &il(1), 3, 2),
            "default_il1_t5_p2": out(&d, &il(1), 5, 2),
            "default_il5_t4_p2": out(&d, &il(5), 4, 2),
            "expected_grid_character_cheese_sword_tmax4": grid,
        });
        for (k, w) in want.as_object().unwrap() {
            assert!(close(&got[k], w), "{k}:\n got  {}\n want {w}", got[k]);
        }
    }

    // Python: tests/test_enhance_sim.py::test_markov_matches_monte_carlo_mean's loop under random.seed(20260430) (Phase 1, cowstuff 1fb1e20)
    #[test]
    fn markov_mean_matches_seeded_monte_carlo() {
        use crate::character_stats::tests::{close, parity_gdc};
        let g = parity_gdc();
        let want: Value = serde_json::from_str(r#"{"seed": 20260430, "n": 5000, "total_actions": 125284, "mc_mean": 25.0568, "markov_actions": 24.590034858717097}"#).unwrap();
        let sim = EnhanceSim::new(&g, &PARITY_MARKET, false, None);
        let cfg = EnhancementConfig::default();
        let (target, protect_at, n) = (4usize, 2usize, 5000);
        let bonus = sim.compute_total_bonus(&cfg, 5);
        let chances: Vec<f64> = (0..target).map(|i| SUCCESS_RATE_PCT[i] / 100.0 * bonus).collect();
        let mut rng = Mt19937::new(20260430);
        let mut total = 0u64;
        for _ in 0..n {
            let (mut level, mut actions) = (0usize, 0u64);
            while level < target {
                actions += 1;
                if rng.random() < chances[level] {
                    level += 1;
                } else if level >= protect_at {
                    level -= 1;
                } else {
                    level = 0;
                }
            }
            total += actions;
        }
        let markov = sim.expected_outcome(&cfg, &json!({"itemLevel": 5, "enhancementCosts": []}), target, protect_at as i64).unwrap().actions;
        let mean = total as f64 / n as f64;
        let got = json!({"seed": 20260430, "n": n, "total_actions": total, "mc_mean": mean, "markov_actions": markov});
        for (k, w) in want.as_object().unwrap() {
            assert!(close(&got[k], w), "{k}:\n got  {}\n want {w}", got[k]);
        }
        assert!((mean - markov).abs() / markov < 0.05, "MC mean {mean} vs Markov {markov}");
    }

    // Python: cow/enhance_sim.py::monte_carlo on the parity fixture (Phase 1, cowstuff 1fb1e20)
    #[test]
    fn monte_carlo_matches_python_seeds() {
        use crate::character_stats::tests::{close, parity_gdc};
        let g = parity_gdc();
        let want: Value = serde_json::from_str(r#"{"seed11_monotonic": {"n_samples": 2000, "attempt_time": 6.030150753768845, "success_rate_with_coins": null, "percentiles": {"25": {"cost": 0.0, "mat_cost": 0.0, "actions": 5, "protects": 0, "xp": 110.87999999999998, "time_seconds": 30.150753768844222, "exp_per_hour": 13239.071999999996, "total_cost": 42764.56783919598}, "50": {"cost": 100.0, "mat_cost": 100.0, "actions": 9, "protects": 1, "xp": 147.83999999999997, "time_seconds": 54.2713567839196, "exp_per_hour": 9806.719999999998, "total_cost": 77037.42211055277}, "75": {"cost": 200.0, "mat_cost": 200.0, "actions": 16, "protects": 2, "xp": 207.89999999999992, "time_seconds": 96.48241206030151, "exp_per_hour": 7757.2687499999965, "total_cost": 136938.41708542715}, "90": {"cost": 300.0, "mat_cost": 300.0, "actions": 25, "protects": 3, "xp": 287.98, "time_seconds": 150.75376884422113, "exp_per_hour": 6876.9624, "total_cost": 213924.83919597996}, "95": {"cost": 400.0, "mat_cost": 400.0, "actions": 32, "protects": 4, "xp": 355.74, "time_seconds": 192.96482412060303, "exp_per_hour": 6636.774375, "total_cost": 273825.8341708543}, "99": {"cost": 600.0, "mat_cost": 600.0, "actions": 51, "protects": 6, "xp": 532.84, "time_seconds": 307.53768844221105, "exp_per_hour": 6237.362352941177, "total_cost": 436341.391959799}}}, "seed13_columns": {"n_samples": 1000, "attempt_time": 6.153846153846154, "success_rate_with_coins": null, "percentiles": {"25": {"cost": 0.0, "mat_cost": 0.0, "actions": 5, "protects": 0, "xp": 151.2, "time_seconds": 30.76923076923077, "exp_per_hour": 17690.399999999998, "total_cost": 43640.74358974359}, "50": {"cost": 100.0, "mat_cost": 100.0, "actions": 9, "protects": 1, "xp": 201.59999999999997, "time_seconds": 55.38461538461539, "exp_per_hour": 13103.999999999996, "total_cost": 78614.53846153847}, "75": {"cost": 200.0, "mat_cost": 200.0, "actions": 16, "protects": 2, "xp": 285.59999999999997, "time_seconds": 98.46153846153847, "exp_per_hour": 10442.249999999998, "total_cost": 139742.1794871795}, "90": {"cost": 300.0, "mat_cost": 300.0, "actions": 25, "protects": 3, "xp": 417.9, "time_seconds": 153.84615384615387, "exp_per_hour": 9778.859999999997, "total_cost": 218305.717948718}, "95": {"cost": 400.0, "mat_cost": 400.0, "actions": 32, "protects": 4, "xp": 485.09999999999997, "time_seconds": 196.92307692307693, "exp_per_hour": 8868.234375, "total_cost": 279433.358974359}, "99": {"cost": 600.0, "mat_cost": 600.0, "actions": 50, "protects": 6, "xp": 665.7, "time_seconds": 307.69230769230774, "exp_per_hour": 7788.689999999999, "total_cost": 436560.435897436}}}, "seed17_xp": {"n_samples": 800, "attempt_time": 6.217616580310881, "success_rate_with_coins": null, "percentiles": {"25": {"cost": 0.0, "mat_cost": 0.0, "actions": 1, "protects": 0, "xp": 23.799999999999997, "time_seconds": 6.217616580310881, "exp_per_hour": 13780.199999999999, "total_cost": 8808.290155440414}, "50": {"cost": 0.0, "mat_cost": 0.0, "actions": 1, "protects": 0, "xp": 23.799999999999997, "time_seconds": 6.217616580310881, "exp_per_hour": 13780.199999999999, "total_cost": 8808.290155440414}, "75": {"cost": 0.0, "mat_cost": 0.0, "actions": 2, "protects": 0, "xp": 26.179999999999996, "time_seconds": 12.435233160621761, "exp_per_hour": 7579.11, "total_cost": 17616.58031088083}, "90": {"cost": 0.0, "mat_cost": 0.0, "actions": 4, "protects": 0, "xp": 30.939999999999998, "time_seconds": 24.870466321243523, "exp_per_hour": 4478.565, "total_cost": 35233.16062176166}, "95": {"cost": 0.0, "mat_cost": 0.0, "actions": 4, "protects": 0, "xp": 30.939999999999998, "time_seconds": 24.870466321243523, "exp_per_hour": 4478.565, "total_cost": 35233.16062176166}, "99": {"cost": 0.0, "mat_cost": 0.0, "actions": 6, "protects": 0, "xp": 35.699999999999996, "time_seconds": 37.30569948186528, "exp_per_hour": 3445.05, "total_cost": 52849.74093264248}}}, "seed17_step_xp": 23.799999999999997, "seed5_autoprice_character": {"n_samples": 1500, "attempt_time": 5.730166461335703, "success_rate_with_coins": 49.06666666666666, "percentiles": {"25": {"cost": 2370.0, "mat_cost": 2370.0, "actions": 27, "protects": 3, "xp": 1239.9050160000002, "time_seconds": 154.71449445606396, "exp_per_hour": 28850.936515632002, "total_cost": 221851.26714609063}, "50": {"cost": 4930.0, "mat_cost": 4930.0, "actions": 53, "protects": 7, "xp": 1979.8483319999996, "time_seconds": 303.69882245079225, "exp_per_hour": 23468.823282496745, "total_cost": 435523.59847195575}, "75": {"cost": 9180.0, "mat_cost": 9180.0, "actions": 99, "protects": 13, "xp": 3319.745688, "time_seconds": 567.2864796722346, "exp_per_hour": 21067.106136047994, "total_cost": 813274.4462023323}, "90": {"cost": 14710.0, "mat_cost": 14710.0, "actions": 161, "protects": 22, "xp": 5085.324719999999, "time_seconds": 922.5568002750481, "exp_per_hour": 19843.947805210428, "total_cost": 1322214.6670563181}, "95": {"cost": 19410.0, "mat_cost": 19410.0, "actions": 206, "protects": 30, "xp": 6476.646707999995, "time_seconds": 1180.4142910351547, "exp_per_hour": 19752.32621790208, "total_cost": 1692306.7789664692}, "99": {"cost": 28430.0, "mat_cost": 28430.0, "actions": 306, "protects": 41, "xp": 9293.573771999982, "time_seconds": 1753.430937168725, "exp_per_hour": 19080.800315536195, "total_cost": 2513280.760989027}}}, "cheapest_protection_cheese_sword": 250.0, "base_price_cheese_sword": 250.0}"#).unwrap();
        let d = EnhancementConfig::default();
        let run = |cfg: &EnhancementConfig, item: &Value, target: usize, prot: i64, n: usize, seed: i128,
                   mats: Option<&[f64]>, prices: Option<(f64, f64)>, money: f64| {
            let mut sim = EnhanceSim::new(&g, &PARITY_MARKET, false, None);
            let r = sim
                .monte_carlo(cfg, item, target, prot, n, mats, prices.map(|p| p.0), prices.map(|p| p.1), money, &mut Mt19937::new(seed))
                .unwrap();
            json!({"n_samples": r.n_samples, "attempt_time": r.attempt_time,
                   "success_rate_with_coins": r.success_rate_with_coins, "percentiles": r.percentiles})
        };
        let ws = |il: i64| json!({"hrid": "/items/wooden_sword", "itemLevel": il, "enhancementCosts": []});
        let sword = g.get_item("/items/cheese_sword").unwrap();
        let mut sim = EnhanceSim::new(&g, &PARITY_MARKET, false, None);
        let char_cfg = sim.config_from_character();
        let got = json!({
            "seed11_monotonic": run(&d, &ws(1), 3, 2, 2000, 11, Some(&[]), Some((100.0, 50.0)), 0.0),
            "seed13_columns": run(&d, &ws(5), 3, 2, 1000, 13, Some(&[]), Some((100.0, 50.0)), 0.0),
            "seed17_xp": run(&d, &ws(7), 1, 1, 800, 17, Some(&[]), Some((0.0, 0.0)), 0.0),
            "seed17_step_xp": (1.0 + sim.compute_xp_bonus(&d)) * EnhanceSim::cal_exp(7, 0),
            // protect and base prices auto-detected (cheapest_protection), blessed tea, coin budget:
            "seed5_autoprice_character": run(&char_cfg, sword, 6, 3, 1500, 5, None, None, 5000.0),
            "cheapest_protection_cheese_sword": sim.cheapest_protection(sword),
            "base_price_cheese_sword": sim.full_item_price("/items/cheese_sword"),
        });
        for (k, w) in want.as_object().unwrap() {
            assert!(close(&got[k], w), "{k}:\n got  {}\n want {w}", got[k]);
        }
    }

    // Python: cow/enhance_sim.py::mirror_plan (depth <= 1) on the parity fixture (Phase 1, cowstuff 1fb1e20)
    #[test]
    fn mirror_plan_matches_python() {
        use crate::character_stats::tests::{close, parity_gdc};
        let g = parity_gdc();
        let want: Value = serde_json::from_str(r#"{"tmax2": {"triggered": false, "mirror_at": 0, "num_lower_fodder": 0, "num_upper_fodder": 0, "num_mirrors": 0, "cost_lower_fodder": 0.0, "cost_upper_fodder": 0.0, "cost_mirror_each": 0.0, "grand_total": 0.0}, "tmax5_never": {"triggered": false, "mirror_at": 0, "num_lower_fodder": 0, "num_upper_fodder": 0, "num_mirrors": 0, "cost_lower_fodder": 0.0, "cost_upper_fodder": 0.0, "cost_mirror_each": 0.0, "grand_total": 0.0}, "tmax4_depth0": {"triggered": true, "mirror_at": 4, "num_lower_fodder": 1, "num_upper_fodder": 1, "num_mirrors": 1, "cost_lower_fodder": 616.8323103460211, "cost_upper_fodder": 1150.347646144642, "cost_mirror_each": 1.0, "grand_total": 1768.1799564906632}, "tmax5_depth1": {"triggered": true, "mirror_at": 4, "num_lower_fodder": 1, "num_upper_fodder": 2, "num_mirrors": 2, "cost_lower_fodder": 616.8323103460211, "cost_upper_fodder": 1150.347646144642, "cost_mirror_each": 1.0, "grand_total": 2919.5276026353054}, "tmax7_depth3_DISAGREES_mirror_fib": {"triggered": true, "mirror_at": 4, "num_lower_fodder": 3, "num_upper_fodder": 5, "num_mirrors": 4, "cost_lower_fodder": 616.8323103460211, "cost_upper_fodder": 1150.347646144642, "cost_mirror_each": 1.0, "grand_total": 7606.235161761275}, "tmax12_depth8_DISAGREES_mirror_fib": {"triggered": true, "mirror_at": 4, "num_lower_fodder": 34, "num_upper_fodder": 55, "num_mirrors": 54, "cost_lower_fodder": 616.8323103460211, "cost_upper_fodder": 1150.347646144642, "cost_mirror_each": 1.0, "grand_total": 84295.41908972003}, "python_mirror_fib_0_to_8": [1, 2, 2, 4, 7, 12, 20, 33, 54]}"#).unwrap();
        let cfg = EnhancementConfig { hourly_rate: 0.0, percent_rate: 0.0, ..Default::default() };
        let sword = g.get_item("/items/cheese_sword").unwrap();
        let plan = |tmax: usize, mirror: f64| {
            let mut sim = EnhanceSim::new(&g, &PARITY_MARKET, false, None);
            serde_json::to_value(sim.mirror_plan(&cfg, sword, tmax, 250.0, 250.0, Some(&[25.0]), mirror).unwrap()).unwrap()
        };
        let got = json!({"tmax2": plan(2, 1.0), "tmax5_never": plan(5, 1e12), "tmax4_depth0": plan(4, 1.0), "tmax5_depth1": plan(5, 1.0)});
        for k in ["tmax2", "tmax5_never", "tmax4_depth0", "tmax5_depth1"] {
            assert!(close(&got[k], &want[k]), "{k}:\n got  {}\n want {}", got[k], want[k]);
        }
    }

    // Python: cow/enhance_sim.py::mirror_plan's nested mirror_fib, and mirror_plan at depth 3, on the parity fixture (Phase 1, cowstuff 1fb1e20)
    #[test]
    #[ignore = "Phase 2: inventory disagreement mirror_fib (Python value pinned; Phase 2 picks the winner, then inverts or deletes this test)"]
    fn mirror_fib_matches_python() {
        use crate::character_stats::tests::{close, parity_gdc};
        let g = parity_gdc();
        let want: Value = serde_json::from_str(r#"{"tmax2": {"triggered": false, "mirror_at": 0, "num_lower_fodder": 0, "num_upper_fodder": 0, "num_mirrors": 0, "cost_lower_fodder": 0.0, "cost_upper_fodder": 0.0, "cost_mirror_each": 0.0, "grand_total": 0.0}, "tmax5_never": {"triggered": false, "mirror_at": 0, "num_lower_fodder": 0, "num_upper_fodder": 0, "num_mirrors": 0, "cost_lower_fodder": 0.0, "cost_upper_fodder": 0.0, "cost_mirror_each": 0.0, "grand_total": 0.0}, "tmax4_depth0": {"triggered": true, "mirror_at": 4, "num_lower_fodder": 1, "num_upper_fodder": 1, "num_mirrors": 1, "cost_lower_fodder": 616.8323103460211, "cost_upper_fodder": 1150.347646144642, "cost_mirror_each": 1.0, "grand_total": 1768.1799564906632}, "tmax5_depth1": {"triggered": true, "mirror_at": 4, "num_lower_fodder": 1, "num_upper_fodder": 2, "num_mirrors": 2, "cost_lower_fodder": 616.8323103460211, "cost_upper_fodder": 1150.347646144642, "cost_mirror_each": 1.0, "grand_total": 2919.5276026353054}, "tmax7_depth3_DISAGREES_mirror_fib": {"triggered": true, "mirror_at": 4, "num_lower_fodder": 3, "num_upper_fodder": 5, "num_mirrors": 4, "cost_lower_fodder": 616.8323103460211, "cost_upper_fodder": 1150.347646144642, "cost_mirror_each": 1.0, "grand_total": 7606.235161761275}, "tmax12_depth8_DISAGREES_mirror_fib": {"triggered": true, "mirror_at": 4, "num_lower_fodder": 34, "num_upper_fodder": 55, "num_mirrors": 54, "cost_lower_fodder": 616.8323103460211, "cost_upper_fodder": 1150.347646144642, "cost_mirror_each": 1.0, "grand_total": 84295.41908972003}, "python_mirror_fib_0_to_8": [1, 2, 2, 4, 7, 12, 20, 33, 54]}"#).unwrap();
        let cfg = EnhancementConfig { hourly_rate: 0.0, percent_rate: 0.0, ..Default::default() };
        let sword = g.get_item("/items/cheese_sword").unwrap();
        let mut sim = EnhanceSim::new(&g, &PARITY_MARKET, false, None);
        let tmax7 = serde_json::to_value(sim.mirror_plan(&cfg, sword, 7, 250.0, 250.0, Some(&[25.0]), 1.0).unwrap()).unwrap();
        let tmax12 = serde_json::to_value(sim.mirror_plan(&cfg, sword, 12, 250.0, 250.0, Some(&[25.0]), 1.0).unwrap()).unwrap();
        let fibs: Vec<u64> = (0..=8).map(mirror_fib).collect();
        assert!(close(&json!(fibs), &want["python_mirror_fib_0_to_8"]), "mirror_fib(0..=8): got {fibs:?}");
        let k = "tmax7_depth3_DISAGREES_mirror_fib";
        assert!(close(&tmax7, &want[k]), "{k}:\n got  {tmax7}\n want {}", want[k]);
        let k = "tmax12_depth8_DISAGREES_mirror_fib";
        assert!(close(&tmax12, &want[k]), "{k}:\n got  {tmax12}\n want {}", want[k]);
    }

    // Python: cow/enhance_sim.py::decomposition_value, ::full_item_price, ::attach_costs and cow/item_value.py::calculate_item_value on the parity fixture (Phase 1, cowstuff 1fb1e20)
    #[test]
    fn decomposition_and_prices_match_python() {
        use crate::character_stats::tests::{close, parity_gdc};
        let g = parity_gdc();
        let want: Value = serde_json::from_str(r#"{"decomp_l50_t10": {"none": {"essence_count_idealised": 3373, "essence_count": 2023, "base_success_rate": 0.6, "alchemy_bonus": 0.0, "catalyst_multiplier": 1.0, "effective_success_rate": 0.6, "cap_hit": false, "catalyst": "none", "catalyst_label": "No catalyst", "catalyst_hrid": null, "catalyst_price": 0.0, "essence_price": 40.0}, "decomposition": {"essence_count_idealised": 3373, "essence_count": 2327, "base_success_rate": 0.6, "alchemy_bonus": 0.0, "catalyst_multiplier": 1.15, "effective_success_rate": 0.69, "cap_hit": false, "catalyst": "decomposition", "catalyst_label": "Catalyst of Decomposition", "catalyst_hrid": "/items/catalyst_of_decomposition", "catalyst_price": 60.0, "essence_price": 40.0}, "prime": {"essence_count_idealised": 3373, "essence_count": 2529, "base_success_rate": 0.6, "alchemy_bonus": 0.0, "catalyst_multiplier": 1.25, "effective_success_rate": 0.75, "cap_hit": false, "catalyst": "prime", "catalyst_label": "Prime Catalyst", "catalyst_hrid": "/items/prime_catalyst", "catalyst_price": 90.0, "essence_price": 40.0}}, "decomp_l10_t10_none": {"essence_count_idealised": 1358, "essence_count": 814, "base_success_rate": 0.6, "alchemy_bonus": 0.0, "catalyst_multiplier": 1.0, "effective_success_rate": 0.6, "cap_hit": false, "catalyst": "none", "catalyst_label": "No catalyst", "catalyst_hrid": null, "catalyst_price": 0.0, "essence_price": 40.0}, "decomp_l10_t5_bogus": {"essence_count_idealised": 42, "essence_count": 25, "base_success_rate": 0.6, "alchemy_bonus": 0.0, "catalyst_multiplier": 1.0, "effective_success_rate": 0.6, "cap_hit": false, "catalyst": "none", "catalyst_label": "No catalyst", "catalyst_hrid": null, "catalyst_price": 0.0, "essence_price": 40.0}, "market_price": {"/items/cheese": 25.0, "/items/cheese_sword": 250.0, "/items/verdant_sword": 750.0, "/items/egg": 0.0, "/items/mirror_of_protection": 5000.0, "/items/philosophers_mirror": 9000.0}, "iron_price": {"/items/cheese": 8.829820201014421, "/items/cheese_sword": 87.57368393942409, "/items/coin": 0.0, "/items/relic": 0.0}, "item_value_cheese": 8.829820201014421, "iron_attach_costs": {"actions": 100, "protects": 5, "xp": 50, "attempt_time": 12, "mat_cost": 700.0, "total_cost": 1907.0}}"#).unwrap();
        let mut m = EnhanceSim::new(&g, &PARITY_MARKET, false, None);
        let mut iron = EnhanceSim::new(&g, &PARITY_MARKET, true, None);
        let mut o = ExpectedOutcome { actions: 100.0, protects: 5.0, xp: 50.0, attempt_time: 12.0, ..Default::default() };
        let item = json!({"hrid": "/items/wooden_sword", "itemLevel": 1,
                          "enhancementCosts": [{"itemHrid": "/items/milk", "count": 2}, {"itemHrid": "/items/coin", "count": 10}]});
        let costly = EnhancementConfig { hourly_rate: 999_999_999.0, percent_rate: 50.0, ..Default::default() };
        iron.attach_costs(&mut o, &item, &costly, 20.0, 7.0, Some(&[3.0]));
        let prices = |sim: &mut EnhanceSim, hs: &[&str]| -> Value { hs.iter().map(|h| (h.to_string(), json!(sim.full_item_price(h)))).collect() };
        let got = json!({
            "decomp_l50_t10": (["none", "decomposition", "prime"].iter()
                .map(|c| (c.to_string(), m.decomposition_value(50, 10, c))).collect::<Map<_, _>>()),
            "decomp_l10_t10_none": m.decomposition_value(10, 10, "none"),
            "decomp_l10_t5_bogus": m.decomposition_value(10, 5, "ALCHEMY_OF_LIES"),
            "market_price": prices(&mut m, &["/items/cheese", "/items/cheese_sword", "/items/verdant_sword", "/items/egg",
                                              "/items/mirror_of_protection", "/items/philosophers_mirror"]),
            "iron_price": prices(&mut iron, &["/items/cheese", "/items/cheese_sword", "/items/coin", "/items/relic"]),
            "item_value_cheese": ItemValueCalculator::new(&g, None).calculate_item_value("/items/cheese").unwrap(),
            "iron_attach_costs": serde_json::to_value(&o).unwrap(),
        });
        for (k, w) in want.as_object().unwrap() {
            assert!(close(&got[k], w), "{k}:\n got  {}\n want {w}", got[k]);
        }
        // test_decomposition_value_user_example, through the real Rust function. The decomp_* keys hold Rust values:
        // Python enhance_sim.py's 0.5 x 1.05 rule lost in Phase 2; this fixture has no Catalytic Tea, so the rate is 0.6.
        let ex = &got["decomp_l10_t10_none"];
        assert_eq!((ex["essence_count_idealised"].as_i64(), ex["effective_success_rate"].as_f64(), ex["essence_count"].as_i64()),
                   (Some(1358), Some(0.6), Some(814)));
    }
}
