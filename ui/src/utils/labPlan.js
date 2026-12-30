// =============================================================================
// labPlan — the page's half of the labyrinth tools (Full Run, Lab Builds): which
// loadout each room gets (the game's own assignment until one is picked here),
// what a skilling loadout is worth inside the maze, the request the tools take
// and the loadouts a build search writes back. Framework-free (api/tests).
// =============================================================================
import { DEFAULT_SUPPLIES, LAB_MONSTERS, LAB_SKILLS } from '../../../shared/labyrinth.js';
import { resolvePlayer } from './characterStore';
import { toPlayerDTO } from './playerDTO';

export const DEFAULT_LAB_PLAN = { mode: 'time', seconds: 120, percent: 70, twoKits: true, swapFloor: 10, attempts: 300, starts: 2 };
export const isLabPlan = (v) => !!v && Object.entries(DEFAULT_LAB_PLAN).every(([k, d]) => typeof v[k] === typeof d);
/** { [characterId]: { [roomHrid]: [loadout, loadout from the swap floor on] } }: picks made here, over the game's. */
export const isLabPicks = (v) => !!v && typeof v === 'object' && !Array.isArray(v)
  && Object.values(v).every((rooms) => !!rooms && typeof rooms === 'object' && Object.values(rooms).every(Array.isArray));

/** { [characterId]: { [skillHrid]: { [slot]: [itemHrid, level], or null for emptied } } }: skilling gear changed here, over the game's loadout. */
const isMap = (v) => !!v && typeof v === 'object' && !Array.isArray(v);
export const isLabGear = (v) => isMap(v) && Object.values(v).every((skills) => isMap(skills) && Object.values(skills).every((edits) => isMap(edits)
  && Object.values(edits).every((p) => p === null || (Array.isArray(p) && typeof p[0] === 'string' && Number.isFinite(p[1])))));

const pascal = (hrid) => hrid.split('/').pop().split('_').map((w) => w[0].toUpperCase() + w.slice(1)).join('');
const list = (v) => (Array.isArray(v) ? v : []);
const num = (v) => Number(v) || 0;

/** The game loadout (raw snapshot entry) the character assigned to a labyrinth room, or null. */
function assignedLoadout(snapshot, room) {
  const id = snapshot?.characterSetting?.[`labyrinthLoadout${pascal(room)}`];
  return id ? Object.values(snapshot.characterLoadoutMap || {}).find((l) => String(l?.id) === String(id)) ?? null : null;
}

/**
 * [loadout, loadout from the swap floor on] for a monster, by name: the game's assignment, and its "L-" / "L10-" pair
 * when the character keeps one (MWIX's labyrinth-loadout-guard naming). Nulls when the game says nothing.
 */
export function gameKits(snapshot, monster, loadouts) {
  const name = assignedLoadout(snapshot, monster)?.name;
  if (!name || !Object.hasOwn(loadouts || {}, name)) return [null, null];
  const base = name.replace(/^L(10)?-/, '');
  const pick = (want) => (base !== name && Object.hasOwn(loadouts, want) ? want : name);
  return [pick(`L-${base}`), pick(`L10-${base}`)];
}

/** Every monster's pair: the pick made here when its loadout still exists, else the game's. */
export function monsterKits(character, snapshot, picks) {
  const loadouts = character?.loadouts || {};
  return Object.fromEntries(LAB_MONSTERS.map((monster) => {
    const game = gameKits(snapshot, monster, loadouts);
    return [monster, [0, 1].map((i) => {
      const picked = picks?.[monster]?.[i];
      return picked && Object.hasOwn(loadouts, picked) ? picked : game[i];
    })];
  }));
}

/** What a skilling room can be done in: [{ id, name }], that skill's own loadouts first. */
export function skillLoadouts(snapshot, skill) {
  const own = (l) => l.actionTypeHrid === `/action_types/${skill.split('/').pop()}`;
  return Object.values(snapshot?.characterLoadoutMap || {}).filter((l) => l?.id != null && l.actionTypeHrid !== '/action_types/combat')
    .sort((a, b) => own(b) - own(a)).map((l) => ({ id: String(l.id), name: l.name || `loadout ${l.id}` }));
}
export function skillLoadoutId(snapshot, skill, picks) {
  const picked = picks?.[skill]?.[0];
  if (picked && skillLoadouts(snapshot, skill).some((l) => l.id === picked)) return picked;
  const game = assignedLoadout(snapshot, skill);
  return game ? String(game.id) : null;
}

const TWO_HAND = '/item_locations/two_hand';
const ONE_HANDS = ['/item_locations/main_hand', '/item_locations/off_hand'];
/**
 * slot → [itemHrid, level] once `loadout` is on: the rules of mwi-econ character_stats.rs resolve_loadout_items. The
 * best held copy (the saved level under useExactEnhancement); a slot it leaves empty keeps what the snapshot wears.
 */
function wornWith(snapshot, loadout) {
  const held = list(snapshot.characterItems).filter((i) => i?.itemHrid && (i.count === undefined || num(i.count) > 0));
  const worn = Object.fromEntries(held.filter((i) => i.itemLocationHrid && i.itemLocationHrid !== '/item_locations/inventory')
    .map((i) => [i.itemLocationHrid, [i.itemHrid, num(i.enhancementLevel)]]));
  const own = {};
  for (const [slot, ref] of Object.entries(loadout?.wearableMap || {})) {
    const [, , hrid, saved] = String(ref || '').split('::');
    const levels = held.filter((i) => i.itemHrid === hrid).map((i) => num(i.enhancementLevel))
      .filter((level) => !loadout.useExactEnhancement || level === num(saved));
    if (hrid && levels.length) own[slot] = [hrid, Math.max(...levels)];
  }
  if (own[TWO_HAND]) ONE_HANDS.forEach((slot) => delete worn[slot]);
  if (ONE_HANDS.some((slot) => own[slot])) delete worn[TWO_HAND];
  return { ...worn, ...own };
}

/** What a skilling room is done in: `loadoutId` as the game puts it on, then the changes made here (unowned gear included). */
export function skillGear(snapshot, loadoutId, edits = {}) {
  const gear = wornWith(snapshot, Object.values(snapshot.characterLoadoutMap || {}).find((l) => String(l?.id) === loadoutId));
  if (edits[TWO_HAND]) ONE_HANDS.forEach((slot) => delete gear[slot]);
  if (ONE_HANDS.some((slot) => edits[slot])) delete gear[TWO_HAND];
  return Object.fromEntries(Object.entries({ ...gear, ...edits }).filter(([, piece]) => piece));
}

/** `edits` with `piece` ([itemHrid, level], null: emptied) in `slot`. Set back to `game`'s own, the slot follows the game again. */
export function editGear(game, edits, slot, piece) {
  const next = { ...edits, [slot]: piece };
  if (piece && slot === TWO_HAND) ONE_HANDS.forEach((s) => delete next[s]);
  if (piece && ONE_HANDS.includes(slot)) delete next[TWO_HAND];
  if (String(piece ?? '') === String(game[slot] ?? '')) delete next[slot];
  return next;
}

const BUFF_MAPS = ['guild', 'house', 'community', 'mooPass', 'achievement'].map((m) => `${m}ActionTypeBuffsMap`);
const GATHERING = LAB_SKILLS.slice(0, 3);
/** The community buffs a skilling room feels, by the plan's key: the game's communityBuffTypeDetailMap (level 1, then per level). */
const COMMUNITY_MAP = 'communityActionTypeBuffsMap';
const COMMUNITY = {
  gathering: { typeHrid: '/buff_types/gathering', first: 0.2, per: 0.005, actions: LAB_SKILLS.slice(0, 3) },
  production: { typeHrid: '/buff_types/efficiency', first: 0.14, per: 0.003, actions: LAB_SKILLS.slice(3, 9) },
  enhancing: { typeHrid: '/buff_types/action_speed', first: 0.2, per: 0.005, actions: LAB_SKILLS.slice(9) },
  experience: { typeHrid: '/buff_types/wisdom', first: 0.2, per: 0.005, actions: [...LAB_SKILLS, '/skills/combat'] }
};
const actionType = (skill) => skill.replace('/skills/', '/action_types/');
/** Community buff levels, 0 for none: as set here (`plan.community`), else as of the snapshot. */
export function communityLevels(snapshot, plan) {
  return Object.fromEntries(Object.entries(COMMUNITY).map(([key, { typeHrid, first, per, actions }]) => {
    const flat = num(list(snapshot?.[COMMUNITY_MAP]?.[actionType(actions[0])]).find((b) => b?.typeHrid === typeHrid)?.flatBoost);
    return [key, plan?.community?.[key] ?? (flat ? Math.round((flat - first) / per) + 1 : 0)];
  }));
}
/** The snapshot with the community levels set here in place of the game's; the others are left as they are. */
function withCommunity(snapshot, plan) {
  const map = { ...snapshot?.[COMMUNITY_MAP] };
  for (const [key, level] of Object.entries(plan.community || {})) {
    const { typeHrid, first, per, actions } = COMMUNITY[key] || {};
    for (const action of (actions || []).map(actionType)) {
      map[action] = [...list(map[action]).filter((b) => b?.typeHrid !== typeHrid), ...(level > 0 ? [{ typeHrid, flatBoost: first + per * (level - 1) }] : [])];
    }
  }
  return snapshot && { ...snapshot, [COMMUNITY_MAP]: map };
}
/** The experience a character's standing buffs and the lab-shop upgrade add; personal scrolls do nothing in the maze. */
const standingXp = (snapshot, action) => num(snapshot.characterInfo?.labyrinthExperienceLevel) / 100
  + BUFF_MAPS.flatMap((map) => list(snapshot[map]?.[`/action_types/${action}`])).reduce((sum, b) => sum + (b?.typeHrid === '/buff_types/wisdom' ? num(b.flatBoost) : 0), 0);
/** The tea crate's experience is for skilling rooms only, the coffee crate's for combat. */
const crateXp = (crates, crateBuffs, kind) => crates.flatMap((c) => crateBuffs?.[c] || [])
  .reduce((sum, b) => sum + (b?.uniqueHrid === `/buff_uniques/labyrinth_crate_${kind}_xp` ? num(b.flatBoost) : 0), 0);
/**
 * A skill's totals inside the maze, as shared/labyrinth.js skillingRoom takes them, or null without its level: the
 * loadout's gear, the character's standing buffs, the crates and the lab-shop skilling upgrades. No tea: the game takes
 * it at the door. The model is cowstuff's labyrinth.rs (mods_from_items, build_run_config).
 */
export function skillStats(snapshot, skill, loadoutId, { crates, items, crateBuffs, multipliers, edits }) {
  const base = list(snapshot?.characterSkills).find((s) => s?.skillHrid === skill)?.level;
  if (!base) return null;
  const name = skill.split('/').pop();
  const loadout = Object.values(snapshot.characterLoadoutMap || {}).find((l) => String(l?.id) === loadoutId);
  const gathering = GATHERING.includes(skill);
  const upgrade = (key) => num(snapshot.characterInfo?.[`labyrinth${key}Level`]) / 100;
  const out = { name: `${loadout?.name ?? 'worn gear'}${Object.keys(edits || {}).length ? ' (edited)' : ''}`, level: num(base), efficiency: upgrade('SkillingEfficiency'), speed: upgrade('SkillActionSpeed'),
    success: upgrade('SkillingSuccess') / 2, double: upgrade('SkillingDoubleProgress') };
  let wisdom = standingXp(snapshot, name) + crateXp(crates, crateBuffs, 'skilling');

  for (const [hrid, level] of Object.values(skillGear(snapshot, loadoutId, edits))) {
    const gear = items?.[hrid]?.equipmentDetail;
    const stat = (key) => {
      const [flat, per] = [num(gear?.noncombatStats?.[key]), num(gear?.noncombatEnhancementBonuses?.[key])];
      return flat || per ? flat + per * (multipliers[Math.min(level, multipliers.length - 1)] ?? 0) : 0;
    };
    out.speed += stat(`${name}Speed`) + stat('skillingSpeed');
    out.efficiency += stat(`${name}Efficiency`) + (name === 'enhancing' ? 0 : stat('skillingEfficiency'));
    wisdom += stat('skillingExperience') + stat(`${name}Experience`); // one sum here, as captured; in combat a skill's own multiplies
    // shortcut: challenge success joins the success bracket, as cowstuff has it; unconfirmed by the game.
    out.success += stat(`${name}Success`) + stat(`${name}ChallengeSuccess`);
    out.double += stat('skillingChallengeDoubleProgress') + (gathering ? stat('gatheringQuantity') : 0);
  }
  const buffs = [...BUFF_MAPS.flatMap((map) => list(snapshot[map]?.[`/action_types/${name}`])), ...crates.flatMap((c) => crateBuffs[c] || [])];
  for (const b of buffs) {
    const amount = num(b?.flatBoost) + num(b?.ratioBoost);
    if (b?.typeHrid === `/buff_types/${name}_level`) out.level += amount;
    else if (b?.typeHrid === '/buff_types/efficiency') out.efficiency += amount;
    else if (b?.typeHrid === '/buff_types/action_speed') out.speed += amount;
    else if (b?.typeHrid === '/buff_types/success_rate') out.success += amount;
    else if (b?.typeHrid === '/buff_types/labyrinth_double_progress' || (gathering && b?.typeHrid === '/buff_types/gathering')) out.double += amount;
  }
  out.xp = 1 + wisdom; // what a room's experience is multiplied by
  return out;
}

/** The strip's crates and combat upgrades as the game has them, or null when the snapshot does not say. */
export function gameLabConfig(snapshot) {
  const [setting, info] = [snapshot?.characterSetting, snapshot?.characterInfo];
  if (!setting || !info) return null;
  return {
    crates: { tea: setting.labyrinthTeaCrateHrid || null, coffee: setting.labyrinthCoffeeCrateHrid || null, food: setting.labyrinthFoodCrateHrid || null },
    upgrades: Object.fromEntries(['combatDamage', 'attackSpeed', 'castSpeed', 'criticalRate']
      .map((key) => [key, num(info[`labyrinth${key[0].toUpperCase()}${key.slice(1)}Level`])]))
  };
}

/** Full Run's rush floor, torches and shrouds: as set here (`plan.supplies`), else the game's own setting and caps. */
export function labSupplies(snapshot, plan) {
  const [setting, info] = [snapshot?.characterSetting, snapshot?.characterInfo];
  const game = { rushFloor: setting?.labyrinthRushForExitFloor, torches: info?.labyrinthTorchCap, torch: setting?.labyrinthTorchHrid || undefined, shrouds: info?.labyrinthShroudCap };
  return Object.fromEntries(Object.keys(DEFAULT_SUPPLIES).map((key) => [key, plan?.supplies?.[key] ?? game[key] ?? DEFAULT_SUPPLIES[key]]));
}

/** Everything a run brings home, chests and boxes opened: { itemHrid: average count }. The totals are runDepth's, summed over floors. */
export function runDrops({ tokens, runes, chests, boxes, combatBoxes }, lootMap) {
  const drops = { '/items/labyrinth_token': tokens, '/items/purity_rune': runes };
  const opened = { labyrinth_refinement_chest: chests, purdoras_box_skilling: boxes - combatBoxes, purdoras_box_combat: combatBoxes };
  for (const [box, count] of Object.entries(opened)) {
    for (const d of list(lootMap[`/items/${box}`])) drops[d.itemHrid] = (drops[d.itemHrid] ?? 0) + (count * d.dropRate * (d.minCount + d.maxCount)) / 2;
  }
  return drops;
}

/** What both tools are sent. `buffsOf(player)` gives the shrine buffs a labyrinth fight keeps. */
export function labPayload({ character, snapshot: asOfGame, picks, gearEdits, plan, labConfig, extra, buffsOf, gameData }) {
  if (!character) return null;
  const snapshot = withCommunity(asOfGame, plan);
  const kits = Object.fromEntries(Object.entries(character.loadouts || {}).map(([name, loadout]) => {
    const player = resolvePlayer(character, loadout);
    return [name, { player: { ...toPlayerDTO(player, { hrid: 'player1' }), extraBuffs: buffsOf(player) }, triggerMemory: loadout.triggerMemory || {} }];
  }));
  const crates = Object.values(labConfig.crates || {}).filter(Boolean);
  return {
    kits, rooms: monsterKits(character, snapshot, picks), swapFloor: plan.twoKits ? plan.swapFloor : null,
    target: { mode: plan.mode, value: plan.mode === 'clear' ? plan.percent : plan.seconds },
    crates, upgrades: labConfig.upgrades, extra, attempts: plan.attempts, supplies: labSupplies(snapshot, plan),
    combatXpBonus: snapshot ? standingXp(snapshot, 'combat') + crateXp(crates, gameData.labCrates, 'combat') : undefined, // gear apart: each loadout has its own
    skills: Object.fromEntries(LAB_SKILLS.map((skill) => [skill, snapshot
      ? skillStats(snapshot, skill, skillLoadoutId(snapshot, skill, picks), { crates, items: gameData.items, crateBuffs: gameData.labCrates, multipliers: gameData.enhancementMultipliers, edits: gearEdits?.[skill] })
      : null]))
  };
}

/** The name a build is saved under; saving again replaces it. */
export const buildName = (row, monsterName, swapFloor) => `Lab ${monsterName}${row.depth ? ` F${swapFloor}+` : ''}`;

/** A build (engine shape, api/lib/labSearch.js bestBuild) as a stored loadout. */
export function buildLoadout({ equipment, abilities, talismans }) {
  const slots = [0, 1, 2, 3, 4].map((i) => (abilities?.[i]?.hrid ? { hrid: abilities[i].hrid, triggers: abilities[i].triggers || [] } : null));
  return {
    equipment: Object.fromEntries(Object.entries(equipment || {}).filter(([, p]) => p?.hrid)
      .map(([slot, p]) => [slot, { itemHrid: p.hrid, enhancementLevel: p.enhancementLevel ?? 0 }])),
    abilities: slots, triggerMemory: Object.fromEntries(slots.filter(Boolean).map((a) => [a.hrid, a.triggers])), talismans: talismans || []
  };
}
