// Dungeon runs and zone repeats over Workers: message plumbing around rust/src/dungeon_runs.rs, which plans the split and merges the
// results. src/multiWorker.js runs these over a pool, hooks/useSimulation.js over one worker when it has none. Await initWasm() first.
import { call } from '../../../shared/wasm.js';

/** Runs per worker, at most one shard per core. */
export const planShards = (totalRuns, concurrency) => call('dungeon.planShards', { totalRuns, concurrency });
/** SimResults laid end to end on one clock. */
export const mergeSimResults = (results) => call('dungeon.mergeSimResults', { results });
/** The idle between a dungeon's runs, for the final total only: shards and batches stay raw. */
export const addRunIdleTime = (result) => call('dungeon.addRunIdleTime', { result });

/**
 * Run `totalRuns` in batches, one after another, and merge them raw: the caller adds the idle, once.
 *
 * runBatch(n, batchIndex, onBatchProgress) => Promise<SimResult> runs n runs and calls onBatchProgress(p) with p in [0, 1].
 * onProgress, if given, gets the overall fraction, never decreasing, ending at 1.
 */
export async function runDungeonRunsSerial({ totalRuns, maxRunDurationNs, runBatch, onProgress }) {
  const results = [];
  let done = 0;
  let last = 0;
  const report = (p) => {
    last = Math.max(last, Math.min(p, 1));
    onProgress?.(last);
  };
  for (const [i, n] of call('dungeon.planBatches', { totalRuns, maxRunDurationNs }).entries()) {
    results.push(await runBatch(n, i, (p) => report((done + p * n) / totalRuns)));
    done += n;
    report(done / totalRuns);
  }
  return mergeSimResults(results);
}

/**
 * A planet zone's Workers field: `count` independent simulations of message.simulationTimeLimit, spread over `workers`
 * (src/worker.js instances, one simulation at a time each) and merged, so 16 runs of 100 h read as one of 1600 h. Each worker
 * has its own Math.random, and runs that share one continue its stream: no two repeat. onProgress gets the overall fraction.
 */
export async function runZoneRepeats({ count, workers, message, onProgress }) {
  call('dungeon.checkRunCount', { count, what: 'zone runs' });
  const results = new Array(count);
  const progress = new Array(count).fill(0);
  const report = () => onProgress?.(progress.reduce((a, b) => a + b, 0) / count);
  let next = 0;
  let failed = false;
  await Promise.all(workers.slice(0, count).map(async (worker) => {
    // maxRuns: undefined keeps worker.js in hours mode.
    const run = workerBatchRunner(worker, message);
    // One failure fails the whole: the other workers start nothing new.
    while (next < count && !failed) {
      const i = next++;
      try {
        results[i] = await run(undefined, i, (p) => { progress[i] = p; report(); });
      } catch (e) {
        failed = true;
        throw e;
      }
      progress[i] = 1;
      report();
    }
  }));
  return mergeSimResults(results);
}

/**
 * A runBatch for runDungeonRunsSerial: each batch is one `start_simulation` message with `maxRuns: n` on `worker` (a src/worker.js
 * Worker, or anything with postMessage/onmessage), one at a time. `message` is the rest of that message.
 */
export function workerBatchRunner(worker, message) {
  return (n, batchIndex, onBatchProgress) =>
    new Promise((resolve, reject) => {
      const fail = (raw) => reject(raw instanceof Error ? raw : new Error(String(raw?.message || raw || 'Simulation failed')));
      worker.onmessage = ({ data }) => {
        if (data.type === 'simulation_progress') onBatchProgress(data.progress);
        else if (data.type === 'simulation_result') resolve(data.simResult);
        else if (data.type === 'simulation_error') fail(data.error);
      };
      worker.onerror = (e) => {
        e?.preventDefault?.();
        fail(e?.message || 'Simulation worker crashed');
      };
      worker.postMessage({ ...message, type: 'start_simulation', maxRuns: n });
    });
}
