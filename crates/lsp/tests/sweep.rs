//! The server on every example and on the self-hosted front end, file by file: each opens with no
//! errors but the ones it's meant to have, and every name that goes to a definition goes to one
//! that names it. `survey` says how much of each file has a definition and a hover, and how long
//! each took.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fennec_lsp::{Json, Session, path_of, uri_of};

/// Words that are the language's own, which have nothing to go to.
const KEYWORDS: &[&str] = &[
    "and",
    "as",
    "assert",
    "break",
    "case",
    "continue",
    "def",
    "elif",
    "else",
    "enum",
    "error",
    "except",
    "export",
    "extend",
    "fail",
    "fails",
    "False",
    "for",
    "from",
    "if",
    "import",
    "in",
    "interface",
    "is",
    "match",
    "mut",
    "None",
    "not",
    "or",
    "pass",
    "ref",
    "return",
    "self",
    "Self",
    "shared",
    "struct",
    "test",
    "True",
    "type",
    "where",
    "while",
    "with",
    "yield",
    "parallel",
    "_",
];

fn repo() -> std::io::Result<PathBuf> {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize()
}

/// Every `.fen` file of the examples and of the self-hosted front end, in order.
fn programs() -> std::io::Result<Vec<PathBuf>> {
    fn walk(dir: &Path, found: &mut Vec<PathBuf>) -> std::io::Result<()> {
        let mut paths: Vec<PathBuf> =
            std::fs::read_dir(dir)?.map(|entry| entry.map(|entry| entry.path())).collect::<Result<_, _>>()?;
        paths.sort();
        for path in paths {
            if path.is_dir() {
                walk(&path, found)?;
            } else if path.extension().is_some_and(|extension| extension == "fen") {
                found.push(path);
            }
        }
        Ok(())
    }
    let root = repo()?;
    let mut found = Vec::new();
    for folder in ["examples", "selfhost/src"] {
        walk(&root.join(folder), &mut found)?;
    }
    Ok(found)
}

/// Each name in `text` outside comments and strings, by line and column in UTF-16 code units.
fn names(text: &str) -> Vec<(usize, usize, String)> {
    let mut found = Vec::new();
    for (line, content) in text.lines().enumerate() {
        let (mut quote, mut column, mut start, mut word) = (None, 0, 0, String::new());
        let mut chars = content.chars().peekable();
        while let Some(ch) = chars.next() {
            if quote.is_none() && ch == '#' {
                break;
            }
            let was_quoted = quote.is_some();
            match quote {
                Some(_) if ch == '\\' => {
                    column += chars.next().map_or(0, char::len_utf16);
                }
                Some(open) if ch == open => quote = None,
                None if ch == '"' || ch == '\'' => {
                    quote = Some(ch);
                    // `f"..."`: the `f` is part of the string.
                    if word == "f" || word == "b" || word == "r" {
                        word.clear();
                    }
                }
                _ => {}
            }
            if !was_quoted && quote.is_none() && (ch.is_alphanumeric() || ch == '_') {
                if word.is_empty() {
                    start = column;
                }
                word.push(ch);
            } else if !word.is_empty() {
                found.push((line, start, std::mem::take(&mut word)));
            }
            column += ch.len_utf16();
        }
        if !word.is_empty() {
            found.push((line, start, word));
        }
    }
    found.retain(|(_, _, word)| {
        !word.starts_with(|ch: char| ch.is_ascii_digit()) && !KEYWORDS.contains(&word.as_str())
    });
    found
}

/// A session on one file.
struct Editor {
    session: Session,
    requests: usize,
    uri: String,
}

impl Editor {
    fn request(&mut self, method: &str, params: Json) -> Option<Json> {
        self.requests += 1;
        let message = Json::object([
            ("jsonrpc", Json::string("2.0")),
            ("id", Json::number(self.requests)),
            ("method", Json::string(method)),
            ("params", params),
        ]);
        let id = Json::number(self.requests);
        let answers = self.session.handle(&message);
        let answer = answers.into_iter().find(|answer| answer.get("id") == Some(&id))?;
        answer.get("result").filter(|result| **result != Json::Null).cloned()
    }

    /// A request's result, or why it was refused.
    fn answer(&mut self, method: &str, params: Json) -> Result<Json, String> {
        self.requests += 1;
        let message = Json::object([
            ("jsonrpc", Json::string("2.0")),
            ("id", Json::number(self.requests)),
            ("method", Json::string(method)),
            ("params", params),
        ]);
        let id = Json::number(self.requests);
        let answers = self.session.handle(&message);
        let answer = answers.into_iter().find(|answer| answer.get("id") == Some(&id)).ok_or("no answer")?;
        match answer.get("result") {
            Some(result) if *result != Json::Null => Ok(result.clone()),
            _ => Err(answer.at(&["error", "message"]).and_then(Json::as_str).unwrap_or("nothing").to_owned()),
        }
    }

    /// Opens the file, giving back the errors published for it.
    fn open(path: &Path, text: &str) -> (Editor, Vec<String>) {
        let mut editor = Editor { session: Session::new(), requests: 0, uri: uri_of(path) };
        editor.request("initialize", Json::object([]));
        let document = Json::object([
            ("uri", Json::string(editor.uri.as_str())),
            ("languageId", Json::string("fennec")),
            ("version", Json::number(1)),
            ("text", Json::string(text)),
        ]);
        let message = Json::object([
            ("jsonrpc", Json::string("2.0")),
            ("method", Json::string("textDocument/didOpen")),
            ("params", Json::object([("textDocument", document)])),
        ]);
        let mut errors = Vec::new();
        for published in editor.session.handle(&message) {
            let diagnostics =
                published.at(&["params", "diagnostics"]).and_then(Json::as_array).unwrap_or(&[]);
            for diagnostic in diagnostics {
                if diagnostic.get("severity").and_then(Json::as_usize).unwrap_or(1) == 1 {
                    errors.push(diagnostic.get("message").and_then(Json::as_str).unwrap_or("").to_owned());
                }
            }
        }
        (editor, errors)
    }

    fn at(&self, line: usize, column: usize) -> Json {
        Json::object([
            ("textDocument", Json::object([("uri", Json::string(self.uri.as_str()))])),
            ("position", Json::object([("line", Json::number(line)), ("character", Json::number(column))])),
        ])
    }
}

/// The text a location's range covers, read from its file.
fn covered(location: &Json) -> Option<String> {
    let path = path_of(location.get("uri")?.as_str()?)?;
    let text = std::fs::read_to_string(path).ok()?;
    let line = location.at(&["range", "start", "line"])?.as_usize()?;
    let from = location.at(&["range", "start", "character"])?.as_usize()?;
    let to = location.at(&["range", "end", "character"])?.as_usize()?;
    let content: Vec<u16> = text.lines().nth(line)?.encode_utf16().collect();
    Some(String::from_utf16_lossy(content.get(from..to.max(from))?))
}

/// What one file came to.
#[derive(Default)]
struct Seen {
    names: usize,
    defined: usize,
    hovered: usize,
    errors: Vec<String>,
    wrong: Vec<String>,
    undefined: Vec<String>,
    slowest: Duration,
    opened: Duration,
}

/// Opens `path` and asks for each name's definition, and its hover when `hovers` says so.
fn seen(path: &Path, root: &Path, hovers: bool) -> std::io::Result<Seen> {
    let text = std::fs::read_to_string(path)?;
    let shown = path.strip_prefix(root).unwrap_or(path).display().to_string();
    let started = Instant::now();
    let (mut editor, errors) = Editor::open(path, &text);
    let mut seen = Seen { opened: started.elapsed(), ..Seen::default() };
    // The examples that are meant to fail are the ones in an `errors` folder.
    if path.strip_prefix(root).unwrap_or(path).components().any(|part| part.as_os_str() == "errors") {
        return Ok(seen);
    }
    seen.errors = errors.into_iter().map(|error| format!("{shown}: {error}")).collect();
    for (line, column, word) in names(&text) {
        seen.names += 1;
        let place = format!("{shown}:{}:{} `{word}`", line + 1, column + 1);
        let started = Instant::now();
        let location = match editor.request("textDocument/definition", editor.at(line, column)) {
            Some(Json::Array(items)) => items.first().cloned(),
            other => other,
        };
        if hovers && editor.request("textDocument/hover", editor.at(line, column)).is_some() {
            seen.hovered += 1;
        }
        seen.slowest = seen.slowest.max(started.elapsed());
        let Some(location) = location else {
            seen.undefined.push(place);
            continue;
        };
        seen.defined += 1;
        let named = covered(&location);
        // A module goes to the start of its file, and an alias to the name it renames.
        let module = named.as_deref() == Some("");
        let alias = text.contains(&format!(" as {word}"));
        if !module && !alias && !named.as_deref().is_some_and(|named| named.contains(word.as_str())) {
            seen.wrong.push(format!("{place} goes to {named:?}"));
        }
    }
    Ok(seen)
}

/// Every `step`th file seen, on every core: 1 for every file.
fn all_seen(hovers: bool, step: usize) -> std::io::Result<Vec<(PathBuf, Seen)>> {
    let root = repo()?;
    let files: Vec<PathBuf> = programs()?.into_iter().step_by(step).collect();
    let threads = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(path) = files.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let found = seen(path, &root, hovers);
                    results
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push((path.clone(), found));
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
    results.sort_by(|a, b| a.0.cmp(&b.0));
    results.into_iter().map(|(path, found)| found.map(|found| (path, found))).collect()
}

/// Each symbol of a file's outline, and its members, by name and where its name starts.
fn outlined(symbols: &Json, found: &mut Vec<(String, usize, usize)>) {
    for symbol in symbols.as_array().unwrap_or(&[]) {
        let name = symbol.get("name").and_then(Json::as_str).unwrap_or("").to_owned();
        let line = symbol.at(&["selectionRange", "start", "line"]).and_then(Json::as_usize);
        let column = symbol.at(&["selectionRange", "start", "character"]).and_then(Json::as_usize);
        if let (Some(line), Some(column)) = (line, column) {
            found.push((name, line, column));
        }
        if let Some(children) = symbol.get("children") {
            outlined(children, found);
        }
    }
}

/// `text` with a rename's edits made, each a range and its new text, by line and column.
fn renamed(text: &str, edits: &[Json]) -> String {
    let starts: Vec<usize> =
        std::iter::once(0).chain(text.match_indices('\n').map(|(at, _)| at + 1)).collect();
    let offset = |position: &Json| -> Option<usize> {
        let line = position.get("line")?.as_usize()?;
        let column = position.get("character")?.as_usize()?;
        let start = *starts.get(line)?;
        let utf16: Vec<u16> = text.get(start..)?.encode_utf16().take(column).collect();
        Some(start + String::from_utf16_lossy(&utf16).len())
    };
    let mut places: Vec<(usize, usize, String)> = edits
        .iter()
        .filter_map(|edit| {
            let range = edit.get("range")?;
            let text = edit.get("newText")?.as_str()?.to_owned();
            Some((offset(range.get("start")?)?, offset(range.get("end")?)?, text))
        })
        .collect();
    places.sort_by_key(|(start, ..)| std::cmp::Reverse(*start));
    let mut changed = text.to_owned();
    for (start, end, new) in places {
        changed.replace_range(start..end, &new);
    }
    changed
}

/// The most renames of `RENAMED`'s names `rename` refuses. Each is refused rather than made,
/// since the program as renamed wouldn't check: a use the lookup doesn't follow yet, as a field's
/// name in its `where` rule (#3002). It only comes down, as those uses get targets.
const RENAMES_REFUSED_AT_MOST: usize = 4;

/// The examples whose every name is renamed: between them, a field with a `where` rule and `copy`,
/// structs and their methods, an interface and errors in `fails` and `except`, enums and their
/// cases, a union's `case` bindings, a `match` that leaves, channels, generic methods, and
/// constants. Each rename checks the whole program twice, as `rename` does and then as the test
/// does, which on a busy machine is a second or more, so every example's names, about 1,900, take
/// minutes: the nightly renames those.
const RENAMED: [&str; 10] = [
    "where_rules",
    "structs",
    "interface_fails",
    "notes_added",
    "enums",
    "unions",
    "match_all_leave",
    "channel_waits",
    "generic_methods",
    "baked_constants",
];

/// What renaming each name in one example's outline came to: how many were tried, and those
/// renamed to a program that doesn't check, and those refused, with why.
fn renames_in(path: &Path, root: &Path) -> (usize, Vec<String>, Vec<String>) {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let (mut editor, errors) = Editor::open(path, &text);
    if !errors.is_empty() {
        return (0, Vec::new(), Vec::new());
    }
    let params = Json::object([("textDocument", Json::object([("uri", Json::string(editor.uri.as_str()))]))]);
    let mut names = Vec::new();
    outlined(&editor.request("textDocument/documentSymbol", params).unwrap_or(Json::Null), &mut names);
    // A test's name is text, and an operator method's is no name.
    names.retain(|(name, ..)| name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_'));
    let shown = path.strip_prefix(root).unwrap_or(path).display().to_string();
    let (mut broken, mut refused) = (Vec::new(), Vec::new());
    for (name, line, column) in &names {
        // The new name keeps the old one's form, as a person renaming would: a capitalized type or
        // case stays capitalized, as `case renamed_TooWeak(level)` would bind a name rather than
        // match the error, and a file-private name stays private.
        let new_name = if name.starts_with(char::is_uppercase) {
            format!("Renamed{name}")
        } else if name.starts_with('_') {
            format!("_renamed{name}")
        } else {
            format!("renamed_{name}")
        };
        let mut params = editor.at(*line, *column);
        if let Json::Object(fields) = &mut params {
            fields.push(("newName".to_owned(), Json::string(new_name.as_str())));
        }
        let edit = match editor.answer("textDocument/rename", params) {
            Ok(edit) => edit,
            Err(why) => {
                refused.push(format!("{shown} `{name}`: {why}"));
                continue;
            }
        };
        let edits = edit.at(&["changes", editor.uri.as_str()]).and_then(Json::as_array).unwrap_or(&[]);
        let changed = renamed(&text, edits);
        let checks = fennec_syntax::parse(&changed)
            .is_ok_and(|module| fennec_check::check_typed_refusing(&module).is_ok());
        if !checks {
            broken.push(format!("{shown} `{name}`"));
        }
    }
    (names.len(), broken, refused)
}

/// `each` of `paths`, four at a time: each checks a whole program, and one a core took the lsp
/// suite past 4 GB beside its other sweeps.
fn four_at_a_time<T: Send>(paths: &[PathBuf], each: impl Fn(&Path) -> T + Sync) -> Vec<T> {
    let threads = std::thread::available_parallelism().map_or(4, std::num::NonZero::get).min(4);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(path) = paths.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let found = each(path);
                    results.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(found);
                }
            });
        }
    });
    results.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The `.fen` files in a folder of the repository, sorted.
fn fen_files(folder: &str) -> std::io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in std::fs::read_dir(repo()?.join(folder))? {
        let path = entry?.path();
        if path.extension().is_some_and(|extension| extension == "fen") {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

/// Every name in the outlines of `paths` renamed, as an editor renames it: each rename that's made
/// gives a program that checks, and at least `least` are tried. Gives how many were tried, and
/// those refused, each saying why, as `rename` checks the program as renamed first (#3002).
fn renames_check(root: &Path, paths: &[PathBuf], least: usize) -> (usize, Vec<String>) {
    let results = four_at_a_time(paths, |path| renames_in(path, root));
    let tried: usize = results.iter().map(|(tried, ..)| tried).sum();
    let broken: Vec<&String> = results.iter().flat_map(|(_, broken, _)| broken).collect();
    assert!(tried >= least, "only {tried} names were tried");
    assert!(broken.is_empty(), "renames that give a program that doesn't check:\n{broken:#?}");
    let mut refused: Vec<String> = results.iter().flat_map(|(.., refused)| refused).cloned().collect();
    refused.sort();
    (tried, refused)
}

/// Every name the outlines of `RENAMED`'s examples list, each of their types, members and
/// functions, renamed as an editor renames it, with `RENAMES_REFUSED_AT_MOST` refused at most.
#[test]
fn each_name_in_examples_of_each_kind_renames_to_a_program_that_checks() {
    let root = repo().unwrap();
    let paths: Vec<PathBuf> =
        RENAMED.iter().map(|name| root.join("examples").join(format!("{name}.fen"))).collect();
    let (tried, refused) = renames_check(&root, &paths, 77);
    assert!(
        refused.len() <= RENAMES_REFUSED_AT_MOST,
        "{} of {tried} renames were refused, more than {RENAMES_REFUSED_AT_MOST}:\n{refused:#?}",
        refused.len()
    );
}

/// Every name in every example's outline renamed, as the gate's sweep renames `RENAMED`'s. The
/// nightly runs it (`proofs.yml`), since about 1,900 renames, each checking a whole program twice,
/// take minutes, and a test the gate runs takes less than one. A broken rename fails it. A refused
/// one is the editor keeping a program whole, and a new example can bring one, so they're printed
/// rather than held to a ceiling: a line `renames: T tried, R refused`, then each as `refused: `.
/// `.github/scripts/renames-refused.sh` holds them to the night before's.
#[test]
#[ignore = "every example's names, which take minutes: the nightly runs it"]
fn every_examples_names_rename_to_a_program_that_checks() {
    let root = repo().unwrap();
    let (tried, refused) = renames_check(&root, &fen_files("examples").unwrap(), 1500);
    println!("renames: {tried} tried, {} refused", refused.len());
    // Each on a line, without where the checkout is, so one night's reads as the next's.
    let checkout = format!("{}/", root.display());
    for why in &refused {
        println!("refused: {}", why.replace(&checkout, "").replace('\n', " "));
    }
}

/// Whether `fennec check` refuses a lone file, as it does: the checker, then the calls whose
/// positional arguments are easy to get backwards. One that only fails when it runs passes.
fn check_refuses(text: &str) -> bool {
    let Ok(mut module) = fennec_syntax::parse(text) else { return true };
    if fennec_check::check_to_run(&mut module).is_err() {
        return true;
    }
    let mut sources = fennec_syntax::Sources::new();
    sources.add("checked.fen", text);
    !fennec_lint::positional_argument_errors(&module, &sources).is_empty()
}

/// The editor says what `fennec check` says (#3002): each error example `fennec check` refuses
/// publishes its `.err`'s first line as its first error, and each that only fails when it runs
/// publishes none. Positional arguments easy to get backwards were refused by `fennec check` and
/// never marked in the editor. Four files at a time: one at a time, the 352 took over a minute.
#[test]
fn each_error_example_publishes_what_fennec_check_says() {
    let paths = fen_files("examples/errors").unwrap();
    let results = four_at_a_time(&paths, |path| {
        let text = std::fs::read_to_string(path).unwrap();
        let expected = std::fs::read_to_string(path.with_extension("err")).unwrap();
        let wanted = expected.lines().next().unwrap_or("").strip_prefix("error: ").unwrap_or("").to_owned();
        let (_, errors) = Editor::open(path, &text);
        let first = errors.first().and_then(|error| error.lines().next()).map(str::to_owned);
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if check_refuses(&text) {
            let differs = first.as_deref() != Some(wanted.as_str());
            (
                true,
                differs.then(|| format!("{name}: published {first:?}, and `fennec check` says {wanted:?}")),
            )
        } else {
            (false, first.map(|first| format!("{name}: published {first:?}, and `fennec check` passes it")))
        }
    });
    let refused = results.iter().filter(|(refused, _)| *refused).count();
    let mut differ: Vec<&String> = results.iter().filter_map(|(_, differs)| differs.as_ref()).collect();
    differ.sort();
    assert!(refused > 100, "only {refused} of {} error examples are refused", paths.len());
    assert!(differ.is_empty(), "what the editor says isn't what `fennec check` says:\n{differ:#?}");
}

/// Every fourth file of the examples and the self-hosted compiler opens with no error where none
/// is meant, and each name's definition is the one asked for. The nightly opens every file
/// (`every_file_opens_clean_and_each_definition_names_what_was_asked`): on a busy machine, all of
/// them took a minute or more, past what a test the gate runs may take.
#[test]
fn every_fourth_file_opens_clean_and_each_definition_names_what_was_asked() {
    opens_clean(&all_seen(false, 4).unwrap(), 75);
}

/// Every file of the examples and the self-hosted compiler opens clean, as the gate's test opens
/// every fourth. The nightly runs it (`proofs.yml`).
#[test]
#[ignore = "every file, which takes a minute or more: the nightly runs it"]
fn every_file_opens_clean_and_each_definition_names_what_was_asked() {
    opens_clean(&all_seen(false, 1).unwrap(), 300);
}

/// More than `least` files seen, each opened with no error where none is meant, and each name's
/// definition the one asked for.
fn opens_clean(results: &[(PathBuf, Seen)], least: usize) {
    assert!(results.len() > least, "found only {} files", results.len());
    let errors: Vec<&String> = results.iter().flat_map(|(_, seen)| &seen.errors).collect();
    assert!(errors.is_empty(), "errors where none are meant:\n{errors:#?}");
    let wrong: Vec<&String> = results.iter().flat_map(|(_, seen)| &seen.wrong).collect();
    assert!(wrong.is_empty(), "definitions that don't name what was asked:\n{wrong:#?}");
}

#[test]
#[ignore = "a survey: run with --ignored --nocapture"]
fn survey() {
    let results = all_seen(true, 1).unwrap();
    let total = |count: fn(&Seen) -> usize| results.iter().map(|(_, seen)| count(seen)).sum::<usize>();
    println!(
        "{} files, {} names: {} have a definition, {} a hover",
        results.len(),
        total(|seen| seen.names),
        total(|seen| seen.defined),
        total(|seen| seen.hovered)
    );
    let mut undefined: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for place in results.iter().flat_map(|(_, seen)| &seen.undefined) {
        *undefined.entry(place.rsplit('`').nth(1).unwrap_or("")).or_default() += 1;
    }
    let mut common: Vec<_> = undefined.into_iter().collect();
    common.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    println!("most common with no definition: {:?}", common.iter().take(40).collect::<Vec<_>>());
    let slowest = results.iter().max_by_key(|(_, seen)| seen.slowest);
    let opened = results.iter().max_by_key(|(_, seen)| seen.opened);
    println!("slowest definition and hover: {:?}", slowest.map(|(path, seen)| (seen.slowest, path)));
    println!("slowest to open: {:?}", opened.map(|(path, seen)| (seen.opened, path)));
}
