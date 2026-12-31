// csim's rules in Rust (rust/src/api.rs), for the page. main.jsx awaits the wasm before anything that imports this.
import { call } from '../../shared/wasm.js';

export const { DEFAULT_SUPPLIES, LAB_MONSTERS, LAB_SKILLS, MAX_FLOOR, TORCH_PRESERVE } = call('constants', { module: 'labyrinth' });
/** The deepest floor whose every room is at or under `level` (0: none). */
export const floorCleared = (level) => call('lab.floorCleared', { level });
