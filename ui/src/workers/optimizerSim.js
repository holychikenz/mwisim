// =============================================================================
// optimizerSim — one worker of the in-browser optimiser pool (browserPool.js):
// the browser twin of api/lib/triggerSearch/poolWorker.js. `init` loads the
// wasm twin once; then each `run` is one seeded, scored job
// (rust/src/optimizer/job.rs), answered as a `result`.
// =============================================================================

// Static, and none of them awaits: a module worker drops the messages that arrive while a top-level await is pending.
import gameData from "./gameData.js";
import { loadWasmTwin } from "./twinWasm.js";

onmessage = async ({ data }) => {
    if (data?.type === "init") {
        try {
            await loadWasmTwin();
            postMessage({ type: "ready" });
        } catch (error) {
            postMessage({ type: "init_error", error: error?.message || String(error) });
        }
        return;
    }
    if (data?.type !== "run") return;
    const { job } = data;
    let twin;
    try {
        // Per job, as simWorker.js does per message: after a trap loadWasmTwin() hands back a fresh instance (cached otherwise).
        twin = await loadWasmTwin();
    } catch (error) {
        // No engine is a dead worker, not a failed candidate: browserPool ends it, so its later jobs are not all errors.
        postMessage({ type: "fatal", error: error?.message || String(error) });
        return;
    }
    try {
        if (job.dropCreditCosts) twin.ensureCatalog({ combatMonsterDetailMap: gameData.combatMonsterDetailMap }); // the one map scoring reads
        const { metrics } = twin.call("optimizer.job", { job });
        postMessage({ type: "result", id: job.id, metrics });
    } catch (error) {
        // As poolWorker: a candidate that throws reports and does not compete.
        postMessage({ type: "result", id: job.id, error: error?.message || String(error) });
    }
};
