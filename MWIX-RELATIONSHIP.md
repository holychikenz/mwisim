# csim ↔ MWIX

csim began as a fork of [shykai/MWICombatSimulatorTest](https://github.com/shykai/MWICombatSimulatorTest).
Its engine is now Rust (`rust/`), and MWIX, the userscript in `cowstuff/tampermonkey/`, embeds that engine as wasm.

- `cowstuff/tampermonkey/build_twin.py` copies `csim_twin.js` and `csim_twin_bg.wasm` from csim's `rust/pkg/`
  (`$MWIX_CSIM_DIR`, else the nearest `csim/`) into the bundle. It refuses a build older than csim's Rust sources:
  run `./build.sh wasm` here first.
- MWIX calls two exports only, `load_data` and `run`. **Changing either, or what `run` takes and answers, changes MWIX.**
- `./build.sh wasm-engine` builds `rust/pkg-engine/`: the same file names with those two exports alone, at under half
  the size. MWIX does not read it yet; that takes a change of folder in `build_twin.py`.

How the JavaScript engine was retired: `docs/engine-retirement/PLAN.md`.
