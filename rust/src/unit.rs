//! combatUnit.js (with the Player / Monster updateCombatDetails preambles from
//! player.js and monster.js). Stats are persistent state mutated in place, in
//! the JS statement order (H15). Never rebuild them from scratch.

use crate::ability::Ability;
use crate::bt;
use crate::generated::BUFF_TYPE_NAMES;
use crate::buff::{Buff, BuffEntry, PermBuff};
use crate::consumable::Consumable;
use crate::data::MonsterStatic;
use crate::equipment::Equipment;
use crate::js::{self, s, S, MIN_SAFE_INTEGER};
use crate::rng::Mulberry32;
use std::rc::Rc;

macro_rules! combat_stats {
    ($($f:ident = $js:literal = $def:expr;)*) => {
        #[derive(Clone, Debug)]
        pub struct CombatStats {
            $(pub $f: f64,)*
            pub combat_style_hrid: S,
            pub damage_type: S,
            /// "" in the defaults; None when a weapon has no primaryTraining.
            pub primary_training: Option<S>,
            pub focus_training: Option<S>,
            /// Monster residual (only copied, never read by the engine).
            pub combat_style_hrids: Option<Vec<S>>,
        }
        impl Default for CombatStats {
            fn default() -> Self {
                CombatStats {
                    $($f: $def,)*
                    combat_style_hrid: s("/combat_styles/smash"),
                    damage_type: s("/damage_types/physical"),
                    primary_training: Some(s("")),
                    focus_training: Some(s("")),
                    combat_style_hrids: None,
                }
            }
        }
        pub const STAT_NAMES: &[&str] = &[$($js,)*];
        impl CombatStats {
            /// Every field equal, numbers by their bits.
            #[cfg(test)]
            pub fn same_as(&self, o: &CombatStats) -> bool {
                $(self.$f.to_bits() == o.$f.to_bits() &&)*
                    self.combat_style_hrid == o.combat_style_hrid
                    && self.damage_type == o.damage_type
                    && self.primary_training == o.primary_training
                    && self.focus_training == o.focus_training
                    && self.combat_style_hrids == o.combat_style_hrids
            }
            pub fn by_index_mut(&mut self, i: usize) -> &mut f64 {
                let mut k = 0usize;
                $(if i == k { return &mut self.$f; } k += 1;)*
                let _ = k;
                panic!("stat index out of range")
            }
            pub fn by_index(&self, i: usize) -> f64 {
                let mut k = 0usize;
                $(if i == k { return self.$f; } k += 1;)*
                let _ = k;
                panic!("stat index out of range")
            }
        }
    };
}

combat_stats! {
    attack_interval = "attackInterval" = 3000000000.0;
    auto_attack_damage = "autoAttackDamage" = 0.0;
    ability_damage = "abilityDamage" = 0.0;
    critical_rate = "criticalRate" = 0.0;
    critical_damage = "criticalDamage" = 0.0;
    stab_accuracy = "stabAccuracy" = 0.0;
    slash_accuracy = "slashAccuracy" = 0.0;
    smash_accuracy = "smashAccuracy" = 0.0;
    ranged_accuracy = "rangedAccuracy" = 0.0;
    magic_accuracy = "magicAccuracy" = 0.0;
    stab_damage = "stabDamage" = 0.0;
    slash_damage = "slashDamage" = 0.0;
    smash_damage = "smashDamage" = 0.0;
    ranged_damage = "rangedDamage" = 0.0;
    magic_damage = "magicDamage" = 0.0;
    defensive_damage = "defensiveDamage" = 0.0;
    task_damage = "taskDamage" = 0.0;
    physical_amplify = "physicalAmplify" = 0.0;
    water_amplify = "waterAmplify" = 0.0;
    nature_amplify = "natureAmplify" = 0.0;
    fire_amplify = "fireAmplify" = 0.0;
    healing_amplify = "healingAmplify" = 0.0;
    physical_thorns = "physicalThorns" = 0.0;
    elemental_thorns = "elementalThorns" = 0.0;
    max_hitpoints = "maxHitpoints" = 0.0;
    max_manapoints = "maxManapoints" = 0.0;
    stab_evasion = "stabEvasion" = 0.0;
    slash_evasion = "slashEvasion" = 0.0;
    smash_evasion = "smashEvasion" = 0.0;
    ranged_evasion = "rangedEvasion" = 0.0;
    magic_evasion = "magicEvasion" = 0.0;
    armor = "armor" = 0.0;
    water_resistance = "waterResistance" = 0.0;
    nature_resistance = "natureResistance" = 0.0;
    fire_resistance = "fireResistance" = 0.0;
    life_steal = "lifeSteal" = 0.0;
    hp_regen_per10 = "hpRegenPer10" = 0.01;
    mp_regen_per10 = "mpRegenPer10" = 0.01;
    combat_drop_rate = "combatDropRate" = 0.0;
    combat_drop_quantity = "combatDropQuantity" = 0.0;
    combat_rare_find = "combatRareFind" = 0.0;
    combat_experience = "combatExperience" = 0.0;
    food_slots = "foodSlots" = 1.0;
    drink_slots = "drinkSlots" = 1.0;
    armor_penetration = "armorPenetration" = 0.0;
    water_penetration = "waterPenetration" = 0.0;
    nature_penetration = "naturePenetration" = 0.0;
    fire_penetration = "firePenetration" = 0.0;
    mana_leech = "manaLeech" = 0.0;
    cast_speed = "castSpeed" = 0.0;
    threat = "threat" = 100.0;
    parry = "parry" = 0.0;
    mayhem = "mayhem" = 0.0;
    pierce = "pierce" = 0.0;
    curse = "curse" = 0.0;
    ripple = "ripple" = 0.0;
    bloom = "bloom" = 0.0;
    blaze = "blaze" = 0.0;
    weaken = "weaken" = 0.0;
    fury = "fury" = 0.0;
    food_haste = "foodHaste" = 0.0;
    drink_concentration = "drinkConcentration" = 0.0;
    damage_taken = "damageTaken" = 0.0;
    attack_speed = "attackSpeed" = 0.0;
    armor_damage_ratio = "armorDamageRatio" = 0.0;
    hp_drain_ratio = "hpDrainRatio" = 0.0;
    stamina_experience = "staminaExperience" = 0.0;
    intelligence_experience = "intelligenceExperience" = 0.0;
    attack_experience = "attackExperience" = 0.0;
    defense_experience = "defenseExperience" = 0.0;
    melee_experience = "meleeExperience" = 0.0;
    ranged_experience = "rangedExperience" = 0.0;
    magic_experience = "magicExperience" = 0.0;
    retaliation = "retaliation" = 0.0;
    finisher = "finisher" = 0.0;
    smite = "smite" = 0.0;
    shatter = "shatter" = 0.0;
    overkill = "overkill" = 0.0;
    echo = "echo" = 0.0;
    fortify = "fortify" = 0.0;
    consistency = "consistency" = 0.0;
    max_hitpoints_ratio = "maxHitpointsRatio" = 0.0;
    max_manapoints_ratio = "maxManapointsRatio" = 0.0;
    ability_haste = "abilityHaste" = 0.0;
    tenacity = "tenacity" = 0.0;
}

pub fn stat_index(name: &str) -> Option<usize> {
    STAT_NAMES.iter().position(|n| *n == name)
}

/// EQUIPMENT_COMBAT_STATS as CombatStats indices (GameData::from_json rejects unknown names first).
pub fn equipment_stat_idx() -> &'static [usize] {
    static IDX: std::sync::OnceLock<Vec<usize>> = std::sync::OnceLock::new();
    IDX.get_or_init(|| crate::generated::EQUIPMENT_COMBAT_STATS.iter().map(|n| stat_index(n).unwrap_or(0)).collect())
}

/// Level slots, in LEVEL_STATS order.
pub const STAMINA: usize = 0;
pub const INTELLIGENCE: usize = 1;
pub const ATTACK: usize = 2;
pub const MELEE: usize = 3;
pub const DEFENSE: usize = 4;
pub const RANGED: usize = 5;
pub const MAGIC: usize = 6;
pub const LEVEL_NAMES: [&str; 7] = ["stamina", "intelligence", "attack", "melee", "defense", "ranged", "magic"];

#[derive(Clone, Debug)]
pub struct CombatDetails {
    /// staminaLevel .. magicLevel, boosted.
    pub levels: [f64; 7],
    pub max_hitpoints: f64,
    pub current_hitpoints: f64,
    pub max_manapoints: f64,
    pub current_manapoints: f64,
    /// stab, slash, smash, ranged, magic
    pub accuracy_rating: [f64; 5],
    pub max_damage: [f64; 5],
    pub evasion_rating: [f64; 5],
    pub defensive_max_damage: f64,
    pub total_armor: f64,
    pub total_water_resistance: f64,
    pub total_nature_resistance: f64,
    pub total_fire_resistance: f64,
    /// combatDetails.abilityHaste / .tenacity: declared, never written by the engine.
    pub ability_haste: f64,
    pub tenacity: f64,
    pub total_threat: f64,
    /// Dragon patch: flat, from Dragon Scale Coffee; added to Overall Resistance against Dragonbreath [U].
    pub dragonbreath_resistance: f64,
    /// The summed `expose` ratio of the unit's buffs (Provoke), as of the last update.
    pub expose: f64,
    pub cs: CombatStats,
}

impl CombatDetails {
    /// Dragon patch: the average of armor and the average of the three elemental resistances.
    pub fn overall_resistance(&self) -> f64 {
        (self.total_armor + (self.total_water_resistance + self.total_nature_resistance + self.total_fire_resistance) / 3.0) / 2.0
    }
}

impl Default for CombatDetails {
    fn default() -> Self {
        CombatDetails {
            levels: [1.0; 7],
            max_hitpoints: 110.0,
            current_hitpoints: 110.0,
            max_manapoints: 110.0,
            current_manapoints: 110.0,
            accuracy_rating: [11.0; 5],
            max_damage: [11.0; 5],
            evasion_rating: [11.0; 5],
            defensive_max_damage: 0.0,
            total_armor: 0.2,
            total_water_resistance: 0.4,
            total_nature_resistance: 0.4,
            total_fire_resistance: 0.4,
            ability_haste: 0.0,
            tenacity: 0.0,
            dragonbreath_resistance: 0.0,
            expose: 0.0,
            total_threat: 100.0,
            cs: CombatStats::default(),
        }
    }
}

/// The server's attack interval floor, 0.5 s.
pub const MIN_ATTACK_INTERVAL: f64 = 0.5e9;

pub const STAB: usize = 0;
pub const SLASH: usize = 1;
pub const SMASH: usize = 2;
pub const RANGED_STYLE: usize = 3;
pub const MAGIC_STYLE: usize = 4;

/// Dragon patch XP multiplier, T0..T5 (was 1 + 0.5T). A fractional tier interpolates [U: never happens in game].
pub fn tier_exp_multiplier(tier: f64) -> f64 {
    const T: [f64; 6] = [1.0, 1.6, 2.5, 3.7, 5.2, 7.0];
    let t = tier.clamp(0.0, 5.0);
    let (i, f) = (t.floor() as usize, t.fract());
    if f == 0.0 { T[i] } else { T[i] + f * (T[i + 1] - T[i]) }
}

pub fn style_index(hrid: &str) -> Option<usize> {
    match hrid {
        "/combat_styles/stab" => Some(STAB),
        "/combat_styles/slash" => Some(SLASH),
        "/combat_styles/smash" => Some(SMASH),
        "/combat_styles/ranged" => Some(RANGED_STYLE),
        "/combat_styles/magic" => Some(MAGIC_STYLE),
        _ => None,
    }
}

/// When a unit's trigger pass fires nothing: its `consumable_rest` is this one, the time is
/// before `until` (the first slot on cooldown coming ready), and its current HP and MP are within
/// these bounds, inclusive.
#[derive(Clone, Copy, Debug)]
pub struct Quiet {
    pub rest: [f64; 5],
    pub until: f64,
    pub hp: (f64, f64),
    pub mp: (f64, f64),
}

impl Quiet {
    pub fn holds(&self, u: &Unit, now: f64) -> bool {
        let (hp, mp) = (u.cd.current_hitpoints, u.cd.current_manapoints);
        self.rest == u.consumable_rest() && now < self.until && hp >= self.hp.0 && hp <= self.hp.1 && mp >= self.mp.0 && mp <= self.mp.1
    }
}

pub struct PlayerPart {
    /// Object.values(this.equipment) order: the 10 default slots, then DTO-only slots (H16).
    pub equipment: Vec<(S, Option<Equipment>)>,
    /// EQUIPMENT_COMBAT_STATS sums, computed once (equipment never changes in a run).
    pub totals: Vec<f64>,
}

impl PlayerPart {
    pub fn slot(&self, k: &str) -> Option<&Equipment> {
        self.equipment.iter().find(|(kk, _)| &**kk == k).and_then(|(_, e)| e.as_ref())
    }
}

pub struct MonsterPart {
    pub st: Rc<MonsterStatic>,
    pub difficulty_tier: f64,
    pub room_level: f64,
    pub trial_hp_scale_factor: f64,
    pub trial_attack_speed_bonus: f64,
    pub trial_cast_speed_bonus: f64,
    pub trial_ability_haste_bonus: f64,
}

pub enum UnitKind {
    Player(PlayerPart),
    Monster(MonsterPart),
}

pub struct Unit {
    pub uid: u32,
    pub is_player: bool,
    pub hrid: S,
    pub is_stunned: bool,
    pub stun_expire_time: Option<f64>,
    pub is_blinded: bool,
    pub blind_expire_time: Option<f64>,
    pub is_silenced: bool,
    pub silence_expire_time: Option<f64>,
    /// Dragon patch: end time of a charged cast (Dragonbreath) in progress; the Charging Status trigger.
    pub charge_end: Option<f64>,
    /// Talisman Overkill: stored true damage for the next successful direct hit.
    pub overkill_bank: f64,
    /// Whether this unit's next process_attack may spend the Overkill bank (an ability's first target only).
    pub overkill_spend_ok: bool,
    /// Whether this unit's current auto attack is on the last enemy in line (Mayhem and Pierce bonuses).
    pub on_last_enemy: bool,
    /// Talisman Fortify: expiry time of each of the three stacks.
    pub fortify_expire: [f64; 3],
    pub is_out_of_mana: bool,
    pub pending_action_count: u32,
    /// Unboosted base levels (staminaLevel .. magicLevel on the unit).
    pub base: [f64; 7],
    pub experience: f64,
    pub experience_rate: f64,
    pub enrage_time: f64,
    pub abilities: Vec<Option<Ability>>,
    pub food: Vec<Option<Consumable>>,
    pub drinks: Vec<Option<Consumable>>,
    /// The last trigger pass that fired nothing and could be remembered. While it holds, the
    /// pass is still a no-op.
    pub consumable_quiet: Option<Quiet>,
    /// base_update's record list, kept between calls for its capacity only.
    boost_scratch: Vec<(u16, f64, f64)>,
    /// No buff instance expires before this (a lower bound; `remove_expired_buffs` makes it exact).
    earliest_expiry: f64,
    /// A player's stats as its first pre-update left them; every later one copies this back.
    player_pre: Option<Box<CombatStats>>,
    /// A monster's first pre-update: what it depended on, then its base levels, experience and stats.
    #[allow(clippy::type_complexity)]
    monster_pre: Option<([u64; 5], [f64; 7], f64, Box<CombatStats>)>,
    /// Each house room's buffs (actionBuffs then globalBuffs), in DTO entry order.
    pub house_rooms: Vec<(S, Vec<Buff>)>,
    /// `achievements.buffs`; None for monsters (`achievements = null`).
    pub achievement_buffs: Option<Vec<Buff>>,
    pub ability_mana_costs: Vec<(S, f64)>,
    pub cd: CombatDetails,
    /// `combatBuffs` in key order; the key is kept apart from the entry (H11).
    pub combat_buffs: Vec<(S, BuffEntry)>,
    /// `buffInstances`, uniqueHrid -> instances (H12).
    pub buff_instances: Vec<(S, Vec<BuffEntry>)>,
    /// `permanentBuffs`, typeHrid -> entry, first-seen order, never deleted (H13).
    pub permanent_buffs: Vec<(S, PermBuff)>,
    pub zone_buffs: Vec<Buff>,
    pub extra_buffs: Vec<Buff>,
    /// DTO `debuffOnLevelGap` (H26).
    pub debuff_on_level_gap: crate::sim_result::Gap,
    pub kind: UnitKind,
}

const LEVEL_TYPES: [u16; 7] = [
    bt!("/buff_types/stamina_level"),
    bt!("/buff_types/intelligence_level"),
    bt!("/buff_types/attack_level"),
    bt!("/buff_types/melee_level"),
    bt!("/buff_types/defense_level"),
    bt!("/buff_types/ranged_level"),
    bt!("/buff_types/magic_level"),
];

/// The types base_update applies record by record, in combatBuffs order (the rest it only sums).
const LISTED: [bool; BUFF_TYPE_NAMES.len()] = {
    let mut t = [false; BUFF_TYPE_NAMES.len()];
    let mut i = 0;
    while i < LEVEL_TYPES.len() {
        t[LEVEL_TYPES[i] as usize] = true;
        i += 1;
    }
    t[bt!("/buff_types/evasion") as usize] = true;
    t[bt!("/buff_types/attack_speed") as usize] = true;
    t[bt!("/buff_types/armor") as usize] = true;
    t[bt!("/buff_types/water_resistance") as usize] = true;
    t[bt!("/buff_types/nature_resistance") as usize] = true;
    t[bt!("/buff_types/fire_resistance") as usize] = true;
    t
};

/// `Unit::boosts` over the field alone, for a caller that holds `cd` mutably meanwhile.
#[cfg(test)]
fn boosts_in(buffs: &[(S, BuffEntry)], ord: u16) -> impl Iterator<Item = (f64, f64)> + '_ {
    buffs.iter().filter(move |(_, b)| b.type_ord == ord).map(|(_, b)| (b.ratio_boost, b.flat_boost))
}

impl Unit {
    pub fn blank(uid: u32, is_player: bool, hrid: S, kind: UnitKind) -> Unit {
        Unit {
            uid,
            is_player,
            hrid,
            is_stunned: false,
            stun_expire_time: None,
            is_blinded: false,
            blind_expire_time: None,
            is_silenced: false,
            silence_expire_time: None,
            charge_end: None,
            overkill_bank: 0.0,
            overkill_spend_ok: true,
            on_last_enemy: false,
            fortify_expire: [0.0; 3],
            is_out_of_mana: false,
            pending_action_count: 0,
            base: [1.0; 7],
            experience: 0.0,
            experience_rate: 0.0,
            enrage_time: 0.0,
            abilities: vec![None, None, None, None],
            // player.rs fills these; a monster holds none, so the trigger pass skips it.
            food: Vec::new(),
            drinks: Vec::new(),
            consumable_quiet: None,
            boost_scratch: Vec::new(),
            earliest_expiry: f64::INFINITY,
            player_pre: None,
            monster_pre: None,
            house_rooms: Vec::new(),
            achievement_buffs: None,
            ability_mana_costs: Vec::new(),
            cd: CombatDetails::default(),
            combat_buffs: Vec::new(),
            buff_instances: Vec::new(),
            permanent_buffs: Vec::new(),
            zone_buffs: Vec::new(),
            extra_buffs: Vec::new(),
            debuff_on_level_gap: crate::sim_result::Gap::Undef,
            kind,
        }
    }

    pub fn alive(&self) -> bool {
        self.cd.current_hitpoints > 0.0
    }

    pub fn player(&self) -> Option<&PlayerPart> {
        match &self.kind {
            UnitKind::Player(p) => Some(p),
            _ => None,
        }
    }

    pub fn monster(&self) -> Option<&MonsterPart> {
        match &self.kind {
            UnitKind::Monster(m) => Some(m),
            _ => None,
        }
    }

    // ---- buff boost queries (the index/epoch cache in JS is memoisation only) ----

    /// `_buffBoostsFor`: the (ratio, flat) records of one type, in order.
    #[cfg(test)]
    pub(crate) fn boosts(&self, ord: u16) -> impl Iterator<Item = (f64, f64)> + '_ {
        boosts_in(&self.combat_buffs, ord)
    }

    // ---- updateCombatDetails ----

    pub fn update_combat_details(&mut self) {
        match &self.kind {
            UnitKind::Player(_) => self.player_pre_update(),
            UnitKind::Monster(_) => self.monster_pre_update(),
        }
        self.base_update();
        if let UnitKind::Monster(m) = &self.kind {
            let f = m.trial_hp_scale_factor;
            if js::truthy(f) && f != 1.0 {
                self.cd.max_hitpoints = (self.cd.max_hitpoints * f).floor();
            }
        }
    }

    /// The equipment never changes in a run (as `totals` already assumes), and nothing else
    /// writes a player's stats that `write_player_pre` leaves alone, so its first result is
    /// every later one: it is kept and copied back.
    fn player_pre_update(&mut self) {
        let UnitKind::Player(p) = &self.kind else { return };
        match &self.player_pre {
            Some(pre) => {
                #[cfg(test)]
                {
                    let mut fresh = self.cd.cs.clone();
                    Self::write_player_pre(&mut fresh, p);
                    assert!(fresh.same_as(pre), "a player's pre-update is not what it first was");
                }
                self.cd.cs.clone_from(pre);
            }
            None => {
                Self::write_player_pre(&mut self.cd.cs, p);
                self.player_pre = Some(Box::new(self.cd.cs.clone()));
            }
        }
    }

    fn write_player_pre(cs: &mut CombatStats, p: &PlayerPart) {
        let weapon = p.slot("/equipment_types/main_hand").or_else(|| p.slot("/equipment_types/two_hand"));
        if let Some(w) = weapon {
            cs.combat_style_hrid = w.combat_style();
            cs.damage_type = w.damage_type();
            cs.attack_interval = w.get_combat_stat("attackInterval");
            cs.primary_training = w.primary_training();
        } else {
            cs.combat_style_hrid = s("/combat_styles/smash");
            cs.damage_type = s("/damage_types/physical");
            cs.attack_interval = 3000000000.0;
            cs.primary_training = Some(s("/skills/melee"));
        }
        cs.focus_training = match p.slot("/equipment_types/charm") {
            Some(c) => c.focus_training(),
            None => Some(s("")),
        };
        for (i, idx) in equipment_stat_idx().iter().enumerate() {
            *cs.by_index_mut(*idx) = p.totals[i];
        }
        if let Some(pouch) = p.slot("/equipment_types/pouch") {
            cs.food_slots = 1.0 + pouch.get_combat_stat("foodSlots");
            cs.drink_slots = 1.0 + pouch.get_combat_stat("drinkSlots");
        } else {
            cs.food_slots = 1.0;
            cs.drink_slots = 1.0;
        }
    }

    /// A monster's pre-update depends only on its static data and the five numbers of `key`:
    /// while those stand, its first result is every later one, kept and copied back.
    fn monster_pre_update(&mut self) {
        let UnitKind::Monster(m) = &self.kind else { return };
        let key = [m.difficulty_tier, m.room_level, m.trial_attack_speed_bonus, m.trial_cast_speed_bonus, m.trial_ability_haste_bonus].map(f64::to_bits);
        match &self.monster_pre {
            Some((k, base, experience, cs)) if *k == key => {
                #[cfg(test)]
                {
                    let mut fresh = (self.base, self.experience, self.cd.cs.clone());
                    Self::write_monster_pre(&mut fresh.0, &mut fresh.1, &mut fresh.2, m);
                    let same = fresh.0.map(f64::to_bits) == base.map(f64::to_bits) && fresh.1.to_bits() == experience.to_bits() && fresh.2.same_as(cs);
                    assert!(same, "a monster's pre-update is not what it first was");
                }
                self.base = *base;
                self.experience = *experience;
                self.cd.cs.clone_from(cs);
            }
            _ => {
                Self::write_monster_pre(&mut self.base, &mut self.experience, &mut self.cd.cs, m);
                self.monster_pre = Some((key, self.base, self.experience, Box::new(self.cd.cs.clone())));
            }
        }
    }

    fn write_monster_pre(base: &mut [f64; 7], experience: &mut f64, cs: &mut CombatStats, m: &MonsterPart) {
        let st = m.st.clone();
        let d = &st.data.combat_details;
        let tier = m.difficulty_tier;
        let level_multiplier = 1.0 + 0.25 * tier;
        // Dragon patch: stamina scales 50%/tier (was 25%); the other levels are unchanged [U].
        let stamina_multiplier = 1.0 + 0.5 * tier;
        let def_level_multiplier = 1.0 + 0.15 * tier;
        let level_bonus = 20.0 * tier;
        let lsf = m.room_level / 100.0;
        let (asb, csb, ahb) = (m.trial_attack_speed_bonus, m.trial_cast_speed_bonus, m.trial_ability_haste_bonus);

        base[STAMINA] = stamina_multiplier * (d.stamina_level + level_bonus) * lsf;
        base[INTELLIGENCE] = level_multiplier * (d.intelligence_level + level_bonus) * lsf;
        base[ATTACK] = level_multiplier * (d.attack_level + level_bonus) * lsf;
        base[MELEE] = level_multiplier * (d.melee_level + level_bonus) * lsf;
        base[DEFENSE] = def_level_multiplier * (d.defense_level + level_bonus) * lsf;
        base[RANGED] = level_multiplier * (d.ranged_level + level_bonus) * lsf;
        base[MAGIC] = level_multiplier * (d.magic_level + level_bonus) * lsf;

        let exp_multiplier = tier_exp_multiplier(tier);
        let exp_bonus = 5.0 * tier;
        *experience = exp_multiplier * (st.data.experience + exp_bonus);

        cs.combat_style_hrid = st.style0.clone();
        for (i, v) in &st.zeroed {
            *cs.by_index_mut(*i) = *v;
        }
        if let Some(v) = st.attack_interval {
            cs.attack_interval = v;
        }
        // Only ever this monster's own list: copied once, not on every update.
        if let Some(v) = &st.combat_style_hrids {
            if cs.combat_style_hrids.as_ref() != Some(v) {
                cs.combat_style_hrids = Some(v.clone());
            }
        }
        if let Some(v) = &st.damage_type {
            cs.damage_type = v.clone();
        }
        if let Some(v) = st.max_hitpoints_ratio {
            cs.max_hitpoints_ratio = v;
        }
        if let Some(v) = st.max_manapoints_ratio {
            cs.max_manapoints_ratio = v;
        }

        cs.armor *= lsf;
        cs.water_resistance *= lsf;
        cs.nature_resistance *= lsf;
        cs.fire_resistance *= lsf;

        if cs.attack_interval == 0.0 {
            cs.attack_interval = d.attack_interval;
        }

        cs.attack_speed += asb;
        cs.cast_speed += csb;
        cs.ability_haste += ahb;
    }

    /// CombatUnit.updateCombatDetails, statement for statement.
    fn base_update(&mut self) {
        if self.is_player {
            let cs = &mut self.cd.cs;
            if cs.hp_regen_per10 == 0.0 {
                cs.hp_regen_per10 = 0.01;
            } else {
                cs.hp_regen_per10 = 0.01 + cs.hp_regen_per10;
            }
            if cs.mp_regen_per10 == 0.0 {
                cs.mp_regen_per10 = 0.01;
            } else {
                cs.mp_regen_per10 = 0.01 + cs.mp_regen_per10;
            }
        }

        // combat_buffs does not change inside base_update, so one pass over it serves every query:
        // `table` is `_buffBoostFor` for every type (each sums its records in combatBuffs order, from
        // 0), and `listed` holds, in that same order, the records of the types applied one by one.
        let mut listed = std::mem::take(&mut self.boost_scratch);
        listed.clear();
        let mut table = [(0.0, 0.0); BUFF_TYPE_NAMES.len()];
        for (_, b) in &self.combat_buffs {
            let e = &mut table[b.type_ord as usize];
            e.0 += b.ratio_boost;
            e.1 += b.flat_boost;
            if LISTED[b.type_ord as usize] {
                listed.push((b.type_ord, b.ratio_boost, b.flat_boost));
            }
        }
        let each = |ord: u16| listed.iter().filter(move |x| x.0 == ord).map(|x| (x.1, x.2));
        let bst = |o: u16| table[o as usize];

        for i in 0..7 {
            self.cd.levels[i] = self.base[i];
            for (r, f) in each(LEVEL_TYPES[i]) {
                self.cd.levels[i] += self.base[i] * r;
                self.cd.levels[i] += f;
            }
        }

        let max_hp_boost = bst(bt!("/buff_types/max_hitpoints"));
        let max_mp_boost = bst(bt!("/buff_types/max_manapoints"));
        let cd = &mut self.cd;
        cd.max_hitpoints = ((10.0 * (10.0 + cd.levels[STAMINA]) + cd.cs.max_hitpoints + max_hp_boost.1)
            * (1.0 + cd.cs.max_hitpoints_ratio + max_hp_boost.0))
            .floor();
        cd.max_manapoints = ((10.0 * (10.0 + cd.levels[INTELLIGENCE]) + cd.cs.max_manapoints + max_mp_boost.1)
            * (1.0 + cd.cs.max_manapoints_ratio + max_mp_boost.0))
            .floor();

        // Fury is an ordinary accuracy/damage ratio: it adds to Precision, Insanity, weaken, enrage (dev, 2026-12-12).
        let accuracy_ratio_boost = bst(bt!("/buff_types/accuracy")).0 + bst(bt!("/buff_types/fury_accuracy")).0;
        let damage_ratio_boost = bst(bt!("/buff_types/damage")).0 + bst(bt!("/buff_types/fury_damage")).0;

        {
            let cd = &mut self.cd;
            let style_acc = [cd.cs.stab_accuracy, cd.cs.slash_accuracy, cd.cs.smash_accuracy];
            let style_dmg = [cd.cs.stab_damage, cd.cs.slash_damage, cd.cs.smash_damage];
            let style_eva = [cd.cs.stab_evasion, cd.cs.slash_evasion, cd.cs.smash_evasion];
            for i in 0..3 {
                cd.accuracy_rating[i] = (10.0 + cd.levels[ATTACK])
                    * (1.0 + style_acc[i])
                    * (1.0 + accuracy_ratio_boost);
                cd.max_damage[i] = (10.0 + cd.levels[MELEE])
                    * (1.0 + style_dmg[i])
                    * (1.0 + damage_ratio_boost);
                let base_evasion = (10.0 + cd.levels[DEFENSE]) * (1.0 + style_eva[i]);
                cd.evasion_rating[i] = base_evasion;
                for (r, f) in each(bt!("/buff_types/evasion")) {
                    cd.evasion_rating[i] += f;
                    cd.evasion_rating[i] += base_evasion * r;
                }
            }

            cd.defensive_max_damage = (10.0 + cd.levels[DEFENSE])
                * (1.0 + cd.cs.defensive_damage)
                * (1.0 + damage_ratio_boost);
        }

        let bulwark = self
            .player()
            .and_then(|p| p.slot("/equipment_types/two_hand"))
            .map(|e| e.hrid.contains("bulwark"))
            .unwrap_or(false);
        let cd = &mut self.cd;
        if bulwark {
            cd.max_damage[SMASH] += cd.defensive_max_damage;
        }

        cd.accuracy_rating[RANGED_STYLE] = (10.0 + cd.levels[ATTACK])
            * (1.0 + cd.cs.ranged_accuracy)
            * (1.0 + accuracy_ratio_boost);
        cd.max_damage[RANGED_STYLE] = (10.0 + cd.levels[RANGED])
            * (1.0 + cd.cs.ranged_damage)
            * (1.0 + damage_ratio_boost);

        let base_ranged_evasion = (10.0 + cd.levels[DEFENSE]) * (1.0 + cd.cs.ranged_evasion);
        cd.evasion_rating[RANGED_STYLE] = base_ranged_evasion;
        for (r, f) in each(bt!("/buff_types/evasion")) {
            cd.evasion_rating[RANGED_STYLE] += f;
            cd.evasion_rating[RANGED_STYLE] += base_ranged_evasion * r;
        }

        let damage_taken = bst(bt!("/buff_types/damage_taken")).1;
        let cd = &mut self.cd;
        // Equipment (talisman Damage Taken lines) plus the buff; monsters reset it to 0 each update.
        cd.cs.damage_taken += damage_taken;

        cd.accuracy_rating[MAGIC_STYLE] = (10.0 + cd.levels[ATTACK])
            * (1.0 + cd.cs.magic_accuracy)
            * (1.0 + accuracy_ratio_boost);
        cd.max_damage[MAGIC_STYLE] = (10.0 + cd.levels[MAGIC])
            * (1.0 + cd.cs.magic_damage)
            * (1.0 + damage_ratio_boost);

        let base_magic_evasion = (10.0 + cd.levels[DEFENSE]) * (1.0 + cd.cs.magic_evasion);
        cd.evasion_rating[MAGIC_STYLE] = base_magic_evasion;
        for (r, f) in each(bt!("/buff_types/evasion")) {
            cd.evasion_rating[MAGIC_STYLE] += f;
            cd.evasion_rating[MAGIC_STYLE] += base_magic_evasion * r;
        }

        let pa = bst(bt!("/buff_types/physical_amplify")).1;
        let wa = bst(bt!("/buff_types/water_amplify")).1;
        let na = bst(bt!("/buff_types/nature_amplify")).1;
        let fa = bst(bt!("/buff_types/fire_amplify")).1;
        let ha = bst(bt!("/buff_types/healing_amplify")).1;
        let hp_regen = bst(bt!("/buff_types/hp_regen"));
        let mp_regen = bst(bt!("/buff_types/mp_regen"));
        let life_steal = bst(bt!("/buff_types/life_steal")).1;
        let physical_thorns = bst(bt!("/buff_types/physical_thorns")).1;
        let elemental_thorns = bst(bt!("/buff_types/elemental_thorns")).1;
        let wisdom = bst(bt!("/buff_types/wisdom")).1;
        let critical_rate = bst(bt!("/buff_types/critical_rate")).1;
        let critical_damage = bst(bt!("/buff_types/critical_damage")).1;
        let cast_speed = bst(bt!("/buff_types/cast_speed")).1;
        let drop_rate = bst(bt!("/buff_types/combat_drop_rate"));
        let rare_find = bst(bt!("/buff_types/rare_find"));
        let drop_qty = bst(bt!("/buff_types/combat_drop_quantity"));
        let threat = bst(bt!("/buff_types/threat"));
        let retaliation = bst(bt!("/buff_types/retaliation")).1;
        let tenacity = bst(bt!("/buff_types/tenacity")).1;
        let dragonbreath_resistance = bst(bt!("/buff_types/dragonbreath_resistance")).1;

        let cd = &mut self.cd;
        cd.cs.physical_amplify += pa;
        cd.cs.water_amplify += wa;
        cd.cs.nature_amplify += na;
        cd.cs.fire_amplify += fa;
        cd.cs.healing_amplify += ha;

        cd.cs.attack_interval /= 1.0 + (cd.levels[ATTACK] / 2000.0);

        let base_attack_speed = cd.cs.attack_speed;
        cd.cs.attack_interval /= 1.0 + base_attack_speed;
        let mut attack_interval_ratio_boost = 0.0;
        for (r, _) in each(bt!("/buff_types/attack_speed")) {
            attack_interval_ratio_boost = attack_interval_ratio_boost + r;
        }
        cd.cs.attack_interval /= 1.0 + attack_interval_ratio_boost;
        // The server floors the attack interval at 0.5 s (dev, 2026-12-12).
        cd.cs.attack_interval = js::max(cd.cs.attack_interval, MIN_ATTACK_INTERVAL);

        let base_armor = 0.2 * cd.levels[DEFENSE] + cd.cs.armor;
        cd.total_armor = base_armor;
        for (r, f) in each(bt!("/buff_types/armor")) {
            cd.total_armor += f;
            cd.total_armor += base_armor * r;
        }

        let base_water = 0.2 * cd.levels[DEFENSE] + cd.cs.water_resistance;
        cd.total_water_resistance = base_water;
        for (r, f) in each(bt!("/buff_types/water_resistance")) {
            cd.total_water_resistance += f;
            cd.total_water_resistance += base_water * r;
        }

        let base_nature = 0.2 * cd.levels[DEFENSE] + cd.cs.nature_resistance;
        cd.total_nature_resistance = base_nature;
        for (r, f) in each(bt!("/buff_types/nature_resistance")) {
            cd.total_nature_resistance += f;
            cd.total_nature_resistance += base_nature * r;
        }

        let base_fire = 0.2 * cd.levels[DEFENSE] + cd.cs.fire_resistance;
        cd.total_fire_resistance = base_fire;
        for (r, f) in each(bt!("/buff_types/fire_resistance")) {
            cd.total_fire_resistance += f;
            cd.total_fire_resistance += base_fire * r;
        }

        cd.cs.hp_regen_per10 += cd.cs.hp_regen_per10 * hp_regen.0;
        cd.cs.hp_regen_per10 += hp_regen.1;

        cd.cs.mp_regen_per10 += cd.cs.mp_regen_per10 * mp_regen.0;
        cd.cs.mp_regen_per10 += mp_regen.1;

        cd.cs.life_steal += life_steal;
        cd.cs.physical_thorns += physical_thorns;
        cd.cs.elemental_thorns += elemental_thorns;
        cd.cs.combat_experience += wisdom;
        cd.cs.critical_rate += critical_rate;
        cd.cs.critical_damage += critical_damage;

        cd.cs.cast_speed += cast_speed;
        cd.cs.cast_speed += cd.levels[ATTACK] / 2000.0;

        cd.cs.combat_drop_rate += (1.0 + cd.cs.combat_drop_rate) * drop_rate.0;
        cd.cs.combat_drop_rate += drop_rate.1;
        cd.cs.combat_rare_find += (1.0 + cd.cs.combat_rare_find) * rare_find.0;
        cd.cs.combat_rare_find += rare_find.1;
        cd.cs.combat_drop_quantity += (1.0 + cd.cs.combat_drop_quantity) * drop_qty.0;
        cd.cs.combat_drop_quantity += drop_qty.1;

        // Threat = (100 + gear) x (1 + ratio) + flat (dev, 2026-12-12); a ratio buff once dropped the base 100.
        let base_threat = 100.0 + cd.cs.threat;
        cd.total_threat = base_threat;
        cd.cs.threat = base_threat * (1.0 + threat.0) + threat.1;

        cd.cs.retaliation += retaliation;
        cd.cs.tenacity += tenacity;
        cd.dragonbreath_resistance = dragonbreath_resistance;
        cd.expose = bst(bt!("/buff_types/expose")).0;
        self.boost_scratch = listed;
    }

    // ---- buff instances ----

    fn is_active(e: &BuffEntry, now: f64) -> bool {
        !(e.expire_time <= now)
    }

    fn stronger<'a>(a: &'a BuffEntry, b: &'a BuffEntry) -> &'a BuffEntry {
        let ar = a.ratio_boost.abs();
        let br = b.ratio_boost.abs();
        if ar != br {
            return if ar > br { a } else { b };
        }
        let af = a.flat_boost.abs();
        let bf = b.flat_boost.abs();
        if af != bf {
            return if af > bf { a } else { b };
        }
        let ae = if a.expire_time.is_nan() { f64::INFINITY } else { a.expire_time };
        let be = if b.expire_time.is_nan() { f64::INFINITY } else { b.expire_time };
        if ae >= be {
            a
        } else {
            b
        }
    }

    fn effective(arr: &[BuffEntry]) -> BuffEntry {
        let mut best = &arr[0];
        for inst in &arr[1..] {
            best = Self::stronger(best, inst);
        }
        best.clone()
    }

    /// `_commitInstances`: returns whether the effective view changed.
    fn commit(&mut self, hrid: &S, arr: Vec<BuffEntry>) -> bool {
        let pos = self.combat_buffs.iter().position(|(k, _)| k == hrid);
        let ipos = self.buff_instances.iter().position(|(k, _)| k == hrid);
        if arr.is_empty() {
            if let Some(i) = ipos {
                self.buff_instances.remove(i);
            }
            if let Some(p) = pos {
                self.combat_buffs.remove(p);
                return true;
            }
            return false;
        }
        let effective = Self::effective(&arr);
        match ipos {
            Some(i) => self.buff_instances[i].1 = arr,
            None => self.buff_instances.push((hrid.clone(), arr)),
        }
        match pos {
            None => {
                self.combat_buffs.push((hrid.clone(), effective));
                true
            }
            Some(p) => {
                let prev = &self.combat_buffs[p].1;
                let changed = prev.ratio_boost != effective.ratio_boost || prev.flat_boost != effective.flat_boost;
                self.combat_buffs[p].1 = effective;
                changed
            }
        }
    }

    fn apply_buff(&mut self, buff: &Buff, now: Option<f64>, source: u32) -> bool {
        self.apply_parts(&buff.unique_hrid, buff.type_ord, buff.ratio_boost, buff.flat_boost, buff.duration, now, source)
    }

    /// `_applyBuff` then `_commitInstances`, on the lists as they stand: the unique's other
    /// live instances stay in their order, this source's new one goes last.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_parts(&mut self, hrid: &S, type_ord: u16, ratio_boost: f64, flat_boost: f64, duration: f64, now: Option<f64>, source: u32) -> bool {
        let expire_time = match now {
            Some(t) => t + duration,
            None => f64::NAN,
        };
        let entry = BuffEntry { type_ord, ratio_boost, flat_boost, expire_time, source };
        self.earliest_expiry = self.earliest_expiry.min(expire_time);
        let at = match self.buff_instances.iter().position(|(k, _)| k == hrid) {
            Some(i) => {
                let arr = &mut self.buff_instances[i].1;
                arr.retain(|inst| inst.source != source && now.is_none_or(|t| Self::is_active(inst, t)));
                arr.push(entry);
                i
            }
            None => {
                self.buff_instances.push((hrid.clone(), vec![entry]));
                self.buff_instances.len() - 1
            }
        };
        let effective = Self::effective(&self.buff_instances[at].1);
        match self.combat_buffs.iter_mut().find(|(k, _)| k == hrid) {
            None => {
                self.combat_buffs.push((hrid.clone(), effective));
                true
            }
            Some((_, prev)) => {
                let changed = prev.ratio_boost != effective.ratio_boost || prev.flat_boost != effective.flat_boost;
                *prev = effective;
                changed
            }
        }
    }

    fn remove_buff_instance(&mut self, buff: &Buff, source: u32) -> bool {
        let hrid = &buff.unique_hrid;
        let Some((_, arr)) = self.buff_instances.iter().find(|(k, _)| k == hrid) else { return false };
        if arr.is_empty() || !arr.iter().any(|i| i.source == source) {
            return false;
        }
        let filtered: Vec<BuffEntry> = arr.iter().filter(|i| i.source != source).cloned().collect();
        self.commit(&hrid.clone(), filtered)
    }

    /// `addBuffs(buffs, currentTime, sourceRef = this)`.
    pub fn add_buffs(&mut self, buffs: &[Buff], now: Option<f64>, source: Option<u32>) {
        let src = source.unwrap_or(self.uid);
        let mut need = false;
        for b in buffs {
            if self.apply_buff(b, now, src) {
                need = true;
            }
        }
        if need {
            self.update_combat_details();
        }
    }

    pub fn add_buff(&mut self, buff: &Buff, now: Option<f64>, source: Option<u32>) {
        let src = source.unwrap_or(self.uid);
        if self.apply_buff(buff, now, src) {
            self.update_combat_details();
        }
    }

    pub fn remove_buffs(&mut self, buffs: &[Buff]) {
        let src = self.uid;
        let mut need = false;
        for b in buffs {
            if self.remove_buff_instance(b, src) {
                need = true;
            }
        }
        if need {
            self.update_combat_details();
        }
    }

    fn add_permanent_buff(&mut self, b: &Buff) {
        if let Some((_, p)) = self.permanent_buffs.iter_mut().find(|(k, _)| *k == b.type_hrid) {
            p.flat_boost += b.flat_boost;
            p.ratio_boost += b.ratio_boost;
        } else {
            self.permanent_buffs.push((
                b.type_hrid.clone(),
                PermBuff { type_ord: b.type_ord, ratio_boost: b.ratio_boost, flat_boost: b.flat_boost },
            ));
        }
    }

    pub fn generate_permanent_buffs(&mut self) {
        let mut all: Vec<Buff> = Vec::new();
        for (_, bs) in &self.house_rooms {
            all.extend(bs.iter().cloned());
        }
        if let Some(a) = &self.achievement_buffs {
            all.extend(a.iter().cloned());
        }
        all.extend(self.zone_buffs.iter().cloned());
        all.extend(self.extra_buffs.iter().cloned());
        for b in &all {
            self.add_permanent_buff(b);
        }
    }

    pub fn remove_expired_buffs(&mut self, now: f64) {
        // No instance ends before `earliest_expiry`, so before it nothing has expired.
        if now < self.earliest_expiry {
            #[cfg(test)]
            assert!(!self.buff_instances.iter().any(|(_, arr)| arr.iter().any(|i| !Self::is_active(i, now))), "an instance expired before the earliest expiry");
            return;
        }
        // From here on the bound is the true earliest expiry of what is left.
        self.earliest_expiry = f64::INFINITY;
        self.remove_expired(now);
        let live = self.buff_instances.iter().flat_map(|(_, arr)| arr.iter().map(|i| i.expire_time));
        self.earliest_expiry = live.fold(f64::INFINITY, f64::min);
    }

    /// Each unique's expired instances dropped and the rest committed (`_commitInstances`), in
    /// list order, on the lists as they stand.
    fn remove_expired(&mut self, now: f64) {
        let mut changed = false;
        let mut i = 0;
        while i < self.buff_instances.len() {
            let (hrid, arr) = &mut self.buff_instances[i];
            if !arr.iter().any(|x| !Self::is_active(x, now)) {
                i += 1;
                continue;
            }
            arr.retain(|x| Self::is_active(x, now));
            let pos = self.combat_buffs.iter().position(|(k, _)| k == hrid);
            if arr.is_empty() {
                self.buff_instances.remove(i);
                if let Some(p) = pos {
                    self.combat_buffs.remove(p);
                    changed = true;
                }
                continue;
            }
            let effective = Self::effective(arr);
            match pos {
                None => {
                    self.combat_buffs.push((hrid.clone(), effective));
                    changed = true;
                }
                Some(p) => {
                    let prev = &mut self.combat_buffs[p].1;
                    changed |= prev.ratio_boost != effective.ratio_boost || prev.flat_boost != effective.flat_boost;
                    *prev = effective;
                }
            }
            i += 1;
        }
        if changed {
            self.update_combat_details();
        }
    }

    pub fn clear_buffs(&mut self) {
        self.buff_instances.clear();
        self.combat_buffs = self
            .permanent_buffs
            .iter()
            .map(|(k, p)| {
                (
                    k.clone(),
                    BuffEntry { type_ord: p.type_ord, ratio_boost: p.ratio_boost, flat_boost: p.flat_boost, expire_time: f64::NAN, source: 0 },
                )
            })
            .collect();
        self.update_combat_details();
    }

    pub fn clear_ccs(&mut self) {
        self.is_stunned = false;
        self.stun_expire_time = None;
        self.is_silenced = false;
        self.silence_expire_time = None;
        self.is_blinded = false;
        self.blind_expire_time = None;
        self.charge_end = None;
        // Drop the buff part only: a player's gear (talisman Damage Taken lines) keeps its share.
        let gear = crate::generated::EQUIPMENT_COMBAT_STATS.iter().position(|n| *n == "damageTaken");
        self.cd.cs.damage_taken = match (self.player(), gear) {
            (Some(p), Some(i)) => p.totals[i],
            _ => 0.0,
        };
        // A banked Overkill does not outlive a reset, death or respawn [U].
        self.overkill_bank = 0.0;
    }

    /// `reset(currentTime = 0)`.
    pub fn reset(&mut self, now: f64, rng: &mut Mulberry32) {
        self.clear_ccs();
        if now == 0.0 || !self.is_player {
            self.clear_buffs();
            self.reset_cooldowns(now, rng);
        } else {
            self.remove_expired_buffs(now);
        }
        self.cd.current_hitpoints = self.cd.max_hitpoints;
        self.cd.current_manapoints = self.cd.max_manapoints;
    }

    /// What a trigger pass depends on besides the unit's current HP and MP, when every ready
    /// consumable waits on its own HP/MP: the maxima, the hastes of the cooldowns, and stun.
    pub fn consumable_rest(&self) -> [f64; 5] {
        let cd = &self.cd;
        [cd.max_hitpoints, cd.max_manapoints, cd.cs.food_haste, cd.cs.drink_concentration, self.is_stunned as u8 as f64]
    }

    pub fn reset_cooldowns(&mut self, now: f64, rng: &mut Mulberry32) {
        self.consumable_quiet = None;
        for f in self.food.iter_mut().flatten() {
            f.last_used = MIN_SAFE_INTEGER;
        }
        for d in self.drinks.iter_mut().flatten() {
            d.last_used = MIN_SAFE_INTEGER;
        }
        let haste = self.cd.cs.ability_haste;
        let is_player = self.is_player;
        for a in self.abilities.iter_mut().flatten() {
            if is_player {
                a.last_used = MIN_SAFE_INTEGER;
            } else {
                let mut cooldown = a.cooldown_duration;
                if haste > 0.0 {
                    cooldown = cooldown * 100.0 / (100.0 + haste);
                }
                // Dragon patch: first use at U[0.3, 0.7) x cooldown after spawn, specials
                // (auras, Insanity, Invincible, Promote, Revive) U[0.1, 0.4); the labyrinth and trials too.
                let (lo, hi) = if a.is_special_ability { (0.1, 0.4) } else { (0.3, 0.7) };
                a.last_used = now - (cooldown * (1.0 - lo)).floor() + (rng.next_f64() * cooldown * (hi - lo)).floor();
            }
        }
    }

    pub fn add_hitpoints(&mut self, hp: f64) -> f64 {
        if self.cd.current_hitpoints >= self.cd.max_hitpoints {
            return 0.0;
        }
        let new = js::min(self.cd.current_hitpoints + hp, self.cd.max_hitpoints);
        let added = new - self.cd.current_hitpoints;
        self.cd.current_hitpoints = new;
        added
    }

    pub fn add_manapoints(&mut self, mp: f64) -> f64 {
        if self.cd.current_manapoints >= self.cd.max_manapoints {
            return 0.0;
        }
        let new = js::min(self.cd.current_manapoints + mp, self.cd.max_manapoints);
        let added = new - self.cd.current_manapoints;
        self.cd.current_manapoints = new;
        added
    }

    /// `combatStats[type + "Experience"]`.
    pub fn skill_experience(&self, i: usize) -> f64 {
        let cs = &self.cd.cs;
        match i {
            STAMINA => cs.stamina_experience,
            INTELLIGENCE => cs.intelligence_experience,
            ATTACK => cs.attack_experience,
            MELEE => cs.melee_experience,
            DEFENSE => cs.defense_experience,
            RANGED => cs.ranged_experience,
            _ => cs.magic_experience,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generated;

    #[test]
    fn generated_names_resolve() {
        for n in generated::EQUIPMENT_COMBAT_STATS.iter().chain(generated::MONSTER_ZEROED_COMBAT_STATS) {
            assert!(stat_index(n).is_some(), "{n}");
        }
        for n in generated::MONSTER_RESIDUAL_STATS {
            assert!(stat_index(n).is_some() || *n == "combatStyleHrids" || *n == "damageType", "{n}");
        }
        let mut sorted = generated::BUFF_TYPE_NAMES.to_vec();
        sorted.sort();
        assert_eq!(sorted, generated::BUFF_TYPE_NAMES);
        for (i, n) in STAT_NAMES.iter().enumerate() {
            let mut cs = CombatStats::default();
            *cs.by_index_mut(i) = 7.5;
            assert_eq!(cs.by_index(i), 7.5, "{n}");
        }
    }

    // ---- buff instances: the JS buffStacking / buffMirror / buffTypes / statCaching / statSchema tests ----

    use crate::buff::{buff_type_ord, Buff};
    use crate::test_support::data;

    const TYPE: &str = "/buff_types/armor";
    const HRID: &str = "/buff_uniques/test_aura";
    const STRONG: Option<u32> = Some(101);
    const WEAK: Option<u32> = Some(102);

    fn fly() -> Unit {
        let mut cache = crate::monster::AbilityCache::default();
        let mut u = crate::monster::create_monster(data(), &mut cache, "/monsters/fly", 0.0, 0.0, 1).unwrap();
        u.update_combat_details();
        u
    }

    fn aura(ratio: f64, duration: f64) -> Buff {
        Buff::synth(HRID, TYPE, ratio, 0.0, duration)
    }

    /// The effective `combatBuffs[HRID]`: (ratioBoost, sourceKey).
    fn eff(u: &Unit) -> Option<(f64, u32)> {
        u.combat_buffs.iter().find(|(k, _)| &**k == HRID).map(|(_, b)| (b.ratio_boost, b.source))
    }

    fn instances(u: &Unit) -> Option<&Vec<BuffEntry>> {
        u.buff_instances.iter().find(|(k, _)| &**k == HRID).map(|(_, v)| v)
    }

    fn keys(u: &Unit) -> Vec<String> {
        u.combat_buffs.iter().map(|(k, _)| k.to_string()).collect()
    }

    // buffStacking.test.mjs: a weaker source does not replace a stronger active one (magnitude, for debuffs).
    #[test]
    fn weaker_source_does_not_replace_a_stronger_one() {
        let mut u = fly();
        u.add_buff(&aura(-0.5, 100.0), Some(0.0), STRONG);
        u.add_buff(&aura(-0.2, 100.0), Some(10.0), WEAK);
        assert_eq!(eff(&u), Some((-0.5, 101)), "strongest magnitude wins");
        assert_eq!(instances(&u).unwrap().len(), 2, "both instances tracked");
    }

    // buffStacking.test.mjs: a stronger source added over a weaker one takes effect.
    #[test]
    fn stronger_source_takes_effect() {
        let mut u = fly();
        u.add_buff(&aura(0.2, 100.0), Some(0.0), WEAK);
        assert_eq!(eff(&u), Some((0.2, 102)));
        u.add_buff(&aura(0.5, 100.0), Some(0.0), STRONG);
        assert_eq!(eff(&u), Some((0.5, 101)));
    }

    // buffStacking.test.mjs: when the strongest expires, the next strongest takes over.
    #[test]
    fn next_strongest_takes_over_on_expiry() {
        let mut u = fly();
        u.add_buff(&aura(0.5, 50.0), Some(0.0), STRONG);
        u.add_buff(&aura(0.2, 200.0), Some(0.0), WEAK);
        assert_eq!(eff(&u), Some((0.5, 101)));
        u.remove_expired_buffs(60.0);
        assert_eq!(eff(&u), Some((0.2, 102)), "weaker source promoted, entry not deleted");
        assert_eq!(instances(&u).unwrap().len(), 1);
    }

    // buffStacking.test.mjs: the same source re-applying weaker replaces its own instance (fury decay).
    #[test]
    fn same_source_reapplying_weaker_replaces_itself() {
        let mut u = fly();
        u.add_buff(&aura(0.5, 100.0), Some(0.0), STRONG);
        u.add_buff(&aura(0.2, 100.0), Some(10.0), STRONG);
        assert_eq!(eff(&u), Some((0.2, 101)), "own instance replaced, not stacked");
        assert_eq!(instances(&u).unwrap().len(), 1);
    }

    // buffStacking.test.mjs: same source, same strength refreshes the duration.
    #[test]
    fn same_source_same_strength_refreshes() {
        let mut u = fly();
        u.add_buff(&aura(0.3, 100.0), Some(0.0), STRONG);
        assert_eq!(instances(&u).unwrap()[0].expire_time, 100.0);
        u.add_buff(&aura(0.3, 100.0), Some(50.0), STRONG);
        assert_eq!(instances(&u).unwrap().len(), 1, "refresh, not a second instance");
        assert_eq!(instances(&u).unwrap()[0].expire_time, 150.0);
        assert_eq!(eff(&u), Some((0.3, 101)));
    }

    // buffStacking.test.mjs: removing a source promotes the next strongest; the last removal deletes the entry.
    #[test]
    fn removing_sources() {
        let mut u = fly();
        u.add_buff(&aura(0.5, 100.0), Some(0.0), STRONG);
        u.add_buff(&aura(0.2, 100.0), Some(0.0), WEAK);
        u.remove_buff_instance(&aura(0.0, 0.0), 101);
        assert_eq!(eff(&u), Some((0.2, 102)));
        u.remove_buff_instance(&aura(0.0, 0.0), 102);
        assert_eq!(eff(&u), None, "combatBuffs entry deleted");
        assert!(instances(&u).is_none(), "instance array deleted");

        // removeBuffs (the array form) removes the unit's own instance only.
        let mut u = fly();
        u.add_buffs(&[aura(0.4, 100.0)], None, None);
        u.add_buff(&aura(0.1, 100.0), Some(0.0), WEAK);
        u.remove_buffs(&[aura(0.0, 0.0)]);
        assert_eq!(eff(&u), Some((0.1, 102)), "the other source remains effective");
    }

    // buffStacking.test.mjs: permanent buffs survive removeExpiredBuffs; buffs added with no time (enrage) never expire.
    #[test]
    fn permanent_and_timeless_buffs_never_expire() {
        let mut u = fly();
        u.add_permanent_buff(&Buff::synth("/buff_uniques/perm", TYPE, 0.0, 5.0, 100.0));
        u.clear_buffs();
        u.add_buffs(&[aura(0.1, 100.0)], None, STRONG);
        assert!(instances(&u).unwrap()[0].expire_time.is_nan());
        u.remove_expired_buffs(1e12);
        let armor: Vec<_> = u.boosts(buff_type_ord(TYPE).unwrap()).collect();
        assert_eq!(armor, vec![(0.0, 5.0), (0.1, 0.0)], "permanent and timeless buffs both survive");
    }

    // buffMirror.test.mjs: re-assigning a key keeps its position; delete then re-insert moves it to the end.
    #[test]
    fn combat_buffs_keep_js_key_order() {
        let b = |h: &'static str, ratio: f64| Buff::synth(h, TYPE, ratio, 0.0, 1e9);
        let mut u = fly();
        for (h, r) in [("/buff_uniques/m0", 0.1), ("/buff_uniques/m1", 0.2), ("/buff_uniques/m2", 0.3)] {
            u.add_buff(&b(h, r), Some(0.0), STRONG);
        }
        u.add_buff(&b("/buff_uniques/m0", 0.9), Some(0.0), WEAK);
        assert_eq!(keys(&u), ["/buff_uniques/m0", "/buff_uniques/m1", "/buff_uniques/m2"], "re-assign keeps the position");
        assert_eq!(u.combat_buffs[0].1.ratio_boost, 0.9);

        u.remove_buff_instance(&b("/buff_uniques/m0", 0.0), 101);
        u.remove_buff_instance(&b("/buff_uniques/m0", 0.0), 102);
        u.add_buff(&b("/buff_uniques/m0", 0.1), Some(0.0), STRONG);
        assert_eq!(keys(&u), ["/buff_uniques/m1", "/buff_uniques/m2", "/buff_uniques/m0"], "re-insert goes last");
    }

    // buffMirror.test.mjs: clearBuffs rebuilds combatBuffs from permanentBuffs, in key order.
    #[test]
    fn clear_buffs_rebuilds_from_permanent_buffs() {
        let mut u = fly();
        u.add_permanent_buff(&Buff::synth("/buff_uniques/perm_a", "/buff_types/armor", 0.0, 1.0, 0.0));
        u.add_permanent_buff(&Buff::synth("/buff_uniques/perm_b", "/buff_types/damage", 0.0, 2.0, 0.0));
        u.add_buff(&aura(0.1, 100.0), Some(0.0), STRONG);
        u.clear_buffs();
        assert_eq!(keys(&u), ["/buff_types/armor", "/buff_types/damage"], "temporary buffs are gone");
        assert!(instances(&u).is_none(), "and so are their instances");
    }

    // buffMirror.test.mjs / buffTypes.test.mjs: an unknown buff type is a loud failure, not a dropped buff.
    #[test]
    fn unknown_buff_type_is_an_error() {
        // Built at run time: tools/genBuffTypes.mjs collects every buff-type literal in rust/src.
        let bogus = ["/buff_types", "not_a_real_type"].join("/");
        assert!(buff_type_ord(&bogus).unwrap_err().contains("Unknown buff type"));
        assert!(buff_type_ord("constructor").is_err());
        assert_eq!(buff_type_ord(generated::BUFF_TYPE_NAMES[0]), Ok(0));
        let raw: crate::data::RawBuff = serde_json::from_value(serde_json::json!({
            "uniqueHrid": HRID, "typeHrid": bogus, "ratioBoost": 0, "flatBoost": 0, "duration": 0
        }))
        .unwrap();
        assert!(Buff::raw(&raw).is_err());
    }

    fn walk_strings(v: &serde_json::Value, prefix: &str, out: &mut std::collections::BTreeSet<String>) {
        let take = |s: &str, out: &mut std::collections::BTreeSet<String>| {
            if s.len() > prefix.len() && s.starts_with(prefix) {
                out.insert(s.to_string());
            }
        };
        match v {
            serde_json::Value::String(s) => take(s, out),
            serde_json::Value::Array(a) => a.iter().for_each(|x| walk_strings(x, prefix, out)),
            serde_json::Value::Object(o) => {
                for (k, x) in o {
                    take(k, out);
                    walk_strings(x, prefix, out);
                }
            }
            _ => {}
        }
    }

    // buffTypes.test.mjs: every buff type the bundled game data declares has an ordinal.
    #[test]
    fn every_buff_type_in_the_game_data_has_an_ordinal() {
        let mut found = std::collections::BTreeSet::new();
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../src/combatsimulator/data");
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_some_and(|x| x == "json") {
                walk_strings(&serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap(), "/buff_types/", &mut found);
            }
        }
        assert!(found.len() > 20, "the data scan found nothing: the walk is broken");
        let missing: Vec<_> = found.iter().filter(|h| buff_type_ord(h).is_err()).collect();
        assert!(missing.is_empty(), "no ordinal (regenerate generated.rs): {missing:?}");
    }

    // statCaching.test.mjs: updateCombatDetails is idempotent, so a skipped recompute is a no-op.
    #[test]
    fn update_combat_details_is_idempotent() {
        let mut p = crate::test_support::player("melee", 100.0, 1, vec![]);
        p.update_combat_details();
        let once = format!("{:?}", p.cd);
        p.update_combat_details();
        p.update_combat_details();
        assert_eq!(format!("{:?}", p.cd), once, "recomputing compounds");
        p.add_buff(&aura(0.1, 5.0), Some(0.0), STRONG);
        let with_buff = format!("{:?}", p.cd);
        assert_ne!(with_buff, once);
        p.update_combat_details();
        p.update_combat_details();
        assert_eq!(format!("{:?}", p.cd), with_buff, "buff boosts compound across recomputes");
    }

    // statCaching.test.mjs / statSchema.test.mjs: the equipment stat list is complete, and the digit-bearing regen stats survived.
    #[test]
    fn equipment_stat_lists_are_complete() {
        let eq = generated::EQUIPMENT_COMBAT_STATS;
        assert_eq!(eq.len(), 78, "the list lost or gained a stat");
        assert_eq!(eq.iter().collect::<std::collections::BTreeSet<_>>().len(), 78, "duplicate stat name");
        for stat in ["hpRegenPer10", "mpRegenPer10"] {
            assert!(eq.contains(&stat) && generated::MONSTER_ZEROED_COMBAT_STATS.contains(&stat), "{stat}");
        }
        let stray: Vec<_> = generated::MONSTER_ZEROED_COMBAT_STATS.iter().filter(|s| !eq.contains(s)).collect();
        assert!(stray.is_empty(), "monster zero-fill names outside EQUIPMENT_COMBAT_STATS: {stray:?}");

        // Every numeric stat any item grants is summed, or excluded for a stated reason.
        // weapon / pouch sourced; then the talisman belts' stats, read directly by player.rs add_talisman_lines.
        const UNSUMMED: [&str; 5] = ["attackInterval", "foodSlots", "drinkSlots", "talismanPower", "talismanSlots"];
        let items: serde_json::Value = serde_json::from_str(&crate::test_support::read("src/combatsimulator/data/itemDetailMap.json")).unwrap();
        let mut missing = std::collections::BTreeSet::new();
        for item in items.as_object().unwrap().values() {
            for (stat, v) in item["equipmentDetail"]["combatStats"].as_object().into_iter().flatten() {
                if v.is_number() && !eq.contains(&stat.as_str()) && !UNSUMMED.contains(&stat.as_str()) {
                    missing.insert(stat.clone());
                }
            }
        }
        assert!(missing.is_empty(), "granted by items but never summed: {missing:?}");
    }
}
