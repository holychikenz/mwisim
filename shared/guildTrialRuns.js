// =============================================================================
// guildTrialRuns — the guild-trial iteration loop, one request to Rust per chunk,
// shared by the browser shard worker (ui/src/workers/simWorker.js start_guild_trial)
// and the headless API (api/lib/simulator.js runGuildTrialSimulation). Party buffs
// and each DTO's own extraBuffs travel separately in the request; the twin appends
// the DTO's after the party's, per member.
//
// Kept at this path for SCLIRoster: its optimizer/src/csim.js names the file, and
// its test/trial-request.test.js looks here for the text
// "twinTrialRequest({ players: playersData, partyBuffs". It can go once SCLIRoster
// runs its trials through Rust's `run` itself.
// =============================================================================

import { getTwinBackend, runTwin, twinTrialRequest } from './twinEngine.js';

/** Iterations per twin request: how often a backend without progress reports. */
export const TWIN_TRIAL_CHUNK = 32;

/**
 * Run `iterations` full trials and return one summary per iteration (rust/src/trial_stats.rs extract_trial_summary).
 *
 * @param {object} args
 * @param {object[]} args.players        player DTOs; each may carry its own
 *   `extraBuffs` (per-member shrines and seals), appended after `partyBuffs`
 * @param {object[]} args.partyBuffs     buffs every member gets (community, guild buildings)
 * @param {string} args.trialHrid
 * @param {number} [args.startTier]    left out, the twin starts at the bottom of the ladder
 * @param {number} [args.participantCount]  default players.length; drives monster scaling
 * @param {object} [args.trialOptions]
 * @param {number} args.iterations
 * @param {(done: number) => void} [args.onIteration]
 * @returns {Promise<object[]>}
 */
export async function runTrialIterations({
  players: playersData,
  partyBuffs,
  trialHrid,
  startTier,
  participantCount,
  trialOptions = {},
  iterations,
  onIteration,
}) {
  const summaries = [];
  const twin = getTwinBackend();
  // Batch requests of at most TWIN_TRIAL_CHUNK iterations. runTwin threads the seeded stream from one request into
  // the next, so the chunks draw exactly what one batch would. The twin's
  // progress counts completed iterations, so onIteration fires as each finishes (and
  // before a mid-chunk error).
  let done = 0;
  const fire = (n) => { for (; done < n; done++) onIteration?.(done + 1); }; // not `?.(++done)`: an absent callback skips its arguments
  for (let start = 0; start < iterations; start += TWIN_TRIAL_CHUNK) {
    const n = Math.min(TWIN_TRIAL_CHUNK, Math.ceil(iterations - start)); // ceil: a fractional count (10.5) runs 11, as the old loop did; the twin takes only integers
    // 'summary': the summaries only total the damage, so the per-value histogram is not kept.
    const chunk = await runTwin(twin, twinTrialRequest({ players: playersData, partyBuffs, trialHrid, startTier, participantCount, trialOptions, iterations: n, attackDetail: 'summary', reply: 'summaries' }), (k) => fire(start + k));
    // An engine built before `reply` existed ignores it, and its SimResults would be cached and averaged as runs that cleared nothing.
    if (!('maxTierCleared' in chunk[0])) throw new Error('the csim engine is older than its source: run ./build.sh rust wasm');
    fire(start + chunk.length); // backends without progress
    summaries.push(...chunk);
  }
  return summaries;
}
