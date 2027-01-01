// fixtures/golden, recorded from the JavaScript that rust/ replaces, against the wasm build: bit for bit, key order included,
// but for what comes from exp and log (`settled`). rust/src/golden_tests.rs does the same natively.

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

import { withSeed } from './determinism.mjs';
import { encode } from './encode.mjs';
import { runGuildTrialSimulation } from '../lib/simulator.js';
import { wasmBackend } from '../lib/twin/wasm.mjs';
import { checkPlayerDto } from '../lib/unitDetails.js';
import { reviveTwinResult, runTwin, twinZoneRequest } from '../../shared/twinEngine.js';
import { call, ensureCatalog, initWasm, loadData } from '../../shared/wasm.js';
import { clampPoolSize } from '../../ui/src/workers/poolCore.js';
import { runSearch } from '../../ui/src/workers/searchLoop.js';

const ROOT = fileURLToPath(new URL('../..', import.meta.url));
const json = (path) => JSON.parse(readFileSync(join(ROOT, path), 'utf8'));
const DATA = 'src/combatsimulator/data';

process.env.CSIM_ENGINE = 'wasm';
await initWasm();
const maps = Object.fromEntries(readdirSync(join(ROOT, DATA)).filter((f) => f.endsWith('.json')).map((f) => [f.slice(0, -5), json(`${DATA}/${f}`)]));
ensureCatalog(maps);
loadData(maps);
const wasm = await wasmBackend();
await wasm.ensureCatalog(maps);

/** The maze goldens give each room's seconds as a line up to a limit, not level by level (also in golden_tests.rs). */
const expand = ({ table, ...args }) => (table ? { ...args, tables: Object.fromEntries(Object.entries(table).map(([room, { limit, base, slope }]) =>
  [room, Array.from({ length: 501 }, (_, level) => (level <= limit ? base + slope * level : Infinity))])) } : args);

/** What is more than one call: runs on a seeded stream, and the JavaScript entry points that are left. */
const runners = {
  // The JavaScript runSimulation, as rust/src/golden_tests.rs `run_simulation`: the limits, then the engine.
  'dungeon.runSimulation': ({ seed, options }) => withSeed(seed, () => {
    const { players, zone, extra = {}, guildBuffs = [] } = options;
    const limits = call('dungeon.runLimits', options);
    return runTwin(wasm, twinZoneRequest({ players, zone, partyBuffs: call('buffs.buildCommunityBuffs', { extra }).concat(guildBuffs), ...limits }));
  }),
  'trial.runGuildTrialSimulation': ({ seed, options }) => withSeed(seed, () => runGuildTrialSimulation(options)),
  // A tool's two answers to one body.
  // A call, on an instance that has the engine's data.
  'optimizer.plan': ({ path, body, poolSize }) => {
    const { handle, ...plan } = call('search.start', { path, body });
    if (handle) call('search.drop', { handle });
    return { preview: call('optimizer.preview', { path, body, poolSize }), plan };
  },
  'pool.clampPoolSize': ({ workers, fallback }) => clampPoolSize(workers, fallback),
  'unitDetails.checkPlayerDto': ({ dto }) => checkPlayerDto(dto),
  // The command line, at a random stream that starts where the seeded one did; the clock's seconds as the recorder wrote them.
  cli: ({ argv, seed }) => {
    const { status, stdout, stderr } = spawnSync(process.execPath, [join(ROOT, 'api/cli.js'), ...argv], { encoding: 'utf8', env: { ...process.env, CSIM_ENGINE: 'wasm', CSIM_RNG_STATE: String(seed) } });
    return { exitCode: status, stdout: stdout.replace(/completed in \d+\.\d\ds/, 'completed in 0.00s'), stderr };
  },
  'optimizer.job': (args) => wasm.call('optimizer.job', args),
};

const files = readdirSync(join(ROOT, 'fixtures/golden')).filter((f) => f !== 'builds.json' && !f.endsWith('.md')); // builds.json is input
const lines = (file) => readFileSync(join(ROOT, 'fixtures/golden', file), 'utf8').trimEnd().split('\n');

test('every golden is there, and none is left out', () => {
  assert.deepEqual(files.sort(), [
    ...['cli', 'dungeon', 'jobs', 'js', 'labyrinth', 'math', 'optimizer', 'plan', 'roi', 'score', 'shared'].map((name) => `${name}.jsonl`),
    ...['abilities', 'equipment', 'lab-build', 'lab-run', 'loadout', 'progress', 'swaps', 'triggers'].map((name) => `tool-${name}.json`),
    'trial.jsonl',
  ]);
});

/**
 * V8's exp, log and sin differ in the last bits from one platform to another, and the recording is from macOS. So a number that comes from
 * them counts as the recorded one when it is as near as golden_tests.rs `tolerance` allows. Every other number stays as it is.
 */
const FROM_LOGS = /^(pValue$|tCritical|marginOfError|confidence|perLevelMargin|marginPct)/;
const BARE = { 'stats.incompleteBeta': 'pValue', 'stats.studentTTwoSidedP': 'pValue', 'stats.studentTCritical': 'tCritical' };
function settled(fn, got, want, field = BARE[fn] ?? '') {
  if (typeof got === 'number' && typeof want === 'number') {
    const allowed = fn.startsWith('math.') ? 1e-14 * Math.max(1, Math.abs(want)) : FROM_LOGS.test(field) ? 1e-12 * Math.abs(want) : 0;
    return Math.abs(got - want) <= allowed ? want : got;
  }
  if (!got || !want || typeof got !== 'object' || typeof want !== 'object') return got;
  if (Array.isArray(got)) return got.map((v, i) => settled(fn, v, want[i], field));
  return Object.fromEntries(Object.entries(got).map(([k, v]) => [k, settled(fn, v, want[k], k)]));
}

test('only what comes from exp and log may differ, and only in its last bits', () => {
  const at = (fn, got, want) => settled(fn, got, want) === want;
  assert.deepEqual([at('math.exp', 1 + 5e-15, 1), at('math.exp', 1 + 5e-14, 1), at('stats.studentTTwoSidedP', 0.2937978677850501, 0.2937978677850527), at('stats.mean', 1 + 5e-15, 1)], [true, false, true, false]);
  assert.deepEqual(settled('x', { pValue: 1 + 1e-13, mean: 1 + 1e-13 }, { pValue: 1, mean: 1 }), { pValue: 1, mean: 1 + 1e-13 });
});

for (const file of files.filter((f) => f.endsWith('.jsonl'))) {
  test(`golden ${file}`, async () => {
    for (const [i, line] of lines(file).entries()) {
      const { fn, args, ...want } = JSON.parse(line);
      let got;
      try {
        got = { value: encode(await (runners[fn] ?? ((given) => call(fn, expand(given))))(reviveTwinResult(args))) };
      } catch (e) {
        got = { error: e.message, errorKind: e.name, ...(e.status !== undefined && { status: e.status, extra: encode(e.extra) }) };
      }
      if ('value' in got && 'value' in want) got.value = settled(fn, got.value, want.value);
      assert.equal(JSON.stringify(got), JSON.stringify(want), `${file}:${i + 1} ${fn}`);
    }
  });
}

/**
 * One recorded run of a tool, again, through the page's own loop. Each batch must be the next one recorded, job for job, asked for
 * after as many frames; it is answered with what was recorded, first in, first out. Then the frames and the result.
 * lab-build looks for four builds side by side: there a batch or a frame out of its place must be the next one of its own build
 * (why: rust/src/golden_tests.rs `replay`).
 */
async function replay({ dtos }, path, { body, start, common, batches, frames, result }) {
  const same = (got, want, what) => assert.equal(JSON.stringify(encode(got)), JSON.stringify(want), what);
  const sent = [];
  let [asked, answered] = [0, Promise.resolve()];
  const [sideBySide, left] = [path === 'lab-build', [...batches]];
  const buildOf = (jobs) => jobs[0]?.id.split('|')[0];
  const nameOfBuild = (id) => { const [, monster, depth] = /([^/]*):(\d+)$/.exec(id); return monster.replaceAll('_', ' ') + (depth === '0' ? '' : ` from floor ${body.swapFloor}`); };
  const labels = (all, name) => all.filter((f) => f.type === 'progress' && f.label.split(' · ')[0] === name).map((f) => f.label);
  const pool = {
    run(jobs) {
      const own = sideBySide ? buildOf(jobs) : undefined;
      const at = left.findIndex((b) => !sideBySide || buildOf(b.jobs) === own);
      const batch = at < 0 ? undefined : left.splice(at, 1)[0];
      const label = `batch ${asked++}`;
      assert.ok(batch, `${label} is not in the recording`);
      if (own) assert.deepEqual(labels(sent, nameOfBuild(own)), labels(frames.slice(0, batch.after - 1), nameOfBuild(own)), `${label}: frames of its build sent before it`);
      else if (!sideBySide) assert.equal(sent.length, batch.after, `${label}: frames sent before it`);
      for (const [i, { labyrinthConfig, ...job }] of jobs.entries()) {
        assert.ok(batch.jobs[i], `${label}, job ${i} (${job.id}) is not in the recording`);
        const { players, labyrinthConfig: room, ...own } = batch.jobs[i];
        const { labyrinthConfig: shared, ...rest } = common;
        same(job, { id: own.id, playersData: players.map((p) => dtos[p]), ...rest, simulationTimeLimit: own.simulationTimeLimit, seed: own.seed }, `${label}, job ${i} (${job.id})`);
        assert.deepEqual(encode(labyrinthConfig), room && { ...shared, ...room }, `${label}, job ${i} (${job.id}): its room`);
      }
      assert.equal(jobs.length, batch.jobs.length, `${label}: jobs`);
      return (answered = answered.then(() => reviveTwinResult(structuredClone(batch.results))));
    },
    async destroy() {},
  };
  const refused = await runSearch({ path, body: reviveTwinResult(structuredClone(body)), poolSize: 3, createPool: async () => pool, send: (frame) => { sent.push(structuredClone(frame)); } });
  assert.equal(refused, undefined);
  // A batch that is not as recorded fails inside the pool, which ends the run in an `error` frame: say that first.
  const last = sent.at(-1);
  if (last.type === 'error' && frames.at(-1).type !== 'error') assert.fail(last.error);
  same(sent[0], { type: 'start', poolSize: 3, ...start }, 'start');
  const got = sent.slice(1).map((frame, i, all) => (i === all.length - 1 && frame.type === 'result' ? { type: 'result' } : frame));
  if (sideBySide && JSON.stringify(encode(got)) !== JSON.stringify(frames)) {
    const byBuild = (all) => [...new Set(frames.map((f) => f.label?.split(' · ')[0]))].map((name) => labels(all, name));
    assert.deepEqual(byBuild(got), byBuild(frames), 'frames by build');
    assert.equal(got.length, frames.length, 'frames');
    same(got.at(-1), frames.at(-1), 'last frame');
  } else same(got, frames, 'frames');
  if (last.type === 'result') same(last.result, result, 'result');
  assert.equal(asked, batches.length, 'batches');
}

for (const file of files.filter((f) => f.startsWith('tool-'))) {
  const tool = file.slice('tool-'.length, -'.json'.length);
  const recorded = json(`fixtures/golden/${file}`);
  for (const run of recorded.runs) test(`golden ${file}: ${run.name}`, () => replay(recorded, tool.startsWith('lab-') ? tool : `optimize-${tool}`, run));
}

// The same table natively: rust/src/optimizer/grids.rs
test('a grid step next to a power of ten does not depend on the last bit of Math.log10', () => {
  const next = (x, step) => { const v = new DataView(new ArrayBuffer(8)); v.setFloat64(0, x); v.setBigInt64(0, v.getBigInt64(0) + BigInt(step)); return v.getFloat64(0); };
  for (let k = 0; k <= 22; k += 1) {
    const ten = Number(`1e${k}`);
    for (const [raw, want] of [[next(ten, -1), ten], [ten, ten], [next(ten, 1), 2 * ten]]) assert.equal(call('grids.niceStep', { raw }), want, String(raw));
  }
});

test('a failed call throws its own kind of error', () => {
  assert.throws(() => call('nope'), { name: 'Error', message: /no function "nope"/ });
  assert.throws(() => call('js.numStr'), TypeError);
});
