//! `fennec fmt`: formats files in place, or with `--check` lists the ones that aren't
//! formatted, each with its first change. A folder means every `.fen` file under it. With no path, it formats the kit
//! around the current folder, or the current folder if it isn't in a kit.

use fennec_daemon::{eprintln, print, println};
use std::fmt::Write as _;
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
    if let Some(path) = paths.iter().find(|path| Path::new(path).is_file() && !may_be_fennec(Path::new(path)))
    {
        eprintln!("error: `{path}` isn't a Fennec file, which ends in `.fen`, so nothing was formatted");
        return ExitCode::FAILURE;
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

/// Whether a file is one a command may write over: a `.fen` file, or one whose name has no ending.
/// Another may parse all the same, as a `setup.cfg` of `size = 3` lines does.
fn may_be_fennec(path: &Path) -> bool {
    path.extension().is_none_or(|ext| ext.eq_ignore_ascii_case("fen"))
}

/// Adds `path` if it's a Fennec file, or the `.fen` files under it if it's a folder, sorted.
pub(crate) fn collect(path: &Path, named: bool, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
    if !path.is_dir() {
        if named && may_be_fennec(path) || path.extension().is_some_and(|ext| ext == "fen") {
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
        Err(fennec_fmt::Error::TooDeep) => {
            eprintln!(
                "error: formatted, {shown} would nest more than {} deep, so it was left alone",
                fennec_syntax::NESTING_LIMIT
            );
            eprintln!("  put a part of what nests in a variable or a function of its own");
            return Err(());
        }
    };
    if formatted == source {
        return Ok(Done::Kept);
    }
    if check {
        println!("{shown}");
        print!("{}", first_change(&source, &formatted));
    } else {
        write_over(path, &formatted).map_err(|err| eprintln!("error: couldn't write {shown}: {err}"))?;
        println!("formatted {shown}");
    }
    Ok(Done::Changed)
}

/// Writes `text` over the file at `path`: written beside it first, then renamed into its place,
/// as std's `fs.write_text` does, so a full disk or a kill partway leaves the file as it was, never
/// cut short. It keeps the file's permissions, and a link, whose file is the one written. What's
/// beside it starts with `.`, which no walk of a folder formats.
pub(crate) fn write_over(path: &Path, text: &str) -> std::io::Result<()> {
    let path = path.canonicalize()?;
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let beside = path.with_file_name(format!(".{name}.fmt-{}", std::process::id()));
    let written = std::fs::write(&beside, text)
        .and_then(|()| std::fs::set_permissions(&beside, std::fs::metadata(&path)?.permissions()))
        .and_then(|()| std::fs::rename(&beside, &path));
    if written.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    written
}

/// The most lines of each side of a change `--check` shows, so a file that's one change from top
/// to bottom shows what's wrong without all of it.
const SHOWN_LINES: usize = 4;

/// How many lines, taken out and put in together, a change can be and still be found as one.
const LONGEST_CHANGE: usize = 80;

/// The first place formatting changes a file, as `--check` shows it under the file's name: the
/// lines it would take out, marked `-`, then the ones it would put in, marked `+`, each with its
/// line number, and a last line when there's more. Spaces at the end of a line show as `·`, since
/// taking them off is a change too, and a control character as U+FFFD, as in an error.
fn first_change(source: &str, formatted: &str) -> String {
    let old: Vec<&str> = source.split('\n').collect();
    let new: Vec<&str> = formatted.split('\n').collect();
    let same = old.iter().zip(&new).take_while(|(one, other)| one == other).count();
    let (old, new) = (old.get(same..).unwrap_or_default(), new.get(same..).unwrap_or_default());
    let (taken, put) =
        change_at_start(old, new).unwrap_or((old.len().min(SHOWN_LINES + 1), new.len().min(SHOWN_LINES + 1)));
    let width = (same + taken.max(put).min(SHOWN_LINES)).to_string().len();
    let mut shown = String::new();
    for (sign, lines, count) in [('-', old, taken), ('+', new, put)] {
        for (at, whole) in lines.iter().take(count.min(SHOWN_LINES)).enumerate() {
            let line = whole.trim_end_matches(' ');
            let text = fennec_syntax::as_shown(line);
            let spaces = "·".repeat(whole.len() - line.len());
            let _ = writeln!(shown, "  {:>width$} {sign} {text}{spaces}", same + at + 1);
        }
    }
    if taken > SHOWN_LINES || put > SHOWN_LINES || old.get(taken..) != new.get(put..) {
        shown.push_str("  and more after this\n");
    }
    shown
}

/// How many lines at the start of `old` formatting takes out, and how many at the start of `new`
/// it puts in, for its first change: the fewest in all after which both read the same for two
/// lines, or to both their ends. None for a change longer than `LONGEST_CHANGE` lines.
fn change_at_start(old: &[&str], new: &[&str]) -> Option<(usize, usize)> {
    (1..=LONGEST_CHANGE).find_map(|size| {
        (0..=size).map(|taken| (taken, size - taken)).find(|&(taken, put)| {
            // Two slices that are the same and shorter than two lines both run to their ends.
            let after_old = old.get(taken..(taken + 2).min(old.len()));
            after_old.is_some() && after_old == new.get(put..(put + 2).min(new.len()))
        })
    })
}

/// The one-based line and column of a byte offset.
pub(crate) fn position(source: &str, offset: u32) -> (usize, usize) {
    let offset = usize::try_from(offset).unwrap_or(0).min(source.len());
    let before = source.get(..offset).unwrap_or("");
    let line_start = before.rfind('\n').map_or(0, |newline| newline + 1);
    let column = before.get(line_start..).map_or(0, |text| text.chars().count());
    (before.matches('\n').count() + 1, column + 1)
}

#[cfg(test)]
mod tests {
    use super::first_change;

    /// A line changed in place shows as itself taken out and put back formatted, at its line.
    #[test]
    fn a_line_changed_in_place_is_shown_both_ways() {
        let source = "def main(stdout: Stdout):\n    total = 1+2\n    stdout.print(total)\n";
        let formatted = "def main(stdout: Stdout):\n    total = 1 + 2\n    stdout.print(total)\n";
        assert_eq!(first_change(source, formatted), "  2 -     total = 1+2\n  2 +     total = 1 + 2\n");
    }

    /// A line put in, a blank one between two functions say, is shown alone, and the lines after
    /// it that only moved down aren't.
    #[test]
    fn a_line_put_in_is_shown_alone() {
        let source = "def one() -> int:\n    return 1\ndef two() -> int:\n    return 2\n";
        let formatted = "def one() -> int:\n    return 1\n\n\ndef two() -> int:\n    return 2\n";
        assert_eq!(first_change(source, formatted), "  3 + \n  4 + \n");
    }

    /// Spaces at the end of a line show, since taking them off is the change; and a change further
    /// down is said, not shown.
    #[test]
    fn spaces_at_the_end_show_and_a_later_change_is_said() {
        let source = "x = 1  \ny = 2\nz = 3\nw = 4+4\n";
        let formatted = "x = 1\ny = 2\nz = 3\nw = 4 + 4\n";
        assert_eq!(first_change(source, formatted), "  1 - x = 1··\n  1 + x = 1\n  and more after this\n");
    }

    /// A control character, which could clear the screen or change its colors, doesn't get there.
    #[test]
    fn control_characters_are_shown_as_unknown() {
        let source = "x=1 # \u{1b}[2J\n";
        let formatted = "x = 1  # \u{1b}[2J\n";
        assert_eq!(first_change(source, formatted), "  1 - x=1 # \u{fffd}[2J\n  1 + x = 1  # \u{fffd}[2J\n");
    }

    /// A change of more lines than are shown shows the first of them, and says there's more.
    #[test]
    fn a_long_change_shows_its_first_lines() {
        let source = "a=1\nb=2\nc=3\nd=4\ne=5\nf=6\n";
        let formatted = "a = 1\nb = 2\nc = 3\nd = 4\ne = 5\nf = 6\n";
        let shown = first_change(source, formatted);
        assert!(shown.starts_with("  1 - a=1\n  2 - b=2\n  3 - c=3\n  4 - d=4\n  1 + a = 1\n"), "{shown}");
        assert!(shown.ends_with("  4 + d = 4\n  and more after this\n"), "{shown}");
    }
}
