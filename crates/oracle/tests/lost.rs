//! The places the oracle could lose track of something it keeps for itself, held to `lost.txt`.
//! Each message the code gives `lost` is listed, as many times as the code says it, with why it's
//! believed it can't happen, and nothing is listed that the code doesn't say. A refusal that says
//! something was lost, given as one the oracle doesn't model, would be passed over rather than
//! failed, so there's none.

use std::collections::BTreeMap;
use std::path::Path;

/// Each message given after `call` in the Rust files under `dir`, with how many places give it.
fn said(dir: &Path, call: &str, counts: &mut BTreeMap<String, usize>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            said(&path, call, counts)?;
            continue;
        }
        if path.extension().is_none_or(|extension| extension != "rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path)?;
        let mut rest = text.as_str();
        while let Some((_, after)) = rest.split_once(call) {
            let Some((message, next)) = after.split_once('"') else { break };
            *counts.entry(message.to_owned()).or_default() += 1;
            rest = next;
        }
    }
    Ok(())
}

/// What `lost.txt` lists: each message, with how many places say it.
fn listed(list: &str) -> Result<BTreeMap<String, usize>, String> {
    let mut listed = BTreeMap::new();
    for line in list.lines().filter(|line| !line.is_empty() && !line.starts_with('#')) {
        let parts: Vec<&str> = line.split(" | ").collect();
        let [message, why, count] = parts.as_slice() else {
            return Err(format!("lost.txt: `{line}` isn't `what it says | why it can't happen | how many`"));
        };
        if why.trim().is_empty() {
            return Err(format!("lost.txt: `{message}` doesn't say why it can't happen"));
        }
        let Ok(count) = count.parse() else {
            return Err(format!("lost.txt: `{line}` doesn't end with a count"));
        };
        if listed.insert((*message).to_owned(), count).is_some() {
            return Err(format!("lost.txt lists `{message}` twice"));
        }
    }
    Ok(listed)
}

#[test]
fn every_place_the_oracle_could_lose_its_own_is_listed_with_why_it_cant() -> Result<(), String> {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let src = crate_dir.join("src");
    let mut in_code = BTreeMap::new();
    said(&src, "lost(\"", &mut in_code).map_err(|err| err.to_string())?;
    let list = std::fs::read_to_string(crate_dir.join("lost.txt")).map_err(|err| err.to_string())?;
    assert_eq!(
        listed(&list)?,
        in_code,
        "crates/oracle/lost.txt and the code's `lost(...)` calls differ: list each message, with why it can't happen and how many places say it"
    );
    let mut refused = BTreeMap::new();
    said(&src, "unsupported(\"", &mut refused).map_err(|err| err.to_string())?;
    let hidden: Vec<&String> = refused.keys().filter(|why| why.contains(" lost")).collect();
    assert!(
        hidden.is_empty(),
        "these say something was lost, as a refusal the oracle doesn't model: give them `lost`: {hidden:?}"
    );
    Ok(())
}
