// =============================================================================
// loadout — optimiser tool (optimizerTool.js). every saved loadout of ONE party member against the one it
// wears now, on shared seeds. The UI sends each loadout as a DTO; this tool
// owns the ids and everything that is the character's rather than the loadout's,
// and labels a loadout whose unpriced food or drink a costed ranking counts as free.
// =============================================================================
import { call } from '../../../shared/wasm.js';
import { subjectTool } from '../optimizerTool.js';
import { estimateWorkload, rankCandidates } from '../equipmentScan/scan.js';

function prepare({ scan }, body) {
  const { candidates, dtos, skipped } = call('tool.loadouts', { body });
  return { candidates, dtos: new Map(candidates.map(({ id }, i) => [id, dtos[i]])), workload: estimateWorkload(candidates.length, scan), echo: { skipped } };
}

const run = (p, { evaluate, signal, onProgress, seedBase, cancelMessage }) => rankCandidates({
  playerDTOs: p.simPlayers, candidates: p.candidates, objective: p.objective, ...p.scan,
  applyCandidate: (dtos, row) => dtos.map((dto, i) => (i === p.subjectIndex ? p.dtos.get(row.id) : dto)),
  evaluate, signal, onProgress, seedBase, cancelMessage,
});

export default subjectTool({ path: 'optimize-loadout', prepare, run,
  cancelMessage: 'Loadout comparison cancelled', emptyError: 'This character has no other saved loadout to compare' });
