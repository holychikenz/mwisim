// =============================================================================
// searchLoop — a search that lives in Rust (rust/src/optimizer/exec.rs), driven
// from here. Rust says what to send and what to simulate; this side does both
// and hands the results back, until Rust says the search has ended.
// =============================================================================

import { call } from "../../../shared/wasm.js";

/**
 * Steps search `handle` to its end: its frames to `send`, its batches to `evaluate(jobs) → results`, several at once if it asks for
 * several. The last frame is a `result`, an `error`, or once `signal` aborts `cancelled`. Throws only what `send`, `evaluate` or a
 * trap in Rust does, and the search is then gone.
 */
export function stepSearch(handle, { evaluate, send, signal }) {
    return new Promise((resolve, reject) => {
        let over = false;
        const fail = (error) => {
            if (over) return;
            over = true;
            drop(handle);
            reject(error);
        };
        // Called as each batch comes back and not from a loop over them all: the next step then runs at once, as an await in a JavaScript
        // search did, and searches side by side keep the order fixtures/golden/tool-lab-build.json recorded.
        const step = (done) => {
            if (over) return;
            try {
                const { events, finished } = call("search.step", { handle, done, abort: !!signal?.aborted });
                over = finished;
                for (const { frame, batch, jobs } of events) {
                    if (frame) send(frame);
                    else evaluate(jobs).then((results) => step([{ batch, results }]), fail);
                }
                if (finished) resolve();
            } catch (error) {
                over = false; // a last frame that could not be sent
                fail(error);
            }
        };
        signal?.addEventListener("abort", () => step([]), { once: true });
        step([]);
    });
}

/** Forgets a search, if it is still there. */
export function drop(handle) {
    try {
        call("search.drop", { handle });
    } catch {
        // After a trap the whole instance is gone, the search with it.
    }
}

/**
 * Runs the tool at `path` on a pool from `createPool(poolSize)`, sending every frame through `send`. Answers undefined after a run,
 * which never throws, or `{ status, json }` for a request that is refused. The pool is destroyed either way.
 */
export async function runSearch({ path, body, createPool, poolSize, send, signal }) {
    let search;
    try {
        search = call("search.start", { path, body });
    } catch (error) {
        return { status: 400, json: { success: false, error: error.message } };
    }
    const { handle, start, ...refused } = search;
    if (!handle) return refused;
    let pool = null;
    try {
        pool = await createPool(poolSize);
        send({ type: "start", poolSize, ...start });
        await stepSearch(handle, { evaluate: (jobs) => pool.run(jobs), send, signal });
    } catch (error) {
        drop(handle); // if it never began
        send({ type: "error", error: error.message });
    } finally {
        await pool?.destroy();
    }
}
