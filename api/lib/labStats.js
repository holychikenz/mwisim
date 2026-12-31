// The simulator's stats for a labyrinth's monster and player, for lab-parity.mjs to compare with the live game: rust/src/lab_stats.rs.
import { call } from '../../shared/wasm.js';
import '../../ui/src/workers/optimizerData.js'; // hands Rust the game data

export const computeLabMonsterStats = (monsterHrid, roomLevel) => call('labStats.computeLabMonsterStats', { monsterHrid, roomLevel });
export const computeLabPlayerStats = (dto, options) => call('labStats.computeLabPlayerStats', { dto, options });
