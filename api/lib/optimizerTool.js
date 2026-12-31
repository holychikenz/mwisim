// =============================================================================
// optimizerTool — the optimiser tools that are still JavaScript, without a transport. Each tool
// (api/lib/tools/*.js) is { path, preview(body), plan(body) }; previewTool and
// planTool answer a request body, and runPlanned runs a plan on any pool,
// sending the frames `start`, `progress`, `result`, `error` / `cancelled`. The
// UI's in-browser host drives them (ui/src/workers/optimizerHost.js:
// postMessage over Web Workers running the wasm twin), and the api tests drive
// them on the worker_threads pool (triggerSearch/pool.js). Nothing here may import Node: the browser bundles it.
// =============================================================================

import { makePoolEvaluator } from './triggerSearch/poolCore.js';
import { DEFAULT_SEED_BASE, setup as readRequest } from './optimizerRules.js';

/** A request the tool refuses: answered as { success: false, error, ...extra } with `status`, never as a run. Rust's refusals have the same two fields. */
export class Refusal extends Error {
  constructor(message, { status = 400, ...extra } = {}) {
    super(message);
    this.status = status;
    this.extra = extra;
  }
}

const refused = (error) => ({ status: error.status, json: { success: false, error: error.message, ...error.extra } });

/** A tool's preview as { status, json }: 200 with poolSize, its refusal, or 500 when it throws. A trap in Rust is thrown on: it ends the realm's instance. */
export function previewTool(tool, body, poolSize) {
  try {
    return { status: 200, json: { success: true, ...tool.preview(body ?? {}), poolSize } };
  } catch (error) {
    if (error instanceof WebAssembly.RuntimeError) throw error;
    return error.status !== undefined ? refused(error) : { status: 500, json: { success: false, error: error.message } };
  }
}

/** A tool's run plan, { planned }; or { status, json } when it is refused or its setup throws (a hostile body: 400). */
export function planTool(tool, body) {
  try {
    return { planned: tool.plan(body ?? {}) };
  } catch (error) {
    return error.status !== undefined ? refused(error) : { status: 400, json: { success: false, error: error.message } };
  }
}

/** The evaluator's run-wide arguments for a prepared run. */
export const evaluatorArgs = (p, cancelMessage) => ({ zoneConfig: p.target.zone, labyrinthConfig: p.target.labyrinth,
  extraBuffs: p.extraBuffs, consumableCosts: p.consumableCosts, dropCreditCosts: p.dropCreditCosts, ...(cancelMessage ? { cancelMessage } : {}) });

/**
 * Run a plan from planTool on a pool from `createPool(poolSize)`, sending every frame through `send`. Never throws:
 * a cancellation (an AbortError) is a `cancelled` frame, any other failure an `error` frame. The pool is destroyed after.
 */
export async function runPlanned(planned, { createPool, poolSize, send, signal }) {
  let pool = null;
  try {
    pool = await createPool(poolSize);
    send({ type: 'start', poolSize, ...planned.start });
    const evaluate = makePoolEvaluator({ pool, ...planned.evaluator, signal });
    const result = await planned.run({ evaluate, signal, onProgress: (progress) => send({ type: 'progress', ...progress }) });
    send({ type: 'result', result });
  } catch (error) {
    send(error?.name === 'AbortError' ? { type: 'cancelled', error: error.message } : { type: 'error', error: error.message });
  } finally {
    await pool?.destroy();
  }
}

/**
 * The tool for one that ranks replacements for ONE member of the party,
 * players[subjectIndex]: Abilities and Swaps. The tool supplies
 *   prepare(base, body) → { candidates, workload, refusal?, echo?, ...its own state }
 *     (refusal: why this run must not start — the preview echoes it, the run is refused with it)
 *   run(prepared, { evaluate, signal, onProgress, seedBase, cancelMessage }) → result
 * and this owns the evaluator's arguments and the echo; validation, the target, buffs and costs are Rust's
 * (rust/src/optimizer/tool.rs Setup).
 */
export function subjectTool({ path, prepare, run, cancelMessage, emptyError }) {
  // May throw on a hostile body; previewTool and planTool catch it.
  const setup = (body) => {
    const base = readRequest(body, true);
    return { ...base, ...prepare(base, body) };
  };
  // What the panel and the results describe the run by. Never the DTOs.
  const echo = (p) => ({ objective: p.objective, target: p.target, reportedMetrics: p.reportedMetrics,
    consumableCostsKnown: p.consumableCostsKnown, subjectIndex: p.subjectIndex, scan: p.scan, workload: p.workload,
    candidates: p.candidates.length, refusal: p.refusal ?? null, ...p.echo });

  return {
    path,
    preview: (body) => echo(setup(body)),
    plan(body) {
      const prepared = setup(body);
      if (prepared.refusal || !prepared.candidates.length) throw new Refusal(prepared.refusal || emptyError);
      return {
        start: echo(prepared),
        evaluator: evaluatorArgs(prepared, cancelMessage),
        run: async ({ evaluate, signal, onProgress }) => ({
          ...(await run(prepared, { evaluate, signal, cancelMessage, onProgress, seedBase: Number(body.seedBase) || DEFAULT_SEED_BASE })),
          ...echo(prepared),
        }),
      };
    },
  };
}
