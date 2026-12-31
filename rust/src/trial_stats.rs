//! What a guild trial came to: a short record of each run (`extract_trial_summary`), what clearing its tiers pays
//! (`compute_trial_rewards`), and the statistics over many runs (`aggregate_trial_results`).
//!
//! A summary may have been stored as JSON in between (SCLIRoster caches them), so a number may read null.

use crate::api::{entries, num, number_or_zero, obj, to_number, truthy};
use crate::guild_trial::{MAX_TIER, START_TIER, TIER_STEP};
use crate::js::{self, OrderedMap};
use serde_json::{Map, Value};

const ONE_SECOND_NS: f64 = 1e9;

/// The part of the total base Guild Points that every eligible member gets as tokens (7/15/2026 "Guild Trials" patch).
pub const TOKENS_BASE_POINTS_SHARE: f64 = 0.5;
/// What a member who signed up for at least one trial gets instead: this many times as much.
pub const TOKENS_PARTICIPATION_MULTIPLIER: f64 = 1.5;

/// Heal sources that are a unit's own upkeep rather than output to the party, as are consumables ("/items/…"). The game's Healing
/// column measures healing given to other members; with a player's own regen and lifesteal in it, every bruiser would post a figure
/// that is not comparable with a real healer's. A SimResult's `healingDone` keeps every source: only the summary leaves these out.
pub const SELF_UPKEEP_SOURCES: [&str; 2] = ["regen", "lifesteal"];
const CONSUMABLE_SOURCE_PREFIX: &str = "/items/";

/// JS `v ?? undefined`: a property that is there, and neither null nor undefined.
fn given(v: Option<&Value>) -> Option<&Value> {
    v.filter(|v| !v.is_null() && *v != "@undefined")
}

/// The damage `source` dealt to enemies over the run, from `attacks[source][target][ability]`: a count per damage value ("miss"
/// carries none), or with `attackDetail: "summary"` the engine's own `{damage, hits, misses}`. The source is always the unit that
/// attacked: damage over time after its death, parry counters and thorns are its own. Damage to a target in `players` never counts.
pub fn sum_damage_to_enemies(attacks: &Value, source: &str, players: &[&str]) -> f64 {
    let mut total = 0.0;
    for (target, by_ability) in entries(attacks.get(source)) {
        if players.contains(&target.as_str()) {
            continue;
        }
        for (_, hits) in entries(Some(by_ability)) {
            // No histogram has a "hits" key.
            if hits.get("hits").is_some_and(Value::is_number) {
                total += hits["damage"].as_f64().unwrap_or(0.0);
                continue;
            }
            for (hit, count) in entries(Some(hits)) {
                let damage = js::string_to_number(hit);
                if hit != "miss" && damage.is_finite() {
                    total += damage * to_number(Some(count));
                }
            }
        }
    }
    total
}

/// The healing `healer` performed, without its own upkeep. `healingDone` is keyed by who healed, `hitpointsGained` by who was healed.
pub fn sum_healing_done(healing_done: &Value, healer: &str) -> f64 {
    let own_upkeep = |source: &str| SELF_UPKEEP_SOURCES.contains(&source) || source.starts_with(CONSUMABLE_SOURCE_PREFIX);
    let given_away = entries(healing_done.get(healer)).into_iter().filter(|(source, _)| !own_upkeep(source));
    given_away.map(|(_, amount)| to_number(Some(amount))).filter(|x| x.is_finite()).fold(0.0, |sum, x| sum + x)
}

/// The few fields of a trial's SimResult that the statistics read.
pub fn extract_trial_summary(sim_result: &Value) -> Value {
    // manaUsed has every player, so one who dealt no damage still appears, with 0.
    let players: Vec<&str> = entries(sim_result.get("manaUsed")).into_iter().map(|(hrid, _)| hrid.as_str()).collect();
    let per_player = |f: &dyn Fn(&str) -> f64| -> Value { players.iter().map(|&hrid| (hrid.to_string(), num(f(hrid)))).collect::<Map<_, _>>().into() };
    let field = |key: &str| given(sim_result.get(key)).cloned();
    let or_zero = |key: &str| field(key).unwrap_or_else(|| 0.into());
    let in_js_order = |key: &str| -> Value { entries(sim_result.get(key)).into_iter().map(|(k, v)| (k.clone(), v.clone())).collect::<Map<_, _>>().into() };
    obj!({
        "maxTierCleared": or_zero("trialMaxTierCleared"),
        "tiersCleared": or_zero("trialTiersCleared"),
        "endReason": field("trialEndReason").unwrap_or_else(|| "unknown".into()), // "wipe" | "timeout" | "completed"
        "endTime": field("trialEndTime").unwrap_or_else(|| or_zero("simulatedTime")),
        // The tier in progress when the run ended (just cleared, for "completed"), and the part (0 to 1) of its encounter's total
        // HP removed by then: 1 for "completed"; 0 of the next tier for a timeout in the 3 s before it spawns.
        "finalTier": or_zero("trialCurrentTier"),
        "finalTierHpRemovedFrac": or_zero("trialFinalTierHpRemovedFrac"),
        "playerDamageDone": per_player(&|hrid| sum_damage_to_enemies(&sim_result["attacks"], hrid, &players)),
        "playerHealingDone": per_player(&|hrid| sum_healing_done(&sim_result["healingDone"], hrid)),
        "tierTimes": in_js_order("trialTierTimes"), // { tier: ns spent }
        "playerDeaths": in_js_order("trialPlayerDeaths"), // { hrid: [tier, …] }
    })
}

/// What a trial, or the mean of many, pays.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rewards {
    /// Guild Points, with the Builders' Hall bonus.
    pub points: f64,
    pub tokens_per_eligible_member: f64,
    pub tokens_per_participant: f64,
}

/// Clearing n tiers earns 400 + 200 (n - 1) base Guild Points, and the unfinished tier up to half of its own reward, by the part of
/// its HP removed (2026-08-14 rebalance), the first tier included. Tokens come from the base points, the same for every eligible
/// member; Builders' Hall raises only the points and Treasury only the tokens.
///
/// A trial is one attempt a week and no tier is ever cleared twice, so `tiers_cleared` is the number of distinct tiers beaten.
pub fn compute_trial_rewards(tiers_cleared: f64, builders_hall_bonus: f64, treasury_bonus: f64, final_tier_hp_removed_frac: f64) -> Rewards {
    let cleared = if tiers_cleared > 0.0 { tiers_cleared } else { 0.0 };
    let progress = if final_tier_hp_removed_frac.is_finite() { final_tier_hp_removed_frac.clamp(0.0, 1.0) } else { 0.0 };
    let (paid, next) = if cleared > 0.0 { (400.0 + 200.0 * (cleared - 1.0), 200.0) } else { (0.0, 400.0) };
    let base = paid + 0.5 * progress * next;
    if base == 0.0 {
        return Rewards::default();
    }
    let tokens = TOKENS_BASE_POINTS_SHARE * base * (1.0 + treasury_bonus);
    Rewards { points: base * (1.0 + builders_hall_bonus), tokens_per_eligible_member: tokens, tokens_per_participant: tokens * TOKENS_PARTICIPATION_MULTIPLIER }
}

/// `{ buildersHallBonus?, treasuryBonus? }` as numbers.
pub fn reward_bonuses(options: &Value) -> (f64, f64) {
    let bonus = |key| options.get(key).filter(|v| *v != "@undefined").map_or(0.0, |v| to_number(Some(v)));
    (bonus("buildersHallBonus"), bonus("treasuryBonus"))
}

/// A `finalTierHpRemovedFrac` as JS `Number.isFinite` takes it: anything but a finite number is no progress.
pub fn progress(v: Option<&Value>) -> f64 {
    v.and_then(Value::as_f64).unwrap_or(0.0)
}

/// `m[key] = (m[key] || 0) + x`.
fn add(m: &mut OrderedMap<f64>, key: &str, x: f64) {
    match m.0.iter_mut().find(|(k, _)| k == key) {
        Some((_, sum)) => *sum = if js::truthy(*sum) { *sum + x } else { 0.0 + x },
        None => m.0.push((key.to_string(), 0.0 + x)),
    }
}

/// The map in the order JS walks it, each value as `f` makes it.
fn finish(mut m: OrderedMap<f64>, f: impl Fn(&str, f64) -> f64) -> Value {
    m.js_order();
    m.0.into_iter().map(|(k, v)| { let v = num(f(&k, v)); (k, v) }).collect::<Map<_, _>>().into()
}

/// Statistics over many runs' summaries. `options`: `{ startTier?, buildersHallBonus?, treasuryBonus? }`.
pub fn aggregate_trial_results(summaries: &[Value], options: &Value) -> Value {
    let start_tier = given(options.get("startTier")).map_or(START_TIER, |v| to_number(Some(v)));
    let (builders_hall, treasury) = reward_bonuses(options);
    let max_tier = |s: &Value| number_or_zero(s.get("maxTierCleared"));

    let last_timed = |s: &Value| entries(s.get("tierTimes")).into_iter().map(|(tier, _)| js::string_to_number(tier)).fold(0.0, |max, t| if t > max { t } else { max });
    let highest = summaries.iter().fold(start_tier, |m, s| js::max(js::max(m, max_tier(s)), last_timed(s)));
    let mut tiers = Vec::new();
    let mut tier = start_tier;
    while !summaries.is_empty() && tier <= js::min(highest, MAX_TIER) {
        tiers.push(tier);
        tier += TIER_STEP;
    }

    let mut max_tier_distribution = OrderedMap::default();
    let (mut tier_time_sum, mut tier_time_count, mut deaths_by_tier) = (OrderedMap::default(), OrderedMap::default(), OrderedMap::default());
    // By the tier a run ended at: one past the last it cleared, so not maxTierDistribution's buckets.
    let (mut ended_at_tier_count, mut final_hp_removed_sum) = (OrderedMap::default(), OrderedMap::default());
    // Means over all runs of damage per second; a run of no length, or without the player, contributes 0.
    let (mut player_dps_sum, mut party_dps_sum) = (OrderedMap::default(), 0.0);
    // Means of each run's totals. Not the mean rate times the mean duration, because duration and damage go together from run to
    // run (Jensen's inequality); a run of no length contributes its real total here.
    let (mut player_damage_sum, mut player_healing_sum) = (OrderedMap::default(), OrderedMap::default());
    let (mut wipes, mut timeouts, mut completions) = (0.0, 0.0, 0.0);
    let (mut sum_max_tier, mut sum_tiers_cleared) = (0.0, 0.0);
    let mut sum = Rewards::default();
    if !summaries.is_empty() {
        add(&mut max_tier_distribution, "0", 0.0); // cleared nothing: always listed
    }

    for s in summaries {
        let max_tier = max_tier(s);
        sum_max_tier += max_tier;
        sum_tiers_cleared += number_or_zero(s.get("tiersCleared"));
        add(&mut max_tier_distribution, &js::num_str(max_tier), 1.0);

        let end_reason = s.get("endReason").and_then(Value::as_str);
        match end_reason {
            Some("wipe") => wipes += 1.0,
            Some("timeout") => timeouts += 1.0,
            Some("completed") => completions += 1.0,
            _ => {}
        }

        for (tier, ns) in entries(s.get("tierTimes")) {
            add(&mut tier_time_sum, tier, to_number(Some(ns)));
            add(&mut tier_time_count, tier, 1.0);
        }
        for (_, tiers) in entries(s.get("playerDeaths")) {
            for tier in tiers.as_array().into_iter().flatten() {
                add(&mut deaths_by_tier, &js::num_str(to_number(Some(tier))), 1.0);
            }
        }

        let final_tier = js::num_str(given(s.get("finalTier")).map_or(0.0, |v| to_number(Some(v))));
        add(&mut ended_at_tier_count, &final_tier, 1.0);
        add(&mut final_hp_removed_sum, &final_tier, number_or_zero(s.get("finalTierHpRemovedFrac")));

        let end_seconds = number_or_zero(s.get("endTime")) / ONE_SECOND_NS;
        let mut party_damage = 0.0;
        for (hrid, damage) in entries(s.get("playerDamageDone")) {
            let damage = number_or_zero(Some(damage));
            add(&mut player_damage_sum, hrid, damage);
            if end_seconds > 0.0 {
                add(&mut player_dps_sum, hrid, damage / end_seconds);
                party_damage += damage;
            }
        }
        if end_seconds > 0.0 && truthy(s.get("playerDamageDone")) {
            party_dps_sum += party_damage / end_seconds;
        }
        for (hrid, healing) in entries(s.get("playerHealingDone")) {
            add(&mut player_healing_sum, hrid, number_or_zero(Some(healing)));
        }

        // Counted from the highest tier, not read from tiersCleared: no tier is cleared twice, and an old summary may lack the field.
        let cleared = if max_tier >= start_tier { (max_tier - start_tier) / TIER_STEP + 1.0 } else { 0.0 };
        // The progress of a completed run belongs to the last tier, which is paid already.
        let unfinished = if end_reason == Some("completed") { 0.0 } else { progress(s.get("finalTierHpRemovedFrac")) };
        let paid = compute_trial_rewards(cleared, builders_hall, treasury, unfinished);
        sum.points += paid.points;
        sum.tokens_per_eligible_member += paid.tokens_per_eligible_member;
        sum.tokens_per_participant += paid.tokens_per_participant;
    }

    let n = summaries.len() as f64;
    let mean = |total: f64| num(if n > 0.0 { total / n } else { 0.0 });
    let means = |m| finish(m, |_, sum| sum / n);
    // The ladder is climbed in order, so a tier was cleared if a higher one was.
    let clear_chance = tiers.iter().map(|t| (js::num_str(*t), summaries.iter().filter(|s| max_tier(s) >= *t).count() as f64)).collect();
    let count_of = |counts: &OrderedMap<f64>, key: &str| counts.get(key).copied().unwrap_or(f64::NAN);
    obj!({
        "iterations": n,
        "startTier": num(start_tier),
        "tierStep": TIER_STEP,
        "maxTierCap": MAX_TIER,
        "perTierClearProbability": means(OrderedMap(clear_chance)),
        "maxTierDistribution": finish(max_tier_distribution.clone(), |_, count| count),
        "maxTierDistributionPct": means(max_tier_distribution),
        "avgTimePerTierMs": finish(tier_time_sum, |tier, ns| ns / count_of(&tier_time_count, tier) / (ONE_SECOND_NS / 1000.0)),
        "expectedMaxTierCleared": mean(sum_max_tier),
        "expectedTiersCleared": mean(sum_tiers_cleared),
        "wipeRate": mean(wipes),
        "timeoutRate": mean(timeouts),
        "completedRate": mean(completions),
        "deathsByTier": finish(deaths_by_tier, |_, count| count),
        "endedAtTierCount": finish(ended_at_tier_count.clone(), |_, count| count),
        "avgFinalTierHpRemoved": finish(final_hp_removed_sum, |tier, sum| sum / count_of(&ended_at_tier_count, tier)),
        "avgPlayerDps": means(player_dps_sum),
        // Comparable with the game's Damage and Healing columns, which are totals over the whole trial.
        "avgPlayerDamage": means(player_damage_sum),
        "avgPlayerHealing": means(player_healing_sum),
        "avgPartyDps": mean(party_dps_sum),
        "expectedGuildPoints": mean(sum.points),
        "expectedTokensPerEligibleMember": mean(sum.tokens_per_eligible_member),
        "expectedTokensPerParticipant": mean(sum.tokens_per_participant),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{data, read};
    use serde_json::json;

    fn rewards(cleared: f64, builders_hall: f64, treasury: f64, progress: f64) -> [f64; 3] {
        let r = compute_trial_rewards(cleared, builders_hall, treasury, progress);
        [r.points, r.tokens_per_eligible_member, r.tokens_per_participant]
    }

    /// `base` with `more`'s fields on top.
    fn with(base: &Value, more: Value) -> Value {
        let mut all = base.clone();
        all.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        all
    }

    fn aggregate(summaries: &[Value]) -> Value {
        aggregate_trial_results(summaries, &json!({ "startTier": 100 }))
    }

    fn near(got: &Value, want: f64) {
        assert!((got.as_f64().unwrap() - want).abs() < 1e-9, "{got}, want {want}");
    }

    /// Numbers compare by value: 1.0 is 1.
    fn same(got: &Value, want: Value) {
        let read = |v: &Value| entries(Some(v)).into_iter().map(|(k, v)| (k.clone(), v.as_f64().unwrap())).collect::<Vec<_>>();
        assert_eq!(read(got), read(&want));
    }

    /// The weak melee auto-attacker of fixtures/lab, or at a million in every skill one that kills any trial monster in one hit.
    fn fighter(hrid: &str, level: Option<f64>) -> Value {
        let mut dto = serde_json::from_str::<Value>(&read("fixtures/lab/cyclops.holychikenz.game.json")).unwrap()["player"]["dto"].take();
        dto["hrid"] = hrid.into();
        for skill in ["stamina", "intelligence", "attack", "melee", "defense", "ranged", "magic"] {
            if let Some(level) = level {
                dto[format!("{skill}Level")] = level.into();
            }
        }
        dto
    }

    fn trial(players: Vec<Value>, trial: &str, start_tier: f64, participants: f64, more: Value) -> Value {
        let request = json!({ "kind": "trial", "players": players, "guildTrial": { "trialHrid": format!("/guild_combat/{trial}"), "startTier": start_tier, "participantCount": participants }, "rngState": 7 });
        serde_json::from_str(&crate::run(data(), &with(&request, more).to_string(), None)).unwrap()
    }

    // playerDamageDone attributes the kill to the killer; idle players report 0
    #[test]
    fn the_kill_is_the_killers_and_an_idle_player_has_0() {
        // super1 kills the tier 300 monster within milliseconds; player1 (an attack every ~3 s) never gets a swing off.
        let result = trial(vec![fighter("super1", Some(1e6)), fighter("player1", None)], "chameleon", 300.0, 2.0, json!({}));
        let summary = extract_trial_summary(&result["simResult"]);
        assert_eq!(summary["endReason"], "completed");
        let damage = summary["playerDamageDone"].as_object().unwrap();
        assert_eq!(damage.len(), 2);
        assert_eq!(damage["player1"].as_f64(), Some(0.0));
        let dps = damage["super1"].as_f64().unwrap() / (summary["endTime"].as_f64().unwrap() / 1e9);
        assert!(dps > 0.0 && dps.is_finite());

        let total = aggregate_trial_results(&[summary], &json!({ "startTier": 300 }));
        near(&total["avgPlayerDps"]["super1"], dps);
        assert_eq!(total["avgPlayerDps"]["player1"].as_f64(), Some(0.0));
        near(&total["avgPartyDps"], dps);
    }

    // healing is attributed to the healer, not the unit that received it
    #[test]
    fn healing_belongs_to_the_healer() {
        // quick_aid heals the ally with the lowest HP, so all the healer does is heal a party member.
        let mut healer = fighter("healer1", Some(200.0));
        healer["abilities"] = json!([{ "hrid": "/abilities/quick_aid", "level": 100, "triggers": [] }]);
        let result = trial(vec![healer, fighter("player1", None)], "chameleon", 100.0, 5.0, json!({}));
        let sim = &result["simResult"];
        assert!(sim["healingDone"]["healer1"]["/abilities/quick_aid"].as_f64().unwrap() > 0.0, "{}", sim["healingDone"]);
        assert!(entries(sim["hitpointsGained"].get("player1")).iter().any(|(_, v)| v.as_f64().unwrap() > 0.0), "player1 was healed");
        let summary = extract_trial_summary(sim);
        assert!(summary["playerHealingDone"]["healer1"].as_f64().unwrap() > 0.0);
        assert_eq!(summary["playerHealingDone"]["player1"].as_f64(), Some(0.0));
    }

    // attackDetail 'summary' totals each attacks cell and leaves the trial summary as the histogram gives it
    #[test]
    fn a_summarised_attack_table_gives_the_same_summary() {
        let run = |detail: &str| trial(vec![fighter("player1", None), fighter("player2", None)], "jellyfish", 100.0, 2.0, json!({ "attackDetail": detail }));
        let (whole, short) = (extract_trial_summary(&run("histogram")["simResult"]), extract_trial_summary(&run("summary")["simResult"]));
        assert!(whole["playerDamageDone"]["player1"].as_f64().unwrap() > 0.0);
        assert_eq!(whole, short);
    }

    #[test]
    fn a_request_for_summaries_gets_them_and_draws_the_same_stream() {
        let run = |more: Value| trial(vec![fighter("player1", None)], "badger", 100.0, 1.0, more);
        let whole = run(json!({ "iterations": 3, "attackDetail": "summary" }));
        let short = run(json!({ "iterations": 3, "attackDetail": "summary", "reply": "summaries" }));
        let want: Vec<Value> = whole["simResults"].as_array().unwrap().iter().map(extract_trial_summary).collect();
        assert_eq!(short["simResults"], json!(want));
        assert_eq!(short["rngState"], whole["rngState"]);
        assert_eq!(run(json!({ "reply": "summaries" }))["simResult"], want[0]);
        assert!(run(json!({ "reply": "other" }))["error"].as_str().unwrap().contains("reply"));
    }

    // avgPlayerDps / avgPartyDps: hand-checked means; endTime 0 contributes 0
    #[test]
    fn damage_per_second_is_a_mean_over_every_run() {
        let base = json!({ "maxTierCleared": 0, "tiersCleared": 0, "endReason": "wipe", "finalTier": 100, "finalTierHpRemovedFrac": 0.5, "tierTimes": {}, "playerDeaths": {} });
        let total = aggregate(&[
            with(&base, json!({ "endTime": 10e9, "playerDamageDone": { "a": 1000, "b": 500 } })), // a 100, b 50, party 150
            with(&base, json!({ "endTime": 20e9, "playerDamageDone": { "a": 4000 } })), // a 200, party 200
            with(&base, json!({ "endTime": 0, "playerDamageDone": { "a": 999999 } })), // no length: 0
        ]);
        near(&total["avgPlayerDps"]["a"], 300.0 / 3.0);
        near(&total["avgPlayerDps"]["b"], 50.0 / 3.0);
        near(&total["avgPartyDps"], 350.0 / 3.0);
    }

    // computeTrialRewards: base ladder + multipliers
    #[test]
    fn a_tier_pays_200_points_and_the_first_400() {
        assert_eq!(rewards(0.0, 0.0, 0.0, 0.0), [0.0, 0.0, 0.0]);
        assert_eq!(rewards(1.0, 0.0, 0.0, 0.0), [400.0, 200.0, 300.0]);
        assert_eq!(rewards(3.0, 0.0, 0.0, 0.0), [800.0, 400.0, 600.0]);
        // Builders' Hall raises the points only, Treasury the tokens only.
        assert_eq!(rewards(2.0, 0.5, 1.0, 0.0), [900.0, 600.0, 900.0]);
    }

    // unfinished tiers pay half their reward proportional to progress, including the first tier
    #[test]
    fn an_unfinished_tier_pays_up_to_half() {
        assert_eq!(rewards(0.0, 0.0, 0.0, 0.5), [100.0, 50.0, 75.0]);
        assert_eq!(rewards(2.0, 0.5, 1.0, 0.75), [1012.5, 675.0, 1012.5]);
        let points = |summary: Value| aggregate_trial_results(&[summary], &Value::Null)["expectedGuildPoints"].as_f64();
        assert_eq!(points(json!({ "maxTierCleared": 100, "tiersCleared": 1, "finalTier": 110, "finalTierHpRemovedFrac": 0.5, "endReason": "timeout" })), Some(450.0));
        assert_eq!(points(json!({ "maxTierCleared": 300, "tiersCleared": 21, "finalTier": 300, "finalTierHpRemovedFrac": 1, "endReason": "completed" })), Some(4400.0), "the last tier is paid once");
    }

    // aggregateTrialResults: per-tier clear probability + distribution
    #[test]
    fn each_tier_has_its_chance_of_being_cleared() {
        let total = aggregate(&[
            json!({ "maxTierCleared": 100, "tiersCleared": 1, "endReason": "wipe", "tierTimes": { "100": 5e9 }, "playerDeaths": { "a": [110] } }),
            json!({ "maxTierCleared": 120, "tiersCleared": 3, "endReason": "timeout", "tierTimes": { "100": 4e9, "110": 6e9, "120": 8e9 }, "playerDeaths": {} }),
        ]);
        assert_eq!(total["iterations"].as_f64(), Some(2.0));
        same(&total["perTierClearProbability"], json!({ "100": 1, "110": 0.5, "120": 0.5 }));
        assert_eq!(["wipeRate", "timeoutRate", "completedRate"].map(|k| total[k].as_f64().unwrap()), [0.5, 0.5, 0.0]);
        same(&total["maxTierDistribution"], json!({ "0": 0, "100": 1, "120": 1 }));
        assert_eq!(total["expectedMaxTierCleared"].as_f64(), Some(110.0));
        same(&total["deathsByTier"], json!({ "110": 1 }));
        // 400 and 800 base points; tokens are half of them, and half as much again for who signed up.
        assert_eq!(["expectedGuildPoints", "expectedTokensPerEligibleMember", "expectedTokensPerParticipant"].map(|k| total[k].as_f64().unwrap()), [600.0, 300.0, 450.0]);
    }

    // aggregateTrialResults reports completedRate; end-reason rates sum to 1
    #[test]
    fn the_rates_of_how_a_run_ended_sum_to_1() {
        let run = |tier: f64, cleared: f64, reason: &str| json!({ "maxTierCleared": tier, "tiersCleared": cleared, "endReason": reason, "tierTimes": {}, "playerDeaths": {} });
        let total = aggregate(&[run(300.0, 21.0, "completed"), run(0.0, 0.0, "wipe"), run(110.0, 2.0, "timeout")]);
        assert_eq!(["completedRate", "wipeRate", "timeoutRate"].map(|k| total[k].as_f64().unwrap()), [1.0 / 3.0; 3]);
        assert_eq!(total["expectedGuildPoints"].as_f64(), Some((4400.0 + 0.0 + 600.0) / 3.0)); // all 21 tiers: 400 + 200 x 20
    }

    // aggregateTrialResults buckets avgFinalTierHpRemoved and endedAtTierCount by finalTier
    #[test]
    fn progress_is_kept_by_the_tier_a_run_ended_at() {
        let run = |tier: f64, reason: &str, last: f64, frac: f64| json!({ "maxTierCleared": tier, "endReason": reason, "finalTier": last, "finalTierHpRemovedFrac": frac, "tierTimes": {}, "playerDeaths": {} });
        let total = aggregate(&[run(0.0, "wipe", 100.0, 0.2), run(0.0, "wipe", 100.0, 0.8), run(100.0, "timeout", 110.0, 0.5)]);
        same(&total["endedAtTierCount"], json!({ "100": 2, "110": 1 }));
        same(&total["avgFinalTierHpRemoved"], json!({ "100": 0.5, "110": 0.5 }));
        same(&total["maxTierDistribution"], json!({ "0": 2, "100": 1 }));
    }

    // aggregateTrialResults handles empty input
    // aggregateTrialResults empty case includes the new total fields
    #[test]
    fn no_runs_are_all_zeros_and_empty_maps() {
        let total = aggregate_trial_results(&[], &json!({}));
        assert_eq!(total["iterations"].as_f64(), Some(0.0));
        for (key, value) in total.as_object().unwrap() {
            let empty = value.as_object().map_or(value.as_f64() == Some(0.0), Map::is_empty);
            assert!(empty || ["startTier", "tierStep", "maxTierCap"].contains(&key.as_str()), "{key}: {value}");
        }
    }

    // self-upkeep (regen, lifesteal, consumables) is excluded from playerHealingDone
    // a lone regenerating player reports zero healing done
    #[test]
    fn a_units_own_upkeep_is_no_healing_done() {
        let healed = |sources: Value| extract_trial_summary(&json!({ "manaUsed": { "solo1": 0 }, "attacks": {}, "healingDone": { "solo1": sources } }))["playerHealingDone"]["solo1"].as_f64();
        assert_eq!(healed(json!({ "regen": 500, "lifesteal": 250, "/items/marsberry_donut": 300, "/abilities/quick_aid": 42 })), Some(42.0));
        assert_eq!(healed(json!({ "regen": 1234 })), Some(0.0));
    }

    // avgPlayerDamage is the mean of per-iteration TOTALS, not rate x mean duration
    // a degenerate zero-duration iteration still contributes its real total
    #[test]
    fn mean_damage_is_of_the_totals_not_of_the_rates() {
        let run = |end: f64, damage: f64, healing: f64| json!({ "endReason": "wipe", "finalTier": 100, "endTime": end, "playerDamageDone": { "a": damage }, "playerHealingDone": { "a": healing } });
        // Length and damage go together, so the two means really differ.
        let total = aggregate(&[run(1e9, 100.0, 10.0), run(100e9, 50000.0, 90.0)]);
        near(&total["avgPlayerDamage"]["a"], 25050.0);
        near(&total["avgPlayerHealing"]["a"], 50.0);
        let from_rates = total["avgPlayerDps"]["a"].as_f64().unwrap() * (1.0 + 100.0) / 2.0;
        assert!((from_rates - 25050.0).abs() > 1.0, "{from_rates}");

        let total = aggregate(&[run(10e9, 1000.0, 0.0), run(0.0, 500.0, 0.0)]);
        near(&total["avgPlayerDamage"]["a"], 750.0);
        near(&total["avgPlayerDps"]["a"], 50.0);
    }

    // non-regression: the new fields do not disturb the pre-existing ones
    #[test]
    fn a_player_missing_from_a_run_counts_as_0_in_it() {
        let base = json!({ "maxTierCleared": 100, "tiersCleared": 1, "endReason": "wipe", "finalTier": 110, "finalTierHpRemovedFrac": 0.25, "tierTimes": { "100": 5e9 }, "playerDeaths": { "a": [110] } });
        let total = aggregate(&[with(&base, json!({ "endTime": 10e9, "playerDamageDone": { "a": 1000, "b": 500 }, "playerHealingDone": { "a": 7 } })), with(&base, json!({ "endTime": 20e9, "playerDamageDone": { "a": 4000 } }))]);
        same(&total["avgPlayerDps"], json!({ "a": 150, "b": 25 }));
        assert_eq!(["avgPartyDps", "iterations", "wipeRate", "expectedMaxTierCleared"].map(|k| total[k].as_f64().unwrap()), [175.0, 2.0, 1.0, 100.0]);
        same(&total["endedAtTierCount"], json!({ "110": 2 }));
        same(&total["deathsByTier"], json!({ "110": 2 }));
        same(&total["avgPlayerHealing"], json!({ "a": 3.5 })); // the second summary has no playerHealingDone at all
    }
}
