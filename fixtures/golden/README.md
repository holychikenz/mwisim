# What the JavaScript answered

csim's rules were JavaScript until Rust replaced them. These files hold what that code answered, recorded at commit
`9cfb93a`, the last one before the port. They are the proof that the port changed nothing, and only the old code could
record them again: **never edit or re-record one to make a test pass.** When a rule or the game's data changes on purpose,
delete the cases that no longer hold, say so in the commit, and test the new answer in Rust.

| Files | What is in them |
|---|---|
| `*.jsonl` | One call per line: the function, its arguments, and its answer or error. Most names are those of `rust/src/api.rs` |
| `tool-*.json` | Whole runs of the eight tools: the request, each batch of simulations asked for and answered, the frames, the result |
| `builds.json` | Input, not an answer: the players that the eval suite, `twin:check` and the bench simulate |

`"@undefined"`, `"@NaN"`, `"@Infinity"`, `"@-Infinity"` and `"@-0"` stand for what JSON cannot say.

Two tests replay them: `rust/src/golden_tests.rs` natively, and `api/tests/goldenWasm.test.mjs` on the wasm build.

Everything must match exactly, but for p-values and the like: they come from `exp` and `log`, whose last bits are not the
same on every platform (the recording is from macOS), so they may differ by one part in 10¹².

## Two things to know

- **`optimizer.jsonl` line 185 was corrected once** (commit `a098289`). The recording had used one trigger object in two
  places, which its JSON could not show, so no reader of it could give the recorded answer. It was recorded again, from the
  JavaScript, with a copy in the second place: one number changed.
- **`tool-lab-build.json` is compared build by build.** That tool looks for several builds side by side, and the order in
  which their batches interleave is not part of its answer. Each build's own batches, and the result, must match exactly.

The recorder is in the history: `tools/golden/` at `7566ae3`.
