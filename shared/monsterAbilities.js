// Abilities only monsters cast: the game sells no ability book for them (a test
// keeps this list equal to that rule).
const MONSTER_ONLY = new Set(['/abilities/promote', '/abilities/dragonbreath', '/abilities/meteor_shower']);
export const isPlayerAbility = (hrid) => !MONSTER_ONLY.has(hrid);
