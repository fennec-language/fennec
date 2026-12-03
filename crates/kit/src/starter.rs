//! `fennec new` and `fennec init`: a starter kit to build on.

use std::path::Path;

/// Creates a kit in a new folder `dir`, named after the folder as `fennec init` names one: `my-game`
/// is the kit `my_game` (#3004). Gives the kit's name.
pub fn create(dir: &Path) -> Result<String, String> {
    let folder = dir.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let name = crate::init::kit_name(&folder).map_err(|why| format!("`{folder}` can't name a kit: {why}"))?;
    if dir.exists() {
        return Err(format!("{} already exists", dir.display()));
    }
    write(dir, &name)?;
    for (file, text) in [("AGENTS.md", crate::GUIDANCE.to_owned()), (".gitignore", ignored(&name))] {
        std::fs::write(dir.join(file), text)
            .map_err(|err| format!("couldn't write {}: {err}", dir.join(file).display()))?;
    }
    Ok(name)
}

/// A new kit's `.gitignore`: the program `fennec build` makes, named after the kit, in the folder
/// it's run in, so a build's program isn't committed by `git add .`. `fennec init` writes none, as
/// a folder that's there may have its own.
fn ignored(name: &str) -> String {
    format!("# The program `fennec build` makes.\n/{name}\n/{name}.exe\n")
}

/// Writes a kit called `name` into `dir`, which needn't exist yet.
pub(crate) fn write(dir: &Path, name: &str) -> Result<(), String> {
    let files = [
        ("kit.toml", manifest(name)),
        ("src/main.fen", MAIN.replace("NAME", name)),
        ("src/greeting.fen", GREETING.to_owned()),
    ];
    for (path, text) in files {
        let path = dir.join(path);
        let written = match path.parent() {
            Some(parent) => std::fs::create_dir_all(parent).and_then(|()| std::fs::write(&path, text)),
            None => std::fs::write(&path, text),
        };
        written.map_err(|err| format!("couldn't write {}: {err}", path.display()))?;
    }
    Ok(())
}

/// A new kit's `kit.toml`, with a dependency's line to copy, commented out, under `[dependencies]`
/// (#3004).
fn manifest(name: &str) -> String {
    format!(
        "name = \"{name}\"\nversion = \"0.1.0\"\nfennec = \"{}\"\n\n[dependencies]\n{DEPENDENCY_EXAMPLE}",
        made_by()
    )
}

const DEPENDENCY_EXAMPLE: &str =
    "# A kit this one uses, from git, pinned to the commit `git ls-remote <its address> HEAD` gives:
# physics = { git = \"https://example.com/physics\", commit = \"<the commit's whole hash>\" }
";

/// The version of Fennec a new kit asks for: this one's, or `dev` for a build the launcher runs as
/// `dev`, of which there's no release to run (see `fennec toolchain link`).
fn made_by() -> &'static str {
    let linked = std::env::var_os("FENNEC_LINKED_AS");
    if linked.as_deref() == Some(std::ffi::OsStr::new(fennec_deps::manifest::DEV)) {
        fennec_deps::manifest::DEV
    } else {
        env!("CARGO_PKG_VERSION")
    }
}

const MAIN: &str = "from greeting import greet

# main is handed what the program may use: here, standard output.
def main(stdout: Stdout):
    stdout.print(greet(\"NAME\"))
";

const GREETING: &str = "## A greeting for `name`.
def greet(name: str) -> str:
    return f\"Hello from {name}!\"

test \"greeting names who it greets\":
    assert greet(\"fox\") == \"Hello from fox!\"
";

#[cfg(test)]
mod tests {
    /// What `fennec new` writes checks as Fennec of 2026-11-11, with nothing the migration would
    /// rewrite: it's the first Fennec a new kit's author, or an AI, reads and copies.
    #[test]
    fn the_starter_is_in_the_new_forms() {
        let text =
            format!("{}\n{}", super::GREETING, super::MAIN.replace("from greeting import greet\n", ""));
        let mut sources = fennec_syntax::Sources::new();
        let base = sources.add("starter.fen", &text);
        let module = fennec_syntax::parse_at(&text, base).unwrap();
        assert!(fennec_check::check(&module).is_ok(), "{text}");
        let old: Vec<String> =
            fennec_check::migration_fixes(&module, &sources).into_iter().map(|found| found.message).collect();
        assert!(old.is_empty(), "{old:?}");
    }

    /// A new kit's `kit.toml` reads with no dependency, and its commented line, once a commit's
    /// whole hash is put in and the `#` taken off, is one: what it shows is what kit.toml takes.
    #[test]
    fn the_starters_dependency_line_is_one_kit_toml_takes() {
        let text = super::manifest("arena");
        let manifest =
            fennec_deps::manifest::parse(&text, 0).map_err(|errors| format!("{errors:?}")).unwrap();
        assert!(manifest.dependencies.is_empty(), "{text}");
        let line = text.lines().find(|line| line.starts_with("# physics = ")).unwrap_or_default();
        let hash = "3f9c2a1e7b4d3f9c2a1e7b4d3f9c2a1e7b4d3f9c";
        let uncommented =
            text.replace(line, &line.replacen("# ", "", 1).replace("<the commit's whole hash>", hash));
        let manifest =
            fennec_deps::manifest::parse(&uncommented, 0).map_err(|errors| format!("{errors:?}")).unwrap();
        let names: Vec<&str> =
            manifest.dependencies.iter().map(|dependency| dependency.name.as_str()).collect();
        assert_eq!(names, ["physics"], "{uncommented}");
    }
}
