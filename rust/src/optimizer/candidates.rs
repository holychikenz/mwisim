//! Which equipped pieces are worth probing at a higher enhancement level, and by how much. Every piece is measured and listed: the
//! question is not the best build but where the next level is worth spending. So this says only which pieces cannot matter, and why.

use crate::api::{entries, num, obj, number_or_zero, to_number, truthy, Failure};
use crate::catalog::Catalog;
use crate::js;
use serde_json::Value;

/// A single level gains well under the noise of any zone worth optimising for, so six are measured and the gain divided by six. The
/// multiplier table is convex, so that overstates the next level a little: `multiplierRatio` in each row says by how much.
pub const DEFAULT_STEP: f64 = 6.0;

const CHARM: &str = "/equipment_types/charm";
/// utilities.rs TASK_DAMAGE_APPLIES is off, so a task badge would be measured at a certain zero.
const NOT_SIMULATED: &str = "taskDamage";

/// What a level of enhancement is worth in total, by level.
pub struct Multipliers(Vec<f64>);

impl Multipliers {
    pub fn of(catalog: &Catalog) -> Result<Multipliers, Failure> {
        let table = catalog.get("enhancementLevelTotalBonusMultiplierTable")?;
        Ok(Multipliers(table.as_array().into_iter().flatten().map(|v| to_number(Some(v))).collect()))
    }

    /// The highest level the engine can evaluate: past the table's end its stats are NaN.
    pub fn max_level(&self) -> f64 {
        self.0.len().saturating_sub(1) as f64
    }

    /// What the probe `from` -> `to` gains per level, over what the next single level does: 1 is linear, above it the figure per level
    /// is optimistic. None when there is no next level.
    pub fn ratio(&self, from: f64, to: f64) -> Option<f64> {
        let at = |level: f64| if level >= 0.0 && level.fract() == 0.0 { self.0.get(level as usize).copied().filter(|m| m.is_finite()) } else { None };
        let (base, probed, next) = (at(from)?, at(to)?, at(from + 1.0)?);
        (to > from && (next - base).abs() > 1e-9).then(|| (probed - base) / (to - from) / (next - base))
    }
}

/// The stats enhancing `item` moves in the engine. As equipment.rs reads them, a bonus counts only on a stat the item has. A charm's
/// bonuses are experience, which nothing here ranks on.
pub fn live_enhancement_stats(item: Option<&Value>) -> Vec<&String> {
    let Some(detail) = item.and_then(|i| i.get("equipmentDetail")).filter(|d| truthy(Some(d)) && d.get("type").is_none_or(|t| t != CHARM)) else { return Vec::new() };
    let stats = detail.get("combatStats");
    let live = |(stat, bonus): &(&String, &Value)| truthy(Some(bonus)) && truthy(stats.and_then(|s| s.get(stat.as_str()))) && *stat != NOT_SIMULATED;
    entries(detail.get("combatEnhancementBonuses")).into_iter().filter(live).map(|(stat, _)| stat).collect()
}

/// `/equipment_types/main_hand` as `Main hand`.
fn slot_label(slot: &str) -> String {
    let words = slot.rsplit('/').next().unwrap_or("").replace('_', " ");
    let mut chars = words.chars();
    chars.next().map_or(String::new(), |first| first.to_uppercase().chain(chars).collect())
}

/// A row for every equipped piece of every player: `scannable`, or a `reason` why not. `step` is clamped for each piece, and the row
/// has the step it got, because the figure per level divides by it.
pub fn enumerate_equipment(catalog: &Catalog, players: &[Value], step: f64) -> Result<Vec<Value>, Failure> {
    let (items, table) = (catalog.get("itemDetailMap")?, Multipliers::of(catalog)?);
    let max = table.max_level();
    let step = step.floor();
    let requested = js::max(1.0, if js::truthy(step) { step } else { DEFAULT_STEP });
    let mut rows = Vec::new();
    for (index, player) in players.iter().enumerate() {
        for (slot, worn) in entries(player.get("equipment")) {
            let Some(hrid) = worn.get("hrid").filter(|h| truthy(Some(h))) else { continue };
            let hrid = hrid.as_str().ok_or_else(|| Failure::Type("itemHrid.split is not a function".into()))?;
            let item = items.get(hrid);
            let level = js::max(0.0, number_or_zero(worn.get("enhancementLevel")).floor());
            let gained = live_enhancement_stats(item);
            let reason = match item {
                None => Some("unknown item".to_string()),
                Some(item) if !truthy(item.get("equipmentDetail")) => Some("not equipment".into()),
                _ if level >= max => Some(format!("already at +{}", js::num_str(max))),
                _ if gained.is_empty() => Some("no simulated combat stat gains from enhancing".into()),
                _ => None,
            };
            let scannable = reason.is_none();
            let taken = if scannable { js::min(requested, max - level) } else { 0.0 };
            let name = item.and_then(|i| i.get("name")).filter(|n| truthy(Some(n))).cloned();
            rows.push(obj!({
                "id": format!("{index}:{slot}"),
                "playerIndex": index,
                "playerHrid": player.get("hrid").filter(|h| !h.is_null() && *h != "@undefined").cloned().unwrap_or_else(|| format!("player{}", index + 1).into()),
                "slotKey": slot.as_str(),
                "slotName": slot_label(slot),
                "itemHrid": hrid,
                "itemName": name.unwrap_or_else(|| hrid.rsplit('/').next().unwrap_or("").replace('_', " ").into()),
                "currentLevel": level,
                "requestedStep": requested,
                "step": taken,
                "targetLevel": level + taken,
                "multiplierRatio": if scannable { table.ratio(level, level + taken).map(num) } else { None },
                "scannable": scannable,
                "reason": reason,
                "gainedStats": if scannable { gained.into_iter().cloned().collect() } else { Vec::new() },
            }));
        }
    }
    Ok(rows)
}

/// The players with the piece `row` names at its `targetLevel`.
pub fn apply_enhancement(max_level: f64, players: &[Value], row: &Value) -> Result<Vec<Value>, Failure> {
    let mut players = players.to_vec();
    let index = to_number(row.get("playerIndex"));
    let slot = row.get("slotKey").and_then(Value::as_str).unwrap_or("");
    let player = if index >= 0.0 && index.fract() == 0.0 { players.get_mut(index as usize) } else { None };
    match player.and_then(|p| p.get_mut("equipment")).and_then(|e| e.get_mut(slot)).and_then(Value::as_object_mut) {
        Some(worn) => {
            worn.insert("enhancementLevel".into(), num(js::min(max_level, js::max(0.0, to_number(row.get("targetLevel"))))));
            Ok(players)
        }
        None => Err(Failure::Error(format!("Cannot apply enhancement: player {} has nothing in {slot}", js::to_text(row.get("playerIndex"))))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use crate::test_support::{catalog, two_slot_build};

    const HEAD: &str = "/equipment_types/head";

    fn rows(slot: &str, item: Value) -> Vec<Value> {
        enumerate_equipment(catalog(), &[json!({ "hrid": "player1", "equipment": { slot: item } })], DEFAULT_STEP).unwrap()
    }

    fn worn(hrid: &str, level: u32) -> Value {
        json!({ "hrid": hrid, "enhancementLevel": level })
    }

    fn live(item: Value) -> Vec<String> {
        live_enhancement_stats(Some(&item)).into_iter().cloned().collect()
    }

    fn apply(row: &Value) -> Result<Vec<Value>, Failure> {
        apply_enhancement(20.0, &two_slot_build(), row)
    }

    // MAX_ENHANCEMENT_LEVEL comes from the multiplier table and is +20
    #[test]
    fn the_cap_is_the_end_of_the_table() {
        assert_eq!(Multipliers::of(catalog()).unwrap().max_level(), 20.0);
    }

    // enumerateEquipment marks a normal item scannable and steps it by six
    #[test]
    fn a_normal_item_is_probed_six_levels_up() {
        let rows = enumerate_equipment(catalog(), &two_slot_build(), DEFAULT_STEP).unwrap();
        assert_eq!(rows.len(), 2);
        for row in rows {
            assert_eq!((&row["scannable"], &row["step"], &row["targetLevel"], &row["reason"]), (&json!(true), &json!(6.0), &json!(6.0), &Value::Null));
        }
    }

    // enumerateEquipment clamps the step at the cap rather than overshooting it
    #[test]
    fn a_probe_stops_at_the_cap() {
        let row = &rows(HEAD, worn("/items/cheese_helmet", 17))[0];
        assert_eq!((&row["scannable"], &row["step"], &row["targetLevel"], &row["requestedStep"]), (&json!(true), &json!(3.0), &json!(20.0), &json!(6.0)));
    }

    // enumerateEquipment skips an item already at the cap
    // enumerateEquipment skips charms, skilling and combat: they only move experience
    // enumerateEquipment reports an unknown hrid rather than throwing
    // audit-10: a task badge is unscannable, since task damage is not simulated
    #[test]
    fn what_cannot_gain_is_listed_with_the_reason() {
        for (slot, hrid, level, reason) in [
            ("head", "/items/cheese_helmet", 20, "already at +20"),
            ("charm", "/items/advanced_alchemy_charm", 0, "no simulated combat stat gains from enhancing"),
            ("charm", "/items/expert_attack_charm", 0, "no simulated combat stat gains from enhancing"),
            ("head", "/items/not_a_real_item", 0, "unknown item"),
            ("trinket", "/items/expert_task_badge", 3, "no simulated combat stat gains from enhancing"),
        ] {
            let row = &rows(&format!("/equipment_types/{slot}"), worn(hrid, level))[0];
            assert_eq!((&row["scannable"], &row["reason"]), (&json!(false), &json!(reason)), "{hrid}");
        }
    }

    // enumerateEquipment ignores empty slots
    #[test]
    fn empty_slots_have_no_row() {
        assert!(rows(HEAD, Value::Null).is_empty());
        assert!(rows(HEAD, worn("", 0)).is_empty());
    }

    // hasLiveEnhancementBonus mirrors the engine gate on the BASE stat
    // liveEnhancementStats lists exactly the stats the engine will move
    #[test]
    fn a_bonus_counts_only_on_a_stat_the_item_has() {
        let item = |stats: Value, bonuses: Value| json!({ "equipmentDetail": { "combatStats": stats, "combatEnhancementBonuses": bonuses } });
        assert_eq!(live(item(json!({ "armor": 2 }), json!({ "armor": 0.04 }))), ["armor"]);
        assert!(live(item(json!({ "armor": 0 }), json!({ "armor": 0.04 }))).is_empty());
        assert!(live(item(json!({ "armor": 2 }), json!({}))).is_empty());
        assert!(live(json!({})).is_empty());
        assert_eq!(live(item(json!({ "armor": 2, "criticalRate": 0 }), json!({ "armor": 0.04, "criticalRate": 0.002, "evasion": 0.1 }))), ["armor"]);
    }

    // an ordinary item gains several stats
    #[test]
    fn an_ordinary_item_gains_armor() {
        let row = &rows(HEAD, worn("/items/cheese_helmet", 0))[0];
        assert!(row["gainedStats"].as_array().unwrap().contains(&json!("armor")));
        assert_eq!(row["scannable"], true);
    }

    // multiplierRatio is exactly 1 for a single level and above 1 for six
    #[test]
    fn six_levels_gain_more_than_six_times_one() {
        let table = Multipliers::of(catalog()).unwrap();
        assert_eq!(table.ratio(0.0, 1.0), Some(1.0));
        assert!((1.0 + 1e-9..1.5).contains(&table.ratio(0.0, 6.0).unwrap()));
        assert_eq!(table.ratio(20.0, 20.0), None);
    }

    // applyEnhancement deep-clones and never mutates the caller
    // applyEnhancement clamps to the cap and rejects an empty slot
    #[test]
    fn the_probed_piece_is_raised_no_higher_than_the_cap() {
        let mut row = enumerate_equipment(catalog(), &two_slot_build(), DEFAULT_STEP).unwrap()[0].clone();
        assert_eq!(apply(&row).unwrap()[0]["equipment"][HEAD]["enhancementLevel"], 6.0);
        row["targetLevel"] = 99.into();
        assert_eq!(apply(&row).unwrap()[0]["equipment"][HEAD]["enhancementLevel"], 20.0);
        for (key, value) in [("slotKey", json!("/equipment_types/feet")), ("slotKey", Value::Null), ("playerIndex", json!(7)), ("playerIndex", json!("x"))] {
            let mut bad = row.clone();
            bad[key] = value;
            assert!(apply(&bad).unwrap_err().message().0.contains("has nothing in"));
        }
    }
}
