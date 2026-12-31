// The wasm engine for the gates in rust/crates/csim-tools (src/engine.rs): the line protocol of `csim-native serve`, "<id> <json>" each
// way, over rust/pkg in Node, so that they judge what the page and the userscript run. A trap ends this process, and so the check.

import { readFileSync } from 'node:fs';
import { createInterface } from 'node:readline';

import { call, initSync, load_data, run } from '../rust/pkg/csim_twin.js';
import { TWIN_DATA_NAMES } from '../shared/twinEngine.js';

const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url));
initSync({ module: read('rust/pkg/csim_twin_bg.wasm') });
load_data(`{${TWIN_DATA_NAMES.map((name) => `"${name}":${read(`src/combatsimulator/data/${name}.json`)}`).join()}}`);

for await (const line of createInterface({ input: process.stdin })) {
  const [, id, body] = /^(\d+) (.*)$/.exec(line);
  process.stdout.write(`${id} ${body.startsWith('{"call":') ? call(body.slice('{"call":'.length, -1)) : run(body, null)}\n`);
}
