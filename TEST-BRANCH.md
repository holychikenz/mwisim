# The `test` branch

This branch is csim running on the **test server's** game data. It is `main` plus:

- `tools/refreshData.mjs`: `DEFAULT_DUMP` is `cowstuff/milkyway_client_info_test.json`.
- `src/combatsimulator/data/*.json`, refreshed from that dump, along with whatever `./build.sh gen` writes from it
  (`src/combatsimulator/generated/*`, `rust/src/generated.rs`) and any re-recorded `fixtures/{sim,eval}`.
- Gates set aside here only:
  - the two Rust `item_values` market goldens (`#[ignore]`). They are frozen live-data responses of the retired Flask app,
    so they cannot be re-recorded.
  - `lab:check` in CI, on pushes to `test` and PRs into it (`github.ref`/`github.base_ref`). It compares against live game captures.
  - The talisman stat check in `api/tests/statSchema.test.mjs`. Its talisman part is a node:test `todo`, so it is
    reported but does not fail `npm test`. Any other unmodelled stat still fails.

## Rules

- **Never merge `test` into `main`.** Engine fixes are made on `main` and merged into `test`. If a fix was made here,
  cherry-pick only that commit onto `main`. **Never cherry-pick any `(test)`-scope commit** (`chore(test)`, `feat(test)`,
  `test(test)`, `docs(test)`): they carry the test dump default, test data, and the switched-off gates.
  Check: `git diff main...test --stat` lists the data files.
- **Never refresh live data here.** A bare `node tools/refreshData.mjs` reads the test dump.
- `twin-quick` must stay green. JS and Rust see the same data, so a mismatch is a real twin bug. Fix it on `main`; never re-record it away.
- The deploy builds this branch with `VITE_SERVER=test` (TEST DATA badge, `test::` localStorage). Local dev: `cd ui && VITE_SERVER=test npm run dev`.
- Prices stay live. The UI fetches `www.milkywayidle.com/game_data/marketplace.json`, and an item that exists only on test has no price.

## Sync ritual

Run this after each `git merge main` and after each new test dump:

```bash
# ONLY after a `git merge main` with conflicts (it discards unstaged edits otherwise):
#   data/generated: take either side, because the refresh overwrites it
git checkout --theirs -- src/combatsimulator/data src/combatsimulator/generated rust/src/generated.rs
#   tools/refreshData.mjs: keep the test-dump DEFAULT_DUMP, by hand

# every time:
node tools/refreshData.mjs | tee /dev/stderr | grep -q '^source .*_test\.json$' || { echo 'NOT the test dump'; false; }
./build.sh gen
git add tools/refreshData.mjs src/combatsimulator/data src/combatsimulator/generated rust/src/generated.rs fixtures
./build.sh rust check ui                # check includes twin-quick
# eval/sim red: read the case first. Re-record (cd api && npm run eval:record / sim:record)
# only when the game data caused it, and commit the re-record separately from data and code.
```

`refreshData` parses the current files, so it cannot run over conflict markers. That is why the checkout comes first.
The `grep` asserts the source dump is the test dump: its name is the only thing that shows the server,
because `gameVersion` is the same on both.
A merge commit that resolves conflicts carries data and generated changes together. That is unavoidable; keep every
other commit to a single kind.
Keep three kinds of commit apart: data, generated code, and tests/fixtures.

## Talisman combat rules (for when they are modelled)

The dump has no descriptions for the special modifiers (`groupHrid` `/talisman_modifier_groups/special`, weight 0.1).
These rules come from the game Discord, 2026-11-18, answered by a dev (Cow role) unless marked:

- **Overkill** (grades 0.15–0.6): damage beyond a kill is banked and added to the **next direct hit**.
  - In an AoE, the overkill from **every** target is summed into one bank, and the whole bank is spent on the next hit.
  - It does not compound: banked damage spent on a hit never creates new overkill. A player answer says the bank
    "is applied first, before your attack".
  - Only direct attacks spend it, not DoTs or procs (a player answer).
  - `[U]` Whether the grade value is the share of the excess that gets banked.
- **Echo** (grades 0.03–0.12): purely a damage boost, or a heal boost on heals. It does **not** retrigger effects
  (blaze, bloom, ripple and the like). The dev: "u can probably just view it as 1.5x multiplier".
  - `[U]` Echo is therefore most likely a chance to deal ×1.5 (expected value ×(1 + 0.5·p)).
- **Smite, Shatter**: no answer yet.
- Unequipped talismans in the inventory cannot be changed during combat. This does not matter to the sim.

## Known open items (v1.20260927.0 test dump, 2026-11-12)

- Talismans are not modelled. The talisman belts
  (`small/medium/large_talisman_belt`) grant `talismanPower` and `talismanSlots`, and the engine does not model
  talismans (the cores and orbs build and reroll talisman modifiers). It is tracked as a `todo` test, and a guard test
  fails once they are modelled, so `UNMODELLED_ON_TEST` gets deleted then.
- The dump cross-checks in `dropCredit.test.mjs` and `guildBuffs.test.mjs` still read the **live**
  `milkyway_client_info.json`, not the test dump.
- The live and test dumps both report `gameVersion` `v1.20260927.0`, so the version string alone does not tell them apart.

## Dragon patch (test dump 2026-12-04): assumptions to confirm with the dev

Modelled on `test` only (`feat(test)` commits), from the patch notes. Every `[U]` is a guess to put to the dev.

**Tiers** (`unit.rs` `monster_pre_update`, `tier_exp_multiplier`; `shared/drops.js`)
- Stamina level multiplier `1 + 0.5T` (was `0.25T`). `[U]` Intelligence (hence MP) stays at `0.25T`; the notes name only Stamina.
- XP multiplier T0–T5 = 1 / 1.6 / 2.5 / 3.7 / 5.2 / 7 (patch notes, 2026-12-06 test). `[U]` The `+5T` base-XP bonus is unchanged.
- Common drop table tier factor `1 + 0.2T` (was `0.1T`); `dropRatePerDifficultyTier` is unchanged; the rare table still takes none `[U]`.
- Labyrinth and trial monsters spawn at tier 0, so none of this reaches them, as the notes say. Dungeon loot is chests, which are not modelled, so only stamina and XP reach dungeons.

**Opening cooldowns** (`unit.rs` `reset_cooldowns`, `lib.rs`)
- A monster's first use of each ability is at `U[0.3, 0.7)` × cooldown after spawn; specials (`isSpecialAbility`: the five auras, Insanity, Invincible, Promote, Revive) `U[0.1, 0.4)`. Haste shortens the cooldown first, as before.
- This now holds in the labyrinth and guild trials too, so the setting's `auto` is `random` everywhere (**confirmed by the dev, 2026-12-04**: no lab/normal difference any more). `half` now means the midpoint (0.5, specials 0.25) `[U]`.

**Overall Resistance** (`CombatDetails::overall_resistance`): `(armor + (water + nature + fire)/3) / 2`, on the post-buff totals `[U]`.

**Dragonbreath** (`utilities.rs` `process_attack`, `simulator.rs` cast scheduling, `trigger.rs`)
- Charged (`isCharged`): the 5 s `castDuration` is the charge. `[U]` Cast speed does not shorten it (the dragons have `totalCastSpeed` 0.135–0.18).
- A stun or silence of the caster interrupts the charge. `[U]` No MP is spent and no cooldown starts (MP and cooldown are paid at cast end, which never comes), so the dragon may start a new charge as soon as it can act.
- Hit chance: `(10 + caster Attack level)` against `(10 + target Defense level)` in the usual `^1.4` formula, with no style accuracy/evasion bonuses `[U]`.
- Damage: `baseDamageRatio` (4, +0.04/level) × `(10 + caster Attack level)` `[U: the notes say "damage uses the caster's Attack level"]`. No amplify, no penetration, crits on the caster's flat crit rate `[U]`. Thorns do not reflect it `[U]`; retaliation does (unchanged code path) `[U]`.
- Mitigation: the normal `100/(100+r)` with `r = target Overall Resistance + Dragonbreath Resistance` `[U]`. Dragon Scale Coffee's buff is **flat 300** Dragonbreath Resistance in the data, which only makes sense as a resistance number, not a ratio.
- Charging Status trigger: active while a charged cast is in progress (`charge_end >= now`). Dragon Scale Coffee trigger: an exact-buff condition on `/buff_uniques/dragon_scale_coffee`, like the other coffees.

**Provoke** (`simulator.rs` `apply_expose`)
- The caster gets `/buff_types/expose` (ratio 0.04, +0.0004/level, data `ratioBoostCap` 0.5, data duration 65 s = the Provoke buff's).
- Any enemy that attacks the caster loses `min(0.5, expose × caster OR / 100)` of its armor and of each resistance for **6 s**, re-applied by every further attack (**confirmed by Morgan, 2026-12-07**: the caster holds Expose for the data's 65 s; the attacker's debuff is 6 s, not in the data). `[U]` Applied on a hit or a miss, by auto-attacks and abilities alike; a ratio cut of the base value like every ratio buff; a re-application refreshes rather than stacks; several provoking tanks follow the usual same-`uniqueHrid` rule.
- The cap is hard-coded (`EXPOSE_CAP`, the data's 0.5).

**Shield Bash**: bonus damage `overallResistanceDamageRatio` (1, +0.01/level) × caster OR, in place of 0.7 × armor (data). The self buffs flagged `isPerDamageDealt` give `0.2 × damage this cast dealt` flat armor and each resistance for 10 s. `[U]` A miss (0 damage) gives a 0 buff that still refreshes the old one.

**Thorns and retaliation**: take the owner's amplify (thorns: of the reflected damage type; retaliation: physical) and can crit on the owner's flat crit rate and crit damage (`max × (1 + critDamage)`, `min = max`) `[U]`. **Shatter is not modelled**: it exists only on talismans, which are not modelled. Smite and the talisman Attack Speed fix likewise wait for talismans.

**Data vs notes discrepancies**
- Provoke expose `duration` 65 s in the data vs "6 seconds" in the notes: not a conflict. 65 s is the caster's Expose; 6 s is the attacker's debuff, re-applied on each attack (confirmed 2026-12-07).
- "Removed the Defense Experience bonus from bulwarks": the data removes it only from `griffin_bulwark(_refined)` and `spiked_bulwark`; the tiered bulwarks (cheese … holy) still carry `defenseExperience` 0.01–0.06.
- Combat zones' `baseTimeCost` dropped 15 s → 3 s in the data. **A test-server-only convenience (confirmed by Morgan, 2026-12-07); live stays 15 s.** The one exception to "game data wins"; the sim does not read it.
- Not in the notes (skilling): Processing Tea 15% → 12%, the processing personal buff 20% → 16%, and changed transmute tables (Ancient Log/Lumber, Eternal Milk/Cheese added).
