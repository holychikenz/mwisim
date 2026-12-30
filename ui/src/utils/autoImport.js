// =============================================================================
// autoImport — brings the game snapshots into the character store without a click.
//
// Nobody is there to consent, so nothing changed here may be lost. Each record
// remembers a hash of every piece the game last delivered (`imported.pieces`: a
// level, a house room, an ability, a loadout …). A piece still equal to that
// follows the game; any other was edited (or deleted) here and is kept, and named
// in `imported.kept`. gameChanges lists them as they are made, for LoadoutManager to mark; takeGame gives them up.
// Framework-free (api/tests).
// =============================================================================
import { LEVEL_FIELDS, mergeImportedCharacter, upsertCharacter } from './characterStore.js';
import { characterToCharacter } from './characterToStore.js';
import { hashText } from './characterSnapshots.js';

const MAPS = ['houseRooms', 'achievements', 'abilityLevels', 'guildShrines', 'loadouts'];

const isObject = (v) => Boolean(v) && typeof v === 'object' && !Array.isArray(v);
/** Key order and empty slots (null or absent) are not edits: a sheet edit rewrites both. */
const canonical = (_key, v) => (isObject(v)
  ? Object.fromEntries(Object.entries(v).filter(([, x]) => x != null).sort(([a], [b]) => (a < b ? -1 : 1))) : v);
const hash = (v) => hashText(JSON.stringify(v, canonical));

/** The triggers a loadout remembers for the abilities it slots, or for the others: those a sheet edit leaves behind. */
const triggersOf = (loadout, slotted) => Object.fromEntries(Object.entries(loadout?.triggerMemory || {})
  .filter(([hrid]) => Boolean(loadout.abilities?.some((a) => a?.hrid === hrid)) === slotted));

/** { piece: hash } of what `character` carries: 'attackLevel', 'houseRooms:/house_rooms/…', 'loadouts:Tank'. */
export function piecesOf(character) {
  const pieces = {};
  for (const field of LEVEL_FIELDS) if (character[field] != null) pieces[field] = hash(character[field]);
  for (const map of MAPS) {
    for (const [key, value] of Object.entries(character[map] || {})) {
      pieces[`${map}:${key}`] = hash(map === 'loadouts' ? { ...value, triggerMemory: triggersOf(value, true) } : value);
    }
  }
  return pieces;
}

/** characterToCharacter's result, with the record of what the game delivered. */
export function gameCharacter(snapshot, gameData, name) {
  const result = characterToCharacter(snapshot, gameData, name);
  result.character.imported = { savedAt: snapshot.savedAt ?? 0, pieces: piecesOf(result.character), kept: [] };
  return result;
}

/** mergeImportedCharacter, leaving out every piece that was changed here and, from an `older` snapshot, every one already here. */
function mergeUntouched(store, incoming, gameData, older) {
  const all = mergeImportedCharacter(store, incoming);
  if (all.created) return all.store;
  const stored = store.characters[all.id];
  const [now, base, game] = [piecesOf(stored), stored.imported?.pieces || {}, incoming.imported.pieces];
  // Level 1 on an ability the game had not listed is the sheet's default for one tried early, not a typed level.
  const triedEarly = (piece) => piece.startsWith('abilityLevels:') && now[piece] === hash(1) && !(piece in base)
    && stored.imported?.kept?.includes(piece) === false;
  // Triggers set here on an ability that was then unslotted: an edit once the game slots it, unless they are only its defaults.
  const retriggered = (piece) => {
    const name = piece.startsWith('loadouts:') && piece.slice('loadouts:'.length);
    return Object.entries(name ? triggersOf(stored.loadouts[name], false) : {}).some(([hrid, triggers]) => {
      const slot = incoming.loadouts[name].abilities.find((a) => a?.hrid === hrid);
      return slot && ![slot.triggers, gameData?.abilities?.[hrid]?.defaultCombatTriggers || []].some((t) => hash(t) === hash(triggers));
    });
  };
  const edited = (piece) => (now[piece] !== base[piece] && !triedEarly(piece)) || retriggered(piece);
  const left = Object.keys(game).filter((piece) => now[piece] !== game[piece] && (edited(piece) || (older && piece in now)));
  const kept = left.filter(edited);

  const take = { ...incoming };
  if (older) take.game = stored.game; // its name may be from before a rename
  delete take.debuffOnLevelGap; // a setting made here: the import only carries a blank default
  for (const field of LEVEL_FIELDS) if (left.includes(field)) delete take[field];
  for (const map of MAPS) {
    if (!incoming[map]) continue;
    take[map] = { ...stored[map], ...Object.fromEntries(Object.entries(incoming[map]).filter(([key]) => !left.includes(`${map}:${key}`))) };
  }
  for (const [name, loadout] of Object.entries(take.loadouts)) {
    if (loadout !== stored.loadouts[name]) take.loadouts[name] = { ...loadout, triggerMemory: { ...triggersOf(stored.loadouts[name], false), ...loadout.triggerMemory } };
  }
  // A kept piece keeps its old hash, so undoing the edit makes it follow the game again.
  const pieces = { ...base, ...Object.fromEntries(Object.entries(game).filter(([piece]) => !left.includes(piece))) };
  // A present shrine map is the whole answer (characterToStore.js): one it no longer lists is gone, unless set here.
  for (const key of Object.keys(incoming.guildShrines && !older ? stored.guildShrines || {} : {})) {
    const piece = `guildShrines:${key}`;
    if (key in incoming.guildShrines || now[piece] !== base[piece]) continue;
    delete take.guildShrines[key];
    delete pieces[piece];
  }
  take.imported = { savedAt: older ? stored.imported.savedAt : incoming.imported.savedAt, pieces, kept };
  return mergeImportedCharacter(store, take).store;
}

/**
 * `store` with every snapshot that changed since its last import merged in; the same object when none did.
 * `known` holds the game ids that have had a record here: one without a record now was deleted, and stays so.
 */
export function autoImport(store, snapshots, gameData, known = []) {
  let next = store;
  for (const [gameId, snapshot] of Object.entries(snapshots)) {
    try {
      const record = Object.values(next.characters).find((c) => String(c?.game?.id) === gameId);
      // Not `===`: another tab may hold an older snapshot than the one the store already took.
      const older = record?.imported?.savedAt >= (snapshot.savedAt ?? 0);
      // No `kept` yet: only "Open in csim" has filed this character (mergeBridged), so an older snapshot fills in the rest.
      if (record ? older && record.imported.kept : known.includes(gameId)) continue;
      // Missing skills would read as level 1 throughout.
      if (!snapshot.characterSkills?.length) throw new Error('no skills in the snapshot');
      next = mergeUntouched(next, gameCharacter(snapshot, gameData, snapshot.character.name).character, gameData, older);
    } catch (e) {
      console.warn(`[csim-import] character ${gameId} not auto-imported:`, e);
    }
  }
  return next;
}

/** The character as its snapshot has it now, or null when there is none to read. */
export function gameVersion(snapshot, gameData) {
  try {
    return snapshot?.characterSkills?.length ? gameCharacter(snapshot, gameData, snapshot.character.name).character : null;
  } catch {
    return null; // malformed: autoImport has warned
  }
}

/** The pieces edited or deleted here that differ from `game` (gameVersion): what the auto-import holds back. */
export function gameChanges(character, game) {
  if (!character || !game) return [];
  const [now, base, theirs] = [piecesOf(character), character.imported?.pieces || {}, game.imported.pieces];
  return Object.keys(theirs).filter((piece) => now[piece] !== theirs[piece] && (now[piece] !== base[piece] || character.imported?.kept?.includes(piece)));
}

/** `store` with the game's version of `pieces`, which then follow the game again. Nothing else, and no slot, changes. */
export function takeGame(store, id, game, pieces) {
  const stored = store.characters[id];
  if (!stored) return store;
  const next = { ...stored, imported: { ...stored.imported, pieces: { ...stored.imported?.pieces } } };
  if (next.imported.kept) next.imported.kept = next.imported.kept.filter((piece) => !pieces.includes(piece));
  for (const piece of pieces) {
    const [map, key] = [piece.split(':', 1)[0], piece.slice(piece.indexOf(':') + 1)];
    if (map === piece) next[piece] = game[piece];
    else next[map] = { ...next[map], [key]: game[map][key] };
    next.imported.pieces[piece] = game.imported.pieces[piece];
  }
  return upsertCharacter(store, next);
}

/** 'loadouts:L-Tank' → 'L-Tank', 'houseRooms:/house_rooms/dairy_barn' → 'dairy barn', 'attackLevel' → 'attack level'. */
export function pieceLabel(piece) {
  if (piece.startsWith('loadouts:')) return piece.slice('loadouts:'.length);
  return piece.split('/').pop().replace(/_/g, ' ').replace(/Level$/, ' level');
}
