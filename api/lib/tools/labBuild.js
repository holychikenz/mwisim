// =============================================================================
// lab-build — the best build for each ticked labyrinth monster from what the
// character owns (optimizerTool.js): one build per monster, or two with a swap
// floor: the first the fastest on average over the rooms below it, of those that
// meet the target in all of them, and the second for depth beyond. The search
// per build is labSearch.js bestBuild; a few run side by side, since one build's
// batches are smaller than the pool.
// =============================================================================
import { bestBuild, depthRanges, labSetup, MAX_ROUNDS } from '../labSearch.js';
import { Refusal } from '../optimizerTool.js';
import { DEFAULT_SEED_BASE } from '../equipmentScan/scan.js';
import { call } from '../../../shared/wasm.js';

const { LAB_MONSTERS } = call('constants', { module: 'labyrinth' });

const CANCELLED = 'Lab build search cancelled';
const SIDE_BY_SIDE = 4;

function prepare(body) {
  const setup = labSetup(body);
  const asked = new Set(Array.isArray(body.monsters) ? body.monsters.map(String) : LAB_MONSTERS);
  const starts = Math.min(4, Math.max(1, Math.floor(Number(body.starts)) || 2));
  const builds = LAB_MONSTERS.filter((m) => asked.has(m)).flatMap((monster) => depthRanges(setup.swapFloor)
    .map((range) => ({ ...range, id: `${monster}:${range.depth}`, monster, assigned: setup.rooms[monster][range.depth] ?? setup.rooms[monster][0] })));
  return { setup, builds, starts, owned: Array.isArray(body.owned) ? body.owned : [], ownedAbilities: body.ownedAbilities,
    echo: { target: setup.target, swapFloor: setup.swapFloor, attempts: setup.attempts, starts, builds: builds.length, kits: Object.keys(setup.kits).length } };
}

async function run(p, { evaluate, signal, seedBase, onProgress }) {
  const rows = [];
  const steps = p.builds.map(() => 0);
  // Side by side on one pool, whose jobs are told apart by id alone.
  const own = (build) => async (jobs) => (await evaluate(jobs.map((job) => ({ ...job, id: `${build.id}|${job.id}` }))))
    .map((result) => ({ ...result, id: result.id.slice(build.id.length + 1) }));
  // A build's length is not known ahead: its steps count towards the most it can take and it jumps to whole when it ends.
  const longest = p.starts * MAX_ROUNDS * 20;
  const report = (label) => onProgress({ stage: `${rows.length}/${p.builds.length} builds`, label,
    progress: steps.reduce((sum, n) => sum + Math.min(1, n / longest), 0) / p.builds.length });
  const queue = [...p.builds.entries()];
  await Promise.all(Array.from({ length: SIDE_BY_SIDE }, async () => {
    for (let next = queue.shift(); next; next = queue.shift()) {
      const [i, build] = next;
      const name = `${build.monster.split('/').pop().replaceAll('_', ' ')}${build.depth ? ` from floor ${p.setup.swapFloor}` : ''}`;
      const best = await bestBuild({ ...p.setup, ...build, starts: p.starts, owned: p.owned, ownedAbilities: p.ownedAbilities, signal,
        evaluate: own(build), seed: seedBase + i * 1_000_000, onStep: (label) => { steps[i] += 1; report(`${name} · ${label}`); } });
      steps[i] = longest;
      rows.push({ id: build.id, monster: build.monster, depth: build.depth, assigned: build.assigned, ...best });
      report(`${name} · done`);
    }
  }));
  return { rows: p.builds.map((build) => rows.find((row) => row.id === build.id)), ...p.echo };
}

export { prepare as prepareLabBuild, run as runLabBuild };
export default {
  path: 'lab-build',
  preview: (body) => prepare(body).echo,
  plan(body) {
    const prepared = prepare(body);
    if (!prepared.builds.length) throw new Refusal('Tick at least one monster');
    return { start: prepared.echo, evaluator: { ...prepared.setup.evaluator, cancelMessage: CANCELLED },
      run: (io) => run(prepared, { ...io, seedBase: Number(body.seedBase) || DEFAULT_SEED_BASE }) };
  },
};
