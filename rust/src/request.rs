//! The JSON boundary: request and player DTOs (shared/twinEngine.js builds them).

use crate::data::{num_or_nan, RawBuff, TriggerDto};
use crate::js::OrderedMap;
use serde::Deserialize;
use serde_json::Value;

fn bottom_tier() -> Value {
    crate::guild_trial::START_TIER.into()
}

fn nan() -> f64 {
    f64::NAN
}

fn one() -> f64 {
    1.0
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct EquipmentDto {
    pub hrid: String,
    #[serde(default = "nan", deserialize_with = "num_or_nan")]
    pub enhancement_level: f64,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ConsumableDto {
    pub hrid: String,
    pub triggers: Vec<TriggerDto>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AbilityDto {
    pub hrid: String,
    /// Absent -> the constructor's default of 1; null stays null in JS, which is 0 in `(level - 1) * bonus`.
    #[serde(default = "one", deserialize_with = "num_or_nan")]
    pub level: f64,
    pub triggers: Vec<TriggerDto>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PlayerDto {
    pub hrid: String,
    #[serde(deserialize_with = "strict_level")]
    pub stamina_level: f64,
    #[serde(deserialize_with = "strict_level")]
    pub intelligence_level: f64,
    #[serde(deserialize_with = "strict_level")]
    pub attack_level: f64,
    #[serde(deserialize_with = "strict_level")]
    pub melee_level: f64,
    #[serde(deserialize_with = "strict_level")]
    pub defense_level: f64,
    #[serde(deserialize_with = "strict_level")]
    pub ranged_level: f64,
    #[serde(deserialize_with = "strict_level")]
    pub magic_level: f64,
    pub equipment: OrderedMap<Option<EquipmentDto>>,
    /// Raw: a slot DTO is parsed only when JS would read it (truthy, in a usable slot).
    pub food: Vec<Value>,
    pub drinks: Vec<Value>,
    pub abilities: Vec<Value>,
    pub house_rooms: OrderedMap<Value>,
    /// Raw: JS indexes it by hrid, so any non-null shape that is not an object holds nothing.
    pub achievements: Value,
    /// Absent -> undefined; kept raw to tell undefined from null.
    #[serde(default)]
    pub debuff_on_level_gap: Option<Value>,
    #[serde(default)]
    pub extra_buffs: Option<Vec<RawBuff>>,
    /// Equipped talismans, in slot order; only as many as the belt has slots count.
    #[serde(default)]
    pub talismans: Option<Vec<TalismanDto>>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TalismanDto {
    pub modifiers: Vec<TalismanLineDto>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TalismanLineDto {
    pub hrid: String,
    pub grade: f64,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ZoneReq {
    pub zone_hrid: String,
    #[serde(deserialize_with = "strict_tier")]
    pub difficulty_tier: f64,
}

/// A JSON number or an error naming `field`. Anything else makes the JS engine NaN, concatenate, or echo a non-number.
fn strict_num<'de, D: serde::Deserializer<'de>>(d: D, field: &str) -> Result<f64, D::Error> {
    match Value::deserialize(d)? {
        Value::Number(n) => Ok(n.as_f64().unwrap_or(f64::NAN)),
        v => Err(serde::de::Error::custom(format!("{field} must be a number, got {v}"))),
    }
}

fn strict_level<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    strict_num(d, "player level")
}

fn strict_tier<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    strict_num(d, "zone.difficultyTier")
}

fn strict_room_level<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    strict_num(d, "labyrinth.roomLevel")
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LabReq {
    pub labyrinth_hrid: String,
    #[serde(deserialize_with = "strict_room_level")]
    pub room_level: f64,
    #[serde(default)]
    pub crates: Option<Vec<String>>,
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct TrialOptions {
    #[serde(default)]
    pub bonus_hp_regen_ratio: Option<f64>,
    #[serde(default)]
    pub bonus_mp_regen_ratio: Option<f64>,
    #[serde(default)]
    pub enemy_scale: Option<Value>,
    #[serde(default)]
    pub duration_seconds: Option<Value>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TrialReq {
    pub trial_hrid: String,
    #[serde(default = "bottom_tier")]
    pub start_tier: Value,
    pub participant_count: f64,
    #[serde(default)]
    pub trial_options: Option<TrialOptions>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RunLimits {
    /// Not given with `Request::total_runs`.
    #[serde(default)]
    pub max_runs: Value,
    #[serde(default = "nan", deserialize_with = "num_or_nan")]
    pub max_run_duration_ns: f64,
}

#[derive(Deserialize, Clone, Debug)]
pub struct TraceReq {
    #[serde(default)]
    pub from: u64,
    #[serde(default = "u64_max")]
    pub to: u64,
    #[serde(default)]
    pub deep: bool,
}

fn u64_max() -> u64 {
    u64::MAX
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub kind: String,
    pub players: Vec<PlayerDto>,
    #[serde(default)]
    pub party_buffs: Vec<RawBuff>,
    #[serde(default)]
    pub zone: Option<ZoneReq>,
    #[serde(default)]
    pub guild_trial: Option<TrialReq>,
    #[serde(default)]
    pub labyrinth: Option<LabReq>,
    #[serde(default)]
    pub simulation_time_limit: Option<f64>,
    #[serde(default)]
    pub run_limits: Option<RunLimits>,
    /// A dungeon only: this many runs in batches on one stream (dungeon_runs.rs), answered as one SimResult with the idle between runs added.
    #[serde(default)]
    pub total_runs: Option<Value>,
    pub rng_state: u32,
    /// Trial requests only: run this many iterations on one stream and answer `simResults`.
    #[serde(default)]
    pub iterations: Option<u32>,
    #[serde(default)]
    pub trace: Option<TraceReq>,
    /// `attacks` cells: "histogram" (the default, a count per damage value) or "summary"
    /// ({damage, hits, misses}, all any reader takes from the histogram).
    #[serde(default)]
    pub attack_detail: Option<String>,
    /// Trial requests only: "summaries" answers with trial_stats.rs `extract_trial_summary` of each run in place of its SimResult.
    #[serde(default)]
    pub reply: Option<String>,
}

/// `v` as a `T`, read from its text: from_value would be a second copy of every deserializer in the wasm. The error is from_value's,
/// without the place in the text.
pub fn from_json<T: serde::de::DeserializeOwned>(v: &Value) -> Result<T, String> {
    serde_json::from_str(&v.to_string()).map_err(|e| {
        let (text, place) = (e.to_string(), format!(" at line {} column {}", e.line(), e.column()));
        text.strip_suffix(&place).map(String::from).unwrap_or(text)
    })
}

/// `player_details` / `monster_details`: derived stats only, no simulation.
#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct DetailsReq {
    /// Raw, so one malformed DTO is a per-entry error, not a refused request.
    #[serde(default)]
    pub players: Vec<Value>,
    #[serde(default)]
    pub party_buffs: Vec<RawBuff>,
    #[serde(default)]
    pub zone_buffs: Vec<RawBuff>,
    #[serde(default)]
    pub monsters: Vec<MonsterReq>,
    /// Players only: `createFromDTO(dto); updateCombatDetails()` alone (no buffs, no reset).
    #[serde(default)]
    pub bare: bool,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MonsterReq {
    pub hrid: String,
    #[serde(default)]
    pub difficulty_tier: f64,
    #[serde(default)]
    pub room_level: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_num_names_its_field() {
        let e = serde_json::from_str::<ZoneReq>(r#"{"zoneHrid":"z","difficultyTier":"1"}"#).unwrap_err().to_string();
        assert!(e.starts_with("zone.difficultyTier must be a number"), "{e}");
        let e = serde_json::from_str::<LabReq>(r#"{"labyrinthHrid":"m","roomLevel":"60"}"#).unwrap_err().to_string();
        assert!(e.starts_with("labyrinth.roomLevel must be a number"), "{e}");
    }
}
