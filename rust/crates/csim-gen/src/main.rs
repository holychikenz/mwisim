//! What csim takes from the game, and what is derived from it.
//!   csim-gen gen [--stdout]              rust/src/generated.rs (gen.rs); ./build.sh gen runs it
//!   csim-gen refresh-data [--check] [dump]   src/combatsimulator/data, from a client dump (data.rs)
//!   csim-gen refresh-icons               ui/public/icons, from the game's live site (icons.rs)
//! It must not depend on csim-twin, which does not compile without generated.rs.

mod data;
mod gen;
mod icons;
#[path = "../../../src/json_text.rs"]
#[allow(dead_code)]
mod json_text;

use serde_json::Value;
use std::path::{Path, PathBuf};

/// The csim checkout.
fn root() -> PathBuf {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    crate_dir.ancestors().nth(3).unwrap_or(crate_dir).to_path_buf()
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

fn read_json(path: &Path) -> Result<Value, String> {
    serde_json::from_str(&read(path)?).map_err(|e| format!("{}: {e}", path.display()))
}

/// The entries of a folder, by name.
fn listed(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = std::fs::read_dir(dir).and_then(|all| all.map(|e| Ok(e?.path())).collect::<Result<Vec<_>, _>>());
    let mut all = entries.map_err(|e| format!("{}: {e}", dir.display()))?;
    all.sort();
    Ok(all)
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension().is_some_and(|e| e == extension)
}

fn data_dir() -> PathBuf {
    root().join("src/combatsimulator/data")
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().any(|a| a == name);
    let done = match args.first().map(String::as_str) {
        Some("gen") => gen::run(flag("--stdout")),
        Some("refresh-data") => data::run(args[1..].iter().find(|a| !a.starts_with("--")).map(String::as_str), flag("--check")),
        Some("refresh-icons") => icons::run(),
        _ => {
            eprintln!("usage: csim-gen gen [--stdout] | refresh-data [--check] [dump] | refresh-icons");
            std::process::exit(2);
        }
    };
    if let Err(message) = done {
        eprintln!("csim-gen: {message}");
        std::process::exit(1);
    }
}
