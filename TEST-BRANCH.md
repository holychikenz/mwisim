# The `test` branch

This branch is csim running on the **test server's** game data. It is `main` plus:

- `tools/refreshData.mjs`: `DEFAULT_DUMP` is `cowstuff/milkyway_client_info_test.json`.
- `src/combatsimulator/data/*.json`, refreshed from that dump, along with whatever `./build.sh gen` writes from it
  (`rust/src/generated.rs`) and any re-recorded `fixtures/{sim,eval,twin}`.
- Gates set aside here only:
  - the two Rust `item_values` market goldens (`#[ignore]`). They are frozen live-data responses of the retired Flask app,
    so they cannot be re-recorded.
  - `lab:check` in CI, on pushes to `test` and PRs into it (`github.ref`/`github.base_ref`). It compares against live game captures.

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
git checkout --theirs -- src/combatsimulator/data rust/src/generated.rs
#   tools/refreshData.mjs: keep the test-dump DEFAULT_DUMP, by hand

# every time:
node tools/refreshData.mjs | tee /dev/stderr | grep -q '^source .*_test\.json$' || { echo 'NOT the test dump'; false; }
./build.sh gen
git add tools/refreshData.mjs src/combatsimulator/data rust/src/generated.rs fixtures
./build.sh rust check ui                # check includes twin-quick
# eval/sim red: read the case first. Re-record (cd api && npm run eval:record / sim:record / twin:freeze)
# only when the game data caused it, and commit the re-record separately from data and code.
```

`refreshData` parses the current files, so it cannot run over conflict markers. That is why the checkout comes first.
The `grep` asserts the source dump is the test dump: its name is the only thing that shows the server,
because `gameVersion` is the same on both.
A merge commit that resolves conflicts carries data and generated changes together. That is unavoidable; keep every
other commit to a single kind.
Keep three kinds of commit apart: data, generated code, and tests/fixtures.

## Talismans (modelled 2026-12-13)

- **Input**: `PlayerDto.talismans`, `[{modifiers: [{hrid, grade}]}]` in belt-slot order. The UI importer fills it from a
  combat loadout's `talismanIdMap` (slot → `characterTalismans` id, 0 = empty); combat talismans only.
- **Lines** (`player.rs` `add_talisman_lines`): each line adds `gradeValues[grade-1] × (1 + talismanPower)` to every stat in
  its `keys` (12-04 capture). `talismanPower` and `talismanSlots` come from the worn belt, enhancement included; talismans
  past the slot count are ignored. Every key is an equipment stat (`damageTaken` and the six specials were added).
- **Specials**. Game tooltip text is from the test client bundle, and the rules are from the dev's list of
  sim-vs-server differences, **2026-12-12** (it supersedes the 2026-11-18 Discord answers, including the "×1.5" reading
  of Echo):
  - **Smite** (`utilities.rs`): damage × `1 + smite × min(1, target maxHP / 10 000)`. It also applies to thorns and
    retaliation, based on the attacker's max HP.
  - **Shatter**: a crit adds `shatter` to armor and resistance penetration for that hit.
  - **Consistency**: auto attacks only: min = max(normal min, consistency × max).
  - **Overkill**: on a kill, `floor(overkill × excess)` is stored `[U: whole points]`, then added after mitigation (true
    damage) to the next successful hit. On an ability only the cast's first target can spend it; on auto attacks every
    hit can. A new kill overwrites the store `[U]`.
  - **Echo** (`simulator.rs`): one roll per cast. On success, each damage hit is repeated at half damage, with its own
    hit and crit rolls; the armor/OR damage part is halved too. The repeat carries no DoT, no stun/blind/silence, no
    buffs and no pierce, spends no Overkill, and does not feed `isPerDamageDealt` buffs. Each heal is repeated at half
    strength `[U: floor of half a fresh roll]`.
  - **Fortify**: every enemy attack on the unit, hit or miss, adds a stack of `fortify` × armor and each resistance for
    5 s. There are at most 3 stacks, and a fourth refreshes the oldest `[U]`; it is a ratio of the base value, like
    other ratio buffs `[U]`.
- A talisman-free run is bit-identical to before: no new RNG draws, and every multiplier is exactly 1. Only labyrinth
  results changed hash, because they serialise every stat by name.
- Unequipped talismans in the inventory cannot be changed during combat. This does not matter to the sim.

## Known open items (v1.20260927.0 test dump, 2026-11-12)

- The "talisman Attack Speed fix" in the patch notes is unidentified: no data change explains it.
- The dump cross-checks in `dropCredit.test.mjs` and `guildBuffs.test.mjs` still read the **live**
  `milkyway_client_info.json`, not the test dump.
- The live and test dumps both report `gameVersion` `v1.20260927.0`, so the version string alone does not tell them apart.

## Dragon patch (test dump 2026-12-04): assumptions to confirm with the dev

Modelled on `test` only (`feat(test)` commits), from the patch notes. Every `[U]` is a guess to put to the dev.

**Tiers** (`unit.rs` `monster_pre_update`, `tier_exp_multiplier`; `shared/drops.js`)
- Stamina level multiplier `1 + 0.5T` (was `0.25T`). `[U]` Intelligence (hence MP) stays at `0.25T`; the notes name only Stamina.
- XP multiplier T0–T5 = 1 / 1.6 / 2.5 / 3.7 / 5.2 / 7 (patch notes, 2026-12-06 test). `[U]` The `+5T` base-XP bonus is unchanged.
- Common drop table tier factor `1 + 0.2T` (was `0.1T`; **confirmed by the dev, 2026-12-12**); `dropRatePerDifficultyTier` is unchanged; the rare table still takes none `[U]`.
- Labyrinth and trial monsters spawn at tier 0, so none of this reaches them, as the notes say. Dungeon loot is chests, which are not modelled, so only stamina and XP reach dungeons.

**Opening cooldowns** (`unit.rs` `reset_cooldowns`, `lib.rs`)
- A monster's first use of each ability is at `U[0.3, 0.7)` × cooldown after spawn; specials (`isSpecialAbility`: the five auras, Insanity, Invincible, Promote, Revive) `U[0.1, 0.4)` (**confirmed by the dev, 2026-12-12**: 10–40% is the time left before the first cast). Haste shortens the cooldown first, as before. Players have no opening cooldown: their abilities are ready at fight start (confirmed 2026-12-12).
- This now holds in the labyrinth and guild trials too, so the setting's `auto` is `random` everywhere (**confirmed by the dev, 2026-12-04**: no lab/normal difference any more). `half` now means the midpoint (0.5, specials 0.25) `[U]`.

**Overall Resistance** (`CombatDetails::overall_resistance`): `(armor + (water + nature + fire)/3) / 2`, on the post-buff totals `[U]`.

**Dragonbreath** (`utilities.rs` `process_attack`, `simulator.rs` cast scheduling, `trigger.rs`)
- Charged (`isCharged`): the 5 s `castDuration` is the charge. `[U]` Cast speed does not shorten it (the dragons have `totalCastSpeed` 0.135–0.18).
- The cooldown starts when the charge starts (**dev, 2026-12-12**), so the breath cycle is about 20 s, not cast + cooldown. A stun or silence of the caster interrupts the charge and that breath is lost: its cooldown is already running. `[U]` No MP is spent on an interrupted charge (MP is still paid at cast end).
- Hit chance: `(10 + caster Attack level)` against `(10 + target Defense level)` in the usual `^1.4` formula, with no style accuracy/evasion bonuses `[U]`.
- Damage: `baseDamageRatio` (4, +0.04/level) × `(10 + caster Attack level)` `[U: the notes say "damage uses the caster's Attack level"]`. No amplify, no penetration, crits on the caster's flat crit rate `[U]`. Thorns do not reflect it `[U]`; retaliation does (unchanged code path) `[U]`.
- Mitigation: the normal `100/(100+r)` with `r = target Overall Resistance + Dragonbreath Resistance` `[U]`. Dragon Scale Coffee's buff is **flat 300** Dragonbreath Resistance in the data, which only makes sense as a resistance number, not a ratio.
- Charging Status trigger: active while a charged cast is in progress (`charge_end >= now`). Dragon Scale Coffee trigger: an exact-buff condition on `/buff_uniques/dragon_scale_coffee`, like the other coffees.

**Provoke** (`simulator.rs` `apply_expose`)
- The caster gets `/buff_types/expose` (ratio 0.04, +0.0004/level, data `ratioBoostCap` 0.5, data duration 65 s = the Provoke buff's).
- Any enemy that attacks the caster loses `min(0.5, expose × caster OR / 100)` of its armor and of each resistance for **6 s**, re-applied by every further attack (**confirmed by Morgan, 2026-12-07**: the caster holds Expose for the data's 65 s; the attacker's debuff is 6 s, not in the data). Applied on a hit or a miss, by auto-attacks and abilities alike (**confirmed by the dev, 2026-12-12**, as is the `/ 100`). `[U]` A ratio cut of the base value like every ratio buff; a re-application refreshes rather than stacks; several provoking tanks follow the usual same-`uniqueHrid` rule.
- The cap is hard-coded (`EXPOSE_CAP`, the data's 0.5).

**Shield Bash**: bonus damage `overallResistanceDamageRatio` (1, +0.01/level) × caster OR, in place of 0.7 × armor (data). The self buffs flagged `isPerDamageDealt` give `0.2 × damage of the main hit` flat armor and each resistance for 10 s; a hit that dealt 0 gives no buff and refreshes nothing (**dev, 2026-12-12**; the Echo hit does not count).

**Thorns and retaliation**: take the owner's amplify (thorns: of the reflected damage type; retaliation: physical) and can crit on the owner's flat crit rate and crit damage (`max × (1 + critDamage)`, `min = max`) `[U]`. Talisman Smite multiplies them; see Talismans.

**Mayhem, Pierce, Parry** (patch notes, 2026-12-22 test; `utilities.rs`, `simulator.rs`). The values are constants in the code: the 2026-12-22 dump has no stat for them.
- Mayhem: an auto attack on the last alive enemy in line, or on the only one, rolls ×1.05. It applies whenever the attacker has Mayhem, not only when Mayhem procs `[U]`, and multiplies separately from Auto Attack Damage `[U]`.
- Pierce: the same auto attack gets +0.10 armor penetration, added to the unit's own `[U]`; physical damage only. It needs no Pierce proc `[U]`.
- Parry: each parry, hit or miss `[U]`, heals the lowest-HP% unit on the parrier's side, the parrier included `[U]`, for a flat 100 HP that Healing Amplify does not raise `[U]`. The counterattack itself gets no Mayhem or Pierce bonus `[U]`.

**Data vs notes discrepancies**
- Provoke expose `duration` 65 s in the data vs "6 seconds" in the notes: not a conflict. 65 s is the caster's Expose; 6 s is the attacker's debuff, re-applied on each attack (confirmed 2026-12-07).
- "Removed the Defense Experience bonus from bulwarks": the data removes it only from `griffin_bulwark(_refined)` and `spiked_bulwark`; the tiered bulwarks (cheese … holy) still carry `defenseExperience` 0.01–0.06.
- Combat zones' `baseTimeCost` dropped 15 s → 3 s in the data. **A test-server-only convenience (confirmed by Morgan, 2026-12-07); live stays 15 s.** The one exception to "game data wins"; the sim does not read it.
- Not in the notes (skilling): Processing Tea 15% → 12%, the processing personal buff 20% → 16%, and changed transmute tables (Ancient Log/Lumber, Eternal Milk/Cheese added).

## Constellation patch (test dump 2026-12-13)

Mostly data: the Constellation Temple dungeon (50 waves, T0–T2, a 5-player party), its six bosses, the new gear, the
belt renames, bows at 3 s, the dragon and Mimic changes, and the cheese-tier bulwarks losing `defenseExperience`.
Engine:
- **Finisher** (`utilities.rs` `process_attack`, Taurus Slasher `finisher` 0.3): the damage roll × `(1 + finisher)`
  when the target is below 50% HP before the hit. `[U]` It applies to abilities as well as auto attacks, and exactly
  50% does not count.
- **Meteor Shower** (Orion): charged like Dragonbreath (`isCharged`), but an ordinary ranged physical hit on all
  enemies, so it needs no new code.

## The dev's list of sim-vs-server differences (2026-12-12)

The game developer sent this list; it overrides any `[U]` above and in `../CLAUDE.md`. Paraphrased, with what this
branch did. **main** marks a generic engine bug: the `fix(engine)` commit should be cherry-picked onto `main`.

1. Charged abilities: the cooldown starts with the charge; an interrupted charge loses that breath. Done (test only).
2. Specials' opening cooldown: 10–40% of the cooldown left before the first cast; the 30–70% rule is right. Already so. Monsters only; players start ready.
3. Provoke expose: `min(0.5, ratio × OR / 100)`, on every attack against the provoked unit, hit or miss. Already so.
4. Shield Bash: buff = 20% of the main hit's damage; none at 0 damage. Done (test only).
5. Consistency: auto attacks only. Done (test only; see Talismans).
6. Fortify: stacks on every enemy attack, hit or miss. Done (test only; see Talismans).
7. Threat = `(100 + gear) × (1 + ratio) + flat`; the base 100 was lost under Taunt/Provoke. Done (main).
8. Drop tier factor `1 + 0.2T`. Already so (`shared/drops.js`).
9. Promote: the new piece replaces the pawn with the same HP% and MP% and fresh cooldowns. The replacement and reset
   were already in; HP%/MP% done (main). `[U]` Rounding: up, so a living pawn never gives a dead piece.
10. A player's 0-cooldown abilities (Fireball, Water Strike, Entangle) go last; monsters keep their order. Done (main).
11. Fury is an ordinary accuracy/damage ratio: it adds to Precision, Insanity, Crippling Slash, weaken, enrage. Done (main).
12. Blaze: no Ability Damage bonus, no parry check. Done (main).
13. Parry: every alive unit with parry rolls in order, at most 5 rolls; the first success parries. The counterattack
    is an auto attack but adds no curse/fury/weaken/fortify stacks. Done outside guild trials (main); the trial
    path (each struck target rolls its own parry, 5 per attack) is unchanged.
14. Task damage applies only against the player's current task monsters. The sim has no current task, so it stays
    off (`TASK_DAMAGE_APPLIES = false`): no task, no bonus.
15. Ability buffs are kept per caster and the strongest active one is used. Already so (`buff_instances`). New: an
    exact-buff trigger ("is inactive") treats a buff weaker than what the cast would give as absent. Done (main).
16. Echo: second hit at 50%, own rolls, no DoT/CC/buffs/pierce, armor/OR part halved; heals heal twice. Recorded above.
17. Overkill: abilities spend it on the cast's first target only; auto attacks on every hit; it adds to the hit. Recorded above.
18. Curse/weaken: `new = max(existing, min(existing + perHit, 5 × perHit))`. Done (main).
19. Respawning in a zone keeps buffs. Done (main); dungeon refills unchanged.
20. Revive heals its maximum, no roll. Done (main).
21. Smite also applies to thorns and retaliation, from the attacker's max HP. Recorded above.
22. Attack interval minimum 0.5 s. Done (main).
