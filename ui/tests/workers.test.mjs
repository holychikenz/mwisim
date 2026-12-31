// The engine workers (ui/src/workers/simWorker.js, multiWorker.js, optimizerSim.js, twinWasm.js) themselves, on the wasm engine: what they answer
// and in which order, how a failure reaches the page, and a fresh instance after a trap. Node stands in for the browser below.

import test, { after } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { registerHooks } from 'node:module';

import { TWIN_DATA_NAMES } from '../../shared/twinEngine.js';
import { BUILDS, toCsimPlayer } from '../../api/bench/builds.mjs';

// ---- what Vite and the browser provide: `?raw`, `?url`, blob URLs for modules, `self` and Worker

const asModule = (source) => ({ format: 'module', source, shortCircuit: true });
registerHooks({
  load(url, context, next) {
    if (url.endsWith('?raw')) return asModule(`export default ${JSON.stringify(readFileSync(new URL(url), 'utf8'))}`);
    if (url.endsWith('?url')) return asModule(`export default "data:application/wasm;base64,${readFileSync(new URL(url)).toString('base64')}"`);
    return next(url, context);
  },
});
const real = { Blob: globalThis.Blob, create: URL.createObjectURL, revoke: URL.revokeObjectURL, log: console.log };
let copies = 0;
globalThis.Blob = class { constructor(parts) { this.text = parts.join(''); } };
URL.createObjectURL = (blob) => `data:text/javascript;base64,${Buffer.from(`${blob.text}\n// copy ${++copies}`).toString('base64')}`;
URL.revokeObjectURL = () => {};
console.log = () => {}; // the workers log each failure before they report it
after(() => { globalThis.Blob = real.Blob; URL.createObjectURL = real.create; URL.revokeObjectURL = real.revoke; console.log = real.log; });

globalThis.onmessage = null; // a worker script assigns to it
const load = async (path) => { await import(path); return globalThis.onmessage; };
const simWorker = await load('../src/workers/simWorker.js');
const multiWorker = await load('../src/workers/multiWorker.js');
const optimizerSim = await load('../src/workers/optimizerSim.js');
const { loadWasmTwin } = await import('../src/workers/twinWasm.js');
const { default: gameData } = await import('../src/workers/gameData.js');

/** Everything a worker posts for one message. */
async function ask(worker, data) {
  const posted = [];
  await worker.call({ postMessage: (message) => posted.push(structuredClone(message)) }, { data: structuredClone(data) });
  return posted;
}

/** The same of optimizerSim.js, which posts through the global. */
async function askSim(data) {
  const posted = [];
  globalThis.postMessage = (message) => posted.push(structuredClone(message));
  await optimizerSim({ data: structuredClone(data) });
  delete globalThis.postMessage;
  return posted;
}

/** A Worker that runs simWorker.js here; `broken(i)` makes the i-th fail as it says. */
function fakeWorkers(broken = () => null) {
  const all = [];
  globalThis.Worker = class {
    constructor(url) {
      this.url = String(url);
      this.sent = [];
      this.index = all.push(this) - 1;
    }
    postMessage(message) {
      this.sent.push(message);
      const how = broken(this.index);
      if (how === 'hangs') return;
      if (how === 'crashes') { queueMicrotask(() => this.onerror({ message: 'module failed to load', preventDefault() {} })); return; }
      const reply = (data) => { if (!this.terminated) this.onmessage({ data }); };
      if (how) { queueMicrotask(() => reply({ type: 'simulation_error', error: new RangeError(how) })); return; }
      simWorker.call({ postMessage: reply }, { data: message });
    }
    terminate() { this.terminated = true; }
  };
  return all;
}
Object.defineProperty(globalThis, 'navigator', { value: { hardwareConcurrency: 3 }, configurable: true });

const player = (level = 60) => toCsimPlayer(BUILDS.starter, { level, index: 1, items: gameData.itemDetailMap, abilityData: gameData.abilityDetailMap });
const H = 3600e9;
const fly = { zoneHrid: '/actions/combat/fly', difficultyTier: 0 };
const zoneRun = { type: 'start_simulation', players: [player()], zone: fly, simulationTimeLimit: H, extra: {}, guildBuffs: [] };
const trialRun = { players: [player()], guildTrial: { trialHrid: '/guild_combat/badger', startTier: 100, trialOptions: {} }, guildBuffs: [], extra: {}, iterations: 7 };
const dungeonRun = { type: 'start_simulation_dungeon_runs', players: [player(100)], zone: { zoneHrid: '/actions/combat/chimerical_den', difficultyTier: 0 }, simulationTimeLimit: H, maxRuns: 25, maxRunDurationNs: H };
const kinds = (posted) => [...new Set(posted.map((m) => m.type))];

/** A request that traps as Rust would: a WebAssembly.RuntimeError out of the instance. */
const trap = { get length() { throw new WebAssembly.RuntimeError('unreachable'); } };

// ---- twinWasm.js

test('every map the engine asks for is handed to it, under its file name', () => assert.deepEqual(Object.keys(gameData), TWIN_DATA_NAMES));

test('after a trap the next load is a fresh instance, and only then', async () => {
  const first = await loadWasmTwin();
  assert.equal(await loadWasmTwin(), first, 'one instance per worker');
  assert.throws(() => first.call('nope'), /no function/);
  assert.equal(await loadWasmTwin(), first, 'an ordinary error keeps it');
  await assert.rejects(first.run(trap), WebAssembly.RuntimeError);
  const second = await loadWasmTwin();
  assert.notEqual(second, first);
  assert.equal(copies, 1, 'from a second copy of the glue');
  assert.throws(() => first.runSync(trap), WebAssembly.RuntimeError);
  assert.equal(await loadWasmTwin(), second, 'a late trap of the old instance does not drop the new one');
  assert.equal(second.call('dungeon.clampRunCount', { value: 3 }), 3);
});

// ---- simWorker.js

test('audit3-12: the browser worker builds lab upgrades with the one capped function', () => {
  const worker = readFileSync(new URL('../src/workers/simWorker.js', import.meta.url), 'utf8');
  assert.doesNotMatch(worker, /function buildLabUpgradeBuffs/, 'worker has its own uncapped copy again');
  assert.match(worker, /twin\.call\("buffs\.buildLabUpgradeBuffs"/);
});

test('a zone run posts its progress and then its result', async () => {
  const posted = await ask(simWorker, zoneRun);
  assert.deepEqual(kinds(posted), ['simulation_progress', 'simulation_result']);
  assert.deepEqual(Object.keys(posted[0]), ['type', 'progress', 'zone', 'difficultyTier', 'roomLevel']);
  assert.equal(posted[0].zone, fly.zoneHrid);
  assert.equal(posted.filter((m) => m.type === 'simulation_result').length, 1);
  assert.ok(posted.at(-1).simResult.encounters > 0);
});

test('a failed run posts one simulation_error, with a real Error of its own kind', async () => {
  const room = { type: 'start_simulation', players: [player()], labyrinth: { labyrinthHrid: '/monsters/siren', roomLevel: 60, crates: [] }, simulationTimeLimit: H, maxRuns: 3 };
  for (const [message, kind] of [[{ ...zoneRun, zone: { ...fly, zoneHrid: '/actions/combat/none' } }, Error], [room, RangeError], [{ type: 'start_guild_trial', ...trialRun, guildTrial: { ...trialRun.guildTrial, startTier: 105 } }, RangeError]]) {
    const posted = await ask(simWorker, message);
    assert.deepEqual(kinds(posted), ['simulation_error']);
    assert.ok(posted[0].error instanceof kind, String(posted[0].error));
  }
});

test('a worker whose engine trapped runs its next message on a fresh one', async () => {
  await assert.rejects((await loadWasmTwin()).run(trap), WebAssembly.RuntimeError);
  assert.equal((await ask(simWorker, zoneRun)).at(-1).type, 'simulation_result');
});

test('a trial shard posts one progress per iteration and then the summaries', async () => {
  const posted = await ask(simWorker, { type: 'start_guild_trial', ...trialRun });
  assert.deepEqual(posted.map((m) => m.progress ?? m.type), [1 / 7, 2 / 7, 3 / 7, 4 / 7, 5 / 7, 6 / 7, 1, 'guild_trial_result']);
  assert.equal(posted.at(-1).summaries.length, 7);
  assert.ok(posted.at(-1).summaries.every((s) => s.finalTier >= 100 && 'player1' in s.playerDamageDone));
});

test('the costing jobs answer with JSON text, or with an error as a string', async () => {
  assert.deepEqual(await ask(simWorker, { type: 'enhance_config', character: '{}' }).then((p) => p.map((m) => [m.type, typeof m.json])), [['enhance_result', 'string']]);
  assert.deepEqual(await ask(simWorker, { type: 'item_values', character: '{' }).then((p) => p.map((m) => [m.type, JSON.parse(m.json).ok])), [['item_values_result', false]]);
  assert.deepEqual(await ask(simWorker, { type: 'item_values', character: 5 }).then((p) => p.map((m) => [m.type, typeof m.error])), [['item_values_error', 'string']]);
});

// ---- optimizerSim.js

const job = { id: 'a#0', playersData: [player()], zoneConfig: fly, labyrinthConfig: null, extraBuffs: [], simulationTimeLimit: H, seed: 7, consumableCosts: { '/items/cupcake': 30 }, dropCreditCosts: { '/items/sugar': 1 } };

test('an optimiser worker is ready, and answers a job with its metrics, by its seed alone', async () => {
  assert.deepEqual(await askSim({ type: 'init' }), [{ type: 'ready' }]);
  const { random } = Math;
  Math.random = () => assert.fail('a job draws from its seed');
  try {
    const [answer, again] = [await askSim({ type: 'run', job }), await askSim({ type: 'run', job })];
    assert.deepEqual(answer.map((m) => [m.type, m.id]), [['result', 'a#0']]);
    assert.ok(answer[0].metrics.encountersPerHour > 0 && 'dropCreditSecondsPerHour' in answer[0].metrics);
    assert.deepEqual(again, answer);
  } finally {
    Math.random = random;
  }
  assert.deepEqual(await askSim({ type: 'other' }), []);
});

test('a job that throws is a failed candidate, and the next one runs, after a trap on a fresh engine', async () => {
  const [failed] = await askSim({ type: 'run', job: { ...job, zoneConfig: { ...fly, zoneHrid: '/actions/combat/none' } } });
  assert.deepEqual([failed.type, failed.id, typeof failed.error, failed.metrics], ['result', 'a#0', 'string', undefined]);
  const [before] = await askSim({ type: 'run', job });
  await assert.rejects((await loadWasmTwin()).run(trap), WebAssembly.RuntimeError);
  assert.deepEqual(await askSim({ type: 'run', job }), [before]);
});

test('an optimiser worker with no engine says so, and is not a failed candidate', async () => {
  await assert.rejects((await loadWasmTwin()).run(trap), WebAssembly.RuntimeError);
  const { createObjectURL } = URL;
  URL.createObjectURL = () => { throw new Error('no engine'); };
  try {
    assert.deepEqual(await askSim({ type: 'run', job }), [{ type: 'fatal', error: 'no engine' }]);
    assert.deepEqual(await askSim({ type: 'init' }), [{ type: 'init_error', error: 'no engine' }]);
  } finally {
    URL.createObjectURL = createObjectURL;
  }
  assert.equal((await askSim({ type: 'run', job }))[0].type, 'result', 'and it tries again');
});

// ---- multiWorker.js

test('a trial is spread over the pool and comes back as one', async () => {
  const shards = fakeWorkers();
  const posted = await ask(multiWorker, { type: 'start_simulation_guild_trial', ...trialRun, aggregateOptions: { buildersHallBonus: 0.2 } });
  assert.deepEqual(shards.map((w) => w.sent[0].iterations), [3, 2, 2]);
  assert.ok(shards.every((w) => w.url.endsWith('/simWorker.js') && w.terminated));
  assert.deepEqual(kinds(posted), ['simulation_progress', 'simulation_result_guildTrial']);
  const progress = posted.slice(0, -1).map((m) => m.progress);
  assert.deepEqual(progress, [...progress].sort((a, b) => a - b));
  assert.equal(progress.length, 7);
  assert.deepEqual(Object.keys(posted.at(-1)), ['type', 'aggregate', 'summaries']);
  assert.equal(posted.at(-1).aggregate.iterations, 7);
});

test('one failed trial shard stops the others and is reported once', async () => {
  for (const [how, check] of [['no such tier', (e) => e instanceof RangeError], ['crashes', (e) => e === 'module failed to load']]) {
    const shards = fakeWorkers((i) => (i === 1 ? how : 'hangs'));
    const posted = await ask(multiWorker, { type: 'start_simulation_guild_trial', ...trialRun });
    assert.deepEqual(kinds(posted), ['simulation_error']);
    assert.ok(check(posted[0].error), String(posted[0].error));
    assert.ok(shards.length === 3 && shards.every((w) => w.terminated));
  }
  fakeWorkers();
  const [refused] = await ask(multiWorker, { type: 'start_simulation_guild_trial', ...trialRun, iterations: 0 });
  assert.ok(refused.error instanceof RangeError);
});

test("a dungeon's runs are spread, merged and counted; a failed shard stops the others", async () => {
  let shards = fakeWorkers();
  const posted = await ask(multiWorker, dungeonRun);
  assert.deepEqual(kinds(posted), ['simulation_progress', 'simulation_result']);
  const { simResult } = posted.at(-1);
  assert.equal(simResult.dungeonsCompleted + simResult.dungeonsFailed, 25);
  assert.equal(posted.at(-2).progress, 1);
  assert.ok(shards.length === 3 && shards.every((w) => w.terminated));

  shards = fakeWorkers((i) => (i === 2 ? 'broken' : 'hangs'));
  const failed = await ask(multiWorker, dungeonRun);
  assert.deepEqual(failed.map((m) => [m.type, m.error.message]), [['simulation_error', 'broken']]);
  assert.ok(failed[0].error instanceof RangeError && shards.every((w) => w.terminated));
});

test("a zone's repeats share the pool", async () => {
  const shards = fakeWorkers();
  const posted = await ask(multiWorker, { ...zoneRun, type: 'start_simulation_zone_runs', zoneRuns: 5 });
  assert.equal(shards.flatMap((w) => w.sent).length, 5);
  assert.equal(posted.at(-1).simResult.simulatedTime, 5 * H);
  assert.ok(shards.every((w) => w.terminated));
});

test('without nested workers the page is told to run them itself', async () => {
  delete globalThis.Worker;
  assert.deepEqual(await ask(multiWorker, dungeonRun), [{ type: 'dungeon_runs_unsupported' }]);
  assert.deepEqual(await ask(multiWorker, { ...zoneRun, type: 'start_simulation_zone_runs', zoneRuns: 2 }), [{ type: 'zone_runs_unsupported' }]);
});
