//! What a run's kills are expected to drop for one player: averages, no dice.
//!
//! Chance and quantity are independent. Every member rolls the whole rate on every kill, raised by their drop rate or rare
//! find and capped at 1 before and after that; the party splits only the quantity, which the quantity bonus raises.

use crate::api::{entries, num, to_number, truthy};
use crate::js;
use serde_json::{Map, Value};

#[derive(Clone, Debug, PartialEq)]
pub struct Drop {
    pub item_hrid: String,
    pub name: String,
    pub amount: f64,
    /// What a vendor pays, 0 when nothing says.
    pub sell_price: f64,
}

/// JS `v || default` on a number.
fn or(v: Option<&Value>, default: f64) -> f64 {
    let n = to_number(v);
    if js::truthy(n) { n } else { default }
}

/// How many of each item, in the order the monsters' tables name them. `sim`: a SimResult, of which it reads deaths,
/// isDungeon, the four per-player multipliers, difficultyTier and numberOfPlayers. `monsters`: the game's detail map.
/// A dungeon gives none: its loot is in the chests, which are not modelled.
pub fn expected_amounts<'a>(sim: &Value, monsters: &'a Value, player_hrid: &str) -> Vec<(&'a str, f64)> {
    if monsters.is_null() || truthy(sim.get("isDungeon")) {
        return Vec::new();
    }
    let own = |key: &str, default| or(sim.get(key).and_then(|of| of.get(player_hrid)), default);
    let (drop_rate, rare_find) = (own("dropRateMultiplier", 1.0), own("rareFindMultiplier", 1.0));
    let (quantity, level_gap) = (own("combatDropQuantity", 0.0), own("debuffOnLevelGap", 0.0));
    let tier = or(sim.get("difficultyTier"), 0.0);
    let party = or(sim.get("numberOfPlayers"), 1.0);

    let mut found: Vec<(&'a str, f64)> = Vec::new();
    for (monster_hrid, deaths) in entries(sim.get("deaths")) {
        if monster_hrid.starts_with("player") {
            continue;
        }
        let Some(monster) = monsters.get(monster_hrid) else { continue };
        for (table, rare) in [("dropTable", false), ("rareDropTable", true)] {
            for drop in monster.get(table).and_then(Value::as_array).into_iter().flatten() {
                let of = |key: &str| to_number(drop.get(key));
                if of("minDifficultyTier") > tier {
                    continue;
                }
                let chance = if rare {
                    of("dropRate") * rare_find
                } else {
                    // The common table alone gains +20% of itself per tier (+10% before the dragon patch), on top of its own rate per
                    // tier. Both are needed: a dark key fragment, -0.02 + 0.04 a tier, dropped at 0.27 on T5 when it was +10%.
                    let base = js::min(1.0, (1.0 + 0.2 * tier) * (of("dropRate") + or(drop.get("dropRatePerDifficultyTier"), 0.0) * tier));
                    if base <= 0.0 {
                        continue;
                    }
                    js::min(1.0, base * drop_rate)
                };
                let average = (of("minCount") + of("maxCount")) / 2.0;
                let amount = to_number(Some(deaths)) * chance * average * (1.0 + level_gap) * (1.0 + quantity) / party;
                let Some(item) = drop.get("itemHrid").and_then(Value::as_str) else { continue };
                if amount > 0.0 {
                    match found.iter_mut().find(|(hrid, _)| *hrid == item) {
                        Some((_, sum)) => *sum += amount,
                        None => found.push((item, amount)),
                    }
                }
            }
        }
    }
    found
}

/// [`expected_amounts`] with each item's name and price from the game's `items` (without it, named after its hrid), most valuable first.
pub fn expected_drops(sim: &Value, monsters: &Value, items: &Value, player_hrid: &str) -> Vec<Drop> {
    let mut drops: Vec<Drop> = expected_amounts(sim, monsters, player_hrid)
        .into_iter()
        .map(|(hrid, amount)| {
            let item = items.get(hrid);
            let name = item.and_then(|i| i.get("name")).and_then(Value::as_str).filter(|n| !n.is_empty());
            let name = name.unwrap_or_else(|| hrid.rsplit('/').next().unwrap_or(hrid)).to_string();
            Drop { item_hrid: hrid.into(), name, amount, sell_price: or(item.and_then(|i| i.get("sellPrice")), 0.0) }
        })
        .collect();
    js::sort_js(&mut drops, |a, b| b.amount * b.sell_price - a.amount * a.sell_price);
    drops
}

/// Each row with `perHour` added, whatever else it carries.
pub fn drops_per_hour(drops: Vec<Map<String, Value>>, simulated_ns: f64) -> Vec<Map<String, Value>> {
    let hours = simulated_ns / 3600e9;
    let with_rate = |mut row: Map<String, Value>| {
        let rate = to_number(row.get("amount")) / hours;
        row.insert("perHour".into(), num(rate));
        row
    };
    drops.into_iter().map(with_rate).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // T5: tier factor, per-tier rate, the 1.0 cap and the rare table
    #[test]
    fn t5_tier_factor_per_tier_rate_the_cap_and_the_rare_table() {
        let monsters = json!({ "/monsters/m": {
            "dropTable": [
                { "itemHrid": "/items/dark_key_fragment", "dropRate": -0.02, "dropRatePerDifficultyTier": 0.04, "minCount": 1, "maxCount": 1 },
                { "itemHrid": "/items/sugar", "dropRate": 0.8, "minCount": 2, "maxCount": 4 }, // 2.0 x 0.8 = 1.6, capped at 1
                { "itemHrid": "/items/gated", "dropRate": 1, "minDifficultyTier": 6, "minCount": 1, "maxCount": 1 },
            ],
            "rareDropTable": [{ "itemHrid": "/items/rare", "dropRate": 0.001, "minCount": 1, "maxCount": 1 }],
        } });
        let run = json!({ "deaths": { "/monsters/m": 1000 }, "difficultyTier": 5, "numberOfPlayers": 1,
            "dropRateMultiplier": { "player1": 1 }, "rareFindMultiplier": { "player1": 1.2 }, "combatDropQuantity": {}, "debuffOnLevelGap": {} });
        let drops = expected_drops(&run, &monsters, &Value::Null, "player1");
        let got = |hrid: &str| drops.iter().find(|d| d.item_hrid == hrid).map(|d| d.amount);
        assert!((got("/items/dark_key_fragment").unwrap() - 360.0).abs() < 1e-9); // 2.0 x 0.18
        assert_eq!(got("/items/sugar"), Some(3000.0));
        assert_eq!(got("/items/gated"), None);
        assert!((got("/items/rare").unwrap() - 1.2).abs() < 1e-9);
    }

    // a dungeon pays no monster loot: no drops and no drop credit (the credit: costs.rs)
    #[test]
    fn a_dungeon_pays_no_monster_loot() {
        let monsters = json!({ "/monsters/m": { "dropTable": [{ "itemHrid": "/items/sugar", "dropRate": 1, "minCount": 1, "maxCount": 1 }] } });
        let run = |dungeon: bool| expected_drops(&json!({ "isDungeon": dungeon, "deaths": { "/monsters/m": 100 } }), &monsters, &Value::Null, "player1");
        assert_eq!((run(true).len(), run(false).len()), (0, 1));
    }
}
