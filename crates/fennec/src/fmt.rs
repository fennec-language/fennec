//! `fennec fmt`: formats files in place, or with `--check` lists the ones that aren't
//! formatted. A folder means every `.fen` file under it. With no path, it formats the kit
//! around the current folder, or the current folder if it isn't in a kit.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Folders a walk never goes into: build output and hidden folders like `.git`.
const SKIPPED: [&str; 2] = ["target", "node_modules"];

pub(crate) fn fmt(args: &[&str]) -> ExitCode {
    let check = args.contains(&"--check");
    let mut paths: Vec<&str> = args.iter().copied().filter(|arg| *arg != "--check").collect();
    if let Some(flag) = paths.iter().find(|arg| arg.starts_with('-')) {
        eprintln!("error: `fennec fmt` has no option `{flag}`; it has one style and only `--check`");
        return ExitCode::from(2);
    }
    let kit = kit_root(Path::new("."));
    if paths.is_empty() {
        paths.push(kit.as_deref().and_then(Path::to_str).unwrap_or("."));
    }
    let mut files = Vec::new();
    for path in &paths {
        if let Err(err) = collect(Path::new(path), true, &mut files) {
            eprintln!("error: couldn't read {path}: {}", fennec_kit::io_said(&err));
            return ExitCode::FAILURE;
        }
    }
    // Said, so a folder with nothing in it to format doesn't look like one that's all formatted.
    if files.is_empty() {
        println!("no .fen files to format in {}", paths.join(", "));
        return ExitCode::SUCCESS;
    }
    let (mut unformatted, mut skipped) = (0, 0);
    let mut failed = false;
    for file in &files {
        match format_file(file, check) {
            Ok(Done::Kept) => {}
            Ok(Done::Changed) => unformatted += 1,
            Ok(Done::Skipped) => skipped += 1,
            Err(()) => failed = true,
        }
    }
    // One line when all is well, so a run that changed nothing doesn't look like one that didn't run.
    // A file that doesn't parse is counted apart: it was neither formatted nor found formatted.
    let files_said = if files.len() == 1 { "1 file".to_owned() } else { format!("{} files", files.len()) };
    let formatted = files.len() - skipped;
    if !failed && skipped > 0 && !check {
        println!("{files_said}: {formatted} formatted, {unformatted} changed, {skipped} skipped");
    } else if !failed && skipped > 0 {
        println!("{files_said}: {} formatted, {skipped} skipped", formatted - unformatted);
    } else if !failed && !check {
        println!("{files_said} formatted, {unformatted} changed");
    } else if !failed && unformatted == 0 {
        println!("{files_said}, all formatted");
    }
    if check && unformatted > 0 {
        let (files, them) = if unformatted == 1 { ("file isn't", "it") } else { ("files aren't", "them") };
        eprintln!("{unformatted} {files} formatted; run `fennec fmt` to format {them}");
        failed = true;
    }
    // `--check` can't vouch for a file it couldn't read as code.
    if check && skipped > 0 {
        let files = if skipped == 1 { "file doesn't" } else { "files don't" };
        eprintln!("{skipped} {files} parse, so formatting can't be checked; `fennec check` says why");
        failed = true;
    }
    if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

/// What became of one file.
enum Done {
    /// It was formatted already.
    Kept,
    /// It wasn't: it's rewritten, or with `--check`, listed.
    Changed,
    /// It doesn't parse, so it's left as it is.
    Skipped,
}

/// The kit `dir` is in: the nearest folder at or above it with a `kit.toml`, reached only through
/// folders that are trusted, written relative to `dir`, like `../..`. With none it trusts, `fmt`
/// formats only what's under `dir`.
fn kit_root(dir: &Path) -> Option<PathBuf> {
    let absolute = std::fs::canonicalize(dir).ok()?;
    let found = fennec_dist::kit_root(&absolute).ok()??;
    let (levels, _) = absolute.ancestors().enumerate().find(|(_, folder)| *folder == found)?;
    if levels == 0 {
        return Some(dir.to_path_buf());
    }
    Some((0..levels).map(|_| "..").collect())
}

/// Adds `path` if it's a file, or the `.fen` files under it if it's a folder, sorted.
pub(crate) fn collect(path: &Path, named: bool, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
    if !path.is_dir() {
        if named || path.extension().is_some_and(|ext| ext == "fen") {
            files.push(path.to_path_buf());
        }
        return Ok(());
    }
    let name = path.file_name().map(|name| name.to_string_lossy()).unwrap_or_default();
    if !named && (name.starts_with('.') || SKIPPED.contains(&name.as_ref())) {
        return Ok(());
    }
    let mut entries = std::fs::read_dir(path)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()?;
    entries.sort();
    for entry in entries {
        collect(&entry, false, files)?;
    }
    Ok(())
}

/// Formats one file, saying what became of it; with `check`, one that isn't formatted is only
/// listed, not rewritten. A file with a syntax error is skipped with a note.
fn format_file(path: &Path, check: bool) -> Result<Done, ()> {
    let shown = path.strip_prefix(".").unwrap_or(path).display();
    let source = std::fs::read_to_string(path)
        .map_err(|err| eprintln!("error: couldn't read {shown}: {}", fennec_kit::io_said(&err)))?;
    let formatted = match fennec_fmt::format(&source) {
        Ok(formatted) => formatted,
        Err(fennec_fmt::Error::Syntax(diagnostic)) => {
            let (line, column) = position(&source, diagnostic.span.start);
            eprintln!(
                "skipped {shown}: it doesn't parse ({line}:{column}: {}); `fennec check` says more",
                diagnostic.message
            );
            return Ok(Done::Skipped);
        }
        Err(fennec_fmt::Error::WouldChange(what)) => {
            eprintln!("error: formatting {shown} would change its {what}, so it was left alone");
            eprintln!("  this is a bug in `fennec fmt`; please report it with the file");
            return Err(());
        }
    };
    if formatted == source {
        return Ok(Done::Kept);
    }
    if check {
        println!("{shown}");
    } else {
        write_over(path, &formatted).map_err(|err| eprintln!("error: couldn't write {shown}: {err}"))?;
        println!("formatted {shown}");
    }
    Ok(Done::Changed)
}

/// Writes `text` over the file at `path`: written beside it first, then renamed into its place,
/// as std's `fs.write_text` does, so a full disk or a kill partway leaves the file as it was, never
/// cut short. It keeps the file's permissions. What's beside it starts with `.`, which no walk of
/// a folder formats.
fn write_over(path: &Path, text: &str) -> std::io::Result<()> {
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let beside = path.with_file_name(format!(".{name}.fmt-{}", std::process::id()));
    let written = std::fs::write(&beside, text)
        .and_then(|()| std::fs::set_permissions(&beside, std::fs::metadata(path)?.permissions()))
        .and_then(|()| std::fs::rename(&beside, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    written
}

/// The one-based line and column of a byte offset.
pub(crate) fn position(source: &str, offset: u32) -> (usize, usize) {
    let offset = usize::try_from(offset).unwrap_or(0).min(source.len());
    let before = source.get(..offset).unwrap_or("");
    let line_start = before.rfind('\n').map_or(0, |newline| newline + 1);
    let column = before.get(line_start..).map_or(0, |text| text.chars().count());
    (before.matches('\n').count() + 1, column + 1)
}
