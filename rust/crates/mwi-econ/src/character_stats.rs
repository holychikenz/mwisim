//! `cow/character_stats.py`: per-skill speed/efficiency/level stats and their sources (WP1).

use crate::Gdc;
use crate::util::{child, py_int, py_int_str, py_round, py_title, truthy};
use indexmap::IndexMap;
use serde_json::{Value, json};

/// One contribution to a bonus.
#[derive(Clone, Debug, PartialEq)]
pub struct BonusSource {
    pub source: String,
    pub name: String,
    pub value: f64,
}

fn src(source: &str, name: &str, value: f64) -> BonusSource {
    BonusSource { source: source.into(), name: name.into(), value }
}

#[derive(Clone, Debug, Default)]
pub struct SkillStats {
    pub skill_name: String,
    pub skill_hrid: String,
    /// The raw `level` value (kept as JSON so ints stay ints in output).
    pub level: Value,
    pub speed: f64,
    pub speed_sources: Vec<BonusSource>,
    pub efficiency: f64,
    pub efficiency_sources: Vec<BonusSource>,
    pub artisan: f64,
    pub artisan_sources: Vec<BonusSource>,
    pub gourmet: f64,
    pub gourmet_sources: Vec<BonusSource>,
    pub gathering_quantity: f64,
    pub gathering_sources: Vec<BonusSource>,
    pub rare_find: f64,
    pub rare_find_sources: Vec<BonusSource>,
    pub processing: f64,
    pub processing_sources: Vec<BonusSource>,
    pub level_bonus: f64,
    pub level_sources: Vec<BonusSource>,
}

impl SkillStats {
    pub fn level_f64(&self) -> f64 {
        self.level.as_f64().unwrap_or(0.0)
    }
}

const POUCH_EQUIPMENT_TYPE: &str = "/equipment_types/pouch";
const POUCH_LOCATION: &str = "/item_locations/pouch";

pub const SKILL_TO_ACTION_TYPE: [(&str, &str); 10] = [
    ("/skills/milking", "/action_types/milking"),
    ("/skills/foraging", "/action_types/foraging"),
    ("/skills/woodcutting", "/action_types/woodcutting"),
    ("/skills/cheesesmithing", "/action_types/cheesesmithing"),
    ("/skills/crafting", "/action_types/crafting"),
    ("/skills/tailoring", "/action_types/tailoring"),
    ("/skills/cooking", "/action_types/cooking"),
    ("/skills/brewing", "/action_types/brewing"),
    ("/skills/alchemy", "/action_types/alchemy"),
    ("/skills/enhancing", "/action_types/enhancing"),
];

const GATHERING_SKILLS: [&str; 3] = ["/skills/milking", "/skills/foraging", "/skills/woodcutting"];

const GLOBAL_BUFF_MAPS: [(&str, &str); 6] = [
    ("communityActionTypeBuffsMap", "community"),
    ("houseActionTypeBuffsMap", "house"),
    ("achievementActionTypeBuffsMap", "achievement"),
    ("mooPassActionTypeBuffsMap", "moo_pass"),
    ("guildActionTypeBuffsMap", "guild"),
    ("personalActionTypeBuffsMap", "personal"),
];

const SKILLS_WITHOUT_GENERIC_BONUS: [&str; 1] = ["/skills/enhancing"];

fn is_gathering(skill_hrid: &str) -> bool {
    GATHERING_SKILLS.contains(&skill_hrid)
}

fn arr(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

fn num(v: &Value, key: &str) -> f64 {
    v.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

/// `hrid.split('/')[-1].replace('_', ' ').title()`.
fn hrid_title(hrid: &str) -> String {
    py_title(&hrid.rsplit('/').next().unwrap_or(hrid).replace('_', " "))
}

/// Python's left-to-right `x += s.value` over the sources.
fn sum_into(start: f64, v: &[BonusSource]) -> f64 {
    v.iter().fold(start, |acc, s| acc + s.value)
}

fn piece_display_name(info: &Value, lvl: i64) -> String {
    let name = info.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("?");
    if lvl > 0 { format!("{name} +{lvl}") } else { name.to_string() }
}

pub struct CharacterStats<'a> {
    pub gdc: &'a Gdc,
    skill_stats: IndexMap<String, SkillStats>,
    drink_concentration: (f64, Option<String>),
}

impl<'a> CharacterStats<'a> {
    pub fn new(gdc: &'a Gdc) -> Self {
        let mut cs = CharacterStats { gdc, skill_stats: IndexMap::new(), drink_concentration: (0.0, None) };
        cs.drink_concentration = cs.calc_drink_concentration();
        cs.calculate_all_stats();
        cs
    }

    fn char(&self) -> &'a Value {
        &self.gdc.character
    }

    fn calc_drink_concentration(&self) -> (f64, Option<String>) {
        for item in arr(child(self.char(), "characterItems")) {
            // The worn pouch only: the tea totals this splits are the snapshot's, computed with what was worn.
            if item.get("itemLocationHrid").and_then(Value::as_str) != Some(POUCH_LOCATION) || !held(item) {
                continue;
            }
            let hrid = item.get("itemHrid").and_then(Value::as_str).unwrap_or("");
            let Some(info) = self.gdc.get_item(hrid) else { continue };
            let equip = child(info, "equipmentDetail");
            if equip.get("type").and_then(Value::as_str) != Some(POUCH_EQUIPMENT_TYPE) {
                continue;
            }
            let base = num(child(equip, "noncombatStats"), "drinkConcentration");
            if base <= 0.0 {
                continue;
            }
            let enh = item.get("enhancementLevel").and_then(Value::as_i64).unwrap_or(0);
            let mult = self.gdc.get_enhancement_bonus(enh.max(0) as usize);
            let total = base + num(child(equip, "noncombatEnhancementBonuses"), "drinkConcentration") * mult;
            let mut name = info.get("name").and_then(Value::as_str).unwrap_or("Pouch").to_string();
            if enh > 0 {
                name = format!("{name} +{enh}");
            }
            return (total, Some(name));
        }
        (0.0, None)
    }

    pub fn get_drink_concentration(&self) -> (f64, Option<&str>) {
        (self.drink_concentration.0, self.drink_concentration.1.as_deref())
    }

    fn calculate_all_stats(&mut self) {
        for skill in arr(child(self.char(), "characterSkills")) {
            let hrid = skill["skillHrid"].as_str().unwrap_or("");
            let Some(&(_, action_type)) = SKILL_TO_ACTION_TYPE.iter().find(|(s, _)| *s == hrid) else { continue };
            let mut st = SkillStats {
                skill_name: py_title(hrid.rsplit('/').next().unwrap_or(hrid)),
                skill_hrid: hrid.to_string(),
                level: skill["level"].clone(),
                speed: 1.0,
                ..Default::default()
            };
            self.calc_speed(&mut st, action_type);
            self.calc_efficiency(&mut st, action_type);
            if !is_gathering(hrid) {
                st.artisan_sources = self.global_and_tea(action_type, "/buff_types/artisan", "Artisan Tea");
                st.artisan = sum_into(0.0, &st.artisan_sources);
                st.gourmet_sources = self.global_and_tea(action_type, "/buff_types/gourmet", "Gourmet Tea");
                st.gourmet = sum_into(0.0, &st.gourmet_sources);
            }
            self.calc_rare_find(&mut st, action_type);
            st.processing_sources = self.global_and_tea(action_type, "/buff_types/processing", "Processing Tea");
            st.processing = sum_into(0.0, &st.processing_sources);
            self.calc_level_bonus(&mut st, action_type);
            if is_gathering(hrid) {
                self.calc_gathering(&mut st, action_type);
            }
            self.skill_stats.insert(hrid.to_string(), st);
        }
    }

    /// `_get_all_buff_values`: every positive match, in order.
    fn all_buff_values(buffs: &[Value], buff_type: &str) -> Vec<(f64, String)> {
        buffs
            .iter()
            .filter(|b| b.get("typeHrid").and_then(Value::as_str) == Some(buff_type))
            .filter_map(|b| {
                let value = num(b, "flatBoost") + num(b, "ratioBoost");
                let hrid = b.get("uniqueHrid").and_then(Value::as_str).unwrap_or("").to_string();
                (value > 0.0).then_some((value, hrid))
            })
            .collect()
    }

    fn global_buff_sources(&self, action_type: &str, buff_type: &str) -> Vec<BonusSource> {
        let mut out = Vec::new();
        for (map_name, label) in GLOBAL_BUFF_MAPS {
            let buffs = arr(child(child(self.char(), map_name), action_type));
            for (value, hrid) in Self::all_buff_values(buffs, buff_type) {
                let name = if hrid.is_empty() { format!("{} Bonus", py_title(&label.replace('_', " "))) } else { hrid_title(&hrid) };
                out.push(src(label, &name, value));
            }
        }
        out
    }

    fn tea_sources(&self, action_type: &str, buff_type: &str, fallback: &str) -> Vec<BonusSource> {
        let buffs = arr(child(child(self.char(), "consumableActionTypeBuffsMap"), action_type));
        let (dc, pouch) = self.get_drink_concentration();
        let mut out = Vec::new();
        for (value, hrid) in Self::all_buff_values(buffs, buff_type) {
            let tea = if hrid.is_empty() { fallback.to_string() } else { hrid_title(&hrid) };
            if dc > 0.0 {
                let base = value / (1.0 + dc);
                out.push(src("tea", &tea, base));
                out.push(src("pouch", pouch.unwrap_or(""), value - base));
            } else {
                out.push(src("tea", &tea, value));
            }
        }
        out
    }

    fn global_and_tea(&self, action_type: &str, buff_type: &str, fallback: &str) -> Vec<BonusSource> {
        let mut v = self.global_buff_sources(action_type, buff_type);
        v.extend(self.tea_sources(action_type, buff_type, fallback));
        v
    }

    /// The skill's own stat key, plus the neck's generic one except for enhancing.
    fn stat_keys(lower: &str, own: String, generic: &str) -> Vec<String> {
        if SKILLS_WITHOUT_GENERIC_BONUS.contains(&format!("/skills/{lower}").as_str()) {
            vec![own]
        } else {
            vec![own, generic.to_string()]
        }
    }

    fn calc_speed(&self, st: &mut SkillStats, action_type: &str) {
        let lower = st.skill_name.to_lowercase();
        let keys = Self::stat_keys(&lower, format!("{lower}Speed"), "skillingSpeed");
        for (info, lvl) in self.iter_loadout_pieces(action_type) {
            let total = self.piece_contribution(info, lvl, &keys);
            if total > 0.0 {
                st.speed += total;
                st.speed_sources.push(src("equipment", &piece_display_name(info, lvl), total));
            }
        }
        for s in self.global_buff_sources(action_type, "/buff_types/action_speed") {
            st.speed += s.value;
            st.speed_sources.push(s);
        }
    }

    fn calc_efficiency(&self, st: &mut SkillStats, action_type: &str) {
        let mut all = self.global_and_tea(action_type, "/buff_types/efficiency", "Tea");
        let lower = st.skill_name.to_lowercase();
        let keys = Self::stat_keys(&lower, format!("{lower}Efficiency"), "skillingEfficiency");
        for (info, lvl) in self.iter_loadout_pieces(action_type) {
            let total = self.piece_contribution(info, lvl, &keys);
            if total > 0.0 {
                all.push(src("equipment", &piece_display_name(info, lvl), total));
            }
        }
        st.efficiency = sum_into(0.0, &all);
        st.efficiency_sources = all;
    }

    /// `_get_loadout_for_action`: the default loadout for this action type, else the first.
    pub(crate) fn loadout_for_action(&self, action_type: &str) -> Option<&'a Value> {
        let candidates: Vec<&'a Value> = child(self.char(), "characterLoadoutMap")
            .as_object()
            .map(|m| m.values().filter(|lo| lo.get("actionTypeHrid").and_then(Value::as_str) == Some(action_type)).collect())
            .unwrap_or_default();
        candidates.iter().find(|lo| truthy(child(lo, "isDefault"))).or(candidates.first()).copied()
    }

    /// The skill's loadout (with worn gear in the slots it leaves empty), else what is worn now.
    fn iter_loadout_pieces(&self, action_type: &str) -> Vec<(&'a Value, i64)> {
        let items = match self.loadout_for_action(action_type) {
            Some(lo) => resolve_loadout_items(self.char(), lo),
            None => worn_items(self.char()),
        };
        items.into_values().filter_map(|(h, l)| self.gdc.get_item(&h).map(|i| (i, l))).collect()
    }

    fn piece_contribution(&self, info: &Value, lvl: i64, keys: &[String]) -> f64 {
        let equip = child(info, "equipmentDetail");
        let nc = child(equip, "noncombatStats");
        let nce = child(equip, "noncombatEnhancementBonuses");
        let mult = if lvl > 0 { self.gdc.get_enhancement_bonus(lvl as usize) } else { 0.0 };
        let mut total = 0.0;
        for k in keys {
            let (base, per) = (num(nc, k), num(nce, k));
            if base == 0.0 && per == 0.0 {
                continue;
            }
            total += base + per * mult;
        }
        total
    }

    fn calc_gathering(&self, st: &mut SkillStats, action_type: &str) {
        let g = num(child(self.char(), "noncombatStats"), "gatheringQuantity");
        if g > 0.0 {
            st.gathering_quantity += g;
            st.gathering_sources.push(src("equipment", "Earrings/Ring", g));
        }
        for s in self.global_and_tea(action_type, "/buff_types/gathering", "Gathering Tea") {
            st.gathering_quantity += s.value;
            st.gathering_sources.push(s);
        }
    }

    fn calc_rare_find(&self, st: &mut SkillStats, action_type: &str) {
        let lower = st.skill_name.to_lowercase();
        let keys = vec![format!("{lower}RareFind"), "skillingRareFind".to_string()];
        for (info, lvl) in self.iter_loadout_pieces(action_type) {
            let total = self.piece_contribution(info, lvl, &keys);
            if total > 0.0 {
                st.rare_find += total;
                st.rare_find_sources.push(src("equipment", &piece_display_name(info, lvl), total));
            }
        }
        for s in self.global_and_tea(action_type, "/buff_types/rare_find", "Rare Find Tea") {
            st.rare_find += s.value;
            st.rare_find_sources.push(s);
        }
    }

    /// Skill-level buffs raise the effective level; action-level buffs lower it.
    fn calc_level_bonus(&self, st: &mut SkillStats, action_type: &str) {
        let skill_level_buff = format!("/buff_types/{}_level", st.skill_name.to_lowercase());
        for s in self.global_and_tea(action_type, &skill_level_buff, "Skill Tea") {
            st.level_bonus += s.value;
            st.level_sources.push(s);
        }
        for s in self.global_and_tea(action_type, "/buff_types/action_level", "Action Level") {
            st.level_bonus -= s.value;
            st.level_sources.push(BonusSource { value: -s.value, ..s });
        }
    }

    pub fn get_skill_stats(&self, skill_hrid: &str) -> Option<&SkillStats> {
        self.skill_stats.get(skill_hrid)
    }

    pub fn get_all_stats(&self) -> &IndexMap<String, SkillStats> {
        &self.skill_stats
    }

    /// `get_stats_summary`: one row per modelled skill, level descending.
    pub fn get_stats_summary(&self) -> Vec<Value> {
        fn srcs(v: &[BonusSource]) -> Value {
            Value::Array(v.iter().map(|s| json!({"source": s.source, "name": s.name, "value": s.value})).collect())
        }
        fn pct(x: f64) -> String {
            if x > 0.0 { format!("+{:.1}%", x * 100.0) } else { "-".into() }
        }
        let mut rows: Vec<Value> = self
            .skill_stats
            .iter()
            .map(|(hrid, s)| {
                json!({
                    "skill_hrid": hrid,
                    "skill_name": s.skill_name,
                    "level": s.level,
                    "speed": py_round(s.speed, 4),
                    "speed_pct": format!("+{:.1}%", (s.speed - 1.0) * 100.0),
                    "speed_sources": srcs(&s.speed_sources),
                    "efficiency": py_round(s.efficiency, 4),
                    "efficiency_pct": format!("+{:.1}%", s.efficiency * 100.0),
                    "efficiency_sources": srcs(&s.efficiency_sources),
                    "artisan": py_round(s.artisan, 4),
                    "artisan_pct": pct(s.artisan),
                    "artisan_sources": srcs(&s.artisan_sources),
                    "gourmet": py_round(s.gourmet, 4),
                    "gourmet_pct": pct(s.gourmet),
                    "gourmet_sources": srcs(&s.gourmet_sources),
                    "gathering": py_round(s.gathering_quantity, 4),
                    "gathering_pct": pct(s.gathering_quantity),
                    "gathering_sources": srcs(&s.gathering_sources),
                    "rare_find": py_round(s.rare_find, 4),
                    "rare_find_pct": pct(s.rare_find),
                    "rare_find_sources": srcs(&s.rare_find_sources),
                    "processing": py_round(s.processing, 4),
                    "processing_pct": pct(s.processing),
                    "processing_sources": srcs(&s.processing_sources),
                    "level_bonus": py_round(s.level_bonus, 2),
                    "level_sources": srcs(&s.level_sources),
                    "is_gathering": is_gathering(hrid),
                })
            })
            .collect();
        rows.sort_by(|a, b| {
            let (x, y) = (a["level"].as_f64().unwrap_or(0.0), b["level"].as_f64().unwrap_or(0.0));
            y.partial_cmp(&x).unwrap_or(std::cmp::Ordering::Equal)
        });
        rows
    }

    fn stats_for_action_type(&self, action_type: &str) -> Option<&SkillStats> {
        let (skill, _) = SKILL_TO_ACTION_TYPE.iter().find(|(_, a)| *a == action_type)?;
        self.skill_stats.get(*skill)
    }

    /// `1 / speed / (1 + efficiency)`; 1.0 for unmodelled action types.
    pub fn get_action_time_multiplier(&self, action_type: &str) -> f64 {
        let Some(s) = self.stats_for_action_type(action_type) else { return 1.0 };
        let speed_mult = if s.speed > 0.0 { 1.0 / s.speed } else { 1.0 };
        speed_mult * (1.0 / (1.0 + s.efficiency))
    }

    pub fn get_ingredient_multiplier(&self, action_type: &str) -> f64 {
        self.stats_for_action_type(action_type).map_or(1.0, |s| 1.0 - s.artisan)
    }

    pub fn get_output_multiplier(&self, action_type: &str) -> f64 {
        self.stats_for_action_type(action_type).map_or(1.0, |s| 1.0 + s.gourmet)
    }

    pub fn get_gathering_multiplier(&self, skill_hrid: &str) -> f64 {
        self.skill_stats.get(skill_hrid).map_or(1.0, |s| 1.0 + s.gathering_quantity)
    }

    pub fn get_rare_find_multiplier(&self, skill_hrid: &str) -> f64 {
        self.skill_stats.get(skill_hrid).map_or(1.0, |s| 1.0 + s.rare_find)
    }

    pub fn get_processing_fraction(&self, skill_hrid: &str) -> f64 {
        self.skill_stats.get(skill_hrid).map_or(0.0, |s| s.processing)
    }

    /// `max(level, required) + level_bonus`; just `required` for unmodelled skills.
    pub fn get_effective_level(&self, skill_hrid: &str, required_level: f64) -> f64 {
        match self.skill_stats.get(skill_hrid) {
            None => required_level,
            Some(s) => s.level_f64().max(required_level) + s.level_bonus,
        }
    }

    /// Catalytic tea (+ pouch share): additive to the catalyst multiplier.
    pub fn get_alchemy_success_bonus(&self) -> (f64, Vec<BonusSource>) {
        let mut total = 0.0;
        let mut sources = Vec::new();
        let buffs = arr(child(child(self.char(), "consumableActionTypeBuffsMap"), "/action_types/alchemy"));
        for b in buffs {
            if b.get("typeHrid").and_then(Value::as_str) != Some("/buff_types/alchemy_success") {
                continue;
            }
            let bonus = num(b, "ratioBoost");
            if bonus <= 0.0 {
                continue;
            }
            let hrid = b.get("uniqueHrid").and_then(Value::as_str).unwrap_or("");
            let tea = if hrid.is_empty() { "Catalytic Tea".to_string() } else { hrid_title(hrid) };
            let (dc, pouch) = self.get_drink_concentration();
            total += bonus;
            if dc > 0.0 {
                let base = bonus / (1.0 + dc);
                sources.push(src("tea", &tea, base));
                sources.push(src("pouch", pouch.unwrap_or(""), bonus - base));
            } else {
                sources.push(src("tea", &tea, bonus));
            }
        }
        (total, sources)
    }
}

/// slot -> (item hrid, enhancement level), in slot order.
pub type Items = IndexMap<String, (String, i64)>;

const TWO_HAND: &str = "/item_locations/two_hand";
const ONE_HANDS: [&str; 2] = ["/item_locations/main_hand", "/item_locations/off_hand"];

/// A missing `count` is one copy (snapshots that omit it); null or 0 is not held.
fn held(it: &Value) -> bool {
    it.get("count").is_none_or(|c| py_int(c) > 0)
}

/// What is worn now: every item in a non-inventory location with count > 0, or no count.
pub fn worn_items(character: &Value) -> Items {
    let mut out = Items::new();
    for it in arr(child(character, "characterItems")) {
        let loc = it.get("itemLocationHrid").and_then(Value::as_str).unwrap_or("");
        if loc.is_empty() || loc == "/item_locations/inventory" || !held(it) {
            continue;
        }
        let hrid = it.get("itemHrid").and_then(Value::as_str).unwrap_or("").to_string();
        out.insert(loc.to_string(), (hrid, py_int(child(it, "enhancementLevel"))));
    }
    out
}

/// The level the loadout equips for `item_hrid`: the highest held copy, or under `exact` only a held
/// copy at that level. None when there is no such copy; the game then leaves the slot alone.
fn held_level(character: &Value, item_hrid: &str, exact: Option<i64>) -> Option<i64> {
    arr(child(character, "characterItems"))
        .iter()
        .filter(|it| it.get("itemHrid").and_then(Value::as_str) == Some(item_hrid) && held(it))
        .map(|it| py_int(child(it, "enhancementLevel")))
        .filter(|l| exact.is_none_or(|e| *l == e))
        .max()
}

/// `_resolve_loadout_items`: only the pieces the loadout itself names and the character holds, in
/// `wearableMap` order. Each is `<charID>::<source>::<itemHrid>::<enhanceLevel>`; the level is the
/// encoded one under `useExactEnhancement`, else the highest held copy. A piece with no such copy is
/// skipped, so the worn piece stays in its slot (for the exact case this is an assumption [U]).
pub fn loadout_own_items(character: &Value, loadout: &Value) -> Items {
    let use_exact = truthy(child(loadout, "useExactEnhancement"));
    let mut out = Items::new();
    let Some(map) = child(loadout, "wearableMap").as_object() else { return out };
    for (slot, item_str) in map {
        let Some(s) = item_str.as_str().filter(|s| !s.is_empty()) else { continue };
        let parts: Vec<&str> = s.split("::").collect();
        if parts.len() < 4 || parts[2].is_empty() {
            continue;
        }
        let encoded = py_int_str(parts[3]).unwrap_or(0);
        let Some(lvl) = held_level(character, parts[2], use_exact.then_some(encoded)) else { continue };
        out.insert(slot.clone(), (parts[2].to_string(), lvl));
    }
    out
}

/// What the character wears once the loadout is equipped: the loadout's own pieces, and the worn
/// piece in every slot the loadout leaves empty (listed in `wearableMap` order, then the worn slots
/// it does not list). The snapshot's worn gear is the best estimate of what stays in such a slot;
/// it depends on what was worn before the swap. A two-hander from the loadout drops worn main- and
/// off-hand pieces, and a main- or off-hand from it drops a worn two-hander (an assumption; not captured).
pub fn resolve_loadout_items(character: &Value, loadout: &Value) -> Items {
    let own = loadout_own_items(character, loadout);
    let mut worn = worn_items(character);
    if own.contains_key(TWO_HAND) {
        ONE_HANDS.iter().for_each(|s| {
            worn.shift_remove(*s);
        });
    }
    if ONE_HANDS.iter().any(|s| own.contains_key(*s)) {
        worn.shift_remove(TWO_HAND);
    }
    let mut out = Items::new();
    let listed = child(loadout, "wearableMap").as_object().map(|m| m.keys().cloned().collect::<Vec<_>>()).unwrap_or_default();
    for slot in listed.iter().chain(worn.keys()) {
        if out.contains_key(slot) {
            continue;
        }
        if let Some(v) = own.get(slot).or_else(|| worn.get(slot)) {
            out.insert(slot.clone(), v.clone());
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Arc;

    /// A tiny catalogue + character: a Guzzling Pouch +5 and catalytic tea on alchemy.
    pub(crate) fn sample_gdc(with_alchemy_buffs: bool) -> Gdc {
        let mut table = vec![0.0; 21];
        table[5] = 6.0;
        let data = json!({
            "itemDetailMap": {
                "/items/guzzling_pouch": {"name": "Guzzling Pouch", "equipmentDetail": {
                    "type": "/equipment_types/pouch",
                    "noncombatStats": {"drinkConcentration": 0.1},
                    "noncombatEnhancementBonuses": {"drinkConcentration": 0.002}}},
            },
            "actionDetailMap": {},
            "enhancementLevelTotalBonusMultiplierTable": table,
        });
        let mut ch = json!({
            "characterSkills": [{"skillHrid": "/skills/alchemy", "level": 50, "experience": 1}],
            "characterItems": [{"itemHrid": "/items/guzzling_pouch", "enhancementLevel": 5, "count": 1,
                                "itemLocationHrid": "/item_locations/pouch"}],
            "consumableActionTypeBuffsMap": {"/action_types/alchemy": [
                {"typeHrid": "/buff_types/alchemy_success", "uniqueHrid": "/buff_uniques/catalytic_tea",
                 "ratioBoost": 0.0556, "flatBoost": 0}]},
        });
        if !with_alchemy_buffs {
            ch["consumableActionTypeBuffsMap"] = json!({});
        }
        Gdc::new(Arc::new(data), Arc::new(ch))
    }

    #[test]
    fn alchemy_bonus_from_catalytic_tea() {
        let g = sample_gdc(true);
        let (bonus, sources) = CharacterStats::new(&g).get_alchemy_success_bonus();
        assert!((bonus - 0.0556).abs() < 1e-12);
        let tea: Vec<_> = sources.iter().filter(|s| s.source == "tea").collect();
        assert_eq!(tea.len(), 1);
        assert!(tea[0].name.contains("Catalytic Tea"));
    }

    #[test]
    fn alchemy_bonus_includes_pouch() {
        let g = sample_gdc(true);
        let (bonus, sources) = CharacterStats::new(&g).get_alchemy_success_bonus();
        let pouch: Vec<_> = sources.iter().filter(|s| s.source == "pouch").collect();
        assert_eq!(pouch.len(), 1);
        assert!(pouch[0].name.contains("Guzzling Pouch"));
        let total: f64 = sources.iter().map(|s| s.value).sum();
        assert!((total - bonus).abs() < 1e-12);
    }

    #[test]
    fn drink_concentration_with_guzzling_pouch() {
        let g = sample_gdc(true);
        let cs = CharacterStats::new(&g);
        let (dc, name) = cs.get_drink_concentration();
        assert!((dc - (0.1 + 0.002 * 6.0)).abs() < 1e-12);
        assert_eq!(name, Some("Guzzling Pouch +5"));
    }

    #[test]
    fn drink_concentration_ignores_a_pouch_in_the_inventory() {
        let base = sample_gdc(true);
        let pouch = |loc: &str, lvl: i64| json!({"itemHrid": "/items/guzzling_pouch", "enhancementLevel": lvl, "count": 1, "itemLocationHrid": loc});
        let dc = |its: Value| {
            let mut ch = (*base.character).clone();
            ch["characterItems"] = its;
            let g = Gdc::new(base.data.clone(), Arc::new(ch));
            let cs = CharacterStats::new(&g);
            let (dc, name) = cs.get_drink_concentration();
            (dc, name.map(str::to_string))
        };
        assert_eq!(dc(json!([pouch("/item_locations/inventory", 5), pouch(POUCH_LOCATION, 0)])), (0.1, Some("Guzzling Pouch".into())));
        assert_eq!(dc(json!([pouch("/item_locations/inventory", 5)])), (0.0, None));
    }

    #[test]
    fn alchemy_bonus_zero_without_buff() {
        let g = sample_gdc(false);
        let (bonus, sources) = CharacterStats::new(&g).get_alchemy_success_bonus();
        assert_eq!(bonus, 0.0);
        assert!(sources.is_empty());
    }

    #[test]
    fn effective_level_and_unmodelled_defaults() {
        let g = sample_gdc(true);
        let cs = CharacterStats::new(&g);
        assert_eq!(cs.get_effective_level("/skills/alchemy", 60.0), 60.0);
        assert_eq!(cs.get_effective_level("/skills/alchemy", 0.0), 50.0);
        assert_eq!(cs.get_effective_level("/skills/attack", 7.0), 7.0);
        assert_eq!(cs.get_action_time_multiplier("/action_types/combat"), 1.0);
        let rows = cs.get_stats_summary();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["speed_pct"], "+0.0%");
        assert_eq!(rows[0]["artisan_pct"], "-");
    }

    fn loadout_character(worn: Value, owned: Value) -> Value {
        let mut items: Vec<Value> = worn.as_array().unwrap().iter().map(|w| {
            json!({"itemHrid": w[1], "itemLocationHrid": w[0], "enhancementLevel": w[2], "count": 1})
        }).collect();
        items.extend(owned.as_array().unwrap().iter().map(|o| {
            json!({"itemHrid": o[0], "itemLocationHrid": "/item_locations/inventory", "enhancementLevel": o[1], "count": o[2]})
        }));
        json!({"characterItems": items})
    }

    fn items(pairs: &[(&str, &str, i64)]) -> Items {
        pairs.iter().map(|(s, h, l)| (s.to_string(), (h.to_string(), *l))).collect()
    }

    #[test]
    fn an_empty_loadout_slot_keeps_the_worn_piece() {
        let ch = loadout_character(
            json!([["/item_locations/legs", "/items/legs_a", 3], ["/item_locations/body", "/items/body_a", 2],
                   ["/item_locations/milking_tool", "/items/brush_old", 1]]),
            // A brush at +7 with count 0 is not owned; +4 is the highest owned copy.
            json!([["/items/brush", 4, 1], ["/items/brush", 2, 1], ["/items/brush", 7, 0]]),
        );
        let lo = json!({"wearableMap": {"/item_locations/milking_tool": "1::/item_locations/inventory::/items/brush::2",
                                        "/item_locations/legs": ""}});
        let want = items(&[("/item_locations/milking_tool", "/items/brush", 4), ("/item_locations/legs", "/items/legs_a", 3),
                           ("/item_locations/body", "/items/body_a", 2)]);
        assert_eq!(resolve_loadout_items(&ch, &lo), want);
        assert_eq!(loadout_own_items(&ch, &lo), items(&[("/item_locations/milking_tool", "/items/brush", 4)]));
        let mut exact = lo.clone();
        exact["useExactEnhancement"] = json!(true);
        assert_eq!(resolve_loadout_items(&ch, &exact)["/item_locations/milking_tool"], ("/items/brush".to_string(), 2));
    }

    #[test]
    fn a_missing_count_is_one_copy_and_null_or_zero_is_none() {
        let inv = "/item_locations/inventory";
        let ch = json!({"characterItems": [
            {"itemHrid": "/items/legs_a", "itemLocationHrid": "/item_locations/legs", "enhancementLevel": 3},
            {"itemHrid": "/items/hat", "itemLocationHrid": "/item_locations/head", "enhancementLevel": 1, "count": 0},
            {"itemHrid": "/items/brush", "itemLocationHrid": inv, "enhancementLevel": 4},
            {"itemHrid": "/items/brush", "itemLocationHrid": inv, "enhancementLevel": 7, "count": 0},
            {"itemHrid": "/items/brush", "itemLocationHrid": inv, "enhancementLevel": 9, "count": null},
            {"itemHrid": "/items/cape", "itemLocationHrid": "/item_locations/back", "enhancementLevel": 2, "count": null}]});
        let lo = json!({"wearableMap": {"/item_locations/milking_tool": "1::/item_locations/inventory::/items/brush::1"}});
        assert_eq!(resolve_loadout_items(&ch, &lo),
                   items(&[("/item_locations/milking_tool", "/items/brush", 4), ("/item_locations/legs", "/items/legs_a", 3)]));
    }

    #[test]
    fn a_loadout_two_hander_displaces_worn_main_and_off_hand() {
        let ch = loadout_character(
            json!([["/item_locations/main_hand", "/items/sword", 1], ["/item_locations/off_hand", "/items/shield", 2],
                   ["/item_locations/head", "/items/hat", 0]]),
            json!([["/items/bow", 5, 1]]),
        );
        let lo = json!({"wearableMap": {"/item_locations/two_hand": "1::/item_locations/inventory::/items/bow::5"}});
        assert_eq!(resolve_loadout_items(&ch, &lo),
                   items(&[("/item_locations/two_hand", "/items/bow", 5), ("/item_locations/head", "/items/hat", 0)]));
    }

    #[test]
    fn a_loadout_main_hand_displaces_a_worn_two_hander() {
        let ch = loadout_character(
            json!([["/item_locations/two_hand", "/items/bow", 5], ["/item_locations/head", "/items/hat", 0]]),
            json!([["/items/sword", 1, 1]]),
        );
        let lo = json!({"wearableMap": {"/item_locations/main_hand": "1::/item_locations/inventory::/items/sword::1"}});
        assert_eq!(resolve_loadout_items(&ch, &lo),
                   items(&[("/item_locations/main_hand", "/items/sword", 1), ("/item_locations/head", "/items/hat", 0)]));
    }

    #[test]
    fn a_loadout_piece_the_character_does_not_hold_leaves_the_worn_piece() {
        let ch = loadout_character(
            json!([["/item_locations/milking_tool", "/items/brush_old", 1], ["/item_locations/main_hand", "/items/sword", 1]]),
            json!([["/items/brush", 4, 1], ["/items/brush", 7, 0]]),
        );
        let lo = |tool: &str, exact: bool| json!({"useExactEnhancement": exact, "wearableMap": {
            "/item_locations/milking_tool": format!("1::/item_locations/inventory::{tool}"),
            "/item_locations/two_hand": "1::/item_locations/inventory::/items/bow::5"}});
        // Not held at all; held only with count 0 at the exact level; held only at another level under exact.
        for l in [lo("/items/no_such_brush::3", false), lo("/items/brush::7", true), lo("/items/brush::2", true)] {
            assert!(loadout_own_items(&ch, &l).is_empty());
            // The unheld two-hander does not displace the worn main hand either.
            assert_eq!(resolve_loadout_items(&ch, &l), worn_items(&ch));
        }
        let tool4 = items(&[("/item_locations/milking_tool", "/items/brush", 4)]);
        assert_eq!(loadout_own_items(&ch, &lo("/items/brush::4", true)), tool4);
        assert_eq!(loadout_own_items(&ch, &lo("/items/brush::1", false)), tool4);
    }

    /// The Phase 1 parity fixture (`econ_parity_expected.py fixture`), pasted verbatim, plus (Phase 3) held
    /// copies of the two loadout pieces it names (Trainee Milking Charm +2, Chef's Hat +1), so they stay equipped.
    pub(crate) fn parity_gdc() -> Gdc {
        let data: Value = serde_json::from_str(r#"{"itemDetailMap": {"/items/milk": {"hrid": "/items/milk", "name": "Milk", "itemLevel": 1, "sellPrice": 3, "alchemyDetail": {"transmuteSuccessRate": 0.5, "transmuteDropTable": [{"itemHrid": "/items/cheese", "dropRate": 1.0, "minCount": 1, "maxCount": 1}], "bulkMultiplier": 2, "decomposeItems": [{"itemHrid": "/items/milking_essence", "count": 3}]}}, "/items/cheese": {"hrid": "/items/cheese", "name": "Cheese", "sellPrice": 8, "alchemyDetail": null}, "/items/egg": {"hrid": "/items/egg", "name": "Egg"}, "/items/wheat": {"hrid": "/items/wheat", "name": "Wheat"}, "/items/donut": {"hrid": "/items/donut", "name": "Donut"}, "/items/tonic": {"hrid": "/items/tonic", "name": "Tonic"}, "/items/star_shard": {"hrid": "/items/star_shard", "name": "Star Shard"}, "/items/relic": {"hrid": "/items/relic", "name": "Relic"}, "/items/relic_blade": {"hrid": "/items/relic_blade", "name": "Relic Blade"}, "/items/milking_essence": {"hrid": "/items/milking_essence", "name": "Milking Essence"}, "/items/cheese_sword": {"hrid": "/items/cheese_sword", "name": "Cheese Sword", "itemLevel": 5, "sortIndex": 20, "categoryHrid": "/item_categories/equipment", "sellPrice": 100, "enhancementCosts": [{"itemHrid": "/items/cheese", "count": 2}, {"itemHrid": "/items/coin", "count": 10}], "protectionItemHrids": ["/items/cheese_sword", "/items/cheese_sword_refined", "/items/egg"]}, "/items/cheese_sword_refined": {"hrid": "/items/cheese_sword_refined", "name": "Cheese Sword Refined", "sellPrice": 1}, "/items/verdant_sword": {"hrid": "/items/verdant_sword", "name": "Verdant Sword", "itemLevel": 30, "sortIndex": 10, "categoryHrid": "/item_categories/equipment", "enhancementCosts": [{"itemHrid": "/items/cheese", "count": 2}, {"itemHrid": "/items/coin", "count": 10}]}, "/items/cheese_brush": {"hrid": "/items/cheese_brush", "name": "Cheese Brush", "equipmentDetail": {"type": "/equipment_types/milking_tool", "noncombatStats": {"milkingSpeed": 0.15}, "noncombatEnhancementBonuses": {"milkingSpeed": 0.003}}}, "/items/dairy_top": {"hrid": "/items/dairy_top", "name": "Dairyhand's Top", "equipmentDetail": {"type": "/equipment_types/body", "noncombatStats": {"milkingEfficiency": 0.1, "milkingRareFind": 0.02}, "noncombatEnhancementBonuses": {"milkingEfficiency": 0.002, "milkingRareFind": 0.0004}}}, "/items/trainee_milking_charm": {"hrid": "/items/trainee_milking_charm", "name": "Trainee Milking Charm", "equipmentDetail": {"type": "/equipment_types/charm", "noncombatStats": {"milkingEfficiency": 0.01}, "noncombatEnhancementBonuses": {"milkingEfficiency": 0.001}}}, "/items/chef_hat": {"hrid": "/items/chef_hat", "name": "Chef's Hat", "equipmentDetail": {"type": "/equipment_types/head", "noncombatStats": {"cookingEfficiency": 0.08}, "noncombatEnhancementBonuses": {"cookingEfficiency": 0.0016}}}, "/items/philosophers_necklace": {"hrid": "/items/philosophers_necklace", "name": "Philosopher's Necklace", "equipmentDetail": {"type": "/equipment_types/neck", "noncombatStats": {"skillingSpeed": 0.04, "skillingEfficiency": 0.02, "skillingRareFind": 0.01, "skillingExperience": 0.03}, "noncombatEnhancementBonuses": {"skillingSpeed": 0.004, "skillingEfficiency": 0.002, "skillingRareFind": 0.001, "skillingExperience": 0.003}}}, "/items/guzzling_pouch": {"hrid": "/items/guzzling_pouch", "name": "Guzzling Pouch", "equipmentDetail": {"type": "/equipment_types/pouch", "noncombatStats": {"drinkConcentration": 0.1}, "noncombatEnhancementBonuses": {"drinkConcentration": 0.002}}}, "/items/cheese_enhancer": {"hrid": "/items/cheese_enhancer", "name": "Cheese Enhancer", "sortIndex": 2, "equipmentDetail": {"type": "/equipment_types/enhancing_tool", "noncombatStats": {"enhancingSuccess": 0.006}, "noncombatEnhancementBonuses": {"enhancingSuccess": 0.00012}}}, "/items/holy_enhancer": {"hrid": "/items/holy_enhancer", "name": "Holy Enhancer", "sortIndex": 1, "equipmentDetail": {"type": "/equipment_types/enhancing_tool", "noncombatStats": {"enhancingSuccess": 0.036, "enhancingExperience": 0.02}, "noncombatEnhancementBonuses": {"enhancingSuccess": 0.00072}}}, "/items/enchanted_gloves": {"hrid": "/items/enchanted_gloves", "name": "Enchanted Gloves", "equipmentDetail": {"type": "/equipment_types/hands", "noncombatStats": {"enhancingSpeed": 0.1}, "noncombatEnhancementBonuses": {"enhancingSpeed": 0.002}}}, "/items/enhancers_top": {"hrid": "/items/enhancers_top", "name": "Enhancer's Top", "equipmentDetail": {"type": "/equipment_types/body", "noncombatStats": {"enhancingSpeed": 0.05}, "noncombatEnhancementBonuses": {"enhancingSpeed": 0.001}}}, "/items/enhancers_bottoms": {"hrid": "/items/enhancers_bottoms", "name": "Enhancer's Bottoms", "equipmentDetail": {"type": "/equipment_types/legs", "noncombatStats": {"enhancingSpeed": 0.05, "enhancingExperience": 0.04}, "noncombatEnhancementBonuses": {"enhancingSpeed": 0.001, "enhancingExperience": 0.0008}}}, "/items/advanced_enhancing_charm": {"hrid": "/items/advanced_enhancing_charm", "name": "Advanced Enhancing Charm", "equipmentDetail": {"type": "/equipment_types/charm", "noncombatStats": {"enhancingExperience": 0.03}, "noncombatEnhancementBonuses": {"enhancingExperience": 0.003}}}, "/items/enhancing_cape": {"hrid": "/items/enhancing_cape", "name": "Enhancing Cape", "equipmentDetail": {"type": "/equipment_types/back", "noncombatStats": {"enhancingSpeed": 0.05, "enhancingExperience": 0.01}, "noncombatEnhancementBonuses": {"enhancingSpeed": 0.001, "enhancingExperience": 0.0002}}}, "/items/mirror_of_protection": {"hrid": "/items/mirror_of_protection", "name": "Mirror Of Protection", "sellPrice": 5000}, "/items/philosophers_mirror": {"hrid": "/items/philosophers_mirror", "name": "Philosophers Mirror", "sellPrice": 9000}, "/items/enhancing_essence": {"hrid": "/items/enhancing_essence", "name": "Enhancing Essence", "sellPrice": 40}, "/items/catalyst_of_decomposition": {"hrid": "/items/catalyst_of_decomposition", "name": "Catalyst Of Decomposition", "sellPrice": 60}, "/items/prime_catalyst": {"hrid": "/items/prime_catalyst", "name": "Prime Catalyst", "sellPrice": 90}}, "actionDetailMap": {"/actions/milking/cow": {"hrid": "/actions/milking/cow", "type": "/action_types/milking", "baseTimeCost": 6000000000, "levelRequirement": {"skillHrid": "/skills/milking", "level": 1}, "dropTable": [{"itemHrid": "/items/milk", "dropRate": 1.0, "minCount": 1, "maxCount": 2}], "rareDropTable": [{"itemHrid": "/items/star_shard", "dropRate": 0.01, "minCount": 1, "maxCount": 1}]}, "/actions/milking/big_cow": {"hrid": "/actions/milking/big_cow", "type": "/action_types/milking", "baseTimeCost": 9000000000, "levelRequirement": {"skillHrid": "/skills/milking", "level": 40}, "dropTable": [{"itemHrid": "/items/milk", "dropRate": 1.0, "minCount": 2, "maxCount": 2}]}, "/actions/milking/twin_cow": {"hrid": "/actions/milking/twin_cow", "type": "/action_types/milking", "baseTimeCost": 20000000000, "levelRequirement": {"skillHrid": "/skills/milking", "level": 60}, "dropTable": [{"itemHrid": "/items/milk", "dropRate": 1.0, "minCount": 2, "maxCount": 2}]}, "/actions/foraging/farm": {"hrid": "/actions/foraging/farm", "type": "/action_types/foraging", "baseTimeCost": 10000000000, "levelRequirement": {"skillHrid": "/skills/foraging", "level": 1}, "dropTable": [{"itemHrid": "/items/egg", "dropRate": 0.5, "minCount": 1, "maxCount": 3}, {"itemHrid": "/items/wheat", "dropRate": 1.0, "minCount": 1, "maxCount": 1}], "rareDropTable": [{"itemHrid": "/items/star_shard", "dropRate": 0.02, "minCount": 1, "maxCount": 1}]}, "/actions/cheesesmithing/cheese": {"hrid": "/actions/cheesesmithing/cheese", "type": "/action_types/cheesesmithing", "baseTimeCost": 8000000000, "levelRequirement": {"skillHrid": "/skills/cheesesmithing", "level": 1}, "function": "/action_functions/production", "inputItems": [{"itemHrid": "/items/milk", "count": 2}], "outputItems": [{"itemHrid": "/items/cheese", "count": 1}]}, "/actions/cheesesmithing/cheese_sword": {"hrid": "/actions/cheesesmithing/cheese_sword", "type": "/action_types/cheesesmithing", "baseTimeCost": 12000000000, "levelRequirement": {"skillHrid": "/skills/cheesesmithing", "level": 5}, "function": "/action_functions/production", "inputItems": [{"itemHrid": "/items/cheese", "count": 10}], "outputItems": [{"itemHrid": "/items/cheese_sword", "count": 1}]}, "/actions/cheesesmithing/verdant_sword": {"hrid": "/actions/cheesesmithing/verdant_sword", "type": "/action_types/cheesesmithing", "baseTimeCost": 20000000000, "levelRequirement": {"skillHrid": "/skills/cheesesmithing", "level": 30}, "function": "/action_functions/production", "inputItems": [{"itemHrid": "/items/cheese", "count": 20}], "upgradeItemHrid": "/items/cheese_sword", "outputItems": [{"itemHrid": "/items/verdant_sword", "count": 1}]}, "/actions/cooking/donut": {"hrid": "/actions/cooking/donut", "type": "/action_types/cooking", "baseTimeCost": 2500000000, "levelRequirement": {"skillHrid": "/skills/cooking", "level": 10}, "function": "/action_functions/production", "inputItems": [{"itemHrid": "/items/egg", "count": 1}, {"itemHrid": "/items/wheat", "count": 2}], "outputItems": [{"itemHrid": "/items/donut", "count": 2}]}, "/actions/crafting/tonic": {"hrid": "/actions/crafting/tonic", "type": "/action_types/crafting", "baseTimeCost": 4000000000, "levelRequirement": {"skillHrid": "/skills/crafting", "level": 1}, "inputItems": [{"itemHrid": "/items/relic", "count": 1}], "outputItems": [{"itemHrid": "/items/tonic", "count": 1}]}, "/actions/brewing/tonic": {"hrid": "/actions/brewing/tonic", "type": "/action_types/brewing", "baseTimeCost": 10000000000, "levelRequirement": {"skillHrid": "/skills/brewing", "level": 1}, "inputItems": [{"itemHrid": "/items/wheat", "count": 1}], "outputItems": [{"itemHrid": "/items/tonic", "count": 1}]}, "/actions/crafting/relic_blade": {"hrid": "/actions/crafting/relic_blade", "type": "/action_types/crafting", "baseTimeCost": 15000000000, "levelRequirement": {"skillHrid": "/skills/crafting", "level": 1}, "inputItems": [{"itemHrid": "/items/relic", "count": 1}, {"itemHrid": "/items/cheese", "count": 1}], "outputItems": [{"itemHrid": "/items/relic_blade", "count": 1}]}}, "enhancementLevelTotalBonusMultiplierTable": [0, 1, 2.1, 3.3, 4.6, 6, 7.5, 9.1, 10.8, 12.6, 14.5, 16.7, 19.2, 22, 25.1, 28.5, 32.2, 36.2, 40.5, 45.1, 50]}"#).unwrap();
        let ch: Value = serde_json::from_str(r#"{"characterSkills": [{"skillHrid": "/skills/attack", "level": 10, "experience": 1}, {"skillHrid": "/skills/milking", "level": 50, "experience": 1}, {"skillHrid": "/skills/foraging", "level": 40, "experience": 1}, {"skillHrid": "/skills/cheesesmithing", "level": 20, "experience": 1}, {"skillHrid": "/skills/cooking", "level": 30, "experience": 1}, {"skillHrid": "/skills/enhancing", "level": 45, "experience": 1}], "characterItems": [{"itemHrid": "/items/milk", "itemLocationHrid": "/item_locations/inventory", "enhancementLevel": 0, "count": 100}, {"itemHrid": "/items/cheese", "itemLocationHrid": "/item_locations/inventory", "enhancementLevel": 0, "count": 50}, {"itemHrid": "/items/relic", "itemLocationHrid": "/item_locations/inventory", "enhancementLevel": 0, "count": 2}, {"itemHrid": "/items/donut", "itemLocationHrid": "/item_locations/inventory", "enhancementLevel": 0, "count": 4}, {"itemHrid": "/items/cheese_brush", "itemLocationHrid": "/item_locations/inventory", "enhancementLevel": 1, "count": 1}, {"itemHrid": "/items/cheese_brush", "itemLocationHrid": "/item_locations/inventory", "enhancementLevel": 3, "count": 1}, {"itemHrid": "/items/dairy_top", "itemLocationHrid": "/item_locations/inventory", "enhancementLevel": 2, "count": 1}, {"itemHrid": "/items/chef_hat", "itemLocationHrid": "/item_locations/inventory", "enhancementLevel": 4, "count": 1}, {"itemHrid": "/items/trainee_milking_charm", "itemLocationHrid": "/item_locations/inventory", "enhancementLevel": 2, "count": 1}, {"itemHrid": "/items/chef_hat", "itemLocationHrid": "/item_locations/inventory", "enhancementLevel": 1, "count": 1}, {"itemHrid": "/items/guzzling_pouch", "itemLocationHrid": "/item_locations/pouch", "enhancementLevel": 5, "count": 1}, {"itemHrid": "/items/philosophers_necklace", "itemLocationHrid": "/item_locations/neck", "enhancementLevel": 2, "count": 1}, {"itemHrid": "/items/holy_enhancer", "itemLocationHrid": "/item_locations/enhancing_tool", "enhancementLevel": 4, "count": 1}, {"itemHrid": "/items/enchanted_gloves", "itemLocationHrid": "/item_locations/hands", "enhancementLevel": 3, "count": 1}, {"itemHrid": "/items/enhancers_top", "itemLocationHrid": "/item_locations/body", "enhancementLevel": 1, "count": 1}, {"itemHrid": "/items/enhancers_bottoms", "itemLocationHrid": "/item_locations/legs", "enhancementLevel": 6, "count": 1}, {"itemHrid": "/items/advanced_enhancing_charm", "itemLocationHrid": "/item_locations/charm", "enhancementLevel": 2, "count": 1}], "characterLoadoutMap": {"11": {"actionTypeHrid": "/action_types/milking", "isDefault": false, "wearableMap": {"/item_locations/milking_tool": "1::/item_locations/inventory::/items/cheese_brush::0"}}, "22": {"actionTypeHrid": "/action_types/milking", "isDefault": true, "useExactEnhancement": false, "wearableMap": {"/item_locations/milking_tool": "1::/item_locations/inventory::/items/cheese_brush::1", "/item_locations/body": "1::/item_locations/inventory::/items/dairy_top::0", "/item_locations/neck": "1::/item_locations/inventory::/items/philosophers_necklace::0", "/item_locations/feet": "", "/item_locations/charm": "1::/item_locations/inventory::/items/trainee_milking_charm::2", "/item_locations/ring": "1::/item_locations/inventory::/items/no_such_ring::4"}}, "33": {"actionTypeHrid": "/action_types/cooking", "isDefault": false, "useExactEnhancement": true, "wearableMap": {"/item_locations/head": "1::/item_locations/inventory::/items/chef_hat::1"}}}, "characterHouseRoomMap": {"/house_rooms/observatory": {"level": 3}}, "actionTypeDrinkSlotsMap": {"/action_types/enhancing": [{"itemHrid": "/items/ultra_enhancing_tea", "isActive": true}, {"itemHrid": "/items/blessed_tea", "isActive": true}, {"itemHrid": "/items/wisdom_tea", "isActive": false}, null]}, "noncombatStats": {"gatheringQuantity": 0.08}, "communityActionTypeBuffsMap": {"/action_types/milking": [{"typeHrid": "/buff_types/gathering", "uniqueHrid": "/buff_uniques/gathering_community_buff", "flatBoost": 0.2, "ratioBoost": 0}], "/action_types/cheesesmithing": [{"typeHrid": "/buff_types/efficiency", "uniqueHrid": "/buff_uniques/production_efficiency_community_buff", "flatBoost": 0.14, "ratioBoost": 0}], "/action_types/enhancing": [{"typeHrid": "/buff_types/action_speed", "uniqueHrid": "/buff_uniques/enhancing_community_buff", "flatBoost": 0.245, "ratioBoost": 0}, {"typeHrid": "/buff_types/wisdom", "uniqueHrid": "/buff_uniques/experience_community_buff", "flatBoost": 0.22, "ratioBoost": 0}]}, "houseActionTypeBuffsMap": {"/action_types/milking": [{"typeHrid": "/buff_types/efficiency", "uniqueHrid": "/buff_uniques/dairy_barn", "flatBoost": 0.06, "ratioBoost": 0}, {"typeHrid": "/buff_types/rare_find", "uniqueHrid": "", "flatBoost": 0.008, "ratioBoost": 0}, {"typeHrid": "/buff_types/wisdom", "uniqueHrid": "", "flatBoost": 0.002, "ratioBoost": 0}]}, "achievementActionTypeBuffsMap": {"/action_types/milking": [{"typeHrid": "/buff_types/gathering", "uniqueHrid": "/buff_uniques/achievement_gathering", "flatBoost": 0.02, "ratioBoost": 0}], "/action_types/enhancing": [{"typeHrid": "/buff_types/enhancing_success", "uniqueHrid": "/buff_uniques/achievement_champion_enhancing_success", "flatBoost": 0, "ratioBoost": 0.002}]}, "mooPassActionTypeBuffsMap": {"/action_types/foraging": [{"typeHrid": "/buff_types/rare_find", "uniqueHrid": "", "flatBoost": 0.05, "ratioBoost": 0}, {"typeHrid": "/buff_types/efficiency", "uniqueHrid": "/buff_uniques/zero", "flatBoost": 0, "ratioBoost": 0}]}, "guildActionTypeBuffsMap": {"/action_types/milking": [{"typeHrid": "/buff_types/action_speed", "uniqueHrid": "/buff_uniques/guild_tempo", "flatBoost": 0.05, "ratioBoost": 0}]}, "personalActionTypeBuffsMap": {"/action_types/cooking": [{"typeHrid": "/buff_types/efficiency", "uniqueHrid": "/buff_uniques/personal_force", "flatBoost": 0, "ratioBoost": 0.03}]}, "consumableActionTypeBuffsMap": {"/action_types/milking": [{"typeHrid": "/buff_types/milking_level", "uniqueHrid": "/buff_uniques/milking_tea", "flatBoost": 3.336, "ratioBoost": 0}, {"typeHrid": "/buff_types/efficiency", "uniqueHrid": "/buff_uniques/milking_tea", "flatBoost": 0.02224, "ratioBoost": 0}, {"typeHrid": "/buff_types/efficiency", "uniqueHrid": "/buff_uniques/efficiency_tea", "flatBoost": 0.1112, "ratioBoost": 0}, {"typeHrid": "/buff_types/gathering", "uniqueHrid": "/buff_uniques/gathering_tea", "flatBoost": 0.1668, "ratioBoost": 0}, {"typeHrid": "/buff_types/processing", "uniqueHrid": "/buff_uniques/processing_tea", "flatBoost": 0.1668, "ratioBoost": 0}], "/action_types/cheesesmithing": [{"typeHrid": "/buff_types/artisan", "uniqueHrid": "/buff_uniques/artisan_tea", "flatBoost": 0.1112, "ratioBoost": 0}, {"typeHrid": "/buff_types/action_level", "uniqueHrid": "/buff_uniques/artisan_tea", "flatBoost": 5.56, "ratioBoost": 0}], "/action_types/cooking": [{"typeHrid": "/buff_types/gourmet", "uniqueHrid": "/buff_uniques/gourmet_tea", "flatBoost": 0.13344, "ratioBoost": 0}, {"typeHrid": "/buff_types/cooking_level", "uniqueHrid": "", "flatBoost": 3.336, "ratioBoost": 0}]}}"#).unwrap();
        Gdc::new(Arc::new(data), Arc::new(ch))
    }

    /// Python-parity equality: numbers as f64 within 1e-9 relative (absolute floor 1e-12, so 0 == 0.0);
    /// everything else exact, with equal array lengths and key sets.
    /// Null equals null also when a Rust NaN serialised to null (`json!(f64::NAN)` is null); that is safe
    /// here because every null in the Python expectations is an Option field.
    pub(crate) fn close(a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Number(x), Value::Number(y)) => {
                let (x, y) = (x.as_f64().unwrap(), y.as_f64().unwrap());
                (x - y).abs() <= (1e-9 * x.abs().max(y.abs())).max(1e-12)
            }
            (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| close(p, q)),
            (Value::Object(x), Value::Object(y)) => {
                x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| close(v, w)))
            }
            _ => a == b,
        }
    }

    // Python: cow/character_stats.py::CharacterStats on the parity fixture (Phase 1, cowstuff 1fb1e20)
    // Rust values for cooking (Phase 2): loadout "33" names only the head, so the worn Philosopher's Necklace +2
    // stays on for cooking. Python ignores worn gear in empty loadout slots.
    #[test]
    fn stats_summary_matches_python() {
        let g = parity_gdc();
        let cs = CharacterStats::new(&g);
        let want: Value = serde_json::from_str(r#"{"summary": [{"skill_hrid": "/skills/milking", "skill_name": "Milking", "level": 50, "speed": 1.2583, "speed_pct": "+25.8%", "speed_sources": [{"source": "equipment", "name": "Cheese Brush +3", "value": 0.1599}, {"source": "equipment", "name": "Philosopher's Necklace +2", "value": 0.0484}, {"source": "guild", "name": "Guild Tempo", "value": 0.05}], "efficiency": 0.3339, "efficiency_pct": "+33.4%", "efficiency_sources": [{"source": "house", "name": "Dairy Barn", "value": 0.06}, {"source": "tea", "name": "Milking Tea", "value": 0.019999999999999997}, {"source": "pouch", "name": "Guzzling Pouch +5", "value": 0.0022400000000000024}, {"source": "tea", "name": "Efficiency Tea", "value": 0.09999999999999999}, {"source": "pouch", "name": "Guzzling Pouch +5", "value": 0.011200000000000002}, {"source": "equipment", "name": "Dairyhand's Top +2", "value": 0.1042}, {"source": "equipment", "name": "Philosopher's Necklace +2", "value": 0.0242}, {"source": "equipment", "name": "Trainee Milking Charm +2", "value": 0.0121}], "artisan": 0.0, "artisan_pct": "-", "artisan_sources": [], "gourmet": 0.0, "gourmet_pct": "-", "gourmet_sources": [], "gathering": 0.4668, "gathering_pct": "+46.7%", "gathering_sources": [{"source": "equipment", "name": "Earrings/Ring", "value": 0.08}, {"source": "community", "name": "Gathering Community Buff", "value": 0.2}, {"source": "achievement", "name": "Achievement Gathering", "value": 0.02}, {"source": "tea", "name": "Gathering Tea", "value": 0.15}, {"source": "pouch", "name": "Guzzling Pouch +5", "value": 0.01680000000000001}], "rare_find": 0.0409, "rare_find_pct": "+4.1%", "rare_find_sources": [{"source": "equipment", "name": "Dairyhand's Top +2", "value": 0.02084}, {"source": "equipment", "name": "Philosopher's Necklace +2", "value": 0.0121}, {"source": "house", "name": "House Bonus", "value": 0.008}], "processing": 0.1668, "processing_pct": "+16.7%", "processing_sources": [{"source": "tea", "name": "Processing Tea", "value": 0.15}, {"source": "pouch", "name": "Guzzling Pouch +5", "value": 0.01680000000000001}], "level_bonus": 3.34, "level_sources": [{"source": "tea", "name": "Milking Tea", "value": 2.9999999999999996}, {"source": "pouch", "name": "Guzzling Pouch +5", "value": 0.3360000000000003}], "is_gathering": true}, {"skill_hrid": "/skills/enhancing", "skill_name": "Enhancing", "level": 45, "speed": 1.4601, "speed_pct": "+46.0%", "speed_sources": [{"source": "equipment", "name": "Enchanted Gloves +3", "value": 0.1066}, {"source": "equipment", "name": "Enhancer's Top +1", "value": 0.051000000000000004}, {"source": "equipment", "name": "Enhancer's Bottoms +6", "value": 0.0575}, {"source": "community", "name": "Enhancing Community Buff", "value": 0.245}], "efficiency": 0.0, "efficiency_pct": "+0.0%", "efficiency_sources": [], "artisan": 0.0, "artisan_pct": "-", "artisan_sources": [], "gourmet": 0.0, "gourmet_pct": "-", "gourmet_sources": [], "gathering": 0.0, "gathering_pct": "-", "gathering_sources": [], "rare_find": 0.0121, "rare_find_pct": "+1.2%", "rare_find_sources": [{"source": "equipment", "name": "Philosopher's Necklace +2", "value": 0.0121}], "processing": 0.0, "processing_pct": "-", "processing_sources": [], "level_bonus": 0.0, "level_sources": [], "is_gathering": false}, {"skill_hrid": "/skills/foraging", "skill_name": "Foraging", "level": 40, "speed": 1.0484, "speed_pct": "+4.8%", "speed_sources": [{"source": "equipment", "name": "Philosopher's Necklace +2", "value": 0.0484}], "efficiency": 0.0242, "efficiency_pct": "+2.4%", "efficiency_sources": [{"source": "equipment", "name": "Philosopher's Necklace +2", "value": 0.0242}], "artisan": 0.0, "artisan_pct": "-", "artisan_sources": [], "gourmet": 0.0, "gourmet_pct": "-", "gourmet_sources": [], "gathering": 0.08, "gathering_pct": "+8.0%", "gathering_sources": [{"source": "equipment", "name": "Earrings/Ring", "value": 0.08}], "rare_find": 0.0621, "rare_find_pct": "+6.2%", "rare_find_sources": [{"source": "equipment", "name": "Philosopher's Necklace +2", "value": 0.0121}, {"source": "moo_pass", "name": "Moo Pass Bonus", "value": 0.05}], "processing": 0.0, "processing_pct": "-", "processing_sources": [], "level_bonus": 0.0, "level_sources": [], "is_gathering": true}, {"skill_hrid": "/skills/cooking", "skill_name": "Cooking", "level": 30, "speed": 1.0484, "speed_pct": "+4.8%", "speed_sources": [{"source": "equipment", "name": "Philosopher's Necklace +2", "value": 0.0484}], "efficiency": 0.1358, "efficiency_pct": "+13.6%", "efficiency_sources": [{"source": "personal", "name": "Personal Force", "value": 0.03}, {"source": "equipment", "name": "Chef's Hat +1", "value": 0.0816}, {"source": "equipment", "name": "Philosopher's Necklace +2", "value": 0.0242}], "artisan": 0.0, "artisan_pct": "-", "artisan_sources": [], "gourmet": 0.1334, "gourmet_pct": "+13.3%", "gourmet_sources": [{"source": "tea", "name": "Gourmet Tea", "value": 0.12}, {"source": "pouch", "name": "Guzzling Pouch +5", "value": 0.013440000000000007}], "gathering": 0.0, "gathering_pct": "-", "gathering_sources": [], "rare_find": 0.0121, "rare_find_pct": "+1.2%", "rare_find_sources": [{"source": "equipment", "name": "Philosopher's Necklace +2", "value": 0.0121}], "processing": 0.0, "processing_pct": "-", "processing_sources": [], "level_bonus": 3.34, "level_sources": [{"source": "tea", "name": "Skill Tea", "value": 2.9999999999999996}, {"source": "pouch", "name": "Guzzling Pouch +5", "value": 0.3360000000000003}], "is_gathering": false}, {"skill_hrid": "/skills/cheesesmithing", "skill_name": "Cheesesmithing", "level": 20, "speed": 1.0484, "speed_pct": "+4.8%", "speed_sources": [{"source": "equipment", "name": "Philosopher's Necklace +2", "value": 0.0484}], "efficiency": 0.1642, "efficiency_pct": "+16.4%", "efficiency_sources": [{"source": "community", "name": "Production Efficiency Community Buff", "value": 0.14}, {"source": "equipment", "name": "Philosopher's Necklace +2", "value": 0.0242}], "artisan": 0.1112, "artisan_pct": "+11.1%", "artisan_sources": [{"source": "tea", "name": "Artisan Tea", "value": 0.09999999999999999}, {"source": "pouch", "name": "Guzzling Pouch +5", "value": 0.011200000000000002}], "gourmet": 0.0, "gourmet_pct": "-", "gourmet_sources": [], "gathering": 0.0, "gathering_pct": "-", "gathering_sources": [], "rare_find": 0.0121, "rare_find_pct": "+1.2%", "rare_find_sources": [{"source": "equipment", "name": "Philosopher's Necklace +2", "value": 0.0121}], "processing": 0.0, "processing_pct": "-", "processing_sources": [], "level_bonus": -5.56, "level_sources": [{"source": "tea", "name": "Artisan Tea", "value": -4.999999999999999}, {"source": "pouch", "name": "Guzzling Pouch +5", "value": -0.5600000000000005}], "is_gathering": false}], "all_stats_keys": ["/skills/milking", "/skills/foraging", "/skills/cheesesmithing", "/skills/cooking", "/skills/enhancing"], "milking_speed_raw": 1.2583, "attack_stats_is_none": true, "drink_concentration": [0.112, "Guzzling Pouch +5"], "multipliers": {"milking": {"time": 0.5957712033681434, "ingredient": 1.0, "output": 1.0, "gathering": 1.4668, "rare_find": 1.04094, "processing": 0.1668, "effective_level_req30": 53.336}, "foraging": {"time": 0.931297026308992, "ingredient": 1.0, "output": 1.0, "gathering": 1.08, "rare_find": 1.0621, "processing": 0.0, "effective_level_req30": 40.0}, "cheesesmithing": {"time": 0.8193045991630902, "ingredient": 0.8888, "output": 1.0, "gathering": 1.0, "rare_find": 1.0121, "processing": 0.0, "effective_level_req30": 24.44}, "cooking": {"time": 0.8397908208713416, "ingredient": 1.0, "output": 1.13344, "gathering": 1.0, "rare_find": 1.0121, "processing": 0.0, "effective_level_req30": 33.336}, "enhancing": {"time": 0.6848845969454146, "ingredient": 1.0, "output": 1.0, "gathering": 1.0, "rare_find": 1.0121, "processing": 0.0, "effective_level_req30": 45.0}, "attack": {"time": 1.0, "ingredient": 1.0, "output": 1.0, "gathering": 1.0, "rare_find": 1.0, "processing": 0.0, "effective_level_req30": 30.0}}}"#).unwrap();
        let (dc, pouch) = cs.get_drink_concentration();
        let mut multipliers = serde_json::Map::new();
        for s in ["milking", "foraging", "cheesesmithing", "cooking", "enhancing", "attack"] {
            let (at, sk) = (format!("/action_types/{s}"), format!("/skills/{s}"));
            multipliers.insert(s.into(), json!({
                "time": cs.get_action_time_multiplier(&at), "ingredient": cs.get_ingredient_multiplier(&at),
                "output": cs.get_output_multiplier(&at), "gathering": cs.get_gathering_multiplier(&sk),
                "rare_find": cs.get_rare_find_multiplier(&sk), "processing": cs.get_processing_fraction(&sk),
                "effective_level_req30": cs.get_effective_level(&sk, 30.0)}));
        }
        let got = json!({
            "summary": cs.get_stats_summary(),
            "all_stats_keys": cs.get_all_stats().keys().collect::<Vec<_>>(),
            "milking_speed_raw": cs.get_skill_stats("/skills/milking").unwrap().speed,
            "attack_stats_is_none": cs.get_skill_stats("/skills/attack").is_none(),
            "drink_concentration": [dc, pouch],
            "multipliers": multipliers,
        });
        for (k, w) in want.as_object().unwrap() {
            assert!(close(&got[k], w), "{k}:\n got  {}\n want {w}", got[k]);
        }
    }
}
