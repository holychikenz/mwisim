#!/usr/bin/env node
// The command line, `node api/cli.js --help`: starts rust/crates/csim-tools (src/cli.rs) with the same arguments, terminal and exit code.

import { spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const program = fileURLToPath(new URL('../rust/target/release/csim-tools', import.meta.url));
if (!existsSync(program)) {
  console.error('csim command line not built: run ./build.sh rust');
  process.exit(1);
}
const { status, signal, error } = spawnSync(program, ['cli', ...process.argv.slice(2)], { stdio: 'inherit' });
if (error) console.error(`csim command line: ${error.message}`);
if (signal) process.kill(process.pid, signal);
process.exitCode = status ?? 1;
