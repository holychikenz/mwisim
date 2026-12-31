//! One synchronous function call as JSON text, for everything but a simulation's whole result (that is lib.rs `run`):
//!   `{"fn":name,"args":{…}}` -> `{"ok":true,"value":…}` or `{"ok":false,"error","errorKind","status"?,"extra"?}`.
//! undefined, NaN and the infinities travel as "@undefined", "@NaN", "@Infinity" and "@-Infinity", both ways (shared/wasm.js).

use crate::catalog::Catalog;
use crate::data::GameData;
use crate::optimizer::descent::{self, Changes};
use crate::optimizer::exec::{Evaluator, Event, Io, Job, JobResult, Planned, Running, Search};
use crate::optimizer::tool::{Fidelity, DEFAULT_FIDELITY};
use crate::optimizer::{ability, bounds, candidates, grids, job, params, progress, scan, score, stats, swap, target, tool, tools};
use crate::labyrinth::{self as lab, FloorReport, RoomOdds, RunOptions, SkillStats, Target};
use crate::{buffs_config, costs, drops, dungeon_runs, guild_trial, js, roi, trial_stats};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::rc::Rc;

/// `obj!({ "key": value, … })` is `json!` for wide objects, whose values are moved in. json! writes the insertion out again for every
/// field, some 300 bytes of wasm each; this fills them in one shared function.
macro_rules! obj {
    ({ $($key:literal: $value:expr),* $(,)? }) => { $crate::api::object_of(&mut [$(($key, serde_json::Value::from($value))),*]) };
}
pub(crate) use obj;

/// What a call throws in JS.
#[derive(Debug)]
pub enum Failure {
    Error(String),
    Type(String),
    Range(String),
    /// An answer to a bad request: an Error with an HTTP status and more fields for the reply.
    Refusal { message: String, status: u16, extra: Map<String, Value> },
    Abort(String),
}

impl Failure {
    /// What the engine threw (lib.rs `error_kind`).
    pub fn thrown(message: String, range: bool) -> Failure {
        match crate::error_kind(&message, range) {
            ("RangeError", m) => Failure::Range(m.into()),
            ("TypeError", m) => Failure::Type(m.into()),
            (_, m) => Failure::Error(m.into()),
        }
    }

    /// Its message as lib.rs `run` reports it, and whether it is a RangeError.
    pub fn message(self) -> (String, bool) {
        match self {
            Failure::Range(m) => (m, true),
            Failure::Type(m) => (format!("TypeError: {m}"), false),
            Failure::Error(m) | Failure::Abort(m) | Failure::Refusal { message: m, .. } => (m, false),
        }
    }
}

/// What one realm keeps between calls.
#[derive(Default)]
pub struct Session {
    pub catalog: Catalog,
    /// By handle: the searches that run.
    searches: HashMap<u32, Search>,
    last_search: u32,
}

impl Session {
    pub fn new(catalog: Catalog) -> Session {
        Session { catalog, ..Session::default() }
    }
}

/// Never panics on bad input.
pub fn call(data: Option<&GameData>, session: &mut Session, request: &str) -> String {
    #[derive(serde::Deserialize)]
    struct Call {
        #[serde(rename = "fn")]
        name: String,
        #[serde(default)]
        args: Map<String, Value>,
    }
    let answer = serde_json::from_str::<Call>(request)
        .map_err(|e| Failure::Error(format!("csim call: {e}")))
        .and_then(|c| dispatch(data, session, &c.name, c.args));
    match answer {
        Ok(value) => obj!({ "ok": true, "value": value }),
        Err(Failure::Refusal { message, status, extra }) => obj!({ "ok": false, "error": message, "errorKind": "Error", "status": status, "extra": extra }),
        Err(Failure::Type(m)) => obj!({ "ok": false, "error": m, "errorKind": "TypeError" }),
        Err(Failure::Range(m)) => obj!({ "ok": false, "error": m, "errorKind": "RangeError" }),
        Err(Failure::Error(m) | Failure::Abort(m)) => obj!({ "ok": false, "error": m, "errorKind": "Error" }),
    }
    .to_string()
}

fn dispatch(data: Option<&GameData>, session: &mut Session, name: &str, mut args: Map<String, Value>) -> Result<Value, Failure> {
    let each = |key: &str, f: &dyn Fn(f64) -> Value| Ok(Value::Array(numbers(&args, key)?.into_iter().map(f).collect()));
    match name {
        "constants" => constants(session, text(&args, "module")?),
        "catalog.load" => match args.remove("maps") {
            Some(Value::Object(maps)) => {
                session.catalog.load(maps);
                Ok(Value::Null)
            }
            _ => Err(wrong("maps", "an object")),
        },
        "lab.gridSize" => Ok(lab::grid_size(float(&args, "floor")? as u32).into()),
        "lab.floorLevels" => Ok(json!(lab::floor_levels(float(&args, "floor")? as u32))),
        "lab.floorCleared" => Ok(num(lab::floor_cleared(float(&args, "level")?))),
        "lab.secondsPerClear" => Ok(num(lab::seconds_per_clear(float(&args, "chance")?, float(&args, "attemptSeconds")?))),
        "lab.meetsTarget" => {
            let odds = object(&args, "options")?;
            Ok(target(&args)?.met(&RoomOdds { chance: float(odds, "chance")?, seconds: float(odds, "seconds")? }).into())
        }
        "lab.skillingRoom" => {
            let odds = lab::skilling_room(text(&args, "skillHrid")?, float(&args, "roomLevel")?, &skill_stats(&args)?);
            Ok(obj!({ "chance": num(odds.chance), "seconds": num(odds.seconds) }))
        }
        // The highest level in low..=high at which a skilling room meets the target.
        "lab.skillingLimit" => {
            let (skill, stats, target) = (text(&args, "skillHrid")?, skill_stats(&args)?, target(&args)?);
            Ok(lab::highest_level(float(&args, "low")? as i64, float(&args, "high")? as i64, |level| target.met(&lab::skilling_room(skill, level as f64, &stats))).into())
        }
        "lab.roomsAtLevel" => Ok(num(lab::rooms_at_level(float(&args, "level")?, float(&args, "rushFloor")?))),
        "lab.runDepth" => Ok(lab::run_depth(seconds_at(&args)?, &run_options(&args)?).iter().map(floor_json).collect()),
        "lab.shortShare" => {
            let floor = |f: &Value| f.as_object().ok_or_else(|| wrong("floors", "objects")).and_then(|f| Ok(FloorReport { arrive: float(f, "arrive")?, short: float(f, "short")?, ..Default::default() }));
            Ok(num(lab::short_share(&list(&args, "floors")?.iter().map(floor).collect::<Result<Vec<_>, _>>()?)))
        }
        "lab.rushThatLasts" => Ok(json!(lab::rush_that_lasts(seconds_at(&args)?, &run_options(&args)?))),
        "buffs.buildCommunityBuffs" => buffs_config::community_buffs(defined(&args, "extra")).map(Value::Array),
        "buffs.buildLabUpgradeBuffs" => Ok(buffs_config::lab_upgrade_buffs(defined(&args, "labUpgrades")).into()),
        "buffs.resolveSealBuffs" => buffs_config::seal_buffs(defined(&args, "hrids")).map(Value::Array),
        "buffs.isPlayerAbility" => Ok((!args.get("hrid").and_then(Value::as_str).is_some_and(|h| buffs_config::MONSTER_ABILITIES.contains(&h))).into()),
        "costs.isKnownCost" => Ok(costs::known_cost(args.get("value")).is_some().into()),
        "costs.sumConsumablesUsed" => {
            let tally = costs::sum_consumables_used(of(&args, "consumablesUsed"));
            Ok(obj!({ "byItem": number_map(&tally.by_item), "total": num(tally.total) }))
        }
        "costs.consumableSecondsUsed" => Ok(bill_json(costs::consumable_seconds_used(args.get("byItem"), of(&args, "costs")))),
        "costs.partyConsumableSeconds" => {
            let (players, hours) = party(args.get("options"))?;
            Ok(bill_json(costs::party_consumable_seconds(of(&args, "consumablesUsed"), of(&args, "costs"), &players, hours)))
        }
        "costs.partyNetConsumableSeconds" => {
            let (players, hours) = party(args.get("options"))?;
            let net = costs::party_net_consumable_seconds(of(&args, "consumablesUsed"), of(&args, "costs"), of(&args, "creditByPlayer"), &players, hours);
            Ok(obj!({ "seconds": num(net.seconds), "credit": num(net.credit), "floored": net.floored }))
        }
        "costs.partyBills" => party_bills(session, &args),
        "costs.effectiveRatePerHour" => Ok(num(costs::effective_rate_per_hour(number_or_zero(args.get("ratePerHour")), number_or_zero(args.get("consumableSecondsPerHour"))))),
        "costs.effectiveNetRatePerHour" => Ok(num(costs::effective_net_rate_per_hour(number_or_zero(args.get("ratePerHour")), number_or_zero(args.get("netSecondsPerHour"))))),
        "costs.consumableTimeShare" => Ok(num(costs::consumable_time_share(number_or_zero(args.get("consumableSecondsPerHour"))))),
        "costs.consumableClassHrids" => {
            let (items, actions) = (map(session, &args, "itemDetailMap", "itemDetailMap")?, map(session, &args, "actionDetailMap", "actionDetailMap")?);
            Ok(costs::consumable_class_hrids(&items, &actions).into())
        }
        "costs.dropCreditSeconds" => {
            let monsters = map(session, &args, "monsters", "combatMonsterDetailMap")?;
            Ok(costs::drop_credit_seconds(of(&args, "simResult"), &monsters, of(&args, "creditCosts"), &strings(args.get("players"), "players")?))
        }
        "drops.calculateExpectedDrops" => {
            let (monsters, items) = (map(session, &args, "monsters", "combatMonsterDetailMap")?, map(session, &args, "items", "itemDetailMap")?);
            let player = defined(&args, "playerHrid").and_then(Value::as_str).unwrap_or("player1");
            let row = |d: drops::Drop| obj!({ "itemHrid": d.item_hrid, "name": d.name, "amount": num(d.amount), "sellPrice": num(d.sell_price) });
            Ok(drops::expected_drops(of(&args, "simResult"), &monsters, &items, player).into_iter().map(row).collect())
        }
        // For each of `runs`, how many of each of `itemHrids` one player is expected to get.
        "drops.expectedAmounts" => {
            let (monsters, player, wanted) = (map(session, &args, "monsters", "combatMonsterDetailMap")?, text(&args, "playerHrid")?, strings(args.get("itemHrids"), "itemHrids")?);
            let row = |run: &Value| -> Value {
                let amounts = drops::expected_amounts(run, &monsters, player);
                wanted.iter().map(|item| num(amounts.iter().find(|(hrid, _)| hrid == item).map_or(0.0, |(_, amount)| *amount))).collect()
            };
            Ok(list(&args, "runs")?.iter().map(row).collect())
        }
        "drops.calculateDropsPerHour" => {
            let rows = list(&args, "drops")?.iter().map(|d| d.as_object().cloned().ok_or_else(|| wrong("drops", "objects"))).collect::<Result<_, _>>()?;
            Ok(drops::drops_per_hour(rows, to_number(args.get("simulatedTimeNs"))).into_iter().map(Value::Object).collect())
        }
        "roi.chooseProtection" => Ok(roi::choose_protection(rows(&args, "candidates"), option(&args, "protectionPricing").and_then(Value::as_str).unwrap_or(roi::CHEAPEST)).into()),
        "roi.forcedProtectLevel" => Ok(num_or_null(roi::forced_protect_level(option(&args, "protectionPricing"), option(&args, "protectAt")))),
        "roi.pickProtectionRow" => {
            let row = |r: roi::ProtectionRow| {
                obj!({
                    "protectAt": num(r.protect_at), "totalCost": num(r.total_cost), "protects": num_or_null(r.protects),
                    "requestedProtectAt": num_or_null(r.requested_protect_at), "clamped": r.clamped,
                })
            };
            Ok(roi::pick_protection_row(rows(&args, "rows"), option(&args, "protectAt")).map(row).into())
        }
        "roi.isUsableEnhancementCost" => Ok(roi::usable_cost(args.get("value")).is_some().into()),
        "roi.breakEvenHours" => {
            let (base, gain) = (to_number(option(&args, "baselineRate")), to_number(option(&args, "gainPerHour")));
            Ok(num_or_null(roi::break_even_hours(option(&args, "costSeconds"), base, gain)))
        }
        "roi.enhancingHoursPerUnit" => Ok(num_or_null(roi::enhancing_hours_per_unit(option(&args, "costSeconds"), to_number(option(&args, "gainPerLevel"))))),
        "roi.marginalCostFromTargets" => Ok(num_or_null(roi::marginal_cost_from_targets(args.get("costToTarget"), args.get("costToCurrent")))),
        "dungeon.planShards" => Ok(json!(dungeon_runs::plan_shards(args.get("totalRuns"), args.get("concurrency"))?)),
        "dungeon.planBatches" => Ok(json!(dungeon_runs::plan_batches(args.get("totalRuns"), to_number(args.get("maxRunDurationNs")))?)),
        "dungeon.checkRunCount" => dungeon_runs::run_count(args.get("count"), text(&args, "what")?).map(num),
        "dungeon.runLimits" => dungeon_runs::run_limits(args.get("maxRuns"), args.get("maxRunDurationNs"), args.get("simulationTimeLimit")),
        "dungeon.clampRunHours" => Ok(num(dungeon_runs::clamp_run_hours(args.get("value")))),
        "dungeon.clampDuration" => Ok(num(dungeon_runs::clamp_duration(args.get("value")))),
        "dungeon.clampZoneWorkers" => Ok(num(dungeon_runs::clamp_zone_workers(args.get("value")))),
        "dungeon.clampRunCount" => Ok(num(dungeon_runs::clamp_run_count(args.get("value")))),
        "dungeon.mergeSimResults" => match args.remove("results") {
            Some(Value::Array(results)) => dungeon_runs::merge_sim_results(results),
            _ => dungeon_runs::merge_sim_results(Vec::new()),
        },
        "dungeon.addRunIdleTime" => dungeon_runs::add_run_idle_time(args.remove("result").unwrap_or_default()),
        "trial.sumDamageToEnemies" => {
            let players = strings(args.get("playerHridSet"), "playerHridSet")?;
            Ok(num(trial_stats::sum_damage_to_enemies(of(&args, "attacks"), text(&args, "sourceHrid")?, &players.iter().map(String::as_str).collect::<Vec<_>>())))
        }
        "trial.sumHealingDone" => Ok(num(trial_stats::sum_healing_done(of(&args, "healingDone"), text(&args, "healerHrid")?))),
        "trial.extractTrialSummary" => Ok(trial_stats::extract_trial_summary(of(&args, "simResult"))),
        "trial.computeTrialRewards" => {
            let (builders_hall, treasury) = trial_stats::reward_bonuses(of(&args, "options"));
            let paid = trial_stats::compute_trial_rewards(to_number(args.get("tiersCleared")), builders_hall, treasury, trial_stats::progress(option(&args, "finalTierHpRemovedFrac")));
            Ok(obj!({ "points": num(paid.points), "tokensPerEligibleMember": num(paid.tokens_per_eligible_member), "tokensPerParticipant": num(paid.tokens_per_participant) }))
        }
        "trial.aggregateTrialResults" => Ok(trial_stats::aggregate_trial_results(list(&args, "summaries")?, of(&args, "opts"))),
        // One simulated and scored candidate.
        "optimizer.job" => {
            job::run_job(engine(data)?, &session.catalog, args.remove("job").unwrap_or_default())
        }
        "score.scoreSimResult" => {
            let table = |key| option(&args, key).unwrap_or(&Value::Null);
            score::score_sim_result(of(&args, "simResult"), &session.catalog, table("consumableCosts"), table("dropCreditCosts")).map(Value::Object)
        }
        "score.coefficientOfVariation" => {
            let noise = score::coefficient_of_variation(&finite(&args, "values"));
            Ok(obj!({ "mean": num(noise.mean), "sd": num(noise.sd), "cv": num(noise.cv), "samples": noise.samples }))
        }
        "score.scaleCoefficientOfVariation" => {
            let of = |key| to_number(args.get(key));
            Ok(num(score::scale_coefficient_of_variation(of("cv"), of("fromHours"), of("toHours"))))
        }
        "score.noiseAwareEpsilons" => {
            let of = |key, default| option(&args, key).map_or(default, |v| to_number(Some(v)));
            let floors = (of("rankFloor", score::DEFAULT_RANK_EPSILON), of("insensitivityFloor", score::DEFAULT_INSENSITIVITY_EPSILON));
            let e = score::noise_aware_epsilons(of("cv", f64::NAN), of("fromHours", f64::NAN), of("toHours", f64::NAN), floors.0, floors.1);
            Ok(obj!({ "rank": num(e.rank), "insensitivity": num(e.insensitivity), "cvAtStage": num(e.cv_at_stage) }))
        }
        "score.costsKnown" => Ok(score::costs_known(of(&args, "consumableCosts"), of(&args, "dropCreditCosts")).into()),
        "score.reportedMetricsFor" => {
            let target = of(&args, "target");
            Ok(json!(score::reported_metrics(target.get("kind").is_some_and(|k| k == "labyrinth"), truthy(target.get("dungeon")))))
        }
        "score.defaultObjective" => {
            let is = |key| truthy(option(&args, key));
            Ok(score::default_objective(is("consumableCostsKnown"), is("labyrinth"), is("dungeon")).into())
        }
        "score.objectiveSaturation" => Ok(score::objective_saturation(text(&args, "objective")?, to_number(args.get("baselineValue"))).into()),
        "score.rankResults" => {
            let (objective, epsilon) = ranking(&args, score::DEFAULT_RANK_EPSILON);
            let results = rows(&args, "results");
            let ranked: Vec<_> = results.iter().map(|entry| score::Ranked::of(entry, objective)).collect();
            Ok(score::rank_order(&ranked, objective, epsilon).into_iter().map(|i| results[i].clone()).collect())
        }
        "score.insensitiveValues" => {
            let (objective, epsilon) = ranking(&args, score::DEFAULT_INSENSITIVITY_EPSILON);
            Ok(score::insensitive_values(rows(&args, "sweep"), of(&args, "best"), objective, epsilon).into_iter().map(num).collect())
        }
        "score.computeDeltas" => {
            let keys = defined(&args, "keys").map(|keys| strings(Some(keys), "keys")).transpose()?;
            let keys: Vec<&str> = match &keys {
                Some(keys) => keys.iter().map(String::as_str).collect(),
                None => score::all_reported_metrics(),
            };
            Ok(score::compute_deltas(args.get("metrics"), args.get("baseline"), &keys).into())
        }
        "stats.incompleteBeta" => {
            let of = |key| to_number(args.get(key));
            Ok(num(stats::incomplete_beta(of("a"), of("b"), of("x"))))
        }
        "stats.studentTTwoSidedP" => Ok(num(stats::student_t_two_sided_p(to_number(args.get("t")), to_number(args.get("df"))))),
        "stats.studentTCritical" => Ok(num(stats::student_t_critical(to_number(args.get("alpha")), to_number(args.get("df"))))),
        "stats.sidakAlpha" => Ok(num(stats::sidak_alpha(to_number(args.get("alpha")), to_number(args.get("count"))))),
        "stats.mean" => Ok(num(stats::mean(&finite(&args, "values")))),
        "stats.variance" => Ok(num(stats::variance(&finite(&args, "values")))),
        "stats.pairedComparison" => {
            let samples = |key| rows(&args, key).iter().map(|v| to_number(Some(v))).collect::<Vec<_>>();
            let of = |key, default| option(&args, key).map_or(default, |v| to_number(Some(v)));
            Ok(stats::paired_comparison(&samples("candidateSamples"), &samples("baselineSamples"), of("alpha", 0.05), of("familySize", 1.0)).to_json())
        }
        "target.buildCrateBuffs" => target::crate_buffs(&session.catalog, rows(&args, "crates")).map(Value::Array),
        "target.knownCrates" => Ok(json!(target::known_crates(&session.catalog)?)),
        "target.stripConsumables" => Ok(target::strip_consumables(rows(&args, "playerDTOs")).into()),
        "target.normaliseTarget" => target::normalise(&session.catalog, of(&args, "body")),
        "target.markDungeon" => target::mark_dungeon(&session.catalog, of(&args, "target")),
        "target.targetExtraBuffs" => Ok(target::extra_buffs(of(&args, "target")).into()),
        "candidates.multiplierRatio" => {
            let of = |key| to_number(args.get(key));
            Ok(num_or_null(candidates::Multipliers::of(&session.catalog)?.ratio(of("from"), of("to"))))
        }
        "candidates.enumerateEquipment" => candidates::enumerate_equipment(&session.catalog, rows(&args, "playerDTOs"), to_number(option(&args, "step"))).map(Value::Array),
        "candidates.applyEnhancement" => {
            let max = candidates::Multipliers::of(&session.catalog)?.max_level();
            candidates::apply_enhancement(max, rows(&args, "playerDTOs"), of(&args, "candidate")).map(Value::Array)
        }
        "candidates.liveEnhancementStats" => Ok(json!(candidates::live_enhancement_stats(args.get("gameItem")))),
        "candidates.hasLiveEnhancementBonus" => Ok((!candidates::live_enhancement_stats(args.get("gameItem")).is_empty()).into()),
        "tool.sanitiseConsumableCosts" => Ok(tool::known_costs(of(&args, "input"))),
        "tool.sanitiseFidelity" => Ok(tool::Fidelity::sanitised(of(&args, "input")).to_json()),
        "tool.costTables" => {
            let costs = tool::Costs::of(of(&args, "body"), truthy(option(&args, "labyrinth")), option(&args, "simPlayers").and_then(Value::as_array).map_or(&[], Vec::as_slice));
            Ok(obj!({ "consumableCosts": costs.consumables, "dropCreditCosts": costs.drop_credit, "consumableCostsKnown": costs.known }))
        }
        // A request body, checked and read, for the tools that are still JavaScript; a bad one is refused.
        "tool.setup" => {
            let body = of(&args, "body");
            let setup = tool::Setup::of(&session.catalog, body, false)?;
            let metrics = tool::metrics_of(&setup.target);
            Ok(obj!({
                "target": setup.target, "reportedMetrics": metrics, "simPlayers": setup.players, "extraBuffs": setup.extra_buffs, "objective": setup.objective,
                "consumableCosts": setup.costs.consumables, "dropCreditCosts": setup.costs.drop_credit, "consumableCostsKnown": setup.costs.known,
                "scan": Fidelity::of(body).to_json(),
            }))
        }
        "scan.estimateWorkload" => {
            let of = |key, default| option(&args, key).map_or(default, |v| to_number(Some(v)));
            let given = truthy(args.get("options"));
            let (hours, replicates) = if given { (of("hours", f64::NAN), of("replicates", f64::NAN)) } else { (f64::NAN, f64::NAN) };
            Ok(scan::Workload::of(to_number(args.get("candidateCount")), hours, replicates).to_json())
        }
        // For fixtures/golden alone: what either scan says when it is given no candidates.
        "scan.scanEquipment" | "scan.rankCandidates" => {
            let run = scan::Run { players: Rc::default(), candidates: Vec::new(), objective: String::new(), fidelity: DEFAULT_FIDELITY, seed_base: 0.0 };
            let scans = name == "scan.scanEquipment";
            let run = move |io| -> Running { Box::pin(async move { if scans { scan::scan(&io, run).await } else { scan::rank(&io, run).await } }) };
            Search::new(no_target(""), Box::new(run)).step(Vec::new(), false)?.finished.unwrap_or(Ok(Value::Null))
        }
        "grids.niceStep" => Ok(num(grids::nice_step(defined(&args, "raw").and_then(score::finite).unwrap_or(f64::NAN)))),
        "grids.coarseAbsoluteStep" => Ok(num(grids::coarse_absolute_step(to_number(args.get("maxValue")), target_points(&args)?))),
        "grids.coarseAbsoluteGrid" => Ok(values(grids::coarse_absolute(to_number(args.get("maxValue")), target_points(&args)?))),
        "grids.fineAbsoluteGrid" => {
            let most = to_number(args.get("maxValue"));
            let step = defined(&args, "step").map_or_else(|| grids::coarse_absolute_step(most, grids::COARSE_POINTS), |v| to_number(Some(v)));
            Ok(values(grids::fine_absolute(to_number(args.get("current")), most, step)))
        }
        "grids.coarsePercentGrid" => Ok(values(grids::coarse_percent(float_or(&args, "step", grids::COARSE_PERCENT_STEP)?))),
        "grids.finePercentGrid" => {
            let (window, step) = (float_or(&args, "window", grids::FINE_PERCENT_WINDOW)?, float_or(&args, "step", grids::FINE_PERCENT_STEP)?);
            Ok(values(grids::fine_percent(to_number(args.get("current")), window, step)))
        }
        "grids.countGrid" => Ok(values(grids::counts(to_number(args.get("maxValue")), args.get("current").and_then(score::finite)))),
        "grids.gridFor" => Ok(values(grids::of_param(of(&args, "param"), truthy(option(&args, "fine")), option(&args, "current").map_or(0.0, |v| to_number(Some(v)))))),
        "grids.coarseGridSize" => Ok(grids::coarse_size(rows(&args, "params")).into()),
        "params.classifySearchableCondition" => Ok(params::classify(text(&args, "conditionHrid")?).map(|(kind, bound)| obj!({ "kind": kind, "boundKey": bound })).into()),
        "params.validateTriggerShape" => {
            let trigger = Value::Object(args);
            Ok(match params::Rules::of(&session.catalog)?.check(&trigger) {
                Ok(()) => obj!({ "valid": true }),
                Err(reason) => obj!({ "valid": false, "reason": reason }),
            })
        }
        "params.describeSearchability" => {
            let slot_kind = option(&args, "slotKind").and_then(Value::as_str).unwrap_or("");
            Ok(match params::Rules::of(&session.catalog)?.searchable(of(&args, "trigger"), slot_kind, truthy(option(&args, "labyrinth"))) {
                Ok((kind, bound)) => obj!({ "searchable": true, "kind": kind, "boundKey": bound }),
                Err(reason) => obj!({ "searchable": false, "reason": reason }),
            })
        }
        "params.resolveMaxValue" => Ok(params::max_value(text(&args, "dependencyHrid")?, text(&args, "boundKey")?, of(&args, "bounds"), Some(float_or(&args, "playerIndex", 0.0)? as usize))),
        "params.collectSearchParams" => {
            let (rules, labyrinth) = (params::Rules::of(&session.catalog)?, truthy(option(&args, "labyrinth")));
            let (params, rejected) = params::collect(&rules, rows(&args, "playerDTOs"), rows(&args, "selection"), of(&args, "bounds"), labyrinth);
            Ok(obj!({ "params": params, "rejected": rejected }))
        }
        "params.enumerateTriggers" => Ok(params::enumerate(&params::Rules::of(&session.catalog)?, rows(&args, "playerDTOs"), truthy(option(&args, "labyrinth"))).into()),
        "params.applyValues" => {
            let values: Vec<f64> = rows(&args, "values").iter().map(|v| score::finite(v).unwrap_or(f64::NAN)).collect();
            Ok(params::apply(rows(&args, "playerDTOs"), rows(&args, "params"), &values).into())
        }
        "params.countConditions" => Ok(params::count(rows(&args, "playerDTOs")).into()),
        "params.readValues" => Ok(values(params::read(rows(&args, "playerDTOs"), rows(&args, "params")))),
        "bounds.boundsFromSpawnInfo" => Ok(bounds::of_spawn_info(engine(data)?, of(&args, "spawnInfo"), float_or(&args, "difficultyTier", 0.0)?)),
        "bounds.deriveEnemyBounds" => bounds::of_zone(engine(data)?, &session.catalog, text(&args, "zoneHrid")?, float_or(&args, "difficultyTier", 0.0)?),
        "bounds.deriveLabyrinthEnemyBounds" => Ok(bounds::of_room(engine(data)?, args.get("monsterHrid").and_then(Value::as_str), number_or_zero(args.get("roomLevel")))),
        "bounds.derivePlayerBounds" => {
            let none = json!([]);
            let buffs = |key| option(&args, key).unwrap_or(&none);
            Ok(bounds::of_players(engine(data)?, rows(&args, "playerDTOs"), buffs("zoneBuffs"), buffs("extraBuffs")))
        }
        "bounds.deriveBounds" => {
            let none = json!([]);
            let options = object(&args, "options")?;
            bounds::derive(engine(data)?, &session.catalog, rows(options, "playerDTOs"), of(options, "target"), defined(options, "extraBuffs").unwrap_or(&none))
        }
        "progress.xpBetween" => Ok(num(progress::Tables::of(&session.catalog)?.xp_between(to_number(args.get("from")), to_number(args.get("to"))))),
        "progress.mainStatOf" => Ok(progress::Tables::of(&session.catalog)?.main_stat(of(&args, "dto")).into()),
        "progress.bookFor" => {
            let tables = progress::Tables::of(&session.catalog)?;
            Ok(tables.book_for(defined(&args, "abilityHrid").and_then(Value::as_str)).map_or("@undefined".into(), |(hrid, _)| hrid.clone().into()))
        }
        "progress.withCosts" => Ok(progress::with_costs(object(&args, "row")?.clone()).into()),
        "optimizer.preview" => {
            let reply = tools::preview(&session.catalog, text(&args, "path")?, of(&args, "body"), of(&args, "poolSize"));
            Ok(obj!({ "status": reply.status, "json": reply.json }))
        }
        // `{ path, body }`: a tool's run. Or `{ rank: { ids, objective, hours, replicates, alpha, seedBase, cancelled } }`: the ranking of
        // candidates only the caller knows, for the tools that are still JavaScript; its jobs have no players. Or
        // `{ descend }` ([`descend_only`]). Answers `{ handle, start }`, or `{ status, json }` for a request that is refused.
        "search.start" => {
            let planned = match (args.get("rank"), args.get("descend")) {
                (Some(rank), _) => rank_only(rank)?,
                (_, Some(descent)) => descend_only(&session.catalog, descent)?,
                _ => match tools::plan(&session.catalog, text(&args, "path")?, of(&args, "body")) {
                    Ok(planned) => planned,
                    Err(reply) => return Ok(obj!({ "status": reply.status, "json": reply.json })),
                },
            };
            session.last_search += 1;
            session.searches.insert(session.last_search, Search::new(planned.evaluator, planned.run));
            Ok(obj!({ "handle": session.last_search, "start": planned.start }))
        }
        "abilities.labelOf" => Ok(ability::label_of(text(&args, "coordinate")?).into()),
        "abilities.triggersText" => Ok(ability::Words::of(&session.catalog)?.triggers(of(&args, "ability")).into()),
        "abilities.otherTriggers" => Ok(ability::Words::of(&session.catalog)?.other_triggers(of(&args, "was"), of(&args, "is")).into()),
        "swaps.labelOf" => Ok(swap::label_of(text(&args, "coordinate")?).into()),
        "search.step" => search_step(session, &args),
        // Forgets a search before its end. One that has ended is forgotten already.
        "search.drop" => Ok(session.searches.remove(&handle(&args)?).is_some().into()),
        // The JavaScript behaviour later ports lean on, callable so that fixtures/golden can check it on both targets.
        "js.numStr" => each("xs", &|x| js::num_str(x).into()),
        "js.toFixed" => {
            let d = number(args.get("d").unwrap_or(&Value::Null)).filter(|d| (0.0..=100.0).contains(d)).ok_or_else(|| wrong("d", "0 to 100"))?;
            each("xs", &|x| js::to_fixed(x, d as usize).into())
        }
        "js.localeCompare" => {
            let a = text(&args, "a")?;
            list(&args, "bs")?.iter().map(|b| b.as_str().map(|b| json!(js::locale_compare(a, b) as i32)).ok_or_else(|| wrong("bs", "strings"))).collect()
        }
        "js.sort" => sort(&args),
        "lab.highestLevel" => {
            let limit = float(&args, "limit")? as i64;
            Ok(lab::highest_level(float(&args, "low")? as i64, float(&args, "high")? as i64, |level| level <= limit).into())
        }
        "math.exp" => each("xs", &|x| num(js::exp(x))),
        "math.log" => each("xs", &|x| num(js::ln(x))),
        "math.log10" => each("xs", &|x| num(js::log10(x))),
        "math.sin" => each("xs", &|x| num(js::sin(x))),
        "math.pow" => Ok(numbers(&args, "xs")?.into_iter().zip(numbers(&args, "ys")?).map(|(x, y)| num(js::pow(x, y))).collect()),
        _ => Err(Failure::Error(format!("csim call: no function {name:?}"))),
    }
}

/// The engine's data, for the calls that need `load_data`.
fn engine(data: Option<&GameData>) -> Result<&GameData, Failure> {
    data.ok_or_else(|| Failure::Error("csim wasm twin: load_data() was not called".into()))
}

fn values(all: Vec<f64>) -> Value {
    all.into_iter().map(num).collect()
}

fn target_points(args: &Map<String, Value>) -> Result<f64, Failure> {
    let points = float_or(args, "targetPoints", grids::COARSE_POINTS)?;
    if points > 1000.0 { Err(wrong("targetPoints", "at most 1000")) } else { Ok(points) } // each is a value of the grid
}

fn handle(args: &Map<String, Value>) -> Result<u32, Failure> {
    Ok(float(args, "handle")? as u32)
}

/// For a run whose jobs do not leave as they are.
fn no_target(cancelled: &str) -> Evaluator {
    Evaluator { zone: Value::Null, labyrinth: Value::Null, extra_buffs: Vec::new(), consumable_costs: Value::Null, drop_credit_costs: Value::Null, cancelled: cancelled.into() }
}

fn rank_only(options: &Value) -> Result<Planned, Failure> {
    let options = options.as_object().ok_or_else(|| wrong("rank", "an object"))?;
    let candidates = strings(options.get("ids"), "ids")?.into_iter().map(|id| (obj!({ "id": id }), Rc::default())).collect();
    let fidelity = Fidelity { hours: float(options, "hours")?, replicates: float(options, "replicates")?, alpha: float(options, "alpha")? };
    if fidelity.replicates > 1000.0 {
        return Err(wrong("replicates", "at most 1000")); // each is a column of every candidate's table
    }
    let run = scan::Run { players: Rc::default(), candidates, objective: text(options, "objective")?.into(), fidelity, seed_base: float(options, "seedBase")? };
    Ok(Planned { start: obj!({}), evaluator: no_target(text(options, "cancelled")?), run: Box::new(move |io| Box::pin(async move { scan::rank(&io, run).await })) })
}

/// For labSearch.js, which has a ranking of its own: one pass over what one player can change. `changes`: "gear" or "abilities", as `subject`
/// owns them (`owned`, and for abilities `triggerMemory`); `player`: where the descent starts. Each batch is one ranking: the player to
/// beat, `baseline`, then every candidate. Its one result is the best of them, with `{ delta, deltaPct, significant }` as its metrics.
/// Answers `{ steps }`.
fn descend_only(catalog: &Catalog, options: &Value) -> Result<Planned, Failure> {
    let (subject, owned) = (options.get("subject").unwrap_or(&Value::Null), options.get("owned"));
    let (changes, coordinates): (Box<dyn Changes>, Vec<&str>) = match options.get("changes").and_then(Value::as_str) {
        Some("gear") => {
            let all = owned.and_then(Value::as_array).into_iter().flatten().filter_map(|o| o.get("itemHrid")?.as_str().map(String::from)).collect();
            (Box::new(swap::Swaps::of(catalog, subject, owned, Some(all), false, |_| false)?), swap::gear().collect())
        }
        Some("abilities") => (Box::new(ability::Abilities::of(catalog, subject, owned, options.get("triggerMemory"))?), ability::COORDINATES.to_vec()),
        _ => return Err(wrong("changes", "gear or abilities")),
    };
    let player = options.get("player").cloned().unwrap_or_default();
    let run = move |io: Io| -> Running {
        Box::pin(async move {
            let rank = async |player: &Value, rows: Vec<Value>, label: String| {
                io.progress(obj!({ "label": label }));
                let job = |id: String, player: Value| Job { id, players: Rc::new(vec![player]), labyrinth: None, time_limit: 0.0, seed: 0.0 };
                let candidates = rows.iter().map(|row| job(js::to_text(row.get("id")), changes.apply(player, row)));
                let ranked = io.evaluate([job("baseline".into(), player.clone())].into_iter().chain(candidates).collect()).await?;
                let best = ranked.into_iter().next().and_then(|r| Some((rows.into_iter().find(|row| row["id"] == *r.id)?, r.outcome.ok()?)));
                let Some((Value::Object(mut best), measured)) = best else { return Err(Failure::Error("csim search: a ranking has no best candidate".into())) };
                best.extend(entries(Some(&measured)).into_iter().map(|(key, value)| (key.clone(), value.clone())));
                Ok(best.into())
            };
            let (_, steps) = descent::descend(&*changes, player, &coordinates, 1.0, "significant", rank).await?;
            Ok(obj!({ "steps": steps }))
        })
    };
    Ok(Planned { start: obj!({}), evaluator: no_target(""), run: Box::new(run) })
}

/// `{ handle, done?: [{ batch, results: [{ id, metrics } | { id, error }] }], abort? }` -> `{ events: [{ frame } | { batch, jobs }], finished }`.
/// Events are in order. The last frame of a search is its `result`, `cancelled` or `error`, and the search is then forgotten.
fn search_step(session: &mut Session, args: &Map<String, Value>) -> Result<Value, Failure> {
    let handle = handle(args)?;
    let result = |r: &Value| {
        let r = r.as_object().ok_or_else(|| wrong("results", "objects"))?;
        let failed = r.get("error").filter(|e| truthy(Some(e)));
        Ok(JobResult { id: js::to_text(r.get("id")), outcome: failed.map_or_else(|| Ok(r.get("metrics").cloned().unwrap_or_default()), |e| Err(js::to_text(Some(e)))) })
    };
    let batch = |b: &Value| {
        let b = b.as_object().ok_or_else(|| wrong("done", "objects"))?;
        Ok((float(b, "batch")? as u32, list(b, "results")?.iter().map(result).collect::<Result<_, Failure>>()?))
    };
    let done = rows(args, "done").iter().map(batch).collect::<Result<_, Failure>>()?;
    let search = session.searches.get_mut(&handle).ok_or_else(|| Failure::Error(format!("csim search: no search {handle}")))?;
    let step = search.step(done, truthy(args.get("abort")))?;
    let event = |event: Event| match event {
        Event::Batch(batch, jobs) => obj!({ "batch": batch, "jobs": jobs.iter().map(|job| search.evaluator().job_json(job)).collect::<Vec<_>>() }),
        Event::Progress(progress) => {
            let mut frame = Map::from_iter([("type".to_string(), json!("progress"))]);
            frame.extend(entries(Some(&progress)).into_iter().map(|(k, v)| (k.clone(), v.clone())));
            obj!({ "frame": frame })
        }
    };
    let mut events: Vec<Value> = step.events.into_iter().map(event).collect();
    let finished = step.finished.is_some();
    if let Some(end) = step.finished {
        events.push(obj!({ "frame": match end {
            Ok(result) => obj!({ "type": "result", "result": result }),
            Err(Failure::Abort(message)) => obj!({ "type": "cancelled", "error": message }),
            Err(failure) => obj!({ "type": "error", "error": failure.message().0 }),
        } }));
        session.searches.remove(&handle);
    }
    Ok(obj!({ "events": events, "finished": finished }))
}

/// A JS module's exported constants.
fn constants(session: &Session, module: &str) -> Result<Value, Failure> {
    match module {
        "labyrinth" => {
            let supplies = RunOptions::default();
            Ok(obj!({
                "DEFAULT_SUPPLIES": obj!({ "rushFloor": supplies.rush_floor, "torches": supplies.torches, "torch": supplies.torch, "shrouds": supplies.shrouds }),
                "LAB_MONSTERS": lab::LAB_MONSTERS,
                "LAB_ROOMS": supplies.rooms,
                "LAB_SKILLS": lab::LAB_SKILLS,
                "MAX_FLOOR": lab::MAX_FLOOR,
                "ROOM_SECONDS": lab::ROOM_SECONDS,
                "SHORT_RUNS": lab::SHORT_RUNS,
                "TORCH_PRESERVE": lab::TORCH_PRESERVE.iter().map(|(hrid, keep)| (hrid.to_string(), json!(keep))).collect::<Map<_, _>>(),
                "XP_PER_ROOM_LEVEL": lab::XP_PER_ROOM_LEVEL,
            }))
        }
        // Modules with nothing but functions.
        "communityBuffs" | "drops" | "monsterAbilities" => Ok(obj!({})),
        "abilities" => Ok(obj!({ "MONSTER_ABILITIES": buffs_config::MONSTER_ABILITIES })),
        "swaps" => Ok(obj!({ "COORDINATES": swap::COORDINATES.iter().map(|(key, _)| *key).collect::<Vec<_>>() })),
        "labUpgrades" => Ok(obj!({ "LAB_UPGRADE_DEFS": buffs_config::LAB_UPGRADE_DEFS, "MAX_LAB_UPGRADE_LEVEL": buffs_config::MAX_LAB_UPGRADE_LEVEL })),
        "personalBuffs" => Ok(obj!({ "SEAL_DEFS": buffs_config::seal_defs(), "SEAL_OPTIONS": buffs_config::seal_options() })),
        "consumableCost" => Ok(obj!({ "MIN_CLOCK_DIVISOR": costs::MIN_CLOCK_DIVISOR })),
        "target" => Ok(obj!({ "MAX_LAB_UPGRADE_LEVEL": buffs_config::MAX_LAB_UPGRADE_LEVEL, "MAX_ROOM_LEVEL": target::MAX_ROOM_LEVEL, "MIN_ROOM_LEVEL": target::MIN_ROOM_LEVEL })),
        "candidates" => Ok(obj!({ "DEFAULT_STEP": candidates::DEFAULT_STEP, "MAX_ENHANCEMENT_LEVEL": candidates::Multipliers::of(&session.catalog)?.max_level() })),
        "grids" => Ok(obj!({
            "COARSE_PERCENT_STEP": grids::COARSE_PERCENT_STEP, "COARSE_POINTS": grids::COARSE_POINTS, "FINE_PERCENT_STEP": grids::FINE_PERCENT_STEP,
            "FINE_PERCENT_WINDOW": grids::FINE_PERCENT_WINDOW, "FINE_POINTS": grids::FINE_POINTS,
        })),
        "params" => {
            let searchable = |(hrid, kind, bound): (&str, &str, &str)| (hrid.to_string(), obj!({ "kind": kind, "boundKey": bound }));
            Ok(obj!({
                "LABYRINTH_CONSUMABLE_REASON": params::LABYRINTH_CONSUMABLE_REASON, "SEARCHABLE_CONDITIONS": params::SEARCHABLE.into_iter().map(searchable).collect::<Map<_, _>>(),
                "SLOT_KINDS": params::SLOT_KINDS.to_vec(),
            }))
        }
        "scan" => {
            let d = DEFAULT_FIDELITY;
            Ok(obj!({ "DEFAULT_SCAN": obj!({ "hours": num(d.hours), "replicates": num(d.replicates), "step": num(candidates::DEFAULT_STEP), "alpha": num(d.alpha) }), "DEFAULT_SEED_BASE": num(scan::DEFAULT_SEED_BASE) }))
        }
        "progress" => Ok(obj!({ "DEFAULT_LEVELS": num(progress::DEFAULT_LEVELS), "EXTRA_STATS": progress::EXTRA_STATS, "MAX_LEVEL": num(progress::Tables::of(&session.catalog)?.max_level()) })),
        "score" => Ok(obj!({
            "ALL_REPORTED_METRICS": score::all_reported_metrics(),
            "COMPLETION_OBJECTIVES": score::COMPLETION_OBJECTIVES,
            "COSTED_OBJECTIVES": score::COSTED_OBJECTIVES,
            "DEFAULT_INSENSITIVITY_EPSILON": score::DEFAULT_INSENSITIVITY_EPSILON,
            "DEFAULT_RANK_EPSILON": score::DEFAULT_RANK_EPSILON,
            "DUNGEON_REPORTED_METRICS": score::DUNGEON_REPORTED_METRICS,
            "INSENSITIVITY_SIGMA_MULTIPLIER": score::INSENSITIVITY_SIGMA_MULTIPLIER,
            "LABYRINTH_REPORTED_METRICS": score::LABYRINTH_REPORTED_METRICS,
            "MAX_DERIVED_EPSILON": score::MAX_DERIVED_EPSILON,
            "OBJECTIVE_METRICS": score::OBJECTIVE_METRICS,
            "ONE_HOUR_NS": score::ONE_HOUR_NS,
            "RANK_SIGMA_MULTIPLIER": score::RANK_SIGMA_MULTIPLIER,
            "REPORTED_METRICS": score::REPORTED_METRICS,
        })),
        "enhancementRoi" => Ok(obj!({
            "MIRROR_OF_PROTECTION": roi::MIRROR_OF_PROTECTION,
            "PROTECTION_PRICING": obj!({ "CHEAPEST": roi::CHEAPEST, "MIRROR": roi::MIRROR, "FREE": roi::FREE }),
        })),
        "dungeonRuns" => Ok(obj!({
            "BATCH_BUDGET_HOURS": dungeon_runs::BATCH_BUDGET_HOURS,
            "DEFAULT_CONCURRENCY": dungeon_runs::DEFAULT_CONCURRENCY,
            "DEFAULT_DUNGEON_RUNS": dungeon_runs::DEFAULT_DUNGEON_RUNS,
            "DEFAULT_MAX_RUN_HOURS": dungeon_runs::DEFAULT_MAX_RUN_HOURS,
            "MAX_DUNGEON_RUNS": dungeon_runs::MAX_DUNGEON_RUNS,
            "MAX_DURATION_HOURS": dungeon_runs::MAX_DURATION_HOURS,
            "MAX_RUN_HOURS": dungeon_runs::MAX_RUN_HOURS,
            "MAX_SHARDS": dungeon_runs::MAX_SHARDS,
            "MAX_ZONE_WORKERS": dungeon_runs::MAX_ZONE_WORKERS,
            "MERGE_RULES": dungeon_runs::MERGE_RULES.iter().map(|(key, rule)| (key.to_string(), json!(rule))).collect::<Map<_, _>>(),
            "MIN_DURATION_HOURS": dungeon_runs::MIN_DURATION_HOURS,
            "MIN_RUNS_PER_SHARD": dungeon_runs::MIN_RUNS_PER_SHARD,
            "MIN_RUN_HOURS": dungeon_runs::MIN_RUN_HOURS,
            "ONE_HOUR_NS": dungeon_runs::ONE_HOUR_NS,
        })),
        "guildTrialStats" => Ok(obj!({
            "SELF_UPKEEP_SOURCES": trial_stats::SELF_UPKEEP_SOURCES,
            "TOKENS_BASE_POINTS_SHARE": trial_stats::TOKENS_BASE_POINTS_SHARE,
            "TOKENS_PARTICIPATION_MULTIPLIER": trial_stats::TOKENS_PARTICIPATION_MULTIPLIER,
        })),
        "trialLadder" => Ok(obj!({
            "TRIAL_DURATION_NS": guild_trial::TRIAL_DURATION_NS,
            "TRIAL_MAX_TIER": guild_trial::MAX_TIER,
            "TRIAL_START_TIER": guild_trial::START_TIER,
            "TRIAL_TIER_STEP": guild_trial::TIER_STEP,
        })),
        _ => Err(Failure::Error(format!("csim call: no constants for {module:?}"))),
    }
}

/// `target`: `{ mode: "time" | "clear", value }`.
fn target(args: &Map<String, Value>) -> Result<Target, Failure> {
    let target = object(args, "target")?;
    let value = float(target, "value")?;
    Ok(if target.get("mode").and_then(Value::as_str) == Some("time") { Target::Time(value) } else { Target::Chance(value) })
}

fn skill_stats(args: &Map<String, Value>) -> Result<SkillStats, Failure> {
    let stats = object(args, "options")?;
    let ratio = |key| float_or(stats, key, 0.0);
    Ok(SkillStats { level: float(stats, "level")?, efficiency: ratio("efficiency")?, speed: ratio("speed")?, success: ratio("success")?, double: ratio("double")? })
}

/// `tables`: `{ room: [seconds at level 0, 1, …] }`, @Infinity for a room that cannot be cleared, as is any level past the end.
fn seconds_at(args: &Map<String, Value>) -> Result<impl Fn(&str, u32) -> f64, Failure> {
    let tables = object(args, "tables")?;
    let tables = tables.keys().map(|room| Ok((room.clone(), numbers(tables, room)?))).collect::<Result<HashMap<_, _>, Failure>>()?;
    Ok(move |room: &str, level: u32| tables.get(room).and_then(|t| t.get(level as usize)).copied().unwrap_or(f64::INFINITY))
}

fn run_options(args: &Map<String, Value>) -> Result<RunOptions, Failure> {
    let (options, d) = (object(args, "options")?, RunOptions::default());
    let whole = |key, default: u32| float_or(options, key, default.into()).map(|n| n as u32);
    Ok(RunOptions {
        rooms: if options.contains_key("rooms") { list(options, "rooms")?.iter().map(|r| r.as_str().map(String::from).ok_or_else(|| wrong("rooms", "strings"))).collect::<Result<_, _>>()? } else { d.rooms },
        runs: whole("runs", d.runs)?,
        max_floor: whole("maxFloor", d.max_floor)?,
        seed: whole("seed", d.seed)?,
        rush_floor: whole("rushFloor", d.rush_floor)?,
        torches: float_or(options, "torches", d.torches)?,
        torch: if options.contains_key("torch") { text(options, "torch")?.into() } else { d.torch },
        shrouds: float_or(options, "shrouds", d.shrouds)?,
    })
}

fn floor_json(f: &FloorReport) -> Value {
    obj!({
        "floor": f.floor, "levels": <[u32; 2]>::from(f.levels), "open": num(f.open), "arrive": num(f.arrive), "cross": num(f.cross), "short": num(f.short), "torches": num(f.torches),
        "shrouds": num(f.shrouds), "treasure": num(f.treasure), "chests": num(f.chests), "boxes": num(f.boxes), "combatBoxes": num(f.combat_boxes),
        "tokens": num(f.tokens), "runes": num(f.runes), "minutes": num(f.minutes),
        "cleared": f.cleared.iter().map(|(room, levels)| (room.clone(), num(*levels))).collect::<Map<_, _>>(),
    })
}

fn bill_json(bill: costs::Bill) -> Value {
    obj!({ "seconds": num(bill.seconds), "priced": bill.priced, "unpriced": bill.unpriced })
}

/// `{ players?, hours? }`: who shares a bill, and over how many hours (1).
fn party(options: Option<&Value>) -> Result<(Vec<String>, f64), Failure> {
    let hours = options.and_then(|o| o.get("hours")).filter(|h| *h != "@undefined");
    Ok((strings(options.and_then(|o| o.get("players")), "players")?, hours.map_or(1.0, |h| to_number(Some(h)))))
}

/// [`costs::party_bill`] for the zone results: `{ runs, costs, creditCosts? }`, one answer per run
/// `{ consumablesUsed, players, hours, rates?, drops? }`. `effective` is its `rates` on the real clock.
/// With drops (a SimResult's kills and multipliers) and creditCosts, `net` holds the drop credit and what it leaves, and is the clock.
fn party_bills(session: &Session, args: &Map<String, Value>) -> Result<Value, Failure> {
    let credit_costs = of(args, "creditCosts");
    let run = |run: &Value| {
        let run = run.as_object().ok_or_else(|| wrong("runs", "objects"))?;
        let monsters = if truthy(run.get("drops")) && truthy(Some(credit_costs)) { Some(session.catalog.get("combatMonsterDetailMap")?) } else { None };
        let drops = monsters.as_ref().map(|monsters| (of(run, "drops"), &**monsters, credit_costs));
        let bill = costs::party_bill(of(run, "consumablesUsed"), of(args, "costs"), drops, &strings(run.get("players"), "players")?, to_number(run.get("hours")));
        let effective: Vec<Value> = rows(run, "rates").iter().map(|rate| num(bill.on_clock(number_or_zero(Some(rate))))).collect();
        Ok(obj!({
            "unitsPerHour": num(bill.units),
            "unitsPerHourByItem": number_map(&bill.units_by_item),
            "secondsPerHour": num(bill.seconds),
            "timeShare": num(bill.time_share),
            "priced": bill.priced,
            "unpriced": bill.unpriced,
            "net": bill.net.as_ref().map(|net| obj!({ "creditSecondsPerHour": num(net.credit), "secondsPerHour": num(net.seconds), "floored": net.floored })),
            "effective": effective,
        }))
    };
    list(args, "runs")?.iter().map(run).collect()
}

/// `{ key: number }` for the reply.
pub fn number_map(m: &js::OrderedMap<f64>) -> Map<String, Value> {
    m.iter().map(|(k, v)| (k.clone(), num(*v))).collect()
}

/// `items` sorted as `by` says: the order as indexes, or for "utf16" (a bare `.sort()`) the strings themselves.
fn sort(args: &Map<String, Value>) -> Result<Value, Failure> {
    let (by, items) = (text(args, "by")?, list(args, "items")?);
    if matches!(by, "locale" | "utf16") {
        let strings: Vec<&str> = items.iter().map(|v| v.as_str().ok_or_else(|| wrong("items", "strings"))).collect::<Result<_, _>>()?;
        let mut order: Vec<usize> = (0..strings.len()).collect();
        if by == "locale" {
            js::sort_js(&mut order, |a, b| js::locale_compare(strings[*a], strings[*b]) as i32 as f64);
            return Ok(json!(order));
        }
        js::sort_js(&mut order, |a, b| strings[*a].encode_utf16().cmp(strings[*b].encode_utf16()) as i32 as f64);
        return Ok(order.into_iter().map(|i| strings[i]).collect());
    }
    let keys = numbers(args, "items")?;
    let sign = match by {
        "ascending" => 1.0,
        "descending" | "descendingOrZero" => -1.0,
        _ => return Err(wrong("by", "a known order")),
    };
    let mut order: Vec<usize> = (0..keys.len()).collect();
    js::sort_js(&mut order, |a, b| sign * (keys[*a] - keys[*b]));
    Ok(json!(order))
}

#[inline(never)]
pub fn object_of(fields: &mut [(&str, Value)]) -> Value {
    fields.iter_mut().map(|(key, value)| (key.to_string(), value.take())).collect()
}

/// `m[key] = value`, shared for the same reason.
#[inline(never)]
pub fn put(m: &mut Map<String, Value>, key: &str, value: Value) {
    m.insert(key.into(), value);
}

/// A number for the reply.
#[inline(never)]
pub fn num(x: f64) -> Value {
    if x.is_finite() { x.into() } else { format!("@{}", js::num_str(x)).into() }
}

/// A number for the reply, or null.
#[inline(never)]
pub fn num_or_null(x: Option<f64>) -> Value {
    x.map_or(Value::Null, num)
}

/// A number out of the arguments; null is 0, as in JS arithmetic.
pub fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Null => Some(0.0),
        Value::String(s) => match s.as_str() {
            "@NaN" | "@undefined" => Some(f64::NAN),
            "@Infinity" => Some(f64::INFINITY),
            "@-Infinity" => Some(f64::NEG_INFINITY),
            "@-0" => Some(-0.0),
            _ => None,
        },
        _ => None,
    }
}

/// JS `Number(v)`; a property that is not there is undefined, so NaN.
#[inline(never)]
pub fn to_number(v: Option<&Value>) -> f64 {
    v.map_or(f64::NAN, |v| number(v).unwrap_or_else(|| js::number(v)))
}

/// JS `Number(v) || 0`.
#[inline(never)]
pub fn number_or_zero(v: Option<&Value>) -> f64 {
    let n = to_number(v);
    if js::truthy(n) { n } else { 0.0 }
}

/// What a property holds, unless that is null or undefined: the left of a JS `??`.
pub fn given(v: Option<&Value>) -> Option<&Value> {
    v.filter(|v| !v.is_null() && *v != "@undefined")
}

/// JS truthiness of what a property holds.
#[inline(never)]
pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Array(_) | Value::Object(_)) => true,
        Some(Value::String(s)) => !s.is_empty() && number(&Value::String(s.clone())).is_none_or(js::truthy),
        Some(n) => js::truthy(to_number(Some(n))),
    }
}

/// `Object.entries(v || {})`, in the order JS walks an object: integer keys first, by value.
#[inline(never)]
pub fn entries(v: Option<&Value>) -> Vec<(&String, &Value)> {
    let mut all: Vec<_> = v.and_then(Value::as_object).into_iter().flatten().collect();
    if all.iter().any(|(k, _)| js::is_array_index(k)) {
        all.sort_by_key(|(k, _)| if js::is_array_index(k) { k.parse().unwrap_or(0) } else { u64::MAX });
    }
    all
}

/// An argument, null when it is not there.
fn of<'a>(args: &'a Map<String, Value>, key: &str) -> &'a Value {
    args.get(key).unwrap_or(&Value::Null)
}

/// A property of the `options` argument, if it is there and not undefined.
fn option<'a>(args: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    args.get("options").and_then(|o| o.get(key)).filter(|v| *v != "@undefined")
}

/// An array argument, empty when it is anything else.
fn rows<'a>(args: &'a Map<String, Value>, key: &str) -> &'a [Value] {
    args.get(key).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

/// The finite numbers of an array argument, none when it is anything else.
fn finite(args: &Map<String, Value>, key: &str) -> Vec<f64> {
    rows(args, key).iter().filter_map(score::finite).collect()
}

/// `options`: `{ objective?, epsilon? }`.
fn ranking(args: &Map<String, Value>, epsilon: f64) -> (&str, f64) {
    (option(args, "objective").and_then(Value::as_str).unwrap_or("encountersPerHour"), option(args, "epsilon").map_or(epsilon, |v| to_number(Some(v))))
}

/// An argument that is there and not undefined.
fn defined<'a>(args: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    args.get(key).filter(|v| *v != "@undefined")
}

/// A game-data map: the argument `key`, or the catalog's `name` when `catalog: true` says so.
fn map(session: &Session, args: &Map<String, Value>, key: &str, name: &str) -> Result<Rc<Value>, Failure> {
    if truthy(args.get("catalog")) { session.catalog.get(name) } else { Ok(Rc::new(of(args, key).clone())) }
}

/// Strings, none when there is no list.
fn strings(v: Option<&Value>, key: &str) -> Result<Vec<String>, Failure> {
    match v {
        Some(Value::Array(all)) => all.iter().map(|s| s.as_str().map(String::from).ok_or_else(|| wrong(key, "strings"))).collect(),
        other if !truthy(other) => Ok(Vec::new()),
        _ => Err(wrong(key, "an array")),
    }
}

pub(crate) fn wrong(key: &str, want: &str) -> Failure {
    Failure::Type(format!("csim call: {key} must be {want}"))
}

fn text<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a str, Failure> {
    args.get(key).and_then(Value::as_str).ok_or_else(|| wrong(key, "a string"))
}

fn list<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a Vec<Value>, Failure> {
    args.get(key).and_then(Value::as_array).ok_or_else(|| wrong(key, "an array"))
}

fn object<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a Map<String, Value>, Failure> {
    args.get(key).and_then(Value::as_object).ok_or_else(|| wrong(key, "an object"))
}

fn float(args: &Map<String, Value>, key: &str) -> Result<f64, Failure> {
    args.get(key).and_then(number).ok_or_else(|| wrong(key, "a number"))
}

/// A number, or the default of an argument left out or undefined.
fn float_or(args: &Map<String, Value>, key: &str, default: f64) -> Result<f64, Failure> {
    if args.get(key).is_none_or(|v| v == "@undefined") { Ok(default) } else { float(args, key) }
}

fn numbers(args: &Map<String, Value>, key: &str) -> Result<Vec<f64>, Failure> {
    list(args, key)?.iter().map(|v| number(v).ok_or_else(|| wrong(key, "numbers"))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bad_call_is_answered_not_a_panic() {
        let mut s = Session::default();
        for (request, kind) in [
            ("", "Error"), ("[]", "Error"), ("{\"fn\":\"nope\"}", "Error"), ("{\"fn\":\"constants\",\"args\":{\"module\":\"nope\"}}", "Error"),
            ("{\"fn\":\"js.numStr\"}", "TypeError"), ("{\"fn\":\"js.toFixed\",\"args\":{\"xs\":[1],\"d\":-1}}", "TypeError"), ("{\"fn\":\"catalog.load\",\"args\":{\"maps\":3}}", "TypeError"),
            ("{\"fn\":\"bounds.deriveBounds\",\"args\":{\"options\":{}}}", "Error"),
            ("{\"fn\":\"lab.runDepth\",\"args\":{\"tables\":{\"a\":3},\"options\":{}}}", "TypeError"), ("{\"fn\":\"lab.skillingRoom\",\"args\":{\"skillHrid\":\"a\",\"roomLevel\":1,\"options\":{}}}", "TypeError"),
        ] {
            let reply: Value = serde_json::from_str(&call(None, &mut s, request)).unwrap();
            assert_eq!((&reply["ok"], reply["errorKind"].as_str()), (&json!(false), Some(kind)), "{request}: {reply}");
        }
        assert_eq!(call(None, &mut s, "{\"fn\":\"catalog.load\",\"args\":{\"maps\":{\"a\":{}}}}"), "{\"ok\":true,\"value\":null}");
        assert!(s.catalog.get("a").is_ok());
    }

    #[test]
    fn a_descent_asks_for_a_ranking_at_a_time_and_takes_what_is_sure() {
        let mut s = Session::new(Catalog::from_dir(crate::DATA_DIR).unwrap());
        let mut ask = |name: &str, args: Value| dispatch(None, &mut s, name, args.as_object().unwrap().clone());
        for bad in [Value::Null, json!(3), json!({}), json!({ "changes": "food" })] {
            assert!(ask("search.start", json!({ "descend": bad })).is_err(), "{bad}");
        }
        let player = json!({ "attackLevel": 100, "meleeLevel": 100, "equipment": { "/equipment_types/main_hand": { "hrid": "/items/cheese_sword", "enhancementLevel": 1 } } });
        let start = json!({ "descend": { "changes": "gear", "subject": player, "player": player, "owned": [{ "itemHrid": "/items/verdant_sword", "enhancementLevel": 4 }] } });
        let sword = "/equipment_types/main_hand:/items/verdant_sword";
        for (best, significant, taken) in [(sword, true, Some(true)), (sword, false, Some(false)), ("nobody", true, None)] {
            let handle = ask("search.start", start.clone()).unwrap()["handle"].clone();
            let asked = ask("search.step", json!({ "handle": handle })).unwrap()["events"].take();
            assert_eq!(asked[0]["frame"]["label"], "pass 1 · Main Hand");
            assert_eq!((&asked[1]["jobs"][0]["playersData"][0], &asked[1]["jobs"][1]["id"]), (&player, &json!(sword)));
            assert_eq!(asked[1]["jobs"][1]["playersData"][0]["equipment"]["/equipment_types/main_hand"], json!({ "hrid": "/items/verdant_sword", "enhancementLevel": 4.0 }));
            let results = json!([{ "id": best, "metrics": { "delta": 1, "deltaPct": 0.5, "significant": significant } }]);
            let end = ask("search.step", json!({ "handle": handle, "done": [{ "batch": asked[1]["batch"], "results": results }] })).unwrap()["events"][0]["frame"].take();
            match taken {
                Some(taken) => assert_eq!((&end["result"]["steps"][0]["taken"], &end["result"]["steps"][0]["deltaPct"]), (&json!(taken), &json!(0.5))),
                None => assert_eq!(end["type"], "error"),
            }
        }
    }
}
