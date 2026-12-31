# csim — MWI combat simulator

Engine: the Rust twin in `rust/` (native for Node, wasm for the UI; the JS
engine was deleted, docs/engine-retirement/PLAN.md). Game data in
`src/combatsimulator/data/`, React UI in `ui/`, the in-process simulator API
(`api/lib/simulator.js`) and tests in `api/`. Everything builds through
`./build.sh` (`./build.sh rust wasm` for the engine):

```bash
./build.sh            # install, generate, build the UI (ui/dist/)
./build.sh check      # what CI runs
cd ui && npm run dev  # http://localhost:5173
```

## Layout

| Path | What is in it |
|---|---|
| `rust/src/` | The engine (`run`) and every rule around it as JSON calls (`api.rs`); native and wasm. `rust/crates/mwi-econ`: item values, enhancing, alchemy. `rust/crates/csim-tools`: the command line and the gates `sim:check`, `lab:check` and `eval:check` |
| `src/combatsimulator/data/` | The game's own data, and nothing else. SCLIRoster, cow-server and MWIX read it here |
| `ui/` | The page. Its web workers are in `ui/src/workers/`: `simWorker.js` runs one simulation, `multiWorker.js` and `allZonesWorker.js` spread many over a pool of it, `twinWasm.js` loads the engine into each |
| `api/` | The tests, the parity gates, and the few files SCLIRoster imports (`api/lib/`) |
| `shared/` | The JavaScript side of calling Rust (`wasm.js`, `twinEngine.js`), and two files that SCLIRoster imports. Each header says when it can go |

## Labyrinth tools

Under the Lab target, on top of the single-room tools:

- **Full Run** (`rust/src/optimizer/tools/lab_run.rs`): the highest level every room, skilling included, still meets a target at
  (average clear time or clear chance), and how deep that carries a run on its torches and shrouds, rushing for the exit up
  to a set floor, with the chests it finds.
- **Lab Builds** (`rust/src/optimizer/tools/lab_build.rs`): the best build per monster from owned gear and abilities, one or two per
  monster with a swap floor: below it the fastest on average over the rooms a run clears, from it on the deepest.

Room loadouts, crates and lab-shop levels come from the game through `userscript/csim-import.user.js` 0.5.0 or later; talismans need 0.6.0.
In Full Run, a skill's name opens its gear, which can be changed for the lab only, and the community buff levels can be set.
The maze, its loot and the skilling odds are the Rust module `rust/src/labyrinth.rs` (`csim_twin::labyrinth`, public, so
cow-server can call it too); the searches are `rust/src/optimizer/lab.rs`.

## Refreshing game data

`src/combatsimulator/data/*.json` is the game's own catalogue, one file per
top-level key of the `init_client_data` message. MWIX captures that message in
a live game tab and the webapp writes it to `cowstuff/milkyway_client_info.json`;
this repo is refreshed from that file and from nothing else:

```bash
csim-gen() { cargo run --release --locked -q --manifest-path rust/Cargo.toml -p csim-gen -- "$@"; }
csim-gen refresh-data --check   # what would change
csim-gen refresh-data           # write
csim-gen refresh-icons          # the game's icons, from its live site
./build.sh gen                  # generated tables follow the data
./build.sh check                # then read any red case
```

The last two steps are not optional (and `check` fails when a new entity has no icon). The generated tables are a pure function
of this data, and the eval baseline in `fixtures/eval/` was recorded against
the old numbers, so a game patch lands as a failing check. That failure is the
point: read it, decide whether it is the game or a bug, and only then
`npm run eval:record` in `api/`.

Pass a path to refresh from a dump elsewhere. Nothing is auto-discovered, which
is what keeps test-server data out of the bundle.

The Dragon/Constellation patch mechanics and their open `[U]` assumptions are in `PATCH-DRAGON-CONSTELLATION.md`.

See `ui/README.md` and `MWIX-RELATIONSHIP.md` for more.
