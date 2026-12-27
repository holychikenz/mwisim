//! buff.js, and the buff-instance records of combatUnit.js (H11-H14).

use crate::data::RawBuff;
use crate::generated::BUFF_TYPE_NAMES;
use crate::js::{s, S};

/// Index into BUFF_TYPE_NAMES; an unknown type is an error, as in buffTypeOrdinal.
pub fn buff_type_ord(type_hrid: &str) -> Result<u16, String> {
    BUFF_TYPE_NAMES
        .binary_search(&type_hrid)
        .map(|i| i as u16)
        .map_err(|_| format!("Unknown buff type: {type_hrid} — regenerate rust/src/generated.rs with `node tools/genRustTables.mjs`"))
}

/// `buff_type_ord` at compile time, through `bt!`: an unknown name fails the build.
pub const fn ord_const(type_hrid: &str) -> u16 {
    let want = type_hrid.as_bytes();
    let mut i = 0;
    while i < BUFF_TYPE_NAMES.len() {
        let have = BUFF_TYPE_NAMES[i].as_bytes();
        if have.len() == want.len() {
            let mut j = 0;
            while j < want.len() && have[j] == want[j] {
                j += 1;
            }
            if j == want.len() {
                return i as u16;
            }
        }
        i += 1;
    }
    panic!("engine buff type constant missing from BUFF_TYPE_NAMES")
}

/// The ordinal of a literal buff type, resolved at compile time.
#[macro_export]
macro_rules! bt {
    ($t:literal) => {{
        const O: u16 = $crate::buff::ord_const($t);
        O
    }};
}

pub fn ord_of(type_hrid: &str) -> u16 {
    buff_type_ord(type_hrid).expect("engine buff type constant missing from BUFF_TYPE_NAMES")
}

/// A buff definition as the engine passes it around: a `Buff` instance, or a
/// raw buff object (zone, crate, community, guild, synthesised combat effect).
#[derive(Clone, Debug)]
pub struct Buff {
    pub unique_hrid: S,
    pub type_hrid: S,
    pub type_ord: u16,
    pub ratio_boost: f64,
    pub flat_boost: f64,
    pub duration: f64,
    pub multiplier_for_skill_hrid: S,
    pub multiplier_per_skill_level: f64,
    pub is_per_damage_dealt: bool,
}

impl Buff {
    /// `new Buff(buff, level)`.
    pub fn leveled(b: &RawBuff, level: f64) -> Result<Buff, String> {
        Ok(Buff {
            unique_hrid: s(&b.unique_hrid),
            type_hrid: s(&b.type_hrid),
            type_ord: buff_type_ord(&b.type_hrid)?,
            ratio_boost: b.ratio_boost + (level - 1.0) * b.ratio_boost_level_bonus,
            flat_boost: b.flat_boost + (level - 1.0) * b.flat_boost_level_bonus,
            duration: b.duration,
            multiplier_for_skill_hrid: s(b.multiplier_for_skill_hrid.as_deref().unwrap_or("")),
            multiplier_per_skill_level: b.multiplier_per_skill_level.unwrap_or(0.0),
            is_per_damage_dealt: b.is_per_damage_dealt,
        })
    }

    /// A raw buff object used as-is (no level arithmetic).
    pub fn raw(b: &RawBuff) -> Result<Buff, String> {
        Ok(Buff {
            unique_hrid: s(&b.unique_hrid),
            type_hrid: s(&b.type_hrid),
            type_ord: buff_type_ord(&b.type_hrid)?,
            ratio_boost: b.ratio_boost,
            flat_boost: b.flat_boost,
            duration: b.duration,
            multiplier_for_skill_hrid: s(b.multiplier_for_skill_hrid.as_deref().unwrap_or("")),
            multiplier_per_skill_level: b.multiplier_per_skill_level.unwrap_or(f64::NAN),
            is_per_damage_dealt: b.is_per_damage_dealt,
        })
    }

    /// The buff literals combatSimulator.js builds for curse, fury, weaken, enrage. Each
    /// (unique, type) pair is built once a thread and cloned after: three strings and a type
    /// lookup per hit otherwise, and a shared `unique_hrid` compares by pointer in combat_buffs.
    pub fn synth(unique: &'static str, ty: &'static str, ratio: f64, flat: f64, duration: f64) -> Buff {
        thread_local! {
            static MADE: std::cell::RefCell<Vec<(&'static str, &'static str, Buff)>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        let mut b = MADE.with(|m| {
            let mut m = m.borrow_mut();
            // By address first: a call site asks for the same literals every time.
            let at = m
                .iter()
                .position(|(u, t, _)| std::ptr::eq(*u, unique) && std::ptr::eq(*t, ty))
                .or_else(|| m.iter().position(|(u, t, _)| *u == unique && *t == ty));
            let i = at.unwrap_or_else(|| {
                let made = Buff {
                    unique_hrid: s(unique),
                    type_hrid: s(ty),
                    type_ord: ord_of(ty),
                    ratio_boost: 0.0,
                    flat_boost: 0.0,
                    duration: 0.0,
                    multiplier_for_skill_hrid: s(""),
                    multiplier_per_skill_level: f64::NAN,
                    is_per_damage_dealt: false,
                };
                m.push((unique, ty, made));
                m.len() - 1
            });
            m[i].2.clone()
        });
        b.ratio_boost = ratio;
        b.flat_boost = flat;
        b.duration = duration;
        b
    }
}

/// A value in `combatBuffs` / `buffInstances`: a buff instance, or (after
/// clearBuffs) a permanent-buff entry, which has no start or expiry.
#[derive(Clone, Debug)]
pub struct BuffEntry {
    pub type_ord: u16,
    pub ratio_boost: f64,
    pub flat_boost: f64,
    /// NaN for an instance applied with no current time (enrage): never expires (H14).
    pub expire_time: f64,
    /// uid of the applying unit (`sourceKey`); 0 for permanent entries.
    pub source: u32,
}

/// A `permanentBuffs` entry, keyed by typeHrid (H13).
#[derive(Clone, Debug)]
pub struct PermBuff {
    pub type_ord: u16,
    pub ratio_boost: f64,
    pub flat_boost: f64,
}
