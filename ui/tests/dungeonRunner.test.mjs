// ui/src/workers/dungeonRunner.js over fake Workers. rust/src/dungeon_runs.rs tests how runs are split and merged.

import test from 'node:test';
import assert from 'node:assert/strict';

import { call } from '../../shared/wasm.js';
import { runDungeonRunsSerial, runZoneRepeats, workerBatchRunner } from '../src/workers/dungeonRunner.js';

const H = 3600e9;
const GAP = { completed: 3e9, failed: 3e9 };

test('runDungeonRunsSerial runs the planned batches, reports progress, and merges', async () => {
  const sizes = [];
  const progress = [];
  const result = await runDungeonRunsSerial({
    totalRuns: 5,
    maxRunDurationNs: 40 * H,
    runBatch: async (n, i, onBatchProgress) => {
      sizes.push(n);
      onBatchProgress(0.5);
      onBatchProgress(1);
      return { simulatedTime: 10 * n, dungeonsCompleted: n, dungeonsFailed: 0, dungeonsTimedOut: 0, batch: i };
    },
    onProgress: (p) => progress.push(p),
  });
  assert.deepEqual(sizes, call('dungeon.planBatches', { totalRuns: 5, maxRunDurationNs: 40 * H }));
  assert.equal(result.dungeonsCompleted, 5);
  assert.equal(result.simulatedTime, 50);
  for (let i = 1; i < progress.length; i++) assert.ok(progress[i] >= progress[i - 1]);
  assert.equal(progress.at(-1), 1);
});

test('workerBatchRunner drives a simWorker.js one start_simulation per batch', async () => {
  const posted = [];
  const worker = {
    postMessage(msg) {
      posted.push(msg);
      queueMicrotask(() => {
        this.onmessage({ data: { type: 'simulation_progress', progress: 0.5 } });
        this.onmessage({ data: { type: 'simulation_result', simResult: { simulatedTime: msg.maxRuns, dungeonsCompleted: msg.maxRuns, dungeonsFailed: 0 } } });
      });
    },
  };
  const seen = [];
  const run = workerBatchRunner(worker, { players: [1], zone: { zoneHrid: 'z' }, maxRunDurationNs: 3 * H });
  const r = await run(7, 0, (p) => seen.push(p));
  assert.deepEqual(posted, [{ type: 'start_simulation', players: [1], zone: { zoneHrid: 'z' }, maxRunDurationNs: 3 * H, maxRuns: 7 }]);
  assert.deepEqual(seen, [0.5]);
  assert.equal(r.dungeonsCompleted, 7);

  worker.postMessage = function () { queueMicrotask(() => this.onmessage({ data: { type: 'simulation_error', error: 'boom' } })); };
  await assert.rejects(run(1, 1, () => {}), /boom/);
});

test('runZoneRepeats runs N hours-mode simulations over a pool and merges them end to end', async () => {
  const posted = [];
  const fakeWorker = () => ({
    postMessage(msg) {
      posted.push(msg);
      const n = posted.length;
      queueMicrotask(() => {
        this.onmessage({ data: { type: 'simulation_progress', progress: 0.5 } });
        this.onmessage({ data: { type: 'simulation_result', simResult: {
          simulatedTime: msg.simulationTimeLimit, encounters: 10 * n, deaths: { m: n }, experienceGained: { p: { melee: 100 * n } },
        } } });
      });
    },
  });
  const progress = [];
  const T = 100 * H;
  const m = await runZoneRepeats({
    count: 5,
    workers: [fakeWorker(), fakeWorker()],
    message: { players: [1], zone: { zoneHrid: 'z' }, simulationTimeLimit: T },
    onProgress: (p) => progress.push(p),
  });
  assert.equal(posted.length, 5);
  for (const msg of posted) {
    assert.equal(msg.type, 'start_simulation');
    assert.equal(msg.maxRuns, undefined, 'hours mode, not dungeon run mode');
    assert.equal(msg.simulationTimeLimit, T);
  }
  // 5 runs of T read as one 5T result: totals add, so per-hour rates average.
  assert.equal(m.simulatedTime, 5 * T);
  assert.equal(m.encounters, 10 * (1 + 2 + 3 + 4 + 5));
  assert.equal(m.deaths.m / (m.simulatedTime / H), (1 + 2 + 3 + 4 + 5) / 500);
  assert.equal(m.experienceGained.p.melee, 1500);
  assert.equal(m.dungeonIdleTime, undefined);
  for (let i = 1; i < progress.length; i++) assert.ok(progress[i] >= progress[i - 1]);
  assert.equal(progress.at(-1), 1);

  await assert.rejects(runZoneRepeats({ count: 0, workers: [fakeWorker()], message: {} }), RangeError);
});

test('runZoneRepeats starts no new run after one fails', async () => {
  let started = 0;
  const worker = () => ({
    postMessage() {
      const n = ++started;
      queueMicrotask(() => this.onmessage({ data: n === 1
        ? { type: 'simulation_error', error: 'boom' }
        : { type: 'simulation_result', simResult: { simulatedTime: 1 } } }));
    },
  });
  await assert.rejects(runZoneRepeats({ count: 10, workers: [worker(), worker()], message: {} }), /boom/);
  await new Promise((r) => setTimeout(r, 0));
  assert.ok(started <= 3, `started ${started}`);
  await assert.rejects(runZoneRepeats({ count: 0, workers: [worker()], message: {} }), /zone runs/);
});

test('runDungeonRunsSerial returns the raw merge: the idle is for the caller to add once', async () => {
  const r = await runDungeonRunsSerial({
    totalRuns: 5,
    maxRunDurationNs: 10 * H,
    runBatch: async (n) => ({ simulatedTime: n, dungeonsCompleted: n, dungeonsFailed: 0, dungeonRunGapNs: GAP }),
  });
  assert.equal('dungeonIdleTime' in r, false);
  assert.equal(r.simulatedTime, 5);
});
