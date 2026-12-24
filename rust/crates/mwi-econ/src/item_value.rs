//! `cow/item_value.py`: recursive time-to-acquire valuation (WP1).

use crate::character_stats::CharacterStats;
use crate::Gdc;
use crate::util::{child, from_hrid, py_round, py_title, to_hrid};
use indexmap::IndexMap;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub const MINIMUM_ACTION_TIMER: f64 = 3.0;

/// A recipe cycle was reached (Python: RecursionError).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cycle;

const RECIPE_SKILLS: [&str; 5] = ["brewing", "cooking", "crafting", "tailoring", "cheesesmithing"];

pub struct ItemValueCalculator<'a> {
    pub gdc: &'a Gdc,
    pub bootstraps: IndexMap<String, f64>,
    /// `calculate_item_value`'s lru_cache, keyed by the raw argument.
    pub memo: HashMap<String, f64>,
    pub stats: CharacterStats<'a>,
    action_cache: HashMap<String, f64>,
    complete_memo: HashMap<String, bool>,
    /// Items on the current recursion path (value / completeness walks).
    on_stack: HashSet<String>,
}

fn norm(item_hrid: &str) -> String {
    if item_hrid.contains("/items/") { item_hrid.to_string() } else { to_hrid(item_hrid) }
}

fn num(v: &Value, key: &str, default: f64) -> f64 {
    v.get(key).and_then(Value::as_f64).unwrap_or(default)
}

fn s<'v>(v: &'v Value, key: &str) -> &'v str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn arr(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// `action_hrid.split('/')[-1].replace('_', ' ').title()`.
fn action_title(action_hrid: &str) -> String {
    py_title(&action_hrid.rsplit('/').next().unwrap_or("").replace('_', " "))
}

impl<'a> ItemValueCalculator<'a> {
    pub fn new(gdc: &'a Gdc, bootstraps: Option<&IndexMap<String, f64>>) -> Self {
        let bootstraps = bootstraps.map(|b| b.iter().map(|(k, v)| (to_hrid(k), *v)).collect()).unwrap_or_default();
        ItemValueCalculator {
            gdc,
            bootstraps,
            memo: HashMap::new(),
            stats: CharacterStats::new(gdc),
            action_cache: HashMap::new(),
            complete_memo: HashMap::new(),
            on_stack: HashSet::new(),
        }
    }

    /// `calculate_item_value`; a recipe cycle yields 0.0 (every Flask caller catches RecursionError).
    pub fn value(&mut self, item_hrid: &str) -> f64 {
        self.calculate_item_value(item_hrid).unwrap_or(0.0)
    }

    fn actions(&self) -> &'a Value {
        child(&self.gdc.data, "actionDetailMap")
    }

    fn item_name(&self, item_hrid: &str) -> String {
        match self.gdc.get_item(item_hrid) {
            Some(info) => info.get("name").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| from_hrid(item_hrid)),
            None => from_hrid(item_hrid),
        }
    }

    pub fn get_action_time(&mut self, action_hrid: &str) -> f64 {
        if let Some(t) = self.action_cache.get(action_hrid) {
            return *t;
        }
        let details = child(self.actions(), action_hrid);
        if !crate::util::truthy(details) {
            return 0.0;
        }
        let base_time = num(details, "baseTimeCost", 0.0) / 1e9;
        let req = child(details, "levelRequirement");
        let required = num(req, "level", 0.0);
        let skill = s(req, "skillHrid");
        let (speed, efficiency, effective) = match self.stats.get_skill_stats(skill) {
            Some(st) => (st.speed, st.efficiency, self.stats.get_effective_level(skill, required)),
            None => (1.0, 0.0, self.gdc.skill_level(skill) as f64),
        };
        let level_efficiency = (effective - required).max(0.0) * 0.01;
        let total_efficiency = 1.0 + level_efficiency + efficiency;
        let t = (base_time / speed).max(MINIMUM_ACTION_TIMER) / total_efficiency;
        self.action_cache.insert(action_hrid.to_string(), t);
        t
    }

    fn action_type(&self, action_hrid: &str) -> &'a str {
        s(child(self.actions(), action_hrid), "type")
    }

    fn action_skill(&self, action_hrid: &str) -> &'a str {
        s(child(child(self.actions(), action_hrid), "levelRequirement"), "skillHrid")
    }

    pub fn get_artisan_multiplier(&self, action_hrid: &str) -> f64 {
        self.stats.get_ingredient_multiplier(self.action_type(action_hrid))
    }

    pub fn get_gourmet_multiplier(&self, action_hrid: &str) -> f64 {
        self.stats.get_output_multiplier(self.action_type(action_hrid))
    }

    pub fn get_item_recipe(&self, item_hrid: &str) -> Option<&'a Value> {
        let name = item_hrid.rsplit('/').next().unwrap_or("");
        RECIPE_SKILLS.iter().find_map(|a| self.actions().get(format!("/actions/{a}/{name}")))
    }

    /// The action that yields the item in the least time per item, and its yield per action over all its drop rows
    /// (Eternal Milk falls from the common and the rare table both). Ties keep the first in file order.
    /// An action with ingredients counts only when nothing gathers the item (artisan's crates), highest yield first.
    /// shortcut: its ingredients are not charged, so crates are a lower bound; charge them if a crate value matters.
    pub fn get_gathering_action(&mut self, item_hrid: &str) -> Option<(&'a str, f64)> {
        let mut best: Option<(&'a str, f64)> = None;
        let mut best_rank = (true, f64::INFINITY);
        for (action_hrid, detail) in self.actions().as_object()? {
            let row_yield = |table: &str| -> f64 {
                arr(child(detail, table))
                    .iter()
                    .filter(|d| d.get("itemHrid").and_then(Value::as_str) == Some(item_hrid))
                    .map(|d| num(d, "dropRate", 0.0) * (num(d, "minCount", 1.0) + num(d, "maxCount", 1.0)) / 2.0)
                    .sum()
            };
            let (common, rare) = (row_yield("dropTable"), row_yield("rareDropTable"));
            if common + rare <= 0.0 {
                continue;
            }
            let skill = self.action_skill(action_hrid);
            let avg = common * self.stats.get_gathering_multiplier(skill) + rare * self.stats.get_rare_find_multiplier(skill);
            let consumes = !arr(child(detail, "inputItems")).is_empty();
            let rank = (consumes, if consumes { -avg } else { self.get_action_time(action_hrid) / avg });
            if rank < best_rank {
                best_rank = rank;
                best = Some((action_hrid.as_str(), avg));
            }
        }
        best
    }

    /// The recipe's output count for this item, times gourmet.
    fn output_count(&self, recipe: &Value, action_hrid: &str, item_hrid: &str) -> f64 {
        let count = arr(child(recipe, "outputItems"))
            .iter()
            .find(|o| o.get("itemHrid").and_then(Value::as_str) == Some(item_hrid))
            .map_or(1.0, |o| num(o, "count", 1.0));
        count * self.get_gourmet_multiplier(action_hrid)
    }

    /// `recipe_is_complete`: every ingredient is gatherable, bootstrapped or itself complete.
    /// Python has no cycle guard (it would raise); a cycle here counts as incomplete.
    pub fn recipe_is_complete(&mut self, item_hrid: &str) -> bool {
        if let Some(v) = self.complete_memo.get(item_hrid) {
            return *v;
        }
        let hrid = norm(item_hrid);
        if !self.on_stack.insert(format!("c:{hrid}")) {
            return false;
        }
        let v = self.complete_uncached(&hrid);
        self.on_stack.remove(&format!("c:{hrid}"));
        self.complete_memo.insert(item_hrid.to_string(), v);
        v
    }

    fn complete_uncached(&mut self, hrid: &str) -> bool {
        if self.bootstraps.contains_key(hrid) || self.get_gathering_action(hrid).is_some() {
            return true;
        }
        let Some(recipe) = self.get_item_recipe(hrid) else { return false };
        for inp in arr(child(recipe, "inputItems")) {
            let h = s(inp, "itemHrid");
            if !h.is_empty() && !self.recipe_is_complete(h) {
                return false;
            }
        }
        match recipe.get("upgradeItemHrid").and_then(Value::as_str).filter(|u| !u.is_empty()) {
            Some(u) => self.recipe_is_complete(u),
            None => true,
        }
    }

    /// `calculate_item_value`: seconds to acquire one item from scratch; Err on a recipe cycle.
    /// Nothing on a cyclic path is memoised, exactly as an lru_cache unwound by RecursionError.
    pub fn calculate_item_value(&mut self, item_hrid: &str) -> Result<f64, Cycle> {
        if let Some(v) = self.memo.get(item_hrid) {
            return Ok(*v);
        }
        let hrid = norm(item_hrid);
        if !self.on_stack.insert(hrid.clone()) {
            return Err(Cycle);
        }
        let v = self.value_uncached(&hrid);
        self.on_stack.remove(&hrid);
        let v = v?;
        self.memo.insert(item_hrid.to_string(), v);
        Ok(v)
    }

    fn value_uncached(&mut self, hrid: &str) -> Result<f64, Cycle> {
        if let Some(v) = self.bootstraps.get(hrid) {
            return Ok(*v);
        }
        if let Some((action, avg)) = self.get_gathering_action(hrid) {
            if avg > 0.0 {
                return Ok(self.get_action_time(action) / avg);
            }
        }
        let Some(recipe) = self.get_item_recipe(hrid) else { return Ok(0.0) };
        let action = s(recipe, "hrid");
        let action_time = self.get_action_time(action);
        let artisan = self.get_artisan_multiplier(action);
        let mut ingredient_time = 0.0;
        for inp in arr(child(recipe, "inputItems")) {
            let count = num(inp, "count", 1.0) * artisan;
            ingredient_time += self.calculate_item_value(s(inp, "itemHrid"))? * count;
        }
        // Artisan never reduces the upgrade item: one per action.
        if let Some(u) = recipe.get("upgradeItemHrid").and_then(Value::as_str).filter(|u| !u.is_empty()) {
            ingredient_time += self.calculate_item_value(u)?;
        }
        Ok((action_time + ingredient_time) / self.output_count(recipe, action, hrid))
    }

    /// `calculate_all_item_values`: every item worth > 0, value descending.
    pub fn calculate_all_item_values(&mut self) -> Vec<Value> {
        let gdc: &'a Gdc = self.gdc;
        let mut out = Vec::new();
        for (hrid, info) in child(&gdc.data, "itemDetailMap").as_object().into_iter().flatten() {
            let name = info.get("name").cloned().unwrap_or_else(|| json!(from_hrid(hrid)));
            let v = self.value(hrid);
            if v > 0.0 {
                out.push(json!({"hrid": hrid, "name": name, "value_seconds": py_round(v, 2), "value_display": format_time(v)}));
            }
        }
        sort_desc(&mut out, "value_seconds");
        out
    }

    /// `calculate_inventory_values`: one row per inventory entry, total descending.
    pub fn calculate_inventory_values(&mut self) -> Vec<Value> {
        let character = self.gdc.character.clone();
        let mut out = Vec::new();
        for item in arr(child(&character, "characterItems")) {
            let hrid = s(item, "itemHrid");
            let count = item["count"].clone();
            let each = self.value(hrid);
            let total = each * count.as_f64().unwrap_or(0.0);
            out.push(json!({
                "hrid": hrid,
                "name": self.item_name(hrid),
                "count": count,
                "value_each": py_round(each, 2),
                "value_each_display": if each > 0.0 { format_time(each) } else { "-".into() },
                "total_value": py_round(total, 2),
                "total_value_display": if total > 0.0 { format_time(total) } else { "-".into() },
            }));
        }
        sort_desc(&mut out, "total_value");
        out
    }

    /// `get_item_breakdown`; Err on a recipe cycle (Python would raise -> 500).
    pub fn get_item_breakdown(&mut self, item_hrid: &str, count: f64) -> Result<Vec<Value>, Cycle> {
        let mut steps = Vec::new();
        let mut path = HashSet::new();
        self.build_breakdown(&norm(item_hrid), count, &mut steps, 0, &mut path)?;
        Ok(steps)
    }

    fn build_breakdown(&mut self, hrid: &str, count: f64, steps: &mut Vec<Value>, depth: usize, path: &mut HashSet<String>) -> Result<(), Cycle> {
        let item = self.item_name(hrid);
        let step = |kind: &str, action: String, action_hrid: &str, actions_needed: Value, time: f64| {
            json!({
                "depth": depth, "type": kind, "action": action, "action_hrid": action_hrid,
                "item": item, "item_hrid": hrid, "count": py_round(count, 2),
                "actions_needed": actions_needed, "time_seconds": py_round(time, 2), "time_display": format_time(time),
            })
        };
        if let Some(unit) = self.bootstraps.get(hrid) {
            steps.push(step("bootstrap", "Refined / overridden value".into(), "", json!(0), unit * count));
            return Ok(());
        }
        if let Some((action, avg)) = self.get_gathering_action(hrid) {
            if avg > 0.0 {
                let needed = count / avg;
                let total = self.get_action_time(action) * needed;
                steps.push(step("gather", action_title(action), action, json!(py_round(needed, 2)), total));
            }
            return Ok(());
        }
        if let Some(recipe) = self.get_item_recipe(hrid) {
            if !path.insert(hrid.to_string()) {
                return Err(Cycle);
            }
            let action = s(recipe, "hrid");
            let action_time = self.get_action_time(action);
            let artisan = self.get_artisan_multiplier(action);
            let needed = count / self.output_count(recipe, action, hrid);
            steps.push(step("craft", action_title(action), action, json!(py_round(needed, 2)), action_time * needed));
            for inp in arr(child(recipe, "inputItems")) {
                let c = num(inp, "count", 1.0) * needed * artisan;
                self.build_breakdown(s(inp, "itemHrid"), c, steps, depth + 1, path)?;
            }
            if let Some(u) = recipe.get("upgradeItemHrid").and_then(Value::as_str).filter(|u| !u.is_empty()) {
                self.build_breakdown(u, needed, steps, depth + 1, path)?;
            }
            path.remove(hrid);
            return Ok(());
        }
        steps.push(json!({
            "depth": depth, "type": "unknown", "action": "Unknown Source", "action_hrid": "",
            "item": item, "item_hrid": hrid, "count": py_round(count, 2),
            "actions_needed": 0, "time_seconds": 0, "time_display": "0s",
        }));
        Ok(())
    }
}

/// Python's stable `sort(key=..., reverse=True)`: ties keep their order.
fn sort_desc(rows: &mut [Value], key: &str) {
    rows.sort_by(|a, b| {
        let (x, y) = (a[key].as_f64().unwrap_or(0.0), b[key].as_f64().unwrap_or(0.0));
        y.partial_cmp(&x).unwrap_or(std::cmp::Ordering::Equal)
    });
}

/// `ItemValueCalculator.format_time`.
pub fn format_time(seconds: f64) -> String {
    if seconds <= 0.0 {
        "0s".into()
    } else if seconds < 0.001 {
        "<1ms".into()
    } else if seconds < 0.1 {
        format!("{:.0}ms", seconds * 1000.0)
    } else if seconds < 60.0 {
        format!("{seconds:.1}s")
    } else if seconds < 3600.0 {
        format!("{:.1}m", seconds / 60.0)
    } else if seconds < 86400.0 {
        format!("{:.1}h", seconds / 3600.0)
    } else {
        format!("{:.1}d", seconds / 86400.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn format_time_bands() {
        assert_eq!(format_time(0.0), "0s");
        assert_eq!(format_time(-1.0), "0s");
        assert_eq!(format_time(0.0009), "<1ms");
        assert_eq!(format_time(0.001), "1ms");
        assert_eq!(format_time(0.0995), "100ms"); // Python: f"{99.5:.0f}" rounds the binary value up
        assert_eq!(format_time(0.1), "0.1s");
        assert_eq!(format_time(59.99), "60.0s");
        assert_eq!(format_time(60.0), "1.0m");
        assert_eq!(format_time(3600.0), "1.0h");
        assert_eq!(format_time(86400.0), "1.0d");
    }

    /// Two items whose recipes consume each other, plus a sound one.
    fn cyclic_gdc() -> Gdc {
        let data = json!({
            "itemDetailMap": {
                "/items/a": {"name": "A"}, "/items/b": {"name": "B"}, "/items/c": {"name": "C"},
            },
            "actionDetailMap": {
                "/actions/crafting/a": {"hrid": "/actions/crafting/a", "type": "/action_types/crafting", "baseTimeCost": 10e9,
                    "levelRequirement": {"skillHrid": "/skills/crafting", "level": 1},
                    "inputItems": [{"itemHrid": "/items/b", "count": 1}], "outputItems": [{"itemHrid": "/items/a", "count": 1}]},
                "/actions/crafting/b": {"hrid": "/actions/crafting/b", "type": "/action_types/crafting", "baseTimeCost": 10e9,
                    "levelRequirement": {"skillHrid": "/skills/crafting", "level": 1},
                    "inputItems": [{"itemHrid": "/items/a", "count": 1}], "outputItems": [{"itemHrid": "/items/b", "count": 1}]},
                "/actions/crafting/c": {"hrid": "/actions/crafting/c", "type": "/action_types/crafting", "baseTimeCost": 10e9,
                    "levelRequirement": {"skillHrid": "/skills/crafting", "level": 1},
                    "inputItems": [], "outputItems": [{"itemHrid": "/items/c", "count": 2}]},
            },
            "enhancementLevelTotalBonusMultiplierTable": [0.0],
        });
        Gdc::new(Arc::new(data), Arc::new(json!({"characterItems": []})))
    }

    #[test]
    fn recipe_cycle_values_zero_and_breakdown_errs() {
        let g = cyclic_gdc();
        let mut calc = ItemValueCalculator::new(&g, None);
        assert_eq!(calc.value("/items/a"), 0.0);
        assert_eq!(calc.value("/items/b"), 0.0);
        assert!(!calc.memo.contains_key("/items/a"), "a cyclic value must not be memoised");
        assert_eq!(calc.get_item_breakdown("/items/a", 1.0), Err(Cycle));
        assert!(!calc.recipe_is_complete("/items/a"));
        // The calculator stays usable: a sound item still values (10 s / 2 outputs).
        assert_eq!(calc.value("/items/c"), 5.0);
        assert_eq!(calc.value("C"), 5.0);
        // A bootstrap breaks the cycle.
        let boot: IndexMap<String, f64> = [("/items/b".to_string(), 4.0)].into_iter().collect();
        let mut calc = ItemValueCalculator::new(&g, Some(&boot));
        assert_eq!(calc.value("/items/a"), 14.0);
        assert_eq!(calc.get_item_breakdown("/items/a", 1.0).unwrap().len(), 2);
    }

    /// A cycle guard that memoises is still order-independent: a hit on the stack means the item
    /// sits on a cycle of non-base items, which no query order can complete.
    /// The slow action drops more per action, the quick one more per hour; the milk falls from both of a cow's tables.
    #[test]
    fn a_gathered_item_comes_from_its_quickest_source_over_all_rows() {
        let cow = |secs: f64, butter: f64| {
            json!({"type": "/action_types/milking", "baseTimeCost": secs * 1e9, "levelRequirement": {"skillHrid": "/skills/milking", "level": 1},
                   "dropTable": [{"itemHrid": "/items/milk", "dropRate": 0.1, "minCount": 1, "maxCount": 1}],
                   "rareDropTable": [{"itemHrid": "/items/milk", "dropRate": 0.05, "minCount": 1, "maxCount": 1},
                                     {"itemHrid": "/items/butter", "dropRate": butter, "minCount": 1, "maxCount": 1}]})
        };
        let mut cheese = cow(3.0, 1.0);
        cheese["inputItems"] = json!([{"itemHrid": "/items/milk", "count": 2}]);
        let data = json!({"actionDetailMap": {"/actions/cheesesmithing/cheese": cheese, "/actions/milking/slow": cow(45.0, 4e-5), "/actions/milking/quick": cow(30.0, 3e-5)},
                          "itemDetailMap": {"/items/milk": {}, "/items/butter": {}}});
        let g = Gdc::new(std::sync::Arc::new(data), std::sync::Arc::new(json!({})));
        let mut calc = ItemValueCalculator::new(&g, None);
        let (action, each) = calc.get_gathering_action("/items/butter").unwrap();
        assert_eq!((action, each), ("/actions/milking/quick", 3e-5));
        assert!((calc.get_gathering_action("/items/milk").unwrap().1 - 0.15).abs() < 1e-12);
    }

    #[test]
    fn recipe_completeness_does_not_depend_on_query_order() {
        let g = cyclic_gdc();
        let boot: IndexMap<String, f64> = [("/items/b".to_string(), 4.0)].into_iter().collect();
        let items = ["/items/a", "/items/b", "/items/c"];
        for (bootstraps, want) in [(None, [false, false, true]), (Some(&boot), [true, true, true])] {
            for order in [[0, 1, 2], [1, 0, 2], [2, 1, 0]] {
                let mut calc = ItemValueCalculator::new(&g, bootstraps);
                for i in order {
                    assert_eq!(calc.recipe_is_complete(items[i]), want[i], "{} in order {order:?}", items[i]);
                }
            }
        }
    }

    // Python: cow/item_value.py::ItemValueCalculator on the parity fixture (Phase 1, cowstuff 1fb1e20)
    // Rust values for cooking (Phase 2): loadout "33" names only the head, so the worn Philosopher's Necklace +2
    // stays on for cooking. Python ignores worn gear in empty loadout slots.
    // Re-pinned for the quickest-source rule: milk from cow and star shard likewise, where Python took the highest yield per action.
    #[test]
    fn item_values_match_python() {
        use crate::character_stats::tests::{close, parity_gdc};
        let g = parity_gdc();
        let want: Value = serde_json::from_str(r#"{"action_time": {"/actions/milking/cow": 2.5673495041864034, "/actions/milking/big_cow": 4.874604614726445, "/actions/milking/twin_cow": 11.624706194995994, "/actions/foraging/farm": 6.744692507040514, "/actions/cheesesmithing/cheese": 5.87607832647879, "/actions/cheesesmithing/cheese_sword": 9.094241992807909, "/actions/cheesesmithing/verdant_sword": 16.386091983261803, "/actions/cooking/donut": 2.191124485085746, "/actions/crafting/tonic": 4.0, "/actions/brewing/tonic": 10.0, "/actions/crafting/relic_blade": 15.0}, "action_type": {"/actions/cooking/donut": "/action_types/cooking", "/actions/nope": ""}, "artisan": {"/actions/cheesesmithing/cheese": 0.8888, "/actions/cooking/donut": 1.0}, "gourmet": {"/actions/cheesesmithing/cheese": 1.0, "/actions/cooking/donut": 1.13344}, "gathering_mult": {"/actions/milking/cow": 1.4668, "/actions/foraging/farm": 1.08, "/actions/cooking/donut": 1.0}, "rare_find_mult": {"/actions/milking/cow": 1.04094, "/actions/foraging/farm": 1.0621}, "gathering_action": {"/items/milk": ["/actions/milking/cow", 2.2002], "/items/egg": ["/actions/foraging/farm", 1.08], "/items/star_shard": ["/actions/milking/cow", 0.0104094], "/items/cheese": null}, "recipe_hrid": {"/items/tonic": "/actions/brewing/tonic", "/items/cheese": "/actions/cheesesmithing/cheese", "/items/milk": null}, "value": {"/items/milk": 1.1668709681785308, "/items/cheese": 7.950308159512947, "/items/egg": 6.245085654667142, "/items/wheat": 6.245085654667142, "/items/donut": 9.23135827617129, "/items/tonic": 16.245085654667143, "/items/star_shard": 246.63760679639591, "/items/relic": 0, "/items/relic_blade": 22.950308159512947, "/items/milking_essence": 0, "/items/cheese_sword": 79.75658091455898, "/items/cheese_sword_refined": 0, "/items/verdant_sword": 237.46735074132292, "/items/cheese_brush": 0, "/items/dairy_top": 0, "/items/trainee_milking_charm": 0, "/items/chef_hat": 0, "/items/philosophers_necklace": 0, "/items/guzzling_pouch": 0, "/items/cheese_enhancer": 0, "/items/holy_enhancer": 0, "/items/enchanted_gloves": 0, "/items/enhancers_top": 0, "/items/enhancers_bottoms": 0, "/items/advanced_enhancing_charm": 0, "/items/enhancing_cape": 0, "/items/mirror_of_protection": 0, "/items/philosophers_mirror": 0, "/items/enhancing_essence": 0, "/items/catalyst_of_decomposition": 0, "/items/prime_catalyst": 0}, "value_by_name": 237.46735074132292, "all_item_values": [{"hrid": "/items/star_shard", "name": "Star Shard", "value_seconds": 246.64, "value_display": "4.1m"}, {"hrid": "/items/verdant_sword", "name": "Verdant Sword", "value_seconds": 237.47, "value_display": "4.0m"}, {"hrid": "/items/cheese_sword", "name": "Cheese Sword", "value_seconds": 79.76, "value_display": "1.3m"}, {"hrid": "/items/relic_blade", "name": "Relic Blade", "value_seconds": 22.95, "value_display": "23.0s"}, {"hrid": "/items/tonic", "name": "Tonic", "value_seconds": 16.25, "value_display": "16.2s"}, {"hrid": "/items/donut", "name": "Donut", "value_seconds": 9.23, "value_display": "9.2s"}, {"hrid": "/items/cheese", "name": "Cheese", "value_seconds": 7.95, "value_display": "8.0s"}, {"hrid": "/items/egg", "name": "Egg", "value_seconds": 6.25, "value_display": "6.2s"}, {"hrid": "/items/wheat", "name": "Wheat", "value_seconds": 6.25, "value_display": "6.2s"}, {"hrid": "/items/milk", "name": "Milk", "value_seconds": 1.17, "value_display": "1.2s"}], "inventory_values": [{"hrid": "/items/cheese", "name": "Cheese", "count": 50, "value_each": 7.95, "value_each_display": "8.0s", "total_value": 397.52, "total_value_display": "6.6m"}, {"hrid": "/items/milk", "name": "Milk", "count": 100, "value_each": 1.17, "value_each_display": "1.2s", "total_value": 116.69, "total_value_display": "1.9m"}, {"hrid": "/items/donut", "name": "Donut", "count": 4, "value_each": 9.23, "value_each_display": "9.2s", "total_value": 36.93, "total_value_display": "36.9s"}, {"hrid": "/items/relic", "name": "Relic", "count": 2, "value_each": 0.0, "value_each_display": "-", "total_value": 0.0, "total_value_display": "-"}, {"hrid": "/items/cheese_brush", "name": "Cheese Brush", "count": 1, "value_each": 0.0, "value_each_display": "-", "total_value": 0.0, "total_value_display": "-"}, {"hrid": "/items/cheese_brush", "name": "Cheese Brush", "count": 1, "value_each": 0.0, "value_each_display": "-", "total_value": 0.0, "total_value_display": "-"}, {"hrid": "/items/dairy_top", "name": "Dairyhand's Top", "count": 1, "value_each": 0.0, "value_each_display": "-", "total_value": 0.0, "total_value_display": "-"}, {"hrid": "/items/chef_hat", "name": "Chef's Hat", "count": 1, "value_each": 0.0, "value_each_display": "-", "total_value": 0.0, "total_value_display": "-"}, {"hrid": "/items/trainee_milking_charm", "name": "Trainee Milking Charm", "count": 1, "value_each": 0.0, "value_each_display": "-", "total_value": 0.0, "total_value_display": "-"}, {"hrid": "/items/chef_hat", "name": "Chef's Hat", "count": 1, "value_each": 0.0, "value_each_display": "-", "total_value": 0.0, "total_value_display": "-"}, {"hrid": "/items/guzzling_pouch", "name": "Guzzling Pouch", "count": 1, "value_each": 0.0, "value_each_display": "-", "total_value": 0.0, "total_value_display": "-"}, {"hrid": "/items/philosophers_necklace", "name": "Philosopher's Necklace", "count": 1, "value_each": 0.0, "value_each_display": "-", "total_value": 0.0, "total_value_display": "-"}, {"hrid": "/items/holy_enhancer", "name": "Holy Enhancer", "count": 1, "value_each": 0.0, "value_each_display": "-", "total_value": 0.0, "total_value_display": "-"}, {"hrid": "/items/enchanted_gloves", "name": "Enchanted Gloves", "count": 1, "value_each": 0.0, "value_each_display": "-", "total_value": 0.0, "total_value_display": "-"}, {"hrid": "/items/enhancers_top", "name": "Enhancer's Top", "count": 1, "value_each": 0.0, "value_each_display": "-", "total_value": 0.0, "total_value_display": "-"}, {"hrid": "/items/enhancers_bottoms", "name": "Enhancer's Bottoms", "count": 1, "value_each": 0.0, "value_each_display": "-", "total_value": 0.0, "total_value_display": "-"}, {"hrid": "/items/advanced_enhancing_charm", "name": "Advanced Enhancing Charm", "count": 1, "value_each": 0.0, "value_each_display": "-", "total_value": 0.0, "total_value_display": "-"}], "breakdown_verdant_sword_x2": [{"depth": 0, "type": "craft", "action": "Verdant Sword", "action_hrid": "/actions/cheesesmithing/verdant_sword", "item": "Verdant Sword", "item_hrid": "/items/verdant_sword", "count": 2.0, "actions_needed": 2.0, "time_seconds": 32.77, "time_display": "32.8s"}, {"depth": 1, "type": "craft", "action": "Cheese", "action_hrid": "/actions/cheesesmithing/cheese", "item": "Cheese", "item_hrid": "/items/cheese", "count": 35.55, "actions_needed": 35.55, "time_seconds": 208.91, "time_display": "3.5m"}, {"depth": 2, "type": "gather", "action": "Cow", "action_hrid": "/actions/milking/cow", "item": "Milk", "item_hrid": "/items/milk", "count": 63.2, "actions_needed": 28.72, "time_seconds": 73.74, "time_display": "1.2m"}, {"depth": 1, "type": "craft", "action": "Cheese Sword", "action_hrid": "/actions/cheesesmithing/cheese_sword", "item": "Cheese Sword", "item_hrid": "/items/cheese_sword", "count": 2.0, "actions_needed": 2.0, "time_seconds": 18.19, "time_display": "18.2s"}, {"depth": 2, "type": "craft", "action": "Cheese", "action_hrid": "/actions/cheesesmithing/cheese", "item": "Cheese", "item_hrid": "/items/cheese", "count": 17.78, "actions_needed": 17.78, "time_seconds": 104.45, "time_display": "1.7m"}, {"depth": 3, "type": "gather", "action": "Cow", "action_hrid": "/actions/milking/cow", "item": "Milk", "item_hrid": "/items/milk", "count": 31.6, "actions_needed": 14.36, "time_seconds": 36.87, "time_display": "36.9s"}], "breakdown_donut": [{"depth": 0, "type": "craft", "action": "Donut", "action_hrid": "/actions/cooking/donut", "item": "Donut", "item_hrid": "/items/donut", "count": 1.0, "actions_needed": 0.44, "time_seconds": 0.97, "time_display": "1.0s"}, {"depth": 1, "type": "gather", "action": "Farm", "action_hrid": "/actions/foraging/farm", "item": "Egg", "item_hrid": "/items/egg", "count": 0.44, "actions_needed": 0.41, "time_seconds": 2.75, "time_display": "2.8s"}, {"depth": 1, "type": "gather", "action": "Farm", "action_hrid": "/actions/foraging/farm", "item": "Wheat", "item_hrid": "/items/wheat", "count": 0.88, "actions_needed": 0.82, "time_seconds": 5.51, "time_display": "5.5s"}], "breakdown_relic_blade": [{"depth": 0, "type": "craft", "action": "Relic Blade", "action_hrid": "/actions/crafting/relic_blade", "item": "Relic Blade", "item_hrid": "/items/relic_blade", "count": 1.0, "actions_needed": 1.0, "time_seconds": 15.0, "time_display": "15.0s"}, {"depth": 1, "type": "unknown", "action": "Unknown Source", "action_hrid": "", "item": "Relic", "item_hrid": "/items/relic", "count": 1.0, "actions_needed": 0, "time_seconds": 0, "time_display": "0s"}, {"depth": 1, "type": "craft", "action": "Cheese", "action_hrid": "/actions/cheesesmithing/cheese", "item": "Cheese", "item_hrid": "/items/cheese", "count": 1.0, "actions_needed": 1.0, "time_seconds": 5.88, "time_display": "5.9s"}, {"depth": 2, "type": "gather", "action": "Cow", "action_hrid": "/actions/milking/cow", "item": "Milk", "item_hrid": "/items/milk", "count": 1.78, "actions_needed": 0.81, "time_seconds": 2.07, "time_display": "2.1s"}], "breakdown_unknown": [{"depth": 0, "type": "unknown", "action": "Unknown Source", "action_hrid": "", "item": "Nope", "item_hrid": "/items/nope", "count": 1.0, "actions_needed": 0, "time_seconds": 0, "time_display": "0s"}], "bootstrap_value_relic_blade": 122.95030815951294, "bootstrap_breakdown_relic_blade": [{"depth": 0, "type": "craft", "action": "Relic Blade", "action_hrid": "/actions/crafting/relic_blade", "item": "Relic Blade", "item_hrid": "/items/relic_blade", "count": 3.0, "actions_needed": 3.0, "time_seconds": 45.0, "time_display": "45.0s"}, {"depth": 1, "type": "bootstrap", "action": "Refined / overridden value", "action_hrid": "", "item": "Relic", "item_hrid": "/items/relic", "count": 3.0, "actions_needed": 0, "time_seconds": 300.0, "time_display": "5.0m"}, {"depth": 1, "type": "craft", "action": "Cheese", "action_hrid": "/actions/cheesesmithing/cheese", "item": "Cheese", "item_hrid": "/items/cheese", "count": 3.0, "actions_needed": 3.0, "time_seconds": 17.63, "time_display": "17.6s"}, {"depth": 2, "type": "gather", "action": "Cow", "action_hrid": "/actions/milking/cow", "item": "Milk", "item_hrid": "/items/milk", "count": 5.33, "actions_needed": 2.42, "time_seconds": 6.22, "time_display": "6.2s"}]}"#).unwrap();
        let mut calc = ItemValueCalculator::new(&g, None);
        let keys = |m: &str| g.data[m].as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        let (acts, items) = (keys("actionDetailMap"), keys("itemDetailMap"));
        let mut got = serde_json::Map::new();
        let mut put = |k: &str, v: Value| got.insert(k.into(), v);
        put("action_time", acts.iter().map(|a| (a.clone(), json!(calc.get_action_time(a)))).collect());
        let by = |hs: &[&str], f: &dyn Fn(&str) -> Value| -> Value { hs.iter().map(|h| (h.to_string(), f(h))).collect() };
        put("action_type", by(&["/actions/cooking/donut", "/actions/nope"], &|a| json!(calc.action_type(a))));
        let (cheese, donut) = ("/actions/cheesesmithing/cheese", "/actions/cooking/donut");
        put("artisan", by(&[cheese, donut], &|a| json!(calc.get_artisan_multiplier(a))));
        put("gourmet", by(&[cheese, donut], &|a| json!(calc.get_gourmet_multiplier(a))));
        let (cow, farm) = ("/actions/milking/cow", "/actions/foraging/farm");
        put("gathering_mult", by(&[cow, farm, donut], &|a| json!(calc.stats.get_gathering_multiplier(calc.action_skill(a)))));
        put("rare_find_mult", by(&[cow, farm], &|a| json!(calc.stats.get_rare_find_multiplier(calc.action_skill(a)))));
        put("gathering_action", ["/items/milk", "/items/egg", "/items/star_shard", "/items/cheese"].iter().map(|i| {
            (i.to_string(), calc.get_gathering_action(i).map_or(Value::Null, |(a, y)| json!([a, y])))
        }).collect());
        put("recipe_hrid", by(&["/items/tonic", "/items/cheese", "/items/milk"], &|i| {
            calc.get_item_recipe(i).map_or(Value::Null, |r| r["hrid"].clone())
        }));
        put("value", items.iter().map(|i| (i.clone(), json!(calc.calculate_item_value(i).unwrap()))).collect());
        put("value_by_name", json!(calc.calculate_item_value("Verdant Sword").unwrap()));
        put("all_item_values", Value::Array(calc.calculate_all_item_values()));
        put("inventory_values", Value::Array(calc.calculate_inventory_values()));
        put("breakdown_verdant_sword_x2", Value::Array(calc.get_item_breakdown("/items/verdant_sword", 2.0).unwrap()));
        put("breakdown_donut", Value::Array(calc.get_item_breakdown("/items/donut", 1.0).unwrap()));
        put("breakdown_relic_blade", Value::Array(calc.get_item_breakdown("/items/relic_blade", 1.0).unwrap()));
        put("breakdown_unknown", Value::Array(calc.get_item_breakdown("/items/nope", 1.0).unwrap()));
        let boot: IndexMap<String, f64> = [("relic".to_string(), 100.0)].into_iter().collect();
        let mut boot = ItemValueCalculator::new(&g, Some(&boot));
        put("bootstrap_value_relic_blade", json!(boot.calculate_item_value("/items/relic_blade").unwrap()));
        put("bootstrap_breakdown_relic_blade", Value::Array(boot.get_item_breakdown("/items/relic_blade", 3.0).unwrap()));
        let want = want.as_object().unwrap();
        assert_eq!(got.len(), want.len());
        for (k, w) in want {
            assert!(close(&got[k], w), "{k}:\n got  {}\n want {w}", got[k]);
        }
    }
}
