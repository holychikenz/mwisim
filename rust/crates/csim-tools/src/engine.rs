//! The engine a gate judges, native or wasm: CSIM_ENGINE, as api/lib/twin/index.mjs reads it.
//!   unset    native when it passes the pow guard, else wasm
//!   native   csim-twin linked into this program
//!   wasm     rust/pkg in Node, through api/wasm-serve.mjs, on V8's own Math
//! twin:check opens its two by name ([`Engine::served`]): there native is the process `csim-native serve`, which SCLIRoster runs.

use crate::digest::{plain, sha256};
use csim_twin::api::{self, Session};
use csim_twin::data::GameData;
use csim_twin::{js, DATA_DIR};
use serde_json::{json, Map, Value};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::time::Duration;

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
    Served(Served),
}

/// A program that answers `<id> <json>` lines, as `csim-native serve` does. It ends when its input closes. One that has ended is started
/// again for the next request, so that a crash fails one case and not every case after it.
pub struct Served {
    name: &'static str,
    command: Box<dyn Fn() -> Command>,
    /// No output for this long while busy: it is stalled. For a program that shows progress at least once a second.
    stall: Option<Duration>,
    /// Its pow is the platform's, and nobody has compared that with V8's yet.
    pow_unknown: bool,
    running: Option<(Child, ChildStdin, Receiver<String>)>,
}

impl Served {
    fn new(name: &'static str, stall: Option<Duration>, command: impl Fn() -> Command + 'static) -> Served {
        Served { name, command: Box::new(command), stall, pow_unknown: false, running: None }
    }

    fn start(&self) -> Result<(Child, ChildStdin, Receiver<String>), String> {
        let mut child = (self.command)().stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|e| format!("{}: cannot start: {e}", self.name))?;
        let (Some(requests), Some(output)) = (child.stdin.take(), child.stdout.take()) else { return Err(format!("{}: no pipe", self.name)) };
        let (send, replies) = channel();
        std::thread::spawn(move || BufReader::new(output).lines().map_while(Result::ok).try_for_each(|line| send.send(line)));
        Ok((child, requests, replies))
    }

    fn ask(&mut self, body: &str) -> Result<String, String> {
        let (mut child, mut requests, replies) = match self.running.take() { Some(running) => running, None => self.start()? };
        let _ = writeln!(requests, "1 {body}"); // to a child that has gone: the missing reply says so
        loop {
            match self.stall.map_or_else(|| replies.recv().map_err(|_| RecvTimeoutError::Disconnected), |limit| replies.recv_timeout(limit)) {
                Ok(line) if line.starts_with("1 ~progress ") => {}
                Ok(line) => {
                    self.running = Some((child, requests, replies));
                    return Ok(line.strip_prefix("1 ").unwrap_or(&line).into());
                }
                Err(RecvTimeoutError::Timeout) => {
                    let _ = child.kill().and_then(|_| child.wait());
                    return Err(format!("{}: no output for {} s while busy; child killed", self.name, self.stall.unwrap_or_default().as_secs_f64()));
                }
                Err(RecvTimeoutError::Disconnected) => return Err(format!("{} exited ({})", self.name, child.wait().map_or_else(|e| e.to_string(), ending))),
            }
        }
    }
}

/// An exit code, or the name of a signal.
fn ending(status: ExitStatus) -> String {
    let text = status.to_string(); // "signal: 6 (SIGABRT)"
    status.code().map_or_else(|| text.split(['(', ')']).nth(1).unwrap_or(&text).into(), |code| code.to_string())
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
        guard_pow(pow_samples().map(|x| js::pow(x, 1.4)))?;
        Ok(Engine::Native(Box::new((GameData::from_dir(DATA_DIR)?, Session::default()))))
    }

    pub fn wasm() -> Result<Engine, String> {
        if !root().join("rust/pkg/csim_twin_bg.wasm").exists() {
            return Err("csim wasm engine not built: run ./build.sh wasm".into());
        }
        Ok(Engine::v8())
    }

    /// api/wasm-serve.mjs, which needs no wasm for what V8 itself makes of a selftest.
    pub fn v8() -> Engine {
        Engine::Served(Served::new("csim wasm engine: node", None, || {
            let mut node = Command::new("node");
            node.arg(root().join("api/wasm-serve.mjs"));
            node
        }))
    }

    /// An engine as a process of its own; None for an unknown name.
    pub fn served(name: &str) -> Option<Result<Engine, String>> {
        let bin = root().join("rust/target/release/csim-native");
        match name {
            "native" if !bin.exists() => Some(Err("csim native engine not built: run ./build.sh rust".into())),
            "native" => {
                let mut native = Served::new("csim-native", Some(Duration::from_secs(60)), move || {
                    let mut serve = Command::new(&bin);
                    serve.args(["serve", "--data", DATA_DIR]);
                    serve
                });
                native.pow_unknown = true;
                Some(Ok(Engine::Served(native)))
            }
            "wasm" => Some(Engine::wasm()),
            _ => None,
        }
    }

    /// The reply to one line, which is ok.
    pub fn ask(&mut self, body: &str) -> Result<Value, String> {
        let text = match self {
            Engine::Native(engine) => match body.strip_prefix("{\"call\":").and_then(|call| call.strip_suffix('}')) {
                Some(call) => api::call(Some(&engine.0), &mut engine.1, call),
                None => csim_twin::run(&engine.0, body, None),
            },
            Engine::Served(served) => served.ask(body)?,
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

    /// `pow(x, 1.4)` of each of [`pow_samples`]: an engine's own ("selftest"), or V8's ("expect", of [`Engine::v8`]).
    fn pows(&mut self, kind: &str) -> Result<Vec<f64>, String> {
        let asked = json!({ "seed": 0, "draws": 0, "pow": pow_samples().collect::<Vec<_>>(), "numbers": [] });
        let reply = self.ask(&format!("{{\"{kind}\":{asked}}}"))?;
        Ok(reply["pow"].as_array().into_iter().flatten().map(|x| x.as_f64().unwrap_or(f64::NAN)).collect())
    }

    /// The whole reply to one simulation, or to a batch of them, from `state` of the random stream, which it moves on.
    pub fn reply(&mut self, mut request: Value, state: &mut u32) -> Result<Value, String> {
        if matches!(self, Engine::Served(served) if served.pow_unknown) {
            let pows = self.pows("selftest")?;
            guard_pow(pows.into_iter()).map_err(|e| format!("csim-native: {e}"))?;
            if let Engine::Served(served) = self {
                served.pow_unknown = false;
            }
        }
        request["rngState"] = (*state).into();
        let reply = self.ask(&request.to_string())?;
        *state = js::to_u32(api::to_number(reply.get("rngState")));
        Ok(reply)
    }

    /// One simulation from `state` of the random stream: its SimResult, with what JSON cannot say spelled "@NaN" and so on.
    pub fn run(&mut self, request: Value, mut state: u32) -> Result<Value, String> {
        Ok(self.reply(request, &mut state)?["simResult"].take())
    }

    /// The buffs of every member: `extra` (community buffs, MooPass) and `guildBuffs`.
    pub fn party_buffs(&mut self, options: &Value) -> Result<Value, String> {
        let mut buffs = self.call("buffs.buildCommunityBuffs", options.clone())?;
        if let (Some(buffs), Some(guild)) = (buffs.as_array_mut(), options["guildBuffs"].as_array()) {
            buffs.extend(guild.iter().cloned());
        }
        Ok(buffs)
    }

    /// The request for a zone as a caller words it: `{ players, zone, simulationTimeLimit | maxRuns, maxRunDurationNs, extra, guildBuffs }`.
    /// With `maxRuns`, a dungeon is simulated as that many runs.
    pub fn zone_request(&mut self, options: &Value) -> Result<Value, String> {
        let limits = self.call("dungeon.runLimits", options.clone())?;
        let mut request = json!({ "kind": "zone", "players": options["players"], "partyBuffs": self.party_buffs(options)?, "zone": options["zone"] });
        if let (Some(request), Value::Object(limits)) = (request.as_object_mut(), limits) {
            request.extend(limits);
        }
        Ok(plain(&request))
    }

    pub fn run_simulation(&mut self, options: &Value, state: u32) -> Result<Value, String> {
        let request = self.zone_request(options)?;
        self.run(request, state)
    }
}

/// The digest of V8's `Math.pow(x, 1.4)` over [`pow_samples`], on Node 26 on macOS:
/// `createHash('sha256').update(xs.map((x) => String(Math.pow(x, 1.4))).join()).digest('hex')`.
const V8_POW: &str = "208383b5112a539795387fab461101c51086ed72df6ba5354684d77094475a53";

fn pow_samples() -> impl Iterator<Item = f64> {
    (0..4096).map(|i| 10.0 + f64::from(i) * 12.2071 + f64::from(i % 97) * 1e-4) // 10 to 50,000
}

/// pow is the one function of the platform's maths library that a fight uses, so an engine's is checked before any run: `pows` is its
/// `pow(x, 1.4)` of each sample. V8 uses the platform's too, whose last bit is not the same everywhere: where it is not the recorded one,
/// the V8 at hand decides.
fn guard_pow(pows: impl Iterator<Item = f64>) -> Result<(), String> {
    let pows: Vec<f64> = pows.collect();
    if sha256(pows.iter().map(|x| js::num_str(*x)).collect::<Vec<_>>().join(",").as_bytes()) == V8_POW {
        return Ok(());
    }
    if Engine::v8().pows("expect").map_err(|e| format!("its pow cannot be compared with V8's: {e}"))? == pows {
        return Ok(());
    }
    Err("pow(x, 1.4) differs from V8's Math.pow; the native engine is not bit-identical on this platform. Use CSIM_ENGINE=wasm.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &'static str, stall: u64) -> Served {
        Served::new("sh", Some(Duration::from_millis(stall)), move || {
            let mut sh = Command::new("sh");
            sh.args(["-c", script]);
            sh
        })
    }

    #[test]
    fn an_engine_with_another_pow_is_refused() {
        let pows = || pow_samples().map(|x| js::pow(x, 1.4));
        assert_eq!(guard_pow(pows()), Ok(()));
        assert!(guard_pow(pows().take(4095)).is_err() && guard_pow(pows().enumerate().map(|(i, x)| if i == 9 { x.next_up() } else { x })).is_err());
        let mut sh = shell("read id body; echo \"$id {\\\"ok\\\":true,\\\"pow\\\":[1]}\"", 1000);
        sh.pow_unknown = true;
        assert!(Engine::Served(sh).run(json!({}), 1).unwrap_err().starts_with("csim-native: pow(x, 1.4) differs"));
    }

    #[test]
    fn a_child_that_dies_or_stalls_fails_one_request() {
        let mut sh = shell(r#"while read id body; do case $body in die) exit 3;; abort) kill -ABRT $$;; hang) exec sleep 60;; *) echo "$id ~progress 0.5"; echo "$id got $body";; esac; done"#, 1000);
        assert_eq!(sh.ask("a b"), Ok("got a b".into()));
        assert_eq!(sh.ask("die"), Err("sh exited (3)".into()));
        assert_eq!(sh.ask("c"), Ok("got c".into()));
        assert_eq!(sh.ask("abort"), Err("sh exited (SIGABRT)".into()));
        assert_eq!(sh.ask("hang"), Err("sh: no output for 1 s while busy; child killed".into()));
        assert_eq!(sh.ask("d"), Ok("got d".into()));
    }
}
