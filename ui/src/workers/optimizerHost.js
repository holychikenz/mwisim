// =============================================================================
// optimizerHost — the optimiser tools run in the browser, so the UI needs no
// csim API: those in Rust (rust/src/optimizer/tools) through searchLoop.js, the
// rest (api/lib/tools/*.js) through api/lib/optimizerTool.js. postMessage takes
// the frames, and a pool of Web Workers (browserPool.js) runs the simulations.
//
//   in:  { type: 'preview', id, path, body } → { type: 'preview', id, status, json }
//        { type: 'run', path, body }         → { type: 'refused', status, json }
//                                              | { type: 'frame' | 'heartbeat', frame }… then { type: 'done' }
// One run per host; useOptimizerRun starts a fresh host for each.
// =============================================================================

import { call, initWasm } from "../../../shared/wasm.js";

// Loaded after onmessage is set, not by static imports: a module worker drops the messages that arrive while
// its imports evaluate, and api/lib's top-level awaits make that long enough to lose the first request.
// The Rust comes first: the tools read its constants as they load.
const loaded = initWasm().then(() => Promise.all([
    import("../../../api/lib/optimizerTool.js"),
    import("../../../api/lib/triggerSearch/poolCore.js"),
    import("./browserPool.js"),
    import("./searchLoop.js"),
    ...["abilities", "labBuild", "labRun", "swaps", "triggers"].map((name) => import(`../../../api/lib/tools/${name}.js`)),
])).then(([optimizerTool, poolCore, browserPool, searchLoop, ...tools]) => ({
    ...optimizerTool,
    ...poolCore,
    ...browserPool,
    ...searchLoop,
    TOOLS: Object.fromEntries(tools.map(({ default: tool }) => [tool.path, tool])),
}));

// shortcut: the heartbeat proves the host alive, not that a pool job progresses (as the API's SSE heartbeat); add a per-job timeout if a hung candidate shows up.
const HEARTBEAT_MS = 10_000;

onmessage = async ({ data }) => {
    let modules;
    try {
        modules = await loaded;
    } catch (error) {
        // Answered, not dropped: the page would wait on a reply that never comes.
        const failed = { status: 500, json: { success: false, error: `The optimiser failed to load: ${error?.message || error}` } };
        // `loadFailed` tells the page this host is broken, unlike a 500 from a tool whose preview threw.
        postMessage(data?.type === "preview" ? { type: "preview", id: data.id, loadFailed: true, ...failed } : { type: "refused", ...failed });
        // The failed import is cached in `loaded`: end this host so the page's next request gets a fresh one.
        close();
        return;
    }
    const { TOOLS, planTool, previewTool, runPlanned, runSearch, clampPoolSize, browserPoolSize, createBrowserPool } = modules;
    const tool = TOOLS[data?.path];
    const poolSize = clampPoolSize(data?.body?.workers, browserPoolSize());
    // Any path without a JavaScript tool is Rust's, which answers 404 to one it does not know.
    const request = { path: String(data?.path), body: data?.body };
    if (data?.type === "preview") {
        try {
            postMessage({ type: "preview", id: data.id, ...(tool ? previewTool(tool, data.body, poolSize) : call("optimizer.preview", { ...request, poolSize })) });
        } catch (error) {
            // A trap ends the Rust instance this host previews with, so the host goes too: `loadFailed` has the page start another.
            postMessage({ type: "preview", id: data.id, loadFailed: true, status: 500, json: { success: false, error: error?.message || String(error) } });
            close();
        }
        return;
    }
    if (data?.type !== "run") return;
    // A heartbeat, as the API's SSE comments: useOptimizerRun's stall watchdog sees a live host through a long candidate.
    const heartbeat = setInterval(() => postMessage({ type: "heartbeat" }), HEARTBEAT_MS);
    const run = {
        poolSize,
        // Never aborted here: the page cancels by terminating this host, which ends the pool's workers with it.
        signal: new AbortController().signal,
        send: (frame) => postMessage({ type: "frame", frame }),
        createPool: createBrowserPool,
    };
    let refused;
    if (tool) {
        const { planned, ...answer } = planTool(tool, data.body);
        if (planned) await runPlanned(planned, run);
        else refused = answer;
    } else {
        refused = await runSearch({ ...request, ...run });
    }
    clearInterval(heartbeat);
    postMessage(refused ? { type: "refused", ...refused } : { type: "done" });
};
