// =============================================================================
// mwixBridge — receives "Open in csim" payloads from the MWIX userscript.
//
// The in-game launcher (tampermonkey/src/kernel/sim-launch.js) opens this UI
// with `#mwiLabBridge=<encoded>` in the URL. The encoding is
// `json:` + encodeURIComponent(JSON.stringify(payload)), or `gz:` +
// base64url(gzip(JSON)) — rosterBridge.js's format, which cow-server's
// csim links and the Share link button send, because a five-member party is
// ~80 kB as `json:` (past Firefox's ~65 kB URL ceiling) and ~4x less gzipped.
// The decoder also accepts the legacy plain encodeURIComponent(JSON) form.
// (`lz:` payloads are not supported here — see the comment in sim-launch.js.)
//
// Payload shape:
//   {
//     importSet,            // same schema as ImportExport's solo format
//     mwixContext?: {
//       labUpgrades?: { combatDamage, attackSpeed, castSpeed, criticalRate },
//       maze?: { enabled },
//       guildShrines?: { [guildBuffHrid]: level }   // the character's shrine
//                                                  // levels, e.g.
//                                                  // "/guild_buffs/force_combat": 4
//     },
//     source, version, monsterHrid, loadout?: { name, ... }
//   }
//
// A roster, as opposed to one character, comes through a different door:
// utils/rosterBridge.js, at `#rosterBridge=`.
//
// A PARTY rides the same door: MWIX's "Sim Party" button adds
//   party: [{ name, characterId, role, loadout, importSet, mwixContext }, …]
// in the game's slot order, every importSet carrying the party's zone and
// `difficultyTier`. The top-level importSet is the first member's, so an older
// csim still imports P1. See partyFromBridgePayload below.
// =============================================================================

import { exportFormatToPlayer, playerToExportFormat } from './importSet.js';
import { shrineLevelsFrom } from './characterToStore.js';
import { makeCharacterId, mergeImportedCharacter, splitPlayer } from './characterStore.js';
import { decodeRosterLinkValue } from './rosterBridge.js';
import { piecesOf } from './autoImport.js';

const PARAM = 'mwiLabBridge';

/** The public csim, where a shared party link opens for someone else. */
export const SHARE_URL = 'https://holychikenz.github.io/mwisim/';
const SNAPSHOT_GRACE_MS = 10_000;
const SHARE_SOURCE = 'csim share link';
const MWIX_SOURCE = 'mwix-sim-launch';
const MWIX_PARTY_SOURCE = 'mwix-party-sim-launch';
const COW_SOURCE = 'cow-server simulate_zone';

function getRawHashValue() {
  // Parse the hash manually rather than via URLSearchParams: the latter
  // treats `+` as a space, which would corrupt legacy payloads.
  const raw = String(window.location.hash || '').replace(/^#/, '');
  if (!raw) return null;
  const re = new RegExp('(?:^|&)' + PARAM + '=([^&]*)');
  const m = raw.match(re);
  return m ? m[1] : null;
}

async function decodePayload(value) {
  if (!value) return null;
  if (value.startsWith('gz:')) {
    try {
      return await decodeRosterLinkValue(value); // the same gz: format, so the same decoder
    } catch (err) {
      console.error('[mwix-bridge] gz: decode failed', err);
      return null;
    }
  }
  if (value.startsWith('json:')) {
    try {
      return JSON.parse(decodeURIComponent(value.slice(5)));
    } catch (err) {
      console.error('[mwix-bridge] json: decode failed', err);
      return null;
    }
  }
  if (value.startsWith('lz:')) {
    console.error('[mwix-bridge] lz: payloads are not supported by the React UI — use json: encoding');
    return null;
  }
  // Legacy plain encoding: encodeURIComponent(JSON).
  try {
    return JSON.parse(decodeURIComponent(value));
  } catch (err) {
    console.error('[mwix-bridge] legacy decode failed', err);
    return null;
  }
}

/** Read and decode the MWIX payload from the current URL hash: a Promise of it, or of null. */
export async function readMwixBridgePayload() {
  try {
    return await decodePayload(getRawHashValue());
  } catch (err) {
    console.error('[mwix-bridge] readMwixBridgePayload threw:', err);
    return null;
  }
}

/** Remove the bridge parameter from the URL without reloading. */
export function clearMwixBridgeHash() {
  try {
    const url = new URL(window.location.href);
    const raw = String(url.hash || '').replace(/^#/, '');
    if (!raw) return;
    const params = new URLSearchParams(raw);
    params.delete(PARAM);
    const tail = params.toString();
    url.hash = tail ? '#' + tail : '';
    history.replaceState(null, '', url.toString());
  } catch {
    /* noop */
  }
}

/**
 * The csim character an MWIX import lands on. Keyed by the game's characterId
 * when the payload carries a numeric one — players rename, and two alts can
 * share a loadout name, but the id is permanent (farm CLAUDE.md). Without one,
 * the old name key, so characters stored by earlier imports still match.
 */
export function mwixStoreId(gameCharacterId, fallbackName) {
  const id = Number(gameCharacterId);
  const numeric = gameCharacterId != null && gameCharacterId !== '' && Number.isInteger(id) && id > 0;
  return makeCharacterId(numeric ? `mwix ${id}` : `mwix ${fallbackName}`);
}

/**
 * File a bridged loadout on the character it belongs to, patching only what the
 * payload carries. The record with the same game characterId wins (a full
 * character import, with its inventory and other loadouts), else an earlier
 * bridge's `mwix …` record, else mergeImportedCharacter's own name match.
 * MWIX never sends personal buffs, the level-gap setting or unslotted ability
 * levels, so the stored ones stand rather than the import's blank defaults.
 *
 * @param {object} b { gameId, name, legacyName (mwixStoreId's old fallback), loadoutName, player, importSet,
 *   source (the payload's) }
 * @returns mergeImportedCharacter's { store, id, … }
 */
export function mergeBridged(store, { gameId, name, legacyName, loadoutName, player, importSet, source }) {
  const chars = store?.characters || {};
  const { character, loadout } = splitPlayer(player);
  // exportFormatToPlayer always says debuffOnLevelGap 0, so it is not the payload's to say.
  const { personalBuffs, ...carried } = character;
  delete carried.debuffOnLevelGap;
  const legacy = mwixStoreId(gameId, legacyName);
  const known = legacy !== mwixStoreId(null, legacyName); // the payload has a usable game id
  const matched = known && Object.values(chars).find(c => c?.game?.id != null && String(c.game.id) === String(gameId));
  // No game id: the old `mwix <name>` key, so two id-less imports never land on a real character by name.
  const landing = matched ? matched.id : (chars[legacy] || !known ? legacy : undefined);
  const incoming = {
    ...carried,
    name,
    abilityLevels: { ...chars[landing]?.abilityLevels, ...carried.abilityLevels },
    loadouts: { [loadoutName]: loadout }
  };
  if (importSet && Object.hasOwn(importSet, 'personalBuffs')) incoming.personalBuffs = personalBuffs;
  if (known) incoming.game = { id: Number(gameId), name };
  // The game's values, so the auto-import must not take them for edits made here. Any other link's may be edits.
  if (known && [MWIX_SOURCE, MWIX_PARTY_SOURCE, COW_SOURCE].includes(source)) {
    const imported = chars[landing]?.imported;
    // Maps this import replaces whole: what it left out was not deleted here.
    const old = Object.entries(imported?.pieces || {}).filter(([piece]) => !/^(houseRooms|achievements|guildShrines):/.test(piece));
    // MWIX sends the character as it is now; the snapshot the userscript answers this page load with is from the last game load.
    // Not so cow-server's, which may be old or estimated, nor a party's other members, sent from captures of any age: with no
    // import yet to compare with, a snapshot wins over those.
    const current = source === MWIX_SOURCE || (source === MWIX_PARTY_SOURCE && imported?.savedAt != null);
    incoming.imported = { ...imported, ...(current && { savedAt: Date.now() + SNAPSHOT_GRACE_MS }), pieces: { ...Object.fromEntries(old), ...piecesOf({ ...carried, loadouts: incoming.loadouts }) } };
  }
  return mergeImportedCharacter(store, incoming, { id: landing });
}

/**
 * The party carried by a "Sim Party" payload, as flat players for slots 1..5,
 * or null when the payload is a single loadout. Each entry:
 *   { slot, characterId (the game's, or null), name, loadoutName, player }
 * where `player` already carries its own `guildShrines` — shrines are a
 * per-member purchase, so one member's must never stand in for another's.
 */
export function partyFromBridgePayload(payload) {
  const members = Array.isArray(payload?.party) ? payload.party.slice(0, 5) : [];
  if (!members.length) return null;
  return members.map((m, i) => {
    const player = exportFormatToPlayer(m.importSet || {}, i + 1);
    // {} when absent: a party member's missing shrines mean none, not someone else's.
    player.guildShrines = shrineLevelsFrom(m.mwixContext?.guildShrines) ?? {};
    return {
      slot: i + 1,
      characterId: m.characterId ?? null,
      name: String(m.name || `MWIX party ${i + 1}`),
      loadoutName: String(m.loadout?.name || 'bridge'),
      player
    };
  });
}

/**
 * A link that opens `members` as a party, through the same "Sim Party" door
 * MWIX and cow-server's simulate_zone use (partyFromBridgePayload above), so
 * the reader gets every member in its slot with its own shrines.
 *
 * @param {string} base  the page to open, e.g. SHARE_URL
 * @param {Array<{name, characterId, loadoutName, player}>} members  in slot order
 * @param {{zone, difficultyTier, duration}} where
 */
export async function partyBridgeLink(base, members, { zone, difficultyTier, duration }) {
  const party = members.map(m => ({
    name: m.name,
    characterId: m.characterId ?? null,
    loadout: { name: m.loadoutName },
    importSet: playerToExportFormat(m.player, zone, difficultyTier, duration),
    mwixContext: { guildShrines: m.player.guildShrines || {} }
  }));
  const payload = { source: SHARE_SOURCE, version: 1, importSet: party[0]?.importSet, party };
  return `${base}#${PARAM}=${await gzValue(JSON.stringify(payload))}`;
}

/** `gz:` + base64url(gzip(text)): the encoder for rosterBridge.js's decodeRosterLinkValue. */
async function gzValue(text) {
  const stream = new Blob([text]).stream().pipeThrough(new CompressionStream('gzip'));
  const bytes = new Uint8Array(await new Response(stream).arrayBuffer());
  let bin = '';
  for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return 'gz:' + btoa(bin).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}
