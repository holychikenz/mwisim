//! The optimiser: what one simulated candidate is worth (`score`), how sure a difference is (`stats`), one job of its pool (`job`),
//! what a run is fought against (`target`), what the tools read of a request (`tool`), and which equipped pieces to probe (`candidates`), and the tools themselves (`tools`).

pub mod candidates;
pub mod job;
pub mod score;
pub mod stats;
pub mod target;
pub mod tool;
pub mod tools;
