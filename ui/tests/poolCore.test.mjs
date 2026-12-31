// The optimiser pool's queue (ui/src/workers/poolCore.js) and its Web Worker adapter (browserPool.js), over workers that answer when told:
// it settles promptly on destroy, a dying worker and the loss of the last one, instead of leaving run() pending forever.
import test from 'node:test';
import assert from 'node:assert/strict';

import { createBrowserPool } from '../src/workers/browserPool.js';
import { clampPoolSize, startPool } from '../src/workers/poolCore.js';

/** A pool of `size` workers that hold each job until `answer()`; `workers` are they. */
async function held(size) {
  const workers = [];
  const pool = await startPool(size, () => {
    const on = { message: [], error: [], exit: [] };
    const worker = {
      jobs: [],
      ended: false,
      emit: (event, value) => on[event].forEach((fn) => fn(value)),
      on: (event, fn) => on[event].push(fn),
      postMessage: ({ job }) => worker.jobs.push(job.id),
      answer: () => { const id = worker.jobs.shift(); worker.emit('message', { type: 'result', id, metrics: { v: id } }); },
      terminate: async () => { if (!worker.ended) { worker.ended = true; worker.emit('exit'); } },
    };
    workers.push(worker);
    queueMicrotask(() => worker.emit('message', { type: 'ready' }));
    return worker;
  });
  return { pool, workers };
}
const jobs = (...ids) => ids.map((id) => ({ id }));
const inTime = (promise) => Promise.race([promise, new Promise((_, reject) => { setTimeout(() => reject(new Error('still pending')), 500).unref(); })]);

test('startPool queues jobs over any worker with the worker_threads surface, and rejects a failed start', async () => {
  const { pool, workers } = await held(2);
  const run = pool.run(jobs(1, 2, 3));
  assert.deepEqual(workers.map((w) => w.jobs.length), [1, 1], 'one job a worker, the third waits');
  while (workers.some((w) => w.jobs.length)) workers.find((w) => w.jobs.length).answer();
  assert.deepEqual(await inTime(run), [1, 2, 3].map((id) => ({ id, metrics: { v: id } })));
  assert.deepEqual(await pool.run([]), []);
  await pool.destroy();
  assert.ok(workers.every((w) => w.ended));
  await assert.rejects(pool.run(jobs(1)), /destroyed/);

  const started = [];
  await assert.rejects(startPool(2, () => {
    const on = {};
    const first = !started.length;
    const worker = { on: (event, fn) => { on[event] = fn; }, terminate: async () => { worker.ended = true; } };
    started.push(worker);
    queueMicrotask(() => (first ? on.message({ type: 'ready' }) : on.error(new Error('init failed'))));
    return worker;
  }), /init failed/);
  assert.ok(started[0].ended, 'the worker that did start is not leaked');
});

test('a job that failed is a result with its error', async () => {
  const { pool, workers } = await held(1);
  const run = pool.run(jobs('a'));
  workers[0].emit('message', { type: 'result', id: 'a', error: 'boom' });
  assert.deepEqual(await inTime(run), [{ id: 'a', error: 'boom' }]);
});

test('audit-6: destroy() settles queued as well as in-flight jobs', async () => {
  const { pool } = await held(1);
  const run = pool.run(jobs(1, 2, 3));
  await pool.destroy();
  await pool.destroy();
  assert.deepEqual((await inTime(run)).map((r) => r.error), Array(3).fill('pool destroyed'));
  assert.equal(pool.workers.length, 0);
});

test('audit-6: losing the last worker fails the run instead of hanging or ranking a partial batch', async () => {
  const { pool, workers } = await held(1);
  const run = pool.run(jobs(1, 2));
  await workers[0].terminate();
  await assert.rejects(inTime(run), /no workers left/);
});

test('audit2-2: a run() after the last worker is gone rejects instead of hanging', async () => {
  const { pool, workers } = await held(1);
  await workers[0].terminate();
  await assert.rejects(inTime(pool.run(jobs(2))), /no workers left/);
});

test('audit-6: a worker that exits or crashes mid-job fails its job while others carry on', async () => {
  for (const [die, error] of [[(w) => w.terminate(), 'worker exited'], [(w) => { w.emit('error', new Error('crashed')); return w.terminate(); }, 'crashed']]) {
    const { pool, workers } = await held(2);
    const run = pool.run(jobs(1, 2, 3));
    const [lost, kept] = workers;
    const [failed] = lost.jobs;
    await die(lost);
    assert.equal(pool.pending.size, 1, "only the surviving worker's job is still pending");
    while (kept.jobs.length) kept.answer();
    assert.deepEqual((await inTime(run)).map((r) => r.error ?? r.metrics.v), [1, 2, 3].map((id) => (id === failed ? error : id)));
  }
});

test('the pool size asked for is kept between one and the cap', () => assert.deepEqual([0, 3.7, 99, 'x', undefined].map((n) => clampPoolSize(n, 5)), [5, 3, 16, 5, 5]));

test('a Web Worker with no engine fails the start, and one that loses it is dropped', async () => {
  const all = [];
  let engine = false;
  globalThis.Worker = class {
    constructor() { all.push(this); }
    postMessage(message) {
      if (message.type === 'init') queueMicrotask(() => this.onmessage({ data: engine ? { type: 'ready' } : { type: 'init_error', error: 'no engine' } }));
    }
    terminate() { this.ended = true; }
  };
  try {
    await assert.rejects(createBrowserPool(1), /no engine/);
    assert.ok(all[0].ended);
    engine = true;
    const pool = await createBrowserPool(1);
    const run = pool.run(jobs(1));
    all[1].onmessage({ data: { type: 'fatal', error: 'no engine' } });
    await assert.rejects(inTime(run), /no workers left/);
    assert.ok(all[1].ended);
  } finally {
    delete globalThis.Worker;
  }
});
