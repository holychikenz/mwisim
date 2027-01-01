//! The game-data maps the functions behind `api::call` read, each held once as plain JSON. The engine's own copy is data.rs.

use crate::api::Failure;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::rc::Rc;

/// A copy shares the maps.
#[derive(Clone, Default)]
pub struct Catalog {
    maps: HashMap<String, Rc<Value>>,
}

impl Catalog {
    /// Adds `maps`; one that is here already is kept.
    pub fn load(&mut self, maps: Map<String, Value>) {
        for (name, map) in maps {
            self.maps.entry(name).or_insert_with(|| Rc::new(map));
        }
    }

    pub fn get(&self, name: &str) -> Result<Rc<Value>, Failure> {
        self.maps.get(name).cloned().ok_or_else(|| Failure::Error(format!("csim: the game data {name} is not loaded")))
    }

    /// Every `<name>.json` in `dir`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_dir(dir: &str) -> Result<Catalog, String> {
        let mut maps = Map::new();
        for entry in std::fs::read_dir(dir).map_err(|e| format!("{dir}: {e}"))? {
            let path = entry.map_err(|e| format!("{dir}: {e}"))?.path();
            let (Some(name), Some("json")) = (path.file_stem().and_then(|n| n.to_str()), path.extension().and_then(|x| x.to_str())) else { continue };
            let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            maps.insert(name.into(), serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?);
        }
        let mut catalog = Catalog::default();
        catalog.load(maps);
        Ok(catalog)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loaded_map_is_kept_and_a_missing_one_named() {
        let mut c = Catalog::default();
        for n in [1, 2] {
            c.load(serde_json::from_value(serde_json::json!({ "a": n })).unwrap());
        }
        assert_eq!(*c.get("a").unwrap(), 1);
        assert!(matches!(c.get("b"), Err(Failure::Error(m)) if m.contains("game data b ")));
        assert!(Catalog::from_dir(crate::DATA_DIR).unwrap().get("itemDetailMap").unwrap().is_object());
    }
}
