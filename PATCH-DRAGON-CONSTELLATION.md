# Dragon + Constellation patch

The game's Dragon (2026-12-04/06) and Constellation (2026-12-13) patches, modelled on the `test` branch against
the test server's dump and ported here as code only. **The bundled data stays live** until the patch is live.
Every `[U]` is a guess still to put to the dev; anything marked *dev* or *confirmed* is settled.

## What is inert on pre-patch (live) data

The engine keys every new mechanic on what the data contains, so on today's live dump these do nothing:

- **Talismans**: `src/combatsimulator/data/talismanModifierDetailMap.json` is an empty placeholder `{}`, and no live
  belt has `talismanSlots`, so `PlayerDto.talismans` is ignored. A refresh from the patch dump fills the file
  (`tools/refreshData.mjs` refuses a dump without the key, so a pre-patch dump cannot refresh this branch).
- **Dragonbreath, charged casts, Charging Status, Dragon Scale Coffee, Provoke expose, Shield Bash's OR damage and
  per-damage buffs, Finisher, the six talisman specials**: no live ability, item, buff or trigger condition carries
  them. `rust/src/generated.rs` lists the two new trigger conditions (from `tools/engineTables.json`) and the
  `expose`/`dragonbreath_resistance` buff types (scanned from the engine's literals); an unused table entry is harmless.
- The Rust tests that need patch monsters or talisman lines print `SKIP: needs the Dragon/Constellation patch data`
  and return (`without_patch_data()` in `rust/src/simulator_tests.rs`).

**Not inert** (unconditional constants, so this PR must not merge before the patch is live): monster stamina
`1 + 0.5T`, the tier XP table, the common-drop tier factor `1 + 0.2T`, monster opening cooldowns, and the
Mayhem/Pierce last-enemy bonuses and parry heal. They move every
seeded stream, which is why the goldens were re-recorded on live data.

## Patch-day checklist

1. Refresh live data from the post-patch dump: `node tools/refreshData.mjs` (it must report
   `talismanModifierDetailMap.json` updated), commit the data alone.
2. `./build.sh gen`; commit `rust/src/generated.rs` alone if it changed.
3. `./build.sh rust check ui`. Confirm no `SKIP: needs the Dragon/Constellation patch data` line in
   `cd rust && cargo test --release -- --nocapture`. Read every red case; a twin-quick mismatch is a bug, never a re-record.
4. Re-record what the data moved (`cd api && npm run eval:record`, `sim:record`, `twin:freeze`; re-pin seeded digests
   in `api/tests/twin*.test.mjs` and the counts in `api/tests/swapSearch.test.mjs`, e.g. Dragon Scale Coffee adds a
   drink), in its own commit.
5. Mark the PR ready.

## Tiers (`unit.rs` `monster_pre_update`, `tier_exp_multiplier`; `shared/drops.js`)

- Stamina level multiplier `1 + 0.5T` (was `0.25T`). `[U]` Intelligence (hence MP) stays at `0.25T`; the notes name only Stamina.
- XP multiplier T0–T5 = 1 / 1.6 / 2.5 / 3.7 / 5.2 / 7 (patch notes). `[U]` The `+5T` base-XP bonus is unchanged.
- Common drop table tier factor `1 + 0.2T` (was `0.1T`; *dev, 2026-12-12*); `dropRatePerDifficultyTier` unchanged;
  `[U]` the rare table still takes none.
- Labyrinth and trial monsters spawn at tier 0, so none of this reaches them. Dungeon loot is chests (not modelled),
  so only stamina and XP reach dungeons.

## Opening cooldowns (`unit.rs` `reset_cooldowns`, `lib.rs`)

- A monster's first use of each ability is at `U[0.3, 0.7)` × cooldown after spawn; specials (`isSpecialAbility`:
  the five auras, Insanity, Invincible, Promote, Revive) `U[0.1, 0.4)` (*dev, 2026-12-12*). Haste shortens the
  cooldown first. Players start ready.
- The same in the labyrinth and guild trials (*dev, 2026-12-04*), so the UI's "Monster
  opening cooldown" setting is gone; a request that still sends `settings` is accepted and ignored.

## Overall Resistance (`CombatDetails::overall_resistance`)

`(armor + (water + nature + fire)/3) / 2`, on the post-buff totals `[U]`.

## Dragonbreath (`utilities.rs` `process_attack`, `simulator.rs` cast scheduling, `trigger.rs`)

- Charged (`isCharged`): the 5 s `castDuration` is the charge. `[U]` Cast speed does not shorten it.
- The cooldown starts when the charge starts (*dev, 2026-12-12*). A stun or silence of the caster interrupts the
  charge and that breath is lost. `[U]` No MP is spent on an interrupted charge (MP is paid at cast end).
- Hit chance: `(10 + caster Attack level)` against `(10 + target Defense level)` in the usual `^1.4` formula, with
  no style accuracy/evasion bonuses `[U]`.
- Damage: `baseDamageRatio` (4, +0.04/level) × `(10 + caster Attack level)` `[U]`. No amplify, no penetration,
  crits on the caster's flat crit rate `[U]`. Thorns do not reflect it `[U]`; retaliation does `[U]`.
- Mitigation: `100/(100+r)` with `r = target Overall Resistance + Dragonbreath Resistance` `[U]`. Dragon Scale
  Coffee gives flat 300 Dragonbreath Resistance.
- Charging Status trigger: active while a charged cast is in progress. Dragon Scale Coffee trigger: an exact-buff
  condition on `/buff_uniques/dragon_scale_coffee`.
- Meteor Shower (Orion, Constellation) is charged the same way but is an ordinary ranged hit: no new code.

## Provoke expose (`simulator.rs` `apply_expose`)

- The caster gets `/buff_types/expose` (ratio 0.04, +0.0004/level, 65 s = the Provoke buff's).
- Any enemy that attacks the caster loses `min(0.5, expose × caster OR / 100)` of its armor and each resistance for
  6 s, re-applied by every further attack, hit or miss, auto-attack or ability (*dev, 2026-12-12*; 6 s *Morgan,
  2026-12-07*). `[U]` A ratio cut of the base value; a re-application refreshes, not stacks; several provoking
  tanks follow the same-`uniqueHrid` rule. The cap is `EXPOSE_CAP` (the data's 0.5).

## Shield Bash

Bonus damage `overallResistanceDamageRatio` (1, +0.01/level) × caster OR, in place of 0.7 × armor. The
`isPerDamageDealt` self buffs give `0.2 × damage of the main hit` flat armor and each resistance for 10 s; a 0-damage
hit gives no buff and refreshes nothing (*dev, 2026-12-12*; the Echo hit does not count).

## Thorns and retaliation

They take the owner's amplify (thorns: of the reflected type; retaliation: physical) and can crit on the owner's flat
crit rate and crit damage (`max × (1 + critDamage)`, `min = max`) `[U]`. Talisman Smite multiplies them.

## Finisher (Constellation; Taurus Slasher `finisher` 0.3)

The damage roll × `(1 + finisher)` when the target is below 50% HP before the hit. `[U]` Abilities as well as auto
attacks; exactly 50% does not count.

## Mayhem, Pierce, Parry (minor patch, 2026-12-22 test; `utilities.rs`, `simulator.rs`)

The values are constants in the code: the 2026-12-22 dump has no stat for them.

- Mayhem: an auto attack on the last alive enemy in line, or on the only one, rolls ×1.05. It applies whenever the attacker has Mayhem, not only when Mayhem procs `[U]`, and multiplies separately from Auto Attack Damage `[U]`.
- Pierce: the same auto attack gets +0.10 armor penetration, added to the unit's own `[U]`; physical damage only. It needs no Pierce proc `[U]`.
- Parry: each parry, hit or miss `[U]`, heals the lowest-HP% unit on the parrier's side, the parrier included `[U]`, for a flat 100 HP that Healing Amplify does not raise `[U]`. The counterattack itself gets no Mayhem or Pierce bonus `[U]`.

## Talismans (`player.rs` `add_talisman_lines`, `utilities.rs`, `simulator.rs`)

- **Input**: `PlayerDto.talismans`, `[{modifiers: [{hrid, grade}]}]` in belt-slot order. The UI importer
  (`characterToStore.js`) fills it from a combat loadout's `talismanIdMap`; combat talismans only, an empty slot
  kept in place. The store keeps them per loadout (`LOADOUT_KEYS`) and the import set carries `talismans`.
  Not yet: the `worn` fallback (a character with no combat loadouts) imports none, and MWIX's Sim Party bridge
  sends none until its import set adds the field.
- **Lines**: each adds `gradeValues[grade-1] × (1 + talismanPower)` to every stat in its `keys`. `talismanPower` and
  `talismanSlots` come from the worn belt; talismans past the slot count are ignored.
- **Specials** (dev, 2026-12-12):
  - Smite: damage × `1 + smite × min(1, target maxHP / 10 000)`; also thorns and retaliation, from the attacker's max HP.
  - Shatter: a crit adds `shatter` to armor and resistance penetration for that hit.
  - Consistency: auto attacks only: min = max(normal min, consistency × max).
  - Overkill: on a kill, `floor(overkill × excess)` is stored `[U: whole points]` and added after mitigation to the
    next successful hit. An ability spends it on the cast's first target only; auto attacks on any hit. `[U]` A new
    kill overwrites the store; a reset, death, respawn or revive empties it.
  - Echo: one roll per cast; on success each damage hit repeats at half damage with its own hit and crit rolls (the
    armor/OR part halved too), with no DoT, CC, buffs, pierce or Overkill, not feeding `isPerDamageDealt` buffs. Each
    heal repeats at half strength `[U: floor of half a fresh roll]`. The repeat drains no HP `[U]`.
  - Fortify: every enemy attack on the unit, hit or miss, adds a stack of `fortify` × armor and each resistance for
    5 s, at most 3 stacks `[U: a fourth refreshes the oldest; a ratio of the base value]`.
- A talisman-free run is bit-identical: no new RNG draws, every multiplier exactly 1.

## Data vs patch notes

- The tiered bulwarks (cheese … holy) still carry `defenseExperience`; only griffin/spiked lost it (Dragon dump).
  The Constellation dump removes it from the cheese tiers too.
- Combat zones' `baseTimeCost` 15 s → 3 s is a test-server convenience; live stays 15 s. The sim does not read it.
- Skilling, not in the notes: Processing Tea 15% → 12%, the processing personal buff 20% → 16%, new transmute tables.

## Open items

- The "talisman Attack Speed fix" in the patch notes is unidentified.
- `dropCredit.test.mjs` and `guildBuffs.test.mjs` cross-check against `cowstuff/milkyway_client_info.json`; re-run them
  after the live dump updates.
