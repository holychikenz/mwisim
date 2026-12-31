//! The optimiser: what one simulated candidate is worth (`score`), how sure a difference is (`stats`), one job of its pool (`job`),
//! what a run is fought against (`target`), what the tools read of a request (`tool`), which equipped pieces and levels to probe
//! (`candidates`, `progress`), the paired run (`scan`), what runs it on a pool that is not ours (`exec`), and the tools themselves (`tools`).

pub mod candidates;
pub mod exec;
pub mod job;
pub mod progress;
pub mod scan;
pub mod score;
pub mod stats;
pub mod target;
pub mod tool;
pub mod tools;
