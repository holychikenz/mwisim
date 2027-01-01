//! The optimiser: what one simulated candidate is worth (`score`), how sure a difference is (`stats`), one job of its pool (`job`),
//! what a run is fought against (`target`), what the tools read of a request (`tool`), which equipped pieces and levels to probe
//! (`candidates`, `progress`), what else to try on one player and the search through it (`ability`, `swap`, `descent`), which trigger values to try and how
//! far they reach (`params`, `grids`, `bounds`), the paired run (`scan`), how deep a labyrinth loadout goes and the best build for a room (`lab`), what runs it on a pool that is not ours (`exec`), and the tools themselves (`tools`).

pub mod ability;
pub mod bounds;
pub mod candidates;
pub mod descent;
pub mod exec;
pub mod grids;
pub mod job;
pub mod lab;
pub mod params;
pub mod progress;
pub mod scan;
pub mod search;
pub mod score;
pub mod stats;
pub mod swap;
pub mod target;
pub mod tool;
pub mod tools;
