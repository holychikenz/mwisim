//! src/combatsimulator/data/*.json, refreshed from a client dump.
//!
//! Every file there is named after a top-level key of the game's `init_client_data` message, so a refresh is a copy per key. MWIX captures the
//! message and cow-server writes it to `milkyway_client_info.json`; this is the only way from that file to csim's copy. The dump's path is given
//! or the default, never looked for, so the test server's data comes in only when someone names it.
//!
//! The whole dump is checked before any file is written: a key that is missing, or whose type differs from the current file's, refuses it all.
//! A file is written only if its content differs, so a dump that was only written differently touches nothing; and it is written as
//! `JSON.stringify(value, null, 4)`, the format these files have always had, with the final newline where the file had one.
//!
//! The generated tables follow the data and the eval baseline was recorded on the old numbers: hence the reminder at the end, and README
//! "Refreshing game data".

use crate::json_text::json;
use crate::{data_dir, has_extension, listed, read, root, write};
use serde_json::Value;
use std::path::Path;

struct Refreshed {
    version: String,
    timestamp: String,
    updated: Vec<String>,
    unchanged: Vec<String>,
}

fn kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
        Value::String(_) => "string",
        Value::Number(_) => "number",
        Value::Bool(_) => "boolean",
    }
}

fn refresh(dump_path: &Path, data_dir: &Path, check: bool) -> Result<Refreshed, String> {
    let parse = |text: &str, path: &Path| serde_json::from_str::<Value>(text).map_err(|e| format!("{}: {e}", path.display()));
    let dump = parse(&read(dump_path)?, dump_path)?;
    let text = |key: &str| dump.get(key).map_or("undefined".into(), |v| v.as_str().map_or_else(|| json(v, None), String::from));
    if dump["type"] != "init_client_data" {
        return Err(format!("{}: not an init_client_data dump (type={})", dump_path.display(), text("type")));
    }

    let (mut plan, mut problems, mut unchanged) = (Vec::new(), Vec::new(), Vec::new());
    for path in listed(data_dir)?.into_iter().filter(|f| has_extension(f, "json")) {
        let key = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let Some(new) = dump.get(&key) else {
            problems.push(format!("{key} missing from the dump"));
            continue;
        };
        let current = read(&path)?;
        let old = parse(&current, &path)?;
        if kind(new) != kind(&old) {
            problems.push(format!("{key} is {}, was {}", kind(new), kind(&old)));
        } else if json(&old, None) == json(new, None) {
            unchanged.push(format!("{key}.json"));
        } else {
            plan.push((format!("{key}.json"), path, json(new, Some(4)) + if current.ends_with('\n') { "\n" } else { "" }));
        }
    }
    if !problems.is_empty() {
        return Err(format!("{}: refusing a partial refresh, nothing written — {}", dump_path.display(), problems.join("; ")));
    }
    if !check {
        for (_, path, text) in &plan {
            write(path, text)?;
        }
    }
    Ok(Refreshed { version: text("gameVersion"), timestamp: text("versionTimestamp"), updated: plan.into_iter().map(|p| p.0).collect(), unchanged })
}

pub fn run(dump: Option<&str>, check: bool) -> Result<(), String> {
    let default = root().with_file_name("cowstuff").join("milkyway_client_info.json");
    let dump_path = dump.map_or(default.as_path(), Path::new);
    let r = refresh(dump_path, &data_dir(), check)?;
    println!("source {}", dump_path.display());
    println!("  gameVersion {} ({})", r.version, r.timestamp);
    for file in &r.updated {
        println!("  {}: {file}", if check { "would update" } else { "updated" });
    }
    println!("{} changed, {} unchanged", r.updated.len(), r.unchanged.len());
    if !r.updated.is_empty() && !check {
        println!("\nThe refresh is not finished. Next:");
        println!("  ./build.sh gen      # generated tables follow the data");
        println!("  ./build.sh check    # a red eval case is a real behaviour change:");
        println!("                      # read it, then `npm run eval:record` in api/ if it is the game, not a bug");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A data folder and a dump: one map of the same content, NOT in the house format, and one stale.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let folder = Folder(std::env::temp_dir().join(format!("csim-refresh-{}-{name}", std::process::id())));
            std::fs::create_dir_all(folder.0.join("data")).unwrap();
            folder.put("data/sameMap.json", r#"{"a":{"n":1}}"#);
            folder.put("data/staleMap.json", "{\n    \"a\": 1\n}");
            folder.put("dump.json", r#"{"type":"init_client_data","gameVersion":"v1.20261113.0","sameMap":{"a":{"n":1}},"staleMap":{"b":2,"10":[],"9":{},"crit":0.00008,"big":1e21,"whole":3.0}}"#);
            folder
        }
        fn put(&self, file: &str, text: &str) {
            std::fs::write(self.0.join(file), text).unwrap();
        }
        fn get(&self, file: &str) -> String {
            std::fs::read_to_string(self.0.join(file)).unwrap()
        }
        fn refresh(&self, check: bool) -> Result<Refreshed, String> {
            refresh(&self.0.join("dump.json"), &self.0.join("data"), check)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    // refreshData: content-equal files are left byte-for-byte alone;
    // refreshData: a changed file is rewritten in the house format
    #[test]
    fn a_changed_file_is_written_in_the_house_format_and_no_other() {
        let f = Folder::new("changed");
        let r = f.refresh(false).unwrap();
        assert_eq!((r.updated, r.unchanged, r.version, r.timestamp), (vec!["staleMap.json".to_string()], vec!["sameMap.json".to_string()], "v1.20261113.0".into(), "undefined".into()));
        assert_eq!(f.get("data/sameMap.json"), r#"{"a":{"n":1}}"#);
        // node -e of JSON.stringify(JSON.parse(…), null, 4): integer keys first, the game's own number text where JavaScript has it.
        assert_eq!(f.get("data/staleMap.json"), "{\n    \"9\": {},\n    \"10\": [],\n    \"b\": 2,\n    \"crit\": 0.00008,\n    \"big\": 1e+21,\n    \"whole\": 3\n}");
        f.put("data/staleMap.json", "{}\n");
        f.refresh(false).unwrap();
        assert!(f.get("data/staleMap.json").ends_with("3\n}\n"), "a final newline stays");
        assert_eq!(f.refresh(false).unwrap().updated.len(), 0);
    }

    // refreshData: a key absent from the dump refuses the refresh and writes nothing;
    // refreshData: a dump with one key null and one missing writes nothing
    #[test]
    fn a_bad_dump_writes_nothing() {
        let f = Folder::new("bad");
        f.put("data/goneMap.json", "{}");
        let before = f.get("data/staleMap.json");
        assert!(f.refresh(false).err().unwrap().ends_with("refusing a partial refresh, nothing written — goneMap missing from the dump"));
        f.put("dump.json", r#"{"type":"init_client_data","sameMap":{"a":{"n":1}},"staleMap":null}"#);
        assert!(f.refresh(false).err().unwrap().ends_with("— goneMap missing from the dump; staleMap is null, was object"));
        assert_eq!((f.get("data/staleMap.json"), f.get("data/goneMap.json")), (before, "{}".into()));
    }

    // refreshData: --check writes nothing
    #[test]
    fn a_check_writes_nothing() {
        let f = Folder::new("check");
        let before = f.get("data/staleMap.json");
        assert_eq!(f.refresh(true).unwrap().updated, ["staleMap.json"]);
        assert_eq!(f.get("data/staleMap.json"), before);
    }

    // refreshData: a non-client dump is refused
    #[test]
    fn another_message_is_refused() {
        let f = Folder::new("other");
        f.put("dump.json", r#"{"type":"init_character_data"}"#);
        assert!(f.refresh(false).err().unwrap().ends_with("not an init_client_data dump (type=init_character_data)"));
    }
}
