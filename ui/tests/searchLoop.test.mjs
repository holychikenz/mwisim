// What the page drives an optimiser run with: searchLoop.js over the real Rust and a fake pool, and optimizerHost.js's answers.
// The runs themselves, frame by frame: api/tests/goldenWasm.test.mjs.

import test from 'node:test';
import assert from 'node:assert/strict';

import { call } from '../../shared/wasm.js';
import '../../api/lib/optimizerRules.js'; // hands Rust the game data, as in the host
import { runSearch, stepSearch } from '../src/workers/searchLoop.js';

const player = (level) => ({ hrid: 'player1', meleeLevel: level, attackLevel: level, equipment: {}, abilities: [], food: [], drinks: [] });
const LOADOUT = { path: 'optimize-loadout', body: { players: [player(50)], subjectIndex: 0, zone: { zoneHrid: '/actions/combat/fly' }, scan: { hours: 1, replicates: 2 }, candidates: [{ name: 'better', player: player(60) }] } };
const scored = (jobs) => jobs.map((job) => ({ id: job.id, metrics: { encountersPerHour: job.playersData[0].meleeLevel } }));

/** One run: its frames, how often its pool was destroyed, and what runSearch answered. `run(jobs, batch)` is the pool's. */
async function drive({ run = async (jobs) => scored(jobs), createPool, signal, ...request } = {}) {
  const sent = [];
  let [destroyed, batches] = [0, 0];
  const pool = { run: (jobs) => run(jobs, ++batches), destroy: async () => { destroyed += 1; } };
  const answer = await runSearch({ ...LOADOUT, ...request, poolSize: 2, signal, send: (frame) => sent.push(structuredClone(frame)), createPool: createPool ?? (async () => pool) });
  return { sent, destroyed, batches, answer };
}
/** The handle the next search gets. */
const nextHandle = () => { const { handle } = call('search.start', LOADOUT); call('search.drop', { handle }); return handle + 1; };
const isGone = (handle) => assert.equal(call('search.drop', { handle }), false, 'the search is still held in Rust');

// runPlanned: start then result, cancelled or error; the pool always destroyed
test('a run sends start, progress and its result, and destroys its pool', async () => {
  const handle = nextHandle();
  const { sent, destroyed, answer } = await drive();
  assert.equal(answer, undefined);
  assert.deepEqual(sent.map((f) => f.type), ['start', ...Array(5).fill('progress'), 'result']);
  assert.equal(sent[0].poolSize, 2);
  assert.deepEqual(sent.at(-1).result.rows.map((r) => [r.label, r.delta]), [['better', 10]]);
  assert.equal(destroyed, 1);
  isGone(handle);
});

test('a pool that will not start, or that fails, ends the run in an error frame', async () => {
  for (const [options, frames, destroyed] of [
    [{ createPool: async () => { throw new Error('no engine'); } }, 1, 0],
    [{ run: async (jobs, batch) => { if (batch === 2) throw new Error('all workers lost'); return scored(jobs); } }, 6, 1],
    [{ run: () => { throw new Error('thrown at once'); } }, 4, 1],
  ]) {
    const handle = nextHandle();
    const run = await drive(options);
    assert.equal(run.sent.at(-1).type, 'error');
    assert.match(run.sent.at(-1).error, /no engine|all workers lost|thrown at once/);
    assert.equal(run.destroyed, destroyed);
    assert.equal(run.sent.length, frames, JSON.stringify(run.sent.map((f) => f.type)));
    isGone(handle);
  }
});

test('previewTool and planTool answer as the routes did: a request that is refused starts no pool', async () => {
  const createPool = () => assert.fail('no pool for a refused run');
  const hostile = {};
  Object.defineProperty(hostile, 'players', { enumerable: true, get() { throw new Error('hostile'); } });
  for (const [request, status, error] of [
    [{ body: { ...LOADOUT.body, candidates: [] } }, 400, 'This character has no other saved loadout to compare'],
    [{ body: undefined }, 400, 'Players array is required'],
    [{ path: 'nope' }, 404, 'No optimiser tool nope'],
    [{ body: hostile }, 400, 'hostile'],
  ]) {
    const { sent, answer } = await drive({ ...request, createPool });
    assert.deepEqual([sent, answer], [[], { status, json: { success: false, error } }]);
  }
});

// audit-6: an abort mid-batch rejects the evaluation and frees the workers
test('an abort in the middle of a batch cancels the run at once', async () => {
  const handle = nextHandle();
  const controller = new AbortController();
  let failLate;
  const running = drive({ signal: controller.signal, run: () => new Promise((_, reject) => { failLate = reject; setTimeout(() => controller.abort(), 5); }) });
  const { sent, destroyed, batches } = await running;
  assert.deepEqual(sent.at(-1), { type: 'cancelled', error: 'Loadout comparison cancelled' });
  assert.deepEqual([destroyed, batches], [1, 1]);
  isGone(handle);
  failLate(new Error('pool destroyed')); // the batch nobody waits for now: not an unhandled rejection
  await new Promise((r) => setTimeout(r, 5));
  assert.equal(sent.at(-1).type, 'cancelled');
});

test('an abort before the start cancels too', async () => {
  const { sent, batches } = await drive({ signal: AbortSignal.abort() });
  assert.equal(sent.at(-1).type, 'cancelled');
  assert.equal(batches, 0);
});

test('searches side by side, their batches answered out of order, each get their own results', async () => {
  const waiting = [];
  const one = async (worth) => {
    const { handle } = call('search.start', { path: LOADOUT.path, body: { ...LOADOUT.body, candidates: [{ name: 'x', player: player(worth) }] } });
    const frames = [];
    await stepSearch(handle, { send: (f) => frames.push(f), evaluate: (jobs) => new Promise((resolve) => waiting.push(() => resolve(scored(jobs)))) });
    return frames.at(-1).result.rows[0].delta;
  };
  const all = Promise.all([one(51), one(52), one(53)]);
  for (let i = 0; i < 6; i += 1) {
    waiting.pop()(); // the latest asked for first
    await new Promise((r) => setImmediate(r));
  }
  assert.deepEqual(await all, [1, 2, 3]);
});

test('a bad call to a search is an error, and the search goes on', () => {
  const { handle } = call('search.start', LOADOUT);
  const { events } = call('search.step', { handle });
  const { batch, jobs } = events.at(-1);
  for (const done of [[{ batch: 99, results: [] }], [{ batch }], [{ results: [] }], ['x'], [{ batch, results: [1] }]]) assert.throws(() => call('search.step', { handle, done }), JSON.stringify(done));
  for (const args of [{}, { handle: 'x' }, { handle: 1e9 }, { handle: -1 }]) assert.throws(() => call('search.step', args));
  for (const rank of [null, {}, { ids: 'x' }, { ids: ['a'], objective: 'x', hours: 1, replicates: 1e9, alpha: 0.05, seedBase: 1, cancelled: '' }]) assert.throws(() => call('search.start', { rank }));
  assert.equal(call('search.step', { handle, done: [{ batch, results: scored(jobs) }] }).events.at(-1).jobs.length, 2);
  assert.equal(call('search.drop', { handle }), true);
  assert.throws(() => call('search.step', { handle }), /no search/);
});

// ---- optimizerHost.js

/** One message to a fresh host: what it posts, and whether it closed itself. */
async function askHost(message) {
  const posted = [];
  let closed = false;
  Object.assign(globalThis, { onmessage: null, postMessage: (m) => posted.push(m), close: () => { closed = true; } });
  await import(`../src/workers/optimizerHost.js?${Math.random()}`);
  await globalThis.onmessage({ data: message });
  return { posted, closed };
}
/** A body that ends the instance as it is read, as a panic in Rust does. */
const trap = () => Object.defineProperty({ workers: 1 }, 'players', { enumerable: true, get() { throw new WebAssembly.RuntimeError('unreachable'); } });

test('the host previews a tool of either kind and names one it does not have', async () => {
  for (const path of ['optimize-loadout', 'optimize-abilities']) {
    const { posted, closed } = await askHost({ type: 'preview', id: 7, path, body: { ...LOADOUT.body, workers: 1 } });
    assert.deepEqual([posted.length, posted[0].id, posted[0].status, posted[0].json.success, posted[0].json.poolSize, closed], [1, 7, 200, true, 1, false], path);
  }
  const { posted } = await askHost({ type: 'preview', id: 8, path: 'nope', body: {} });
  assert.deepEqual(posted, [{ type: 'preview', id: 8, status: 404, json: { success: false, error: 'No optimiser tool nope' } }]);
  assert.deepEqual((await askHost({ type: 'run', path: 'nope', body: {} })).posted, [{ type: 'refused', status: 404, json: { success: false, error: 'No optimiser tool nope' } }]);
});

test('a panic during a preview retires the host, whichever kind of tool it was', async () => {
  for (const path of ['optimize-loadout', 'optimize-abilities']) {
    const { posted, closed } = await askHost({ type: 'preview', id: 9, path, body: trap() });
    assert.deepEqual([posted.length, posted[0].loadFailed, posted[0].status, closed], [1, true, 500, true], path);
  }
});
