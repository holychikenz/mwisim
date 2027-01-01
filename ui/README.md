# csim React UI — the canonical frontend

A Mantine-based "workbench" UI for the MWI combat simulator, and csim's
only frontend.

## Architecture

```
ui/src/hooks/useSimulation.js ──▶ new Worker(../workers/simWorker.js)
ui/src/hooks/useGameData.js  ──▶ imports ../../src/combatsimulator/data/*.json
ui/src/utils/characterToStore.js ──▶ port of tampermonkey/src/kernel/csim-dto.js
```

- **No server required.** The engine runs in a browser Web Worker using
  the `src/workers/simWorker.js` message protocol (`start_simulation` /
  `simulation_progress` / `simulation_result` / `simulation_error`).
- **The optimisers** (Triggers, Gear, Loadout, Abilities, Progress, Swaps, and the lab's
  Full Run and Lab Builds) are Rust (`rust/src/optimizer/tools`), run in the browser:
  `hooks/useOptimizerRun.js` → `src/workers/optimizerHost.js` → a pool of
  `src/workers/optimizerSim.js` workers on the wasm twin, the only engine.
  See `../docs/engine-retirement/PLAN.md`.
- **Layout**: AppShell workbench — sticky header (zone, tier, duration,
  buffs, All Zones, Run), left rail (party + per-player config), main area
  (results dashboard with tabs).
- **All Zones** sweeps every zone/tier combination in a pool of workers
  (`src/workers/allZonesWorker.js`, one `src/workers/simWorker.js` shard per
  combination) and ranks them by XP/h and effective encounters/hour. See
  [../ALL-ZONES.md](../ALL-ZONES.md).
- **"Load my character"** re-imports a stored character from its game snapshot
  (`src/utils/characterSnapshots.js`, written by the csim-import userscript). Snapshots are also imported by
  themselves (`src/utils/autoImport.js`; off in the settings menu): what was edited or deleted here is kept, and
  party slots are not touched. The member sheet marks each edited loadout and has a button to take the game's version.
- **Iron item times** are computed locally: the snapshot goes through the Rust valuation
  (`rust/crates/mwi-econ`, wasm `item_values`) in a `src/workers/simWorker.js` job. Needs `./build.sh wasm`.

## Commands

```bash
npm install
npm run dev      # http://localhost:5173
npm run build    # production bundle in dist/
npm run lint
npm test         # needs ./build.sh wasm
```

## Engine boundary rules

- The UI only depends on the worker message protocol and the bundled data
  JSON. Engine changes belong in `rust/src/`, in their own commits.
- The import/export "set" format (`utils/importSet.js`) stays compatible with
  upstream's simulator, so sets pasted to and from its users keep working.

## Not yet built

1. **Simulate all labyrinths** — every lab monster × room level 40…220. Copy
   the pool in `src/workers/allZonesWorker.js`, with `labyrinth` in place of
   `zone` in the shard payload.
2. **HP/MP chart** — no engine support (the unused time-series was deleted in audit2-17).
3. **Wipe-events log** — per-death diagnostics (the unread `wipeEvents` was deleted in audit2-5).
4. **Simulate from an uploaded JSON.**
5. **Dungeon start-wave override** — no engine wiring exists yet.
6. **i18n** — the UI is English-only.
