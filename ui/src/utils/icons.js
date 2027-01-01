// Where an engine id's game icon lives under public/icons (rust/crates/csim-gen refresh-icons).
// Relative, so it resolves under any mount point (Pages, /test/, cow-server's /sim/).

const PREFIXES = [
  ['/items/', 'items/'],
  ['/abilities/', 'abilities/'],
  ['/monsters/', 'combat_monsters/'],
  ['/skills/', 'skills/'],
  ['/actions/combat/', 'actions/'],
  ['/house_rooms/', 'misc/house_'],
  ['/guild_combat/', 'combat_monsters/trial_'],
];

// The game ships no art for these (ui/tests/icons.test.mjs says when that changes).
export const NO_ICON = new Set(['/abilities/promote', '/abilities/dragonbreath', '/abilities/meteor_shower']);

/** The icon's URL, or null for anything that has none (players, "autoAttack", loadout names, ...). */
export function iconPath(hrid) {
  if (typeof hrid !== 'string' || NO_ICON.has(hrid)) return null;
  if (hrid === '/guild_combat/swarm') return 'icons/misc/trial_swarm.svg';
  const hit = PREFIXES.find(([prefix]) => hrid.startsWith(prefix));
  return hit ? `icons/${hit[1]}${hrid.slice(hit[0].length)}.svg` : null;
}
