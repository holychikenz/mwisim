// The builds of the gates and the bench (rust/crates/csim-tools/src/cases.rs, whose test holds them to the current game data), as player DTOs.

import { readFileSync } from 'node:fs';

export const BUILDS = JSON.parse(readFileSync(new URL('../../fixtures/golden/builds.json', import.meta.url), 'utf8'));

/** Build `name` with every skill at `level`, as the player in place `index` of a party. */
export function buildPlayer(name, level, index = 1) {
  const player = structuredClone(BUILDS[name]);
  for (const key of Object.keys(player)) if (key.endsWith('Level')) player[key] = level;
  player.hrid = `player${index}`;
  return player;
}
