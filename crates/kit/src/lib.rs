//! Fennec projects. A kit is a folder with a `kit.toml` and its code under `src`, where
//! `src/main.fen` holds `main` and the module `enemies.ai` is the file `src/enemies/ai.fen`.
//!
//! Loading reads a file and everything it imports, checks the imports, and merges the files
//! into one module that the checker and the compiler take as they take a single file. Every file is parsed at its own byte offset, so `Program::sources` can say which
//! file a diagnostic is in.

// A hash map's order changes with every process, so iterating one would make what the compiler
// emits, or the order it checks in, differ from run to run. Iterate a sorted copy or a BTreeMap.
#![deny(clippy::iter_over_hash_type)]

mod embed;
mod init;
mod kept;
mod load;
mod names;

pub use load::PACK_LOCK;
mod scope;
mod starter;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use fennec_syntax::{Blob, Diagnostic, Kind, Module, Sources};

pub use fennec_deps::{Dependency, Manifest, Source, valid_name};
pub use init::{GUIDANCE, Guidance, Initialized, init};
pub use kept::{Compare, KeptLoad, Used, load_keeping};
pub use starter::create;

/// A program ready to check and run: every file merged into one module.
#[derive(Clone, Debug)]
pub struct Program {
    pub module: Module,
    /// Every file, for rendering diagnostics against the file they point into.
    pub sources: Sources,
    /// The kit's `kit.toml`, when the program is a kit rather than a single file.
    pub manifest: Option<Manifest>,
    /// The files `embed` read, since a change to one changes the program.
    pub embedded: Vec<Embedded>,
    /// Where a kit's modules are, and how messages show that, for looking in the ones not loaded.
    pub kit_src: Option<(PathBuf, String)>,
    /// The files loaded from other kits, as messages show them, with the kit each is from.
    pub dependency_files: HashMap<String, FromKit>,
}

/// The kit a dependency's file is from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FromKit {
    /// The name it's imported by.
    pub kit: String,
    /// Whether `kit.lock` pins it to a commit, so nobody here can change it.
    pub pinned: bool,
}

/// What a problem in a pinned dependency's files says in place of a fix.
pub const IN_A_DEPENDENCY: &str = "this is in a kit this one depends on, which no tool changes: the kit changed or is broken, and it isn't handed more than it had without a reason. Move its pin with `fennec update` to a commit where it isn't, or tell its author";

/// A file `embed` read, and what it held then.
#[derive(Clone, Debug)]
pub struct Embedded {
    pub path: PathBuf,
    pub data: Blob,
}

impl Program {
    /// This program with `module` in place of its own, which isn't copied.
    #[must_use]
    pub fn with_module(&self, module: Module) -> Program {
        Program {
            module,
            sources: self.sources.clone(),
            manifest: self.manifest.clone(),
            embedded: self.embedded.clone(),
            kit_src: self.kit_src.clone(),
            dependency_files: self.dependency_files.clone(),
        }
    }

    /// Whether something at `span` is in this kit's own files, rather than a dependency's, whose
    /// lints aren't for this kit to act on.
    #[must_use]
    pub fn is_own(&self, span: fennec_syntax::Span) -> bool {
        self.sources.file_at(span).is_none_or(|(file, ..)| !self.dependency_files.contains_key(file))
    }

    /// Makes each problem in a dependency's files one with no fix, saying the kit changed or is
    /// broken, and drops any fix that would change a dependency's file. A tool never changes
    /// another kit: `fennec fix` once handed a pinned kit the program's `Fs`, by the fix the error
    /// itself offered, and left the store unlike its pin. A kit named by `path` has no pin, and is
    /// often this one's neighbour, so a problem there keeps saying what to write.
    pub fn no_fixes_in_dependencies(&self, diagnostics: &mut [Diagnostic]) {
        for diagnostic in diagnostics {
            let file = self.sources.file_at(diagnostic.span).map(|(file, ..)| file);
            if let Some(from) = file.and_then(|file| self.dependency_files.get(file)) {
                diagnostic.fixes.clear();
                diagnostic.hint = None;
                // What a kit is handed is said of the kit, by its name.
                if diagnostic.kind() != Some(&Kind::Receives) {
                    diagnostic.message = as_in_its_kit(&diagnostic.message, &from.kit);
                }
                if from.pinned {
                    diagnostic.help = Some(IN_A_DEPENDENCY.to_owned());
                } else if let Some(help) = &mut diagnostic.help {
                    *help = as_in_its_kit(help, &from.kit)
                        .replace("`fennec fix`", "`fennec fix` in that kit's own folder");
                }
            } else if diagnostic.fixes.iter().any(|edit| !self.is_own(edit.span)) {
                diagnostic.fixes.clear();
            }
        }
    }

    /// The problems as a command shows them, with those in a dependency's files offering no fix:
    /// see `no_fixes_in_dependencies`.
    #[must_use]
    pub fn render(&self, diagnostics: &[Diagnostic]) -> String {
        let mut told = diagnostics.to_vec();
        self.no_fixes_in_dependencies(&mut told);
        self.sources.render_all(&told)
    }

    /// The changed files a tool may write: this kit's own, never a dependency's.
    #[must_use]
    pub fn own_changes(&self, changed: Vec<(String, String)>) -> Vec<(String, String)> {
        changed.into_iter().filter(|(file, _)| !self.dependency_files.contains_key(file)).collect()
    }

    /// The file of the kit that gives a type this method with `extend`, which this program didn't
    /// load, as messages show it, with its module's name. `who` is how a message names the type.
    #[must_use]
    pub fn extension_elsewhere(&self, who: &str, method: &str) -> Option<(String, String)> {
        let (src, shown_src) = self.kit_src.as_ref()?;
        let names_it =
            |name: &str| who.split(|c: char| !c.is_alphanumeric() && c != '_').any(|word| word == name);
        let mut modules = Vec::new();
        load::find_modules(src, &mut Vec::new(), &mut modules);
        modules.sort();
        modules.into_iter().find_map(|module| {
            let mut path = src.clone();
            path.extend(&module);
            path.set_extension("fen");
            let text = std::fs::read_to_string(path).ok()?;
            if !text.contains("extend ") {
                return None;
            }
            let extends = fennec_syntax::parse(&text).ok()?.items.iter().any(|item| match item {
                fennec_syntax::Item::Extend(extension) => {
                    names_it(&extension.name) && extension.methods.iter().any(|def| def.name == method)
                }
                _ => false,
            });
            extends.then(|| (format!("{shown_src}{}.fen", module.join("/")), module.join(".")))
        })
    }

    /// The files `embed` read, by a name no module has, with a hash for their text.
    #[must_use]
    pub fn embedded_texts(&self) -> Vec<(String, String)> {
        self.embedded.iter().map(|file| (embedded_name(&file.path), file.data.hash().to_hex())).collect()
    }
}

/// What a problem says in `kit`'s own file, where its names are written without it: `Lost`, not
/// `wire.Lost`.
fn as_in_its_kit(said: &str, kit: &str) -> String {
    let named = format!("{kit}.");
    let mut out = String::with_capacity(said.len());
    let mut left = said;
    while let Some((before, after)) = left.split_once(&named) {
        out.push_str(before);
        let whole = !out.ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '/'));
        let a_name = after.starts_with(|c: char| c.is_alphabetic() || c == '_');
        if !(whole && a_name) {
            out.push_str(&named);
        }
        left = after;
    }
    out + left
}

/// How the caches name a file `embed` read, next to a kit's modules.
#[must_use]
pub fn embedded_name(path: &Path) -> String {
    format!("{EMBEDDED}{}", path.display())
}

/// What starts the name of a file `embed` read.
pub const EMBEDDED: &str = "embed:";

/// What a failed read or write says to a person, in words: what went wrong, with none of the
/// system's codes. Rust's own text ends in `(os error 2)`, which tells a newcomer nothing.
#[must_use]
pub fn io_said(err: &std::io::Error) -> String {
    use std::io::ErrorKind;
    match err.kind() {
        ErrorKind::NotFound => "there's no such file or folder".to_owned(),
        ErrorKind::PermissionDenied => "this user isn't allowed to".to_owned(),
        ErrorKind::IsADirectory => "it's a folder, not a file".to_owned(),
        ErrorKind::NotADirectory => "part of the path is a file, not a folder".to_owned(),
        ErrorKind::InvalidData => "it isn't UTF-8 text".to_owned(),
        _ => {
            let said = err.to_string();
            match said.rsplit_once(" (os error ") {
                Some((words, _)) if said.ends_with(')') => words.to_owned(),
                _ => said,
            }
        }
    }
}

/// A folder `embed_folder` reads, from one listing of it: the names it reads, sorted, leaving out
/// hidden ones, and what it's noted as, so the caches look at it as it does.
///
/// The note says what each name is, since what's read through a link is noted by where it led: a
/// link pointed elsewhere, a link made a file, or a folder made a file, is seen here, in the folder.
/// Each name is a letter for what it is, `f` a file, `d` a folder or `l` a link, then the name and
/// a zero byte, and for a link where it leads and a zero byte. No name or target holds a zero byte,
/// so no note reads two ways, whatever a name holds.
///
/// # Errors
/// When the folder, or where a link in it leads, can't be read.
pub fn folder_listing(folder: &Path) -> std::io::Result<(Vec<String>, Vec<u8>)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else { continue };
        if !name.starts_with('.') {
            found.push((name, entry.file_type()?));
        }
    }
    found.sort_by(|(one, _), (other, _)| one.cmp(other));
    let mut noted = Vec::new();
    for (name, kind) in &found {
        let letter = if kind.is_symlink() {
            b'l'
        } else if kind.is_dir() {
            b'd'
        } else {
            b'f'
        };
        noted.push(letter);
        noted.extend_from_slice(name.as_bytes());
        noted.push(0);
        if kind.is_symlink() {
            noted.extend_from_slice(std::fs::read_link(folder.join(name))?.as_os_str().as_encoded_bytes());
            noted.push(0);
        }
    }
    Ok((found.into_iter().map(|(name, _)| name).collect(), noted))
}

/// Where loading starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    /// `main` and what it imports, for running.
    Main,
    /// Every file of the kit.
    Everything,
    /// Every file of the kit, with the examples in its doc comments as tests, for running them.
    Tests,
}

/// Loads a program from a `.fen` file, or from a kit's folder or any folder inside it.
/// `shown_as` is how messages name `path`. Errors come back rendered, ready to print.
pub fn load(path: &Path, shown_as: &str, entry: Entry) -> Result<Program, String> {
    load_with(path, shown_as, entry, &Overlay::new()).map_err(|problems| problems.render())
}

/// The text of every file a program's tests can see: all of a kit's by module name, read
/// without parsing them, or a single file's and what it imports by path. None if they can't be read or loaded,
/// which loading it properly will explain. The files `embed` reads count too, so a kit that might
/// use it is loaded after all.
pub fn all_texts(path: &Path) -> Option<Vec<(String, String)>> {
    let shown = path.to_string_lossy();
    if path.is_dir() {
        let mut texts = load::kit_texts(path)?;
        if texts.iter().any(|(_, text)| text.contains("embed_file(") || text.contains("embed_folder(")) {
            texts.extend(load(path, &shown, Entry::Everything).ok()?.embedded_texts());
        }
        return Some(texts);
    }
    let program = load(path, &shown, Entry::Everything).ok()?;
    let files = program.sources.files().map(|(path, text)| (path.to_owned(), text.to_owned()));
    Some(files.chain(program.embedded_texts()).collect())
}

/// Where each file of a kit is, by module name, with the manifest as `kit.toml`. None if `dir`
/// isn't in a kit.
pub fn kit_paths(dir: &Path) -> Option<Vec<(String, PathBuf)>> {
    load::kit_paths(dir)
}

/// Loads some of a kit's modules and everything they import, by their names.
pub fn load_modules(dir: &Path, shown_as: &str, modules: &[String]) -> Result<Program, Problems> {
    load::kit_modules(dir, shown_as, modules, &Overlay::new())
}

/// Like `load_modules`, with the examples in the doc comments of what's loaded as tests.
pub fn load_modules_to_test(dir: &Path, shown_as: &str, modules: &[String]) -> Result<Program, Problems> {
    load::kit_modules_to_test(dir, shown_as, modules)
}

/// Like `load_modules`, reading the files in `overlay` from it rather than from disk.
pub fn load_modules_with(
    dir: &Path,
    shown_as: &str,
    modules: &[String],
    overlay: &Overlay,
) -> Result<Program, Problems> {
    load::kit_modules(dir, shown_as, modules, overlay)
}

/// Text to read in place of files on disk, by path: an editor's unsaved changes. A path is
/// matched exactly as loading builds it, from the folder it's given.
pub type Overlay = HashMap<PathBuf, String>;

/// Like `load`, reading the files in `overlay` from it rather than from disk, and giving
/// back what went wrong as diagnostics rather than rendered.
pub fn load_with(path: &Path, shown_as: &str, entry: Entry, overlay: &Overlay) -> Result<Program, Problems> {
    load_either(path, shown_as, entry, overlay, load::Keeping::default())
}

/// Like `load_with`, giving the program back even when its files use names they don't import, or
/// import what isn't there: an editor still has something to say about the rest of it. None when
/// a file doesn't parse or can't be found.
pub fn load_despite_names(path: &Path, shown_as: &str, entry: Entry, overlay: &Overlay) -> Option<Program> {
    let keeping = load::Keeping { despite_names: true, ..load::Keeping::default() };
    load_either(path, shown_as, entry, overlay, keeping).ok()
}

fn load_either(
    path: &Path,
    shown_as: &str,
    entry: Entry,
    overlay: &Overlay,
    keeping: load::Keeping<'_>,
) -> Result<Program, Problems> {
    let loaded = if path.is_dir() {
        load::kit(path, shown_as, entry, overlay, keeping)
    } else {
        load::file(path, shown_as, entry, overlay, keeping)
    };
    loaded.map(|(program, _)| program)
}

/// Whether `program`, loaded from `path` as `shown_as` with `Entry::Main`, holds every file of its
/// kit, so that it's just what `Entry::Everything` would load: the same files, visited in the same
/// order. A single file loads the same either way.
#[must_use]
pub fn holds_every_file(program: &Program, path: &Path, shown_as: &str) -> bool {
    !path.is_dir() || load::holds_every_file(program, path, shown_as)
}

/// Parses kept from earlier loads, by what was parsed, for loading to use rather than parsing a
/// file again: a parse of the same text is the same module, wherever among a program's files it is.
pub trait Parses: Send + Sync {
    /// The module the text whose hash is `text`, shown as `shown`, parses to at `base`, if a
    /// parse of it is kept.
    fn kept(&self, text: &fennec_blake3::Hash, shown: &str, doc_examples: bool, base: u32) -> Option<Module>;

    /// Keeps the module the text whose hash is `text` parsed to at `base`.
    fn keep(&self, text: &fennec_blake3::Hash, shown: &str, doc_examples: bool, base: u32, module: &Module);
}

/// Where loading finds and keeps parses, once `keep_parses_in` says.
static PARSES: std::sync::OnceLock<Box<dyn Parses>> = std::sync::OnceLock::new();

/// Has every load in this process find and keep its files' parses in `parses`. Only the first
/// call does anything.
pub fn keep_parses_in(parses: Box<dyn Parses>) {
    let _ = PARSES.set(parses);
}

/// Why a program couldn't be loaded.
#[derive(Clone, Debug, Default)]
pub struct Problems {
    /// The files read before the problems were found.
    pub sources: Sources,
    /// Problems in those files, like a parse error, an import of nothing or a bad `kit.toml`.
    pub diagnostics: Vec<Diagnostic>,
    /// Problems with no place in a file, like a missing `kit.toml`, already rendered.
    pub unplaced: Vec<String>,
}

impl Problems {
    fn unplaced(message: String) -> Self {
        Problems { unplaced: vec![message], ..Problems::default() }
    }

    /// Every problem, rendered, ready to print.
    pub fn render(&self) -> String {
        if self.unplaced.is_empty() {
            self.sources.render_all(&self.diagnostics)
        } else {
            self.unplaced.concat()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::as_in_its_kit;

    #[test]
    fn a_kits_own_names_are_said_without_it() {
        for (said, own) in [
            ("`wire.sent` can fail with wire.Lost", "`sent` can fail with Lost"),
            ("list[wire.Lost | cable.wire.Lost]", "list[Lost | cable.wire.Lost]"),
            ("`hardwire.Lost` in src/wire.fen, from wire. Then /wire.d", ""),
        ] {
            let own = if own.is_empty() { said } else { own };
            assert_eq!(as_in_its_kit(said, "wire"), own);
        }
    }
}
