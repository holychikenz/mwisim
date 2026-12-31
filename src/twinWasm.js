// =============================================================================
// twinWasm — the browser worker's loader for the wasm Rust twin (rust/pkg/,
// built by `./build.sh wasm`). The page needs that build to start at all
// (ui/src/main.jsx); loadWasmTwin() throws if it is missing.
// No top-level await here: it is statically imported by src/worker.js, whose onmessage must be set before any await.
// =============================================================================

import * as dataProvider from "../shared/dataProvider.js";
import { TWIN_DATA_NAMES, bindCalls } from "../shared/twinEngine.js";

const pkg = Object.values(import.meta.glob("../rust/pkg/csim_twin.js", { eager: true }))[0];
// The glue's source, for a fresh module copy after a trap (the glue memoises its instance per module).
const pkgSource = Object.values(import.meta.glob("../rust/pkg/csim_twin.js", { eager: true, query: "?raw", import: "default" }))[0];
const wasmUrl = Object.values(import.meta.glob("../rust/pkg/csim_twin_bg.wasm", { eager: true, query: "?url", import: "default" }))[0];

// dataProvider's export name where it differs from the data file's base name.
const EXPORT_NAME = { enhancementLevelTotalBonusMultiplierTable: "enhancementLevelTotalMultiplierTable" };

let loading = null;
let loads = 0;

/** The wasm backend ({ run(json, onProgress), call(fn, args), ensureCatalog(maps), … }), loaded once per worker, and again after a trap. */
export function loadWasmTwin() {
    loading ??= (async () => {
        if (!pkg || !wasmUrl) throw new Error("The Rust (wasm) engine is not in this build: run ./build.sh wasm ui");
        let mod = pkg;
        if (loads++ > 0) {
            const url = URL.createObjectURL(new Blob([pkgSource], { type: "text/javascript" }));
            try {
                mod = await import(/* @vite-ignore */ url);
            } finally {
                URL.revokeObjectURL(url); // the module is evaluated by now; the URL is only needed to fetch it
            }
        }
        await mod.default({ module_or_path: wasmUrl });
        // shortcut: each worker re-stringifies the 13 maps (~5 ms of a ~20 ms load, measured in Node); pass raw text or a filtered subset (plan R3) if per-worker start-up on wasm starts to matter.
        // The live dataProvider maps, so the twin sees what the rest of this realm sees.
        const data = {};
        for (const name of TWIN_DATA_NAMES) data[name] = dataProvider[EXPORT_NAME[name] ?? name];
        mod.load_data(JSON.stringify(data));
        // The three maps the item valuation and enhancement costing (rust/src/lib.rs item_values,
        // enhance_calculate) read; built on first use, as sim jobs never need them.
        let client = null;
        const clientJson = () => (client ??= JSON.stringify({ actionDetailMap: data.actionDetailMap, itemDetailMap: data.itemDetailMap, enhancementLevelTotalBonusMultiplierTable: data.enhancementLevelTotalBonusMultiplierTable }));
        const mine = loading;
        const guard = (f) => {
            try {
                return f();
            } catch (e) {
                // A trap (Rust panic or abort) leaves this instance unsound: the next load re-instantiates.
                if (e instanceof WebAssembly.RuntimeError && loading === mine) loading = null;
                throw e;
            }
        };
        return {
            run: async (json, onProgress) => guard(() => mod.run(json, onProgress ?? null)),
            // rust/src/api.rs on this instance. An engine worker uses these, never shared/wasm.js: that is the first instance, dead after a trap.
            ...bindCalls((json) => guard(() => mod.call(json))),
            runSync: (json) => guard(() => mod.run(json, null)),
            itemValues: (character, overrides = "") => guard(() => mod.item_values(clientJson(), character, overrides)),
            enhanceConfig: (character) => guard(() => mod.enhance_config(clientJson(), character)),
            enhanceCalculate: (character, body) => guard(() => mod.enhance_calculate(clientJson(), character, body)),
        };
    })();
    loading.catch(() => { loading = null; });
    return loading;
}
