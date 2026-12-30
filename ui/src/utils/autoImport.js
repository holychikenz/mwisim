// =============================================================================
// autoImport — brings the game snapshots into the character store without a click.
//
// Nobody is there to consent, so nothing changed here may be lost. Each record
// remembers a hash of every piece the game last delivered (`imported.pieces`: a
// level, a house room, an ability, a loadout …). A piece still equal to that
// follows the game; any other was edited (or deleted) here and is kept, and named
// in `imported.kept` for CharacterImport to show. The Load button takes them all.
// Framework-free (api/tests).
// =============================================================================
import { LEVEL_FIELDS, mergeImportedCharacter } from './characterStore.js';
import { characterToCharacter } from './characterToStore.js';
import { hashText } from './characterSnapshots.js';

const MAPS = ['houseRooms', 'achievements', 'abilityLevels', 'guildShrines', 'loadouts'];

const isObject = (v) => Boolean(v) && typeof v === 'object' && !Array.isArray(v);
/** Key order and empty slots (null or absent) are not edits: a sheet edit rewrites both. */
const canonical = (_key, v) => (isObject(v)
  ? Object.fromEntries(Object.entries(v).filter(([, x]) => x != null).sort(([a], [b]) => (a < b ? -1 : 1))) : v);
const hash = (v) => hashText(JSON.stringify(v, canonical));

/** { piece: hash } of what `character` carries: 'attackLevel', 'houseRooms:/house_rooms/…', 'loadouts:Tank'. */
export function piecesOf(character) {
  const pieces = {};
  for (const field of LEVEL_FIELDS) if (character[field] != null) pieces[field] = hash(character[field]);
  for (const map of MAPS) {
    for (const [key, value] of Object.entries(character[map] || {})) pieces[`${map}:${key}`] = hash(value);
  }
  return pieces;
}

/** characterToCharacter's result, with the record of what the game delivered. */
export function gameCharacter(snapshot, gameData, name) {
  const result = characterToCharacter(snapshot, gameData, name);
  result.character.imported = { savedAt: snapshot.savedAt ?? 0, pieces: piecesOf(result.character), kept: [] };
  return result;
}

/** mergeImportedCharacter, leaving out every piece that was changed here. */
function mergeUntouched(store, incoming) {
  const all = mergeImportedCharacter(store, incoming);
  if (all.created) return all.store;
  const stored = store.characters[all.id];
  const [now, base, game] = [piecesOf(stored), stored.imported?.pieces || {}, incoming.imported.pieces];
  const kept = Object.keys(game).filter((piece) => now[piece] !== game[piece] && now[piece] !== base[piece]);

  const take = { ...incoming };
  delete take.debuffOnLevelGap; // a setting made here: the import only carries a blank default
  for (const field of LEVEL_FIELDS) if (kept.includes(field)) delete take[field];
  for (const map of MAPS) {
    if (!incoming[map]) continue;
    take[map] = { ...stored[map], ...Object.fromEntries(Object.entries(incoming[map]).filter(([key]) => !kept.includes(`${map}:${key}`))) };
  }
  // A kept piece keeps its old hash, so undoing the edit makes it follow the game again.
  const pieces = { ...base, ...Object.fromEntries(Object.entries(game).filter(([piece]) => !kept.includes(piece))) };
  // A present shrine map is the whole answer (characterToStore.js): one it no longer lists is gone, unless set here.
  for (const key of Object.keys(incoming.guildShrines ? stored.guildShrines || {} : {})) {
    const piece = `guildShrines:${key}`;
    if (key in incoming.guildShrines || now[piece] !== base[piece]) continue;
    delete take.guildShrines[key];
    delete pieces[piece];
  }
  take.imported = { ...incoming.imported, pieces, kept };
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
      if (record ? record.imported?.savedAt >= (snapshot.savedAt ?? 0) : known.includes(gameId)) continue;
      // Missing skills would read as level 1 throughout.
      if (!snapshot.characterSkills?.length) throw new Error('no skills in the snapshot');
      next = mergeUntouched(next, gameCharacter(snapshot, gameData, snapshot.character.name).character);
    } catch (e) {
      console.warn(`[csim-import] character ${gameId} not auto-imported:`, e);
    }
  }
  return next;
}

/** 'loadouts:L-Tank' → 'L-Tank', 'houseRooms:/house_rooms/dairy_barn' → 'dairy barn', 'attackLevel' → 'attack level'. */
export function pieceLabel(piece) {
  if (piece.startsWith('loadouts:')) return piece.slice('loadouts:'.length);
  return piece.split('/').pop().replace(/_/g, ' ').replace(/Level$/, ' level');
}
