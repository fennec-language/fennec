//! The oracle's rules that give the compiled program as their reason, each tagged with what it
//! rests on: claims of `docs/language.md`, `harness` for how the oracle runs a program, or
//! `unpromised` and a name in `unpromised.txt`. A comment that mentions the compiled program has a
//! `Rests on:` line, each claim it names is on the page, and `unpromised.txt` lists each name the
//! code gives, as many times as the code gives it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The files that compare the oracle with the compiled program, rather than model the language:
/// what they say of the compiled program is how the comparing goes.
const COMPARING: [&str; 3] = ["main.rs", "report.rs", "lib.rs"];

/// Each comment of the Rust files under `dir`, a run of lines that start alike, with where it is.
fn comments(dir: &Path, top: bool, found: &mut Vec<(String, Vec<String>)>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        if path.is_dir() {
            comments(&path, false, found)?;
            continue;
        }
        if path.extension().is_none_or(|extension| extension != "rs")
            || (top && COMPARING.contains(&name.as_str()))
        {
            continue;
        }
        let text = std::fs::read_to_string(&path)?;
        let mut lines = text.lines().map(str::trim).enumerate().peekable();
        while let Some((at, line)) = lines.next() {
            if !line.starts_with("//") {
                continue;
            }
            let start: String = line.chars().take(3).collect();
            let mut comment = vec![line.to_owned()];
            while let Some((_, next)) = lines.next_if(|(_, next)| next.starts_with(&start)) {
                comment.push(next.to_owned());
            }
            found.push((format!("{}:{}", path.display(), at + 1), comment));
        }
    }
    Ok(())
}

/// What `unpromised.txt` lists: each name, with how many rules rest on it.
fn listed(list: &str) -> Result<BTreeMap<String, usize>, String> {
    let mut listed = BTreeMap::new();
    for line in list.lines().filter(|line| !line.is_empty() && !line.starts_with('#')) {
        let parts: Vec<&str> = line.split(" | ").collect();
        let [name, what, count] = parts.as_slice() else {
            return Err(format!("unpromised.txt: `{line}` isn't `name | what the oracle does | how many`"));
        };
        if what.trim().is_empty() {
            return Err(format!("unpromised.txt: `{name}` doesn't say what the oracle does"));
        }
        let Ok(count) = count.parse() else {
            return Err(format!("unpromised.txt: `{line}` doesn't end with a count"));
        };
        if listed.insert((*name).to_owned(), count).is_some() {
            return Err(format!("unpromised.txt lists `{name}` twice"));
        }
    }
    Ok(listed)
}

#[test]
fn every_rule_resting_on_the_compiled_program_says_what_it_rests_on() -> Result<(), String> {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let page =
        std::fs::read_to_string(crate_dir.join("../../docs/language.md")).map_err(|err| err.to_string())?;
    let claims: BTreeSet<&str> = page
        .split("<!-- claim: ")
        .skip(1)
        .filter_map(|rest| rest.split_once(" -->").map(|(id, _)| id))
        .collect();
    let mut found = Vec::new();
    comments(&crate_dir.join("src"), true, &mut found).map_err(|err| err.to_string())?;
    let mut untagged = Vec::new();
    let mut unpromised = BTreeMap::new();
    for (place, comment) in &found {
        let rests: Vec<&str> =
            comment.iter().filter_map(|line| line.split_once("Rests on: ").map(|(_, rest)| rest)).collect();
        if rests.is_empty() {
            if comment.iter().any(|line| line.to_lowercase().contains("compiled")) {
                untagged.push(place.as_str());
            }
            continue;
        }
        for rest in rests {
            let Some(rest) = rest.strip_suffix('.') else {
                return Err(format!("{place}: `Rests on: {rest}` doesn't end with a full stop"));
            };
            if rest == "harness" {
                continue;
            }
            if let Some(name) = rest.strip_prefix("unpromised ") {
                *unpromised.entry(name.to_owned()).or_default() += 1;
                continue;
            }
            for id in rest.split(", ") {
                if !claims.contains(id) {
                    return Err(format!(
                        "{place}: it rests on `{id}`, which no claim of docs/language.md is"
                    ));
                }
            }
        }
    }
    assert!(
        untagged.is_empty(),
        "these mention the compiled program but don't say what they rest on: end each with `Rests on:` and the claims, `harness` or `unpromised NAME`: {untagged:?}"
    );
    let list = std::fs::read_to_string(crate_dir.join("unpromised.txt")).map_err(|err| err.to_string())?;
    assert_eq!(
        listed(&list)?,
        unpromised,
        "crates/oracle/unpromised.txt and the code's `Rests on: unpromised` names differ: list each, with what the oracle does and how many rules rest on it"
    );
    Ok(())
}
