// =============================================================================
// guildTrialStats: rust/src/trial_stats.rs, one synchronous call per function.
//
// Kept for SCLIRoster, whose optimizer/src/csim.js imports this path and calls
// aggregateTrialResults(summaries, opts) without await. It can go once SCLIRoster
// takes the aggregate that runGuildTrialSimulation returns, or calls Rust itself.
// Await initWasm() (shared/wasm.js) first in a browser; in Node it is ready.
// =============================================================================

import { call } from './wasm.js';

export const sumDamageToEnemies = (attacks, sourceHrid, playerHridSet) => call('trial.sumDamageToEnemies', { attacks, sourceHrid, playerHridSet: [...playerHridSet] });
export const sumHealingDone = (healingDone, healerHrid) => call('trial.sumHealingDone', { healingDone, healerHrid });
export const extractTrialSummary = (simResult) => call('trial.extractTrialSummary', { simResult });
export const computeTrialRewards = (tiersCleared, options) => call('trial.computeTrialRewards', { tiersCleared, options });
export const aggregateTrialResults = (summaries, opts) => call('trial.aggregateTrialResults', { summaries, opts });
