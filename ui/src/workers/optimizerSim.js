// =============================================================================
// optimizerSim — one worker of the in-browser optimiser pool (browserPool.js):
// the browser twin of api/lib/triggerSearch/poolWorker.js. `init` loads the
// wasm twin once; then each `run` is one seeded,
// scored job (api/lib/triggerSearch/runJob.js), answered as a `result`.
// =============================================================================

import { setTwinBackend } from "../../../shared/twinEngine.js";
import { loadWasmTwin } from "./twinWasm.js";

// Loaded after onmessage is set: a module worker drops the messages (here `init`)
// that arrive while a top-level await in its imports is pending.
const loaded = import("../../../api/lib/triggerSearch/runJob.js");

onmessage = async ({ data }) => {
    if (data?.type === "init") {
        try {
            await loaded;
            await loadWasmTwin();
            postMessage({ type: "ready" });
        } catch (error) {
            postMessage({ type: "init_error", error: error?.message || String(error) });
        }
        return;
    }
    if (data?.type !== "run") return;
    let runJob, twin;
    try {
        ({ runJob } = await loaded);
        // Per job, as simWorker.js does per message: after a trap loadWasmTwin() hands back a fresh instance (cached otherwise).
        twin = await loadWasmTwin();
    } catch (error) {
        // No engine is a dead worker, not a failed candidate: browserPool ends it, so its later jobs are not all errors.
        postMessage({ type: "fatal", error: error?.message || String(error) });
        return;
    }
    try {
        setTwinBackend(twin);
        const { metrics } = await runJob(data.job, twin);
        postMessage({ type: "result", id: data.job.id, metrics });
    } catch (error) {
        // As poolWorker: a candidate that throws reports and does not compete.
        postMessage({ type: "result", id: data.job.id, error: error?.message || String(error) });
    }
};
