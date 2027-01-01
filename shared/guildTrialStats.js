// =============================================================================
// guildTrialStats: the aggregate of a trial's runs (rust/src/trial_stats.rs), synchronously.
//
// Kept for SCLIRoster, whose optimizer/src/csim.js imports this path and calls
// aggregateTrialResults(summaries, opts) without await. It can go once SCLIRoster
// takes the aggregate that runGuildTrialSimulation returns, or calls Rust itself.
// Await initWasm() (shared/wasm.js) first in a browser; in Node it is ready.
// =============================================================================

import { call } from './wasm.js';

export const aggregateTrialResults = (summaries, opts) => call('trial.aggregateTrialResults', { summaries, opts });
