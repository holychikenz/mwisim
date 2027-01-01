//! What food and drink cost in seconds of production, and what that does to a rate per hour.
//!
//! A cost of 0 is free and counts as known; -1 (mwi-econ's "no value known") and anything that is not a number is unknown, and
//! an item with an unknown cost adds nothing: the bill can be too low, never too high. Each character makes their own
//! consumables, so each has their own clock, `rate / (1 + seconds per hour / 3600)`, and the party's bill is the one whose
//! rate is the mean of the members'. Drop credit sets a member's own expected drops against their own eating.

use crate::api::{entries, num, number_or_zero, to_number};
use crate::drops::expected_amounts;
use crate::js::{self, OrderedMap};
use serde_json::{Map, Value};

/// The smallest `1 + net/3600` may be once drops can make the net negative: at 0 they would pay for the whole hour and the rate
/// be infinite, past it negative. A tenth caps the gain at tenfold, which only an infinite pool (a gummy bear's sugar) reaches.
pub const MIN_CLOCK_DIVISOR: f64 = 0.1;

/// The cost, if it is one we can use: a number, or a string that is one, finite and not negative. Not null, '', false or [],
/// which JS would read as 0, free.
pub fn known_cost(v: Option<&Value>) -> Option<f64> {
    let v = v?;
    let seconds = match v {
        Value::Number(_) => to_number(Some(v)),
        Value::String(s) if !js::is_blank(s) => to_number(Some(v)),
        _ => return None,
    };
    (seconds.is_finite() && seconds >= 0.0).then_some(seconds)
}

pub struct Tally {
    pub by_item: OrderedMap<f64>,
    pub total: f64,
}

/// `{ player: { item: count } }` as one count per item: for counting units, not for a bill.
pub fn sum_consumables_used(consumables_used: &Value) -> Tally {
    let mut tally = Tally { by_item: OrderedMap::default(), total: 0.0 };
    for (_, own) in entries(Some(consumables_used)) {
        for (item, count) in entries(Some(own)) {
            let used = number_or_zero(Some(count));
            tally.by_item.insert(item.clone(), tally.by_item.get(item).copied().unwrap_or(0.0) + used);
            tally.total += used;
        }
    }
    tally.by_item.js_order();
    tally
}

/// Seconds over a whole run, and the items behind them.
#[derive(Default)]
pub struct Bill {
    pub seconds: f64,
    pub priced: Vec<String>,
    pub unpriced: Vec<String>,
}

/// The bill for `by_item`, `{ item: count }`, at `costs`, `{ item: seconds each }`.
pub fn consumable_seconds_used(by_item: Option<&Value>, costs: &Value) -> Bill {
    let mut bill = Bill::default();
    for (item, count) in entries(by_item) {
        match known_cost(costs.get(item)) {
            Some(each) => {
                bill.seconds += each * number_or_zero(Some(count));
                bill.priced.push(item.clone());
            }
            None => bill.unpriced.push(item.clone()),
        }
    }
    bill
}

/// The members who share a bill: `players`, among them any who ate nothing, or when that is empty whoever is in the tally.
pub fn roster(players: &[String], consumables_used: &Value) -> Vec<String> {
    if players.is_empty() { entries(Some(consumables_used)).into_iter().map(|(hrid, _)| hrid.clone()).collect() } else { players.to_vec() }
}

/// The seconds over `span` hours whose rate is the mean of the members' (one member: exactly their own).
fn mean_clock(own: &[f64], span: f64) -> f64 {
    if let [solo] = own {
        return *solo;
    }
    let share = own.iter().fold(0.0, |sum, seconds| sum + 1.0 / (1.0 + seconds / span / 3600.0));
    let mean = if own.is_empty() { 1.0 } else { share / own.len() as f64 };
    3600.0 * (1.0 / mean - 1.0) * span
}

fn span(hours: f64) -> f64 {
    if hours > 0.0 { hours } else { 1.0 }
}

/// The party's bill over `hours` of combat.
pub fn party_consumable_seconds(consumables_used: &Value, costs: &Value, players: &[String], hours: f64) -> Bill {
    let mut party = Bill::default();
    let mut seconds = Vec::new();
    for hrid in roster(players, consumables_used) {
        let own = consumable_seconds_used(consumables_used.get(&hrid), costs);
        seconds.push(own.seconds);
        for (all, mine) in [(&mut party.priced, own.priced), (&mut party.unpriced, own.unpriced)] {
            for item in mine {
                if !all.contains(&item) {
                    all.push(item);
                }
            }
        }
    }
    party.seconds = mean_clock(&seconds, span(hours));
    party
}

/// A bill less drop credit, in seconds over a whole run (in a [`PartyBill`], per hour).
pub struct NetBill {
    /// Negative when the drops are worth more than the food.
    pub seconds: f64,
    /// The members' own credit, a plain mean over the roster. Not bill minus net: the floor and the mean clock both bend that.
    pub credit: f64,
    /// A member's net hit [`MIN_CLOCK_DIVISOR`].
    pub floored: bool,
}

/// [`party_consumable_seconds`] with each member's own credit, `{ player: seconds }`, set against their own bill.
pub fn party_net_consumable_seconds(consumables_used: &Value, costs: &Value, credit_by_player: &Value, players: &[String], hours: f64) -> NetBill {
    let roster = roster(players, consumables_used);
    let span = span(hours);
    let lowest = (MIN_CLOCK_DIVISOR - 1.0) * 3600.0 * span;
    let (mut nets, mut credit, mut floored) = (Vec::new(), 0.0, false);
    for hrid in &roster {
        let mine = number_or_zero(credit_by_player.get(hrid));
        let net = consumable_seconds_used(consumables_used.get(hrid), costs).seconds - mine;
        credit += mine;
        floored |= net < lowest;
        nets.push(js::max(lowest, net));
    }
    NetBill { seconds: mean_clock(&nets, span), credit: if roster.is_empty() { 0.0 } else { credit / roster.len() as f64 }, floored }
}

/// A rate per hour of combat as one per hour of combat plus production. With no bill it is the rate unchanged.
pub fn effective_rate_per_hour(rate: f64, consumable_seconds_per_hour: f64) -> f64 {
    if consumable_seconds_per_hour > 0.0 { rate / (1.0 + consumable_seconds_per_hour / 3600.0) } else { rate }
}

/// The same for a net bill, where a surplus lifts the rate above the combat rate, as far as [`MIN_CLOCK_DIVISOR`] lets it.
pub fn effective_net_rate_per_hour(rate: f64, net_seconds_per_hour: f64) -> f64 {
    rate / js::max(MIN_CLOCK_DIVISOR, 1.0 + net_seconds_per_hour / 3600.0)
}

/// The share of real time spent making consumables, 0 to 1.
pub fn consumable_time_share(consumable_seconds_per_hour: f64) -> f64 {
    if consumable_seconds_per_hour > 0.0 { consumable_seconds_per_hour / (3600.0 + consumable_seconds_per_hour) } else { 0.0 }
}

/// Every item drop credit may count: food and drink, and each direct input of a cooking or brewing action.
pub fn consumable_class_hrids(item_detail_map: &Value, action_detail_map: &Value) -> Vec<String> {
    let edible = entries(Some(item_detail_map)).into_iter().filter(|(_, item)| crate::api::truthy(item.get("consumableDetail")));
    let mut hrids: Vec<String> = edible.map(|(hrid, _)| hrid.clone()).collect();
    let kitchen = |hrid: &str| hrid.starts_with("/actions/cooking/") || hrid.starts_with("/actions/brewing/");
    for (_, action) in entries(Some(action_detail_map)).into_iter().filter(|(hrid, _)| kitchen(hrid)) {
        for input in action.get("inputItems").and_then(Value::as_array).into_iter().flatten() {
            if let Some(hrid) = input.get("itemHrid").and_then(Value::as_str).filter(|h| !h.is_empty() && !hrids.iter().any(|x| x == h)) {
                hrids.push(hrid.into());
            }
        }
    }
    hrids
}

/// The production each player's own expected drops ([`expected_amounts`]) stand in for, `{ player: seconds }` over the run, at
/// `credit_costs`, `{ item: seconds each }`.
pub fn drop_credit_seconds(sim: &Value, monsters: &Value, credit_costs: &Value, players: &[String]) -> Value {
    let own = |player: &String| {
        let drops = expected_amounts(sim, monsters, player);
        drops.iter().filter_map(|(item, amount)| known_cost(credit_costs.get(*item)).map(|each| each * amount)).fold(0.0, |sum, s| sum + s)
    };
    players.iter().map(|player| (player.clone(), num(own(player)))).collect::<Map<_, _>>().into()
}

/// What a run's eating comes to, per hour of its combat.
pub struct PartyBill {
    pub units: f64,
    pub units_by_item: OrderedMap<f64>,
    pub seconds: f64,
    pub time_share: f64,
    pub priced: Vec<String>,
    pub unpriced: Vec<String>,
    /// With drop credit.
    pub net: Option<NetBill>,
}

impl PartyBill {
    /// `rate`, per hour of combat, on the real clock: the net bill's when there is one.
    pub fn on_clock(&self, rate: f64) -> f64 {
        self.net.as_ref().map_or_else(|| effective_rate_per_hour(rate, self.seconds), |net| effective_net_rate_per_hour(rate, net.seconds))
    }
}

/// Everything the zone results and the optimiser's scoring say about what a run of `hours` ate. `drops`, for drop credit: the
/// SimResult whose kills dropped them, the monsters' detail map, and `{ item: seconds each }`.
pub fn party_bill(consumables_used: &Value, costs: &Value, drops: Option<(&Value, &Value, &Value)>, players: &[String], hours: f64) -> PartyBill {
    let per_hour = |x: f64| if hours > 0.0 { x / hours } else { 0.0 };
    let mut tally = sum_consumables_used(consumables_used);
    tally.by_item.0.iter_mut().for_each(|(_, used)| *used = per_hour(*used));
    let bill = party_consumable_seconds(consumables_used, costs, players, hours);
    let seconds = per_hour(bill.seconds);
    let net = drops.map(|(sim, monsters, credit_costs)| {
        let credit = drop_credit_seconds(sim, monsters, credit_costs, &roster(players, consumables_used));
        let net = party_net_consumable_seconds(consumables_used, costs, &credit, players, hours);
        NetBill { seconds: per_hour(net.seconds), credit: per_hour(net.credit), floored: net.floored }
    });
    PartyBill { units: per_hour(tally.total), units_by_item: tally.by_item, seconds, time_share: consumable_time_share(seconds), priced: bill.priced, unpriced: bill.unpriced, net }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn hrids(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    // zero is a known cost and -1 is not
    #[test]
    fn zero_is_a_known_cost_and_minus_one_is_not() {
        let known = |v: Value| known_cost(Some(&v));
        assert_eq!((known(json!(0)), known(json!(30)), known(json!("45.5"))), (Some(0.0), Some(30.0), Some(45.5)));
        assert_eq!(known_cost(None), None);
        for bad in [json!(-1), json!(null), json!(""), json!(" "), json!("abc"), json!(false), json!([]), json!("@Infinity"), json!("@undefined")] {
            assert_eq!(known(bad.clone()), None, "{bad}");
        }
    }

    // sumConsumablesUsed merges every player onto one tally; sumConsumablesUsed tolerates an empty or absent tally
    #[test]
    fn every_player_onto_one_tally() {
        let tally = sum_consumables_used(&json!({ "player1": { "/items/donut": 40, "/items/coffee": 20 }, "player2": { "/items/donut": 5 } }));
        assert_eq!(tally.by_item.0, [("/items/donut".to_string(), 45.0), ("/items/coffee".to_string(), 20.0)]);
        assert_eq!(tally.total, 65.0);
        for none in [Value::Null, json!({ "player1": null })] {
            let tally = sum_consumables_used(&none);
            assert!(tally.by_item.is_empty() && tally.total == 0.0);
        }
    }

    // consumableSecondsUsed splits priced from unpriced and counts zeroes as priced
    #[test]
    fn priced_apart_from_unpriced_and_zeroes_priced() {
        let used = json!({ "/items/donut": 40, "/items/coffee": 20, "/items/gummy": 10, "/items/mystery": 3 });
        let bill = consumable_seconds_used(Some(&used), &json!({ "/items/donut": 30, "/items/coffee": 20, "/items/gummy": 0, "/items/mystery": -1 }));
        assert_eq!(bill.seconds, 40.0 * 30.0 + 20.0 * 20.0);
        assert_eq!(bill.priced, ["/items/donut", "/items/coffee", "/items/gummy"]);
        assert_eq!(bill.unpriced, ["/items/mystery"]);
    }

    // effectiveRatePerHour restates a rate on the total clock; effectiveRatePerHour is the identity when nothing is owed
    #[test]
    fn a_rate_on_the_total_clock() {
        assert!((effective_rate_per_hour(100.0, 1600.0) - 100.0 / (1.0 + 1600.0 / 3600.0)).abs() < 1e-9);
        for nothing in [0.0, -50.0, f64::NAN] {
            assert_eq!(effective_rate_per_hour(250.75, nothing), 250.75, "a negative bill is not a bonus");
        }
    }

    // consumableTimeShare is the cooking fraction of real time
    #[test]
    fn the_cooking_fraction_of_real_time() {
        assert!((consumable_time_share(1600.0) - 1600.0 / 5200.0).abs() < 1e-9);
        assert_eq!((consumable_time_share(0.0), consumable_time_share(3600.0)), (0.0, 0.5));
    }

    // audit-11: each character cooks their own; the party rate is the mean of theirs (that the page and the optimiser agree: consumableCost.test)
    #[test]
    fn each_character_cooks_their_own_and_the_party_rate_is_the_mean() {
        let costs = json!({ "/items/peach_gummy": 240, "/items/marsberry_donut": 30 });
        let bill = |gummies: u32, donuts: u32, players: &[&str], hours: f64| {
            let used = json!({ "player1": { "/items/peach_gummy": gummies }, "player2": { "/items/marsberry_donut": donuts } });
            party_consumable_seconds(&used, &costs, &hrids(players), hours).seconds
        };
        // Per-player clocks over one hour: 1/(1+4/3) and 1/(1+1/3); a sum would be 6000, a max 4800.
        let mean = (1.0 / (1.0 + 4800.0 / 3600.0) + 1.0 / (1.0 + 1200.0 / 3600.0)) / 2.0;
        let party = bill(20, 40, &[], 1.0);
        assert!((party - 3600.0 * (1.0 / mean - 1.0)).abs() < 1e-9);
        let solo = json!({ "p": { "/items/peach_gummy": 40 } });
        assert_eq!(party_consumable_seconds(&solo, &costs, &[], 2.0).seconds, 9600.0);
        assert!(bill(20, 80, &[], 1.0) > party, "every member's eating moves the party figure");
        assert!(bill(20, 40, &["player1", "player2", "player3"], 1.0) < party, "a member who ate nothing counts, at no cost");
        assert!((bill(40, 80, &[], 2.0) / 2.0 - party).abs() < 1e-9, "twice the eating over twice the hours is the same rate");
    }

    // the consumable class is food, drink and every cooking or brewing input, derived from the game data
    #[test]
    fn the_consumable_class_comes_from_the_game_data() {
        let catalog = crate::catalog::Catalog::from_dir(crate::DATA_DIR).unwrap();
        let (items, actions) = (catalog.get("itemDetailMap").unwrap(), catalog.get("actionDetailMap").unwrap());
        let class = consumable_class_hrids(&items, &actions);
        let has = |name: &str| class.contains(&format!("/items/{name}"));
        assert!(has("sugar"), "a cooking input with no consumableDetail");
        assert!(has("apple_gummy") && has("stamina_coffee") && has("green_tea_leaf"));
        assert!(!has("cheese_sword") && !has("coin"));
        assert!(class.iter().all(|hrid| items.get(hrid).is_some()));
    }

    // credit is each player's own expected drops: their drop rate and quantity, the quantity split across the party
    #[test]
    fn credit_is_each_players_own_expected_drops() {
        let monsters = json!({ "/monsters/m": { "dropTable": [
            { "itemHrid": "/items/sugar", "dropRate": 1, "minCount": 10, "maxCount": 30 }, { "itemHrid": "/items/apple_gummy", "dropRate": 0.5, "minCount": 1, "maxCount": 1 },
        ] } });
        let mut run = json!({ "deaths": { "/monsters/m": 100, "player1": 3 }, "numberOfPlayers": 2, "difficultyTier": 0,
            "dropRateMultiplier": { "player1": 1, "player2": 1.5 }, "rareFindMultiplier": {}, "combatDropQuantity": { "player1": 0, "player2": 0.2 }, "debuffOnLevelGap": {} });
        let costs = |sugar: i32| json!({ "/items/sugar": sugar, "/items/apple_gummy": 60 });
        // player1: 100 x 20 / 2 sugar x 2 s + 100 x 0.5 / 2 gummies x 60 s. player2's 1.5 drop rate lifts only the gummy (sugar is
        // certain already), and their +20% quantity lifts both.
        assert_eq!(drop_credit_seconds(&run, &monsters, &costs(2), &hrids(&["player1", "player2"])), json!({ "player1": 3500.0, "player2": 5100.0 }));
        assert_eq!(drop_credit_seconds(&run, &monsters, &costs(-1), &hrids(&["player1"])), json!({ "player1": 1500.0 }), "an unknown cost counts nothing");
        run["numberOfPlayers"] = 1.into();
        assert_eq!(drop_credit_seconds(&run, &monsters, &costs(2), &hrids(&["player1"])), json!({ "player1": 7000.0 }));
        // a dungeon pays no monster loot: no drops and no drop credit
        run["isDungeon"] = true.into();
        assert_eq!(drop_credit_seconds(&run, &monsters, &costs(2), &hrids(&["player1"])), json!({ "player1": 0.0 }));
    }

    // own drops offset own eating on the per-player clock; a surplus lifts the rate above EPH, never past the floor
    #[test]
    fn own_drops_offset_own_eating_never_past_the_floor() {
        // player1 ate 300 s and dropped 3500 s; player2 ate nothing and dropped 5100 s, below the floor.
        let used = json!({ "player1": { "/items/donut": 10 } });
        let party = party_net_consumable_seconds(&used, &json!({ "/items/donut": 30 }), &json!({ "player1": 3500, "player2": 5100 }), &hrids(&["player1", "player2"]), 1.0);
        let want = 3600.0 * (1.0 / ((1.0 / (1.0 + (300.0 - 3500.0) / 3600.0) + 1.0 / MIN_CLOCK_DIVISOR) / 2.0) - 1.0);
        assert!((party.seconds - want).abs() < 1e-9 && party.floored);
        assert!(effective_net_rate_per_hour(100.0, party.seconds) > 100.0);
        assert_eq!((effective_net_rate_per_hour(100.0, -1800.0), effective_net_rate_per_hour(100.0, -1e9)), (200.0, 100.0 / MIN_CLOCK_DIVISOR));
        let rich = party_net_consumable_seconds(&json!({}), &json!({}), &json!({ "p": 1e9 }), &hrids(&["p"]), 2.0);
        assert_eq!(rich.seconds, (MIN_CLOCK_DIVISOR - 1.0) * 3600.0 * 2.0);
    }

    // with no credit the net clock is the old one, and the new divisor agrees with the old on any bill
    #[test]
    fn with_no_credit_the_net_clock_is_the_plain_one() {
        let used = json!({ "player1": { "/items/peach_gummy": 20 }, "player2": { "/items/marsberry_donut": 40 } });
        let costs = json!({ "/items/peach_gummy": 240, "/items/marsberry_donut": 30 });
        let (net, plain) = (party_net_consumable_seconds(&used, &costs, &json!({}), &[], 1.0), party_consumable_seconds(&used, &costs, &[], 1.0));
        assert!((net.seconds - plain.seconds).abs() < 1e-9);
        for seconds in [0.0, 1.0, 1600.0, 3600.0, 1e6] {
            assert_eq!(effective_net_rate_per_hour(123.4, seconds), effective_rate_per_hour(123.4, seconds));
        }
    }
}
