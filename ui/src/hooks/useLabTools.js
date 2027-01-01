// The two labyrinth tools (rust/src/optimizer/tools/lab_run.rs, lab_build.rs). The transport and state live in useOptimizerRun,
// shared with the other optimiser tools.
import { useOptimizerRun } from './useOptimizerRun.js';

const RUN = { endpoint: '/api/lab-run', kind: 'labRun', name: 'The full run' };
const BUILD = { endpoint: '/api/lab-build', kind: 'labBuild', name: 'The lab build search' };

export const useLabRun = () => useOptimizerRun(RUN);
export const useLabBuild = () => useOptimizerRun(BUILD);
