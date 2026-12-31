// =============================================================================
// twinEngine — the backend registry for the Rust combat engine (the twin,
// rust/), and the JSON boundary to it. Isomorphic: Node and the browser
// worker both import it; the backend (native child process or wasm) is
// registered by the caller.
//
// It stays JavaScript because it is about a JavaScript global: SCLIRoster seeds
// Math.random before it calls csim (api/lib/triggerSearch/rng.js) and expects the
// engine to draw from that stream. It can go once SCLIRoster passes a seed to
// Rust's `run` instead, and csim's own callers do (the optimiser's jobs do: rust/src/optimizer/job.rs).
//
// The twin TAKES OVER THE JS RANDOM STREAM rather than being given a seed:
// under a seeded Math.random (api/lib/triggerSearch/rng.js mulberry32, whose whole
// state is one u32 behind `.state()`), it continues the exact stream and the
// end state is written back, so a seeded caller's stream stays one continuous sequence.
// Unseeded, the twin is seeded from one Math.random() draw.
// =============================================================================

let backend = null; // set by the caller (api/lib/twin/index.mjs, ui/src/workers/simWorker.js)
export const setTwinBackend = (b) => { backend = b; };
export const getTwinBackend = () => backend;

/** The data files the twin reads, keyed by base name (reaches Rust as rust/src/generated.rs TWIN_DATA_NAMES: rust/crates/csim-gen reads this list as text). */
export const TWIN_DATA_NAMES = [
  'abilityDetailMap',
  'abilitySlotsLevelRequirementList',
  'achievementDetailMap',
  'achievementTierDetailMap',
  'actionDetailMap',
  'combatMonsterDetailMap',
  'combatStyleDetailMap',
  'combatTriggerDependencyDetailMap',
  'enhancementLevelTotalBonusMultiplierTable',
  'guildTrialDetailMap',
  'houseRoomDetailMap',
  'itemDetailMap',
  'labyrinthCrateDetailMap',
  'talismanModifierDetailMap',
];

/**
 * The twin's request shapes, written once; every seam builds its request here.
 * `attackDetail: 'summary'` asks for { damage, hits, misses } per attacks cell in place of the per-value
 * histogram: a faster run and a far smaller result, for a caller that only totals (trial_stats.rs sum_damage_to_enemies).
 */
const detail = (attackDetail) => (attackDetail ? { attackDetail } : {});
export const twinZoneRequest = ({ players, partyBuffs = [], zone, simulationTimeLimit, runLimits, totalRuns, attackDetail }) =>
  ({ kind: 'zone', players, partyBuffs, zone, simulationTimeLimit, ...(runLimits ? { runLimits } : {}), ...(totalRuns !== undefined ? { totalRuns } : {}), ...detail(attackDetail) });
// With `totalRuns` a dungeon is simulated in batches of runs on one stream and answered as one SimResult, idle between runs included.
/**
 * `labyrinth` is { labyrinthHrid, roomLevel, crates }; the crates become the players' zone buffs, as `new Labyrinth` makes them
 * (absent or null crates are none). `runLimits` is carried so the twin refuses it.
 */
export const twinLabRequest = ({ players, partyBuffs = [], labyrinth, simulationTimeLimit, runLimits, attackDetail }) =>
  ({ kind: 'labyrinth', players, partyBuffs, labyrinth, simulationTimeLimit, ...(runLimits ? { runLimits } : {}), ...detail(attackDetail) });
/** One simulate() job: a zone when `zone` is set, else a labyrinth room. */
export const twinRunRequest = ({ zone, labyrinth, ...rest }) => (zone ? twinZoneRequest({ zone, ...rest }) : twinLabRequest({ labyrinth, ...rest }));
/** With `iterations`, the twin runs that many trials on one stream and resolves to an array of SimResults; `reply: 'summaries'` asks for a summary of each instead. */
export const twinTrialRequest = ({ players, partyBuffs = [], trialHrid, startTier, participantCount, trialOptions, iterations, attackDetail, reply }) =>
  ({ kind: 'trial', players, partyBuffs, guildTrial: { trialHrid, startTier, participantCount: participantCount ?? players.length, trialOptions }, ...(iterations !== undefined ? { iterations } : {}), ...detail(attackDetail), ...(reply ? { reply } : {}) });

// The values JSON cannot carry, spelled as canonical() spells them.
const SENTINELS = new Map([['@undefined', undefined], ['@NaN', NaN], ['@Infinity', Infinity], ['@-Infinity', -Infinity], ['@-0', -0]]);

/** Turn the twin's sentinel strings back into real values, in place. */
export function reviveTwinResult(v) {
  if (typeof v === 'string') return SENTINELS.has(v) ? SENTINELS.get(v) : v;
  if (v && typeof v === 'object') for (const k of Object.keys(v)) v[k] = reviveTwinResult(v[k]);
  return v;
}

export const ERROR_KINDS = { Error, TypeError, RangeError };

// JSON has no undefined, NaN, infinities or -0; rust/src/api.rs spells them the same way.
const spell = (_key, v) => (v === undefined ? '@undefined' : typeof v === 'number' && (!Number.isFinite(v) || Object.is(v, -0)) ? `@${Object.is(v, -0) ? '-0' : v}` : v);

/** One function call as rust/src/api.rs reads it, and what its reply says: a value, or an error to throw. */
export const callText = (fn, args = {}) => JSON.stringify({ fn, args }, spell);
export function readReply(text) {
  const reply = JSON.parse(text);
  if (reply.ok) return reviveTwinResult(reply.value);
  const error = new (ERROR_KINDS[reply.errorKind] ?? Error)(reply.error);
  if (reply.status !== undefined) Object.assign(error, { status: reply.status, extra: reviveTwinResult(reply.extra) });
  throw error;
}
/** The call that hands over game-data maps. Plain JSON, and megabytes of it: no spell(). */
export const catalogText = (maps) => JSON.stringify({ fn: 'catalog.load', args: { maps } });

/** rust/src/api.rs on one wasm instance, from its `call(json) -> json`: `{ call, ensureCatalog }`. */
export function bindCalls(raw) {
  const sent = new Set();
  return {
    /** Call one function of api.rs; what it throws in Rust is thrown here. */
    call: (fn, args) => readReply(raw(callText(fn, args))),
    /** Hand over game-data maps, `{ itemDetailMap, … }`, each once per instance. */
    ensureCatalog(maps) {
      const missing = Object.entries(maps).filter(([name]) => !sent.has(name));
      if (!missing.length) return;
      readReply(raw(catalogText(Object.fromEntries(missing))));
      for (const [name] of missing) sent.add(name);
    },
  };
}

/** What rust/src/drops.rs reads of a SimResult, or of a sweep's row: everything else, the attack tables first of all, stays here. */
export const dropInputs = ({ deaths, isDungeon, dropRateMultiplier, rareFindMultiplier, combatDropQuantity, debuffOnLevelGap, difficultyTier, numberOfPlayers }) =>
  ({ deaths, isDungeon, dropRateMultiplier, rareFindMultiplier, combatDropQuantity, debuffOnLevelGap, difficultyTier, numberOfPlayers });

// An error with no `rngState` is a refusal made before or mid-run with the stream state
// unknown: the seeded stream cannot be continued truthfully, so any further seeded twin
// use throws rather than diverging.
function poisonSeededStream(reason) {
  Math.random.state = () => {
    throw new Error(`seeded Math.random is unusable by the twin: an earlier twin-only error (${reason}) left its state unknown`);
  };
}

// One twin run at a time, so two runs never take the same stream state.
let chain = Promise.resolve();

/**
 * Run one request on backend `b` ({ run(json, onProgress) -> Promise<json> }).
 * Resolves to a SimResult (an array of them for a batch request). `onProgress(x)` is the
 * run's progress fraction, or for a batch the number of iterations completed.
 * On an error the stream is advanced as far as the run drew before it threw.
 */
export function runTwin(b, request, onProgress) {
  if (!b) return Promise.reject(new Error('no csim twin backend registered: call selectTwinFromEnv() (api/lib/twin/index.mjs) or setTwinBackend() first'));
  const job = chain.then(async () => {
    const seeded = typeof Math.random.state === 'function';
    const rngState = seeded ? Math.random.state() : (Math.random() * 4294967296) >>> 0;
    const res = JSON.parse(await b.run(JSON.stringify({ ...request, rngState }), onProgress));
    if (seeded) {
      if (res.rngState !== undefined) Math.random.state(res.rngState);
      else poisonSeededStream(res.error);
    }
    if (!res.ok) throw new (ERROR_KINDS[res.errorKind] ?? Error)(res.error);
    return reviveTwinResult(res.simResults ?? res.simResult);
  });
  chain = job.catch(() => {});
  return job;
}
