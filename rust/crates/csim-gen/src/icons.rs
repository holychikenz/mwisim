//! The game's icons, into ui/public/icons/<family>/<slug>.svg.
//!
//! The game draws every icon from hash-named SVG sprites (one `<symbol id=slug>` each) listed in its main JS chunk. Each symbol is
//! self-contained, so it is written as a file of its own and the UI downloads only the icons it shows (cow-server's item_icons.rs cuts them the
//! same way). Run after a game patch. Everything is downloaded and checked before the old icons are replaced.

use crate::{root, write};
use std::path::Path;
use std::process::Command;

const GAME: &str = "https://www.milkywayidle.com";
/// Avatars, chat icons, logos and shop upgrades have no counterpart in the simulator.
const FAMILIES: [&str; 8] = ["items", "abilities", "combat_monsters", "actions", "skills", "misc", "buffs", "achievements"];

/// What stands between each `open` in a text and the `close` after it, if anything does.
fn between<'a>(text: &'a str, open: &'a str, close: char) -> impl Iterator<Item = &'a str> {
    text.split(open).skip(1).filter_map(move |rest| rest.split_once(close).map(|(found, _)| found)).filter(|found| !found.is_empty())
}

/// The attributes ` name="value"` of a text: where each is, from the space before it, and its value.
fn attributes<'a>(text: &'a str, name: &str) -> Vec<(usize, usize, &'a str)> {
    let open = format!("{name}=\"");
    let found = text.match_indices(&open).filter_map(|(at, _)| {
        let space = text[..at].chars().next_back().filter(|c| c.is_whitespace())?;
        let value = text[at + open.len()..].split_once('"')?.0;
        Some((at - space.len_utf8(), at + open.len() + value.len() + 1, value))
    });
    found.collect()
}

/// A sprite's symbols as (slug, SVG file). An error for a symbol that would not draw alone.
fn slice_sprite(sprite: &str) -> Result<Vec<(String, String)>, String> {
    let mut icons: Vec<(String, String)> = Vec::new();
    for rest in sprite.split("<symbol").skip(1).filter(|rest| !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')) {
        let Some((attrs, (body, _))) = rest.split_once('>').and_then(|(attrs, rest)| Some((attrs, rest.split_once("</symbol>")?))) else { continue };
        let id = attributes(attrs, "id").iter().map(|a| a.2).find(|id| !id.is_empty()).unwrap_or("undefined");
        // The slug becomes a file name, so nothing but the game's own alphabet is accepted.
        if attributes(attrs, "id").is_empty() || !id.bytes().all(|c| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'_')) {
            return Err(format!("unexpected symbol id: {id}"));
        }
        let own = attributes(body, "id");
        if let Some(other) = between(body, "url(#", ')').chain(between(body, "href=\"#", '"')).find(|r| !own.iter().any(|o| o.2 == *r)) {
            return Err(format!("{id} references #{other}, which is outside its symbol"));
        }
        let mut kept = attrs.to_string();
        let mut cut = [attributes(attrs, "id"), attributes(attrs, "xmlns")].concat();
        cut.sort_by_key(|a| std::cmp::Reverse(a.0));
        cut.iter().for_each(|(from, to, _)| kept.replace_range(from..to, ""));
        let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\"{kept}>{body}</svg>");
        if !icons.iter().any(|(slug, _)| slug == id) {
            icons.push((id.into(), svg));
        }
    }
    if icons.is_empty() || icons.len() != sprite.matches("<symbol").count() {
        return Err(format!("sliced {} symbols; the sprite's format has changed", icons.len()));
    }
    Ok(icons)
}

/// The first `<before><hash><after>` in a text.
fn hashed(text: &str, before: &str, after: &str) -> Option<String> {
    text.split(before).skip(1).find_map(|rest| {
        let hash = &rest[..rest.find(|c: char| !matches!(c, 'a'..='z' | '0'..='9')).unwrap_or(rest.len())];
        (!hash.is_empty() && rest[hash.len()..].starts_with(after)).then(|| format!("{before}{hash}{after}"))
    })
}

/// Every family's icons, by way of `get`, which downloads a path of the game's site.
fn download(get: &dyn Fn(&str) -> Result<String, String>) -> Result<Vec<(&'static str, Vec<(String, String)>)>, String> {
    let chunk = hashed(&get("")?, "/static/js/main.", ".chunk.js").ok_or("no main JS chunk on the game page")?;
    let js = get(&chunk)?;
    let family = |family: &'static str| {
        let file = hashed(&js, &format!("static/media/{family}_sprite."), ".svg").ok_or_else(|| format!("no {family} sprite in {chunk}"))?;
        Ok((family, slice_sprite(&get(&format!("/{file}"))?)?))
    };
    FAMILIES.into_iter().map(family).collect()
}

fn curl(url: &str) -> Result<String, String> {
    let done = Command::new("curl").args(["-fsSL", url]).output().map_err(|e| format!("curl: {e}"))?;
    if !done.status.success() {
        return Err(format!("{url}: {}", String::from_utf8_lossy(&done.stderr).trim()));
    }
    String::from_utf8(done.stdout).map_err(|e| format!("{url}: {e}"))
}

fn replace(out: &Path, families: &[(&str, Vec<(String, String)>)]) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("{}: {e}", out.display());
    if out.exists() {
        std::fs::remove_dir_all(out).map_err(failed)?;
    }
    for (family, icons) in families {
        std::fs::create_dir_all(out.join(family)).map_err(failed)?;
        for (slug, svg) in icons {
            write(&out.join(family).join(format!("{slug}.svg")), svg)?;
        }
        println!("{family}: {}", icons.len());
    }
    Ok(())
}

pub fn run() -> Result<(), String> {
    replace(&root().join("ui/public/icons"), &download(&|path| curl(&format!("{GAME}{path}")))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    // icons: sliceSprite cuts standalone SVGs and refuses dangling references and odd ids
    #[test]
    fn a_sprite_is_cut_into_files_that_draw_alone() {
        let cut = |inner: &str| slice_sprite(&format!("<svg>{inner}</svg>"));
        assert_eq!(
            cut("<symbol fill=\"none\" viewBox=\"0 0 5 5\" id=\"a_1\" xmlns=\"x\"><g clip-path=\"url(#c)\"/><use xlink:href=\"#c\"/><clipPath id=\"c\"/></symbol>").unwrap(),
            [("a_1".to_string(), "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" fill=\"none\" viewBox=\"0 0 5 5\"><g clip-path=\"url(#c)\"/><use xlink:href=\"#c\"/><clipPath id=\"c\"/></svg>".to_string())]
        );
        let refused = |inner: &str, why: &str| assert!(cut(inner).unwrap_err().contains(why), "{inner}");
        refused("<symbol id=\"a\"><g clip-path=\"url(#c)\"/></symbol>", "a references #c, which is outside its symbol");
        refused("<symbol id=\"a\"><use href=\"#b\"/></symbol>", "outside its symbol");
        refused("<symbol id=\"../a\"></symbol>", "unexpected symbol id: ../a");
        refused("<symbol viewBox=\"0\"></symbol>", "unexpected symbol id: undefined");
        refused("", "format has changed");
        refused("<symbol id=\"a\"></symbol><symbol id=\"a\"></symbol>", "sliced 1 symbols");
        refused("<symbol id=\"a\"></symbol><symbol id=\"b\">", "sliced 1 symbols");
    }

    #[test]
    fn the_sprites_are_found_from_the_game_page() {
        let site = |path: &str| -> Result<String, String> {
            Ok(match path {
                "" => "<script src=\"/static/js/main.X.chunk.js\"></script><script src=\"/static/js/main.1ab.chunk.js\"></script>".into(),
                "/static/js/main.1ab.chunk.js" => FAMILIES.map(|f| format!("e.p+\"static/media/{f}_sprite.9f.svg\"")).join(";"),
                _ => {
                    let family = path.strip_prefix("/static/media/").and_then(|p| p.strip_suffix("_sprite.9f.svg")).ok_or(format!("{path}: 404"))?;
                    format!("<svg><symbol id=\"{family}_1\"></symbol></svg>")
                }
            })
        };
        let all = download(&site).unwrap();
        assert_eq!(all.iter().map(|(f, icons)| (*f, icons[0].0.clone())).collect::<Vec<_>>(), FAMILIES.map(|f| (f, format!("{f}_1"))));
        assert_eq!(download(&|_| Ok(String::new())).unwrap_err(), "no main JS chunk on the game page");
        assert_eq!(download(&|path| if path.is_empty() { site(path) } else { Ok("static/media/items_sprite.svg".into()) }).unwrap_err(), "no items sprite in /static/js/main.1ab.chunk.js");
    }
}
