//! The engine a gate judges, native or wasm: CSIM_ENGINE, as api/lib/twin/index.mjs reads it.
//!   unset    native when it passes the pow guard, else wasm
//!   native   csim-twin linked into this program
//!   wasm     rust/pkg in Node, through api/wasm-serve.mjs, on V8's own Math

use crate::digest::{plain, sha256};
use csim_twin::api::{self, Session};
use csim_twin::data::GameData;
use csim_twin::{js, DATA_DIR};
use serde_json::{json, Map, Value};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, ChildStdout, Command, Stdio};

/// This checkout.
pub fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(3).expect("rust/crates/csim-tools")
}

/// One of the bundled game-data maps.
pub fn game_data(name: &str) -> Result<Value, String> {
    read_json(&PathBuf::from(format!("{DATA_DIR}/{name}.json")))
}

pub fn read_json(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// The `.json` files of `dir` in the order of their names; none when there is no such directory.
pub fn json_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    files.sort();
    files
}

pub fn base_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Where the random stream starts when nobody seeds it. CSIM_RNG_STATE fixes it, for the recorded command lines (api/tests/goldenWasm.test.mjs).
pub fn random_state() -> u32 {
    std::env::var("CSIM_RNG_STATE").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| RandomState::new().build_hasher().finish() as u32)
}

pub enum Engine {
    Native(Box<(GameData, Session)>),
    /// `<id> <json>` lines each way, as `csim-native serve` has them. The child ends when its input closes.
    Wasm { requests: ChildStdin, replies: BufReader<ChildStdout> },
}

impl Engine {
    pub fn from_env() -> Result<Engine, String> {
        match std::env::var("CSIM_ENGINE").as_deref().unwrap_or("") {
            "" | "auto" => Engine::native().or_else(|why| {
                eprintln!("csim: native engine unavailable ({why}); using wasm (CSIM_ENGINE=wasm silences this)");
                Engine::wasm()
            }),
            "native" => Engine::native(),
            "wasm" => Engine::wasm(),
            "js" => Err("CSIM_ENGINE=js: the JS combat engine was removed; use native or wasm (or leave CSIM_ENGINE unset)".into()),
            other => Err(format!("CSIM_ENGINE must be native or wasm (got \"{other}\")")),
        }
    }

    pub fn native() -> Result<Engine, String> {
        if pow_digest() != V8_POW {
            return Err("pow(x, 1.4) differs from V8's Math.pow; the native engine is not bit-identical on this platform. Use CSIM_ENGINE=wasm.".into());
        }
        Ok(Engine::Native(Box::new((GameData::from_dir(DATA_DIR)?, Session::default()))))
    }

    pub fn wasm() -> Result<Engine, String> {
        if !root().join("rust/pkg/csim_twin_bg.wasm").exists() {
            return Err("csim wasm engine not built: run ./build.sh wasm".into());
        }
        let mut child = Command::new("node").arg(root().join("api/wasm-serve.mjs")).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|e| format!("csim wasm engine: cannot start node: {e}"))?;
        let (Some(requests), Some(replies)) = (child.stdin.take(), child.stdout.take()) else { return Err("csim wasm engine: no pipe to node".into()) };
        Ok(Engine::Wasm { requests, replies: BufReader::new(replies) })
    }

    fn ask(&mut self, body: &str) -> Result<Value, String> {
        let text = match self {
            Engine::Native(engine) => match body.strip_prefix("{\"call\":").and_then(|call| call.strip_suffix('}')) {
                Some(call) => api::call(Some(&engine.0), &mut engine.1, call),
                None => csim_twin::run(&engine.0, body, None),
            },
            Engine::Wasm { requests, replies } => {
                let mut line = String::new();
                let gone = |e: std::io::Error| format!("csim wasm engine: {e}");
                writeln!(requests, "1 {body}").map_err(gone)?;
                if replies.read_line(&mut line).map_err(gone)? == 0 {
                    return Err("csim wasm engine: node ended (its error is above)".into());
                }
                line.split_off(2)
            }
        };
        let reply: Value = serde_json::from_str(&text).map_err(|e| format!("csim engine: {e}"))?;
        if reply["ok"] == true { Ok(reply) } else { Err(js::to_text(reply.get("error"))) }
    }

    /// A function of rust/src/api.rs.
    pub fn call(&mut self, name: &str, args: Value) -> Result<Value, String> {
        Ok(self.ask(&json!({ "call": { "fn": name, "args": args } }).to_string())?["value"].take())
    }

    /// Hands over the game-data maps that calls read.
    pub fn load_catalog(&mut self, names: &[&str]) -> Result<(), String> {
        let maps = names.iter().map(|name| Ok((name.to_string(), game_data(name)?))).collect::<Result<Map<_, _>, String>>()?;
        self.call("catalog.load", json!({ "maps": maps })).map(|_| ())
    }

    /// One simulation from `state` of the random stream: its SimResult, with what JSON cannot say spelled "@NaN" and so on.
    pub fn run(&mut self, mut request: Value, state: u32) -> Result<Value, String> {
        request["rngState"] = state.into();
        Ok(self.ask(&request.to_string())?["simResult"].take())
    }

    /// api/lib/simulator.js runSimulation: `{ players, zone, simulationTimeLimit | maxRuns, maxRunDurationNs, extra, guildBuffs }`.
    pub fn run_simulation(&mut self, options: &Value, state: u32) -> Result<Value, String> {
        let limits = self.call("dungeon.runLimits", options.clone())?;
        let mut buffs = self.call("buffs.buildCommunityBuffs", options.clone())?;
        if let (Some(buffs), Some(guild)) = (buffs.as_array_mut(), options["guildBuffs"].as_array()) {
            buffs.extend(guild.iter().cloned());
        }
        let mut request = json!({ "kind": "zone", "players": options["players"], "partyBuffs": buffs, "zone": options["zone"] });
        if let (Some(request), Value::Object(limits)) = (request.as_object_mut(), limits) {
            request.extend(limits);
        }
        self.run(plain(&request), state)
    }
}

/// The digest of V8's `Math.pow(x, 1.4)` over the samples of [`pow_digest`], on Node 26:
/// `createHash('sha256').update(xs.map((x) => String(Math.pow(x, 1.4))).join()).digest('hex')`.
const V8_POW: &str = "208383b5112a539795387fab461101c51086ed72df6ba5354684d77094475a53";

/// pow is the one function of the platform's maths library that a fight uses, so it is checked before any run.
fn pow_digest() -> String {
    let samples = (0..4096).map(|i| 10.0 + f64::from(i) * 12.2071 + f64::from(i % 97) * 1e-4); // 10 to 50,000
    sha256(samples.map(|x| js::num_str(js::pow(x, 1.4))).collect::<Vec<_>>().join(",").as_bytes())
}
