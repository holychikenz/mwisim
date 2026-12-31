// =============================================================================
// poolWorker — a reusable simulation worker for the trigger optimiser
//
// The optimiser runs hundreds of simulations, and loading the engine for each
// would dominate the run. So this is a message loop: it loads the engine once,
// then answers `run` messages until told to stop. What a job is, and why it is
// seeded and scored in Rust: rust/src/optimizer/job.rs.
// =============================================================================

import { parentPort } from 'worker_threads';
import { combatMonsterDetailMap } from '../data.js';
import { selectTwinFromEnv } from '../twin/index.mjs';

// CSIM_ENGINE: each worker registers its own twin backend (env is inherited from the pool's process).
const twin = await selectTwinFromEnv();

parentPort.on('message', async (message) => {
  if (message?.type !== 'run') return;
  const { job } = message;
  try {
    if (job.dropCreditCosts) await twin.ensureCatalog({ combatMonsterDetailMap }); // the one map scoring reads
    const { metrics } = await twin.call('optimizer.job', { job });
    parentPort.postMessage({ type: 'result', id: job.id, metrics });
  } catch (error) {
    // A candidate that throws (an invalid trigger shape, a stalled clock)
    // must not take the run down with it — report and let it not compete.
    parentPort.postMessage({ type: 'result', id: job.id, error: error?.message || String(error) });
  }
});

parentPort.postMessage({ type: 'ready' });
