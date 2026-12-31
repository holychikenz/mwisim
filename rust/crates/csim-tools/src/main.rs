//! csim-tools: csim's command line and the gates that judge its engine. api/package.json has their npm names; `cli` is api/cli.js.
//!   csim-tools cli [options]      one simulation (cli.rs)
//!   csim-tools sim check|record   fixtures/sim, bit for bit (sim.rs)
//!   csim-tools lab check|record   fixtures/lab, against the live game (lab.rs)
//!   csim-tools eval check|record  fixtures/eval, the evaluation corpus (eval.rs)
//! CSIM_ENGINE=native|wasm picks the engine (engine.rs).

/// `writeln!` for a report: a reader that has gone away (`| head`) does not stop the check, whose exit code still counts.
macro_rules! say {
    ($out:expr) => { let _ = writeln!($out); };
    ($out:expr, $($text:tt)*) => { let _ = writeln!($out, $($text)*); };
}

mod cases;
mod cli;
mod digest;
mod engine;
mod eval;
mod lab;
mod sim;

use std::io::{stderr, stdout};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (command, rest) = args.split_first().map_or(("", &[][..]), |(c, rest)| (c.as_str(), rest));
    let (out, err) = (&mut stdout(), &mut stderr());
    std::process::exit(match command {
        "cli" => cli::run(rest, engine::Engine::from_env, engine::random_state(), out, err),
        "sim" => sim::run(rest, out, err),
        "lab" => lab::run(rest, out, err),
        "eval" => eval::run(rest, out, err),
        _ => {
            eprintln!("usage: csim-tools cli|sim|lab|eval ...");
            2
        }
    });
}
