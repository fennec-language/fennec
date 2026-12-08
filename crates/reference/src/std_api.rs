//! The standard library's API, a page for each module and one for the built-in types, written
//! from std's own source: what a module exports, with the `##` comment above it, and the
//! methods and fields of what it exports. So the pages say what the doc comments say, and
//! `std_docs.rs` already holds each comment's examples to what they state.
//!
//! The builtins, the functions every program has with no import, as `len` and `parallel`, have
//! no Fennec source. Their page is written from the checker's table of them, which an editor's
//! hover, signature help and completion read too.
//!
//! A name a module gives that the compiler gives, as `json.loads`, has no Fennec declaration to
//! read, so its page lists it by name and points at the language page.

use std::fmt::Write as _;
use std::path::Path;

/// Where std's modules are, each a `.rs` file naming what it gives and a `.fen` file of its code.
const STDLIB: &str = "crates/syntax/src/stdlib";

/// Where the pages go. They aren't kept in the repository, as the language reference isn't.
const PAGES: &str = "site/src/pages/std";

/// The modules the standard library keeps for its own code, which a program never imports.
const OWN: [&str; 1] = ["intrinsics"];

/// The built-in types whose methods written in Fennec are in a file of their own, in the order
/// their page shows them.
const BUILT_IN: [&str; 10] =
    ["str", "list", "dict", "set", "bytes", "int", "float", "bool", "optional", "sized"];

/// A thing a page shows: a declaration, the comment above it, and what's declared inside it.
struct Shown {
    name: String,
    declared: String,
    doc: Vec<String>,
    members: Vec<Self>,
}

/// One module's page: its name, what it's about, and what it gives.
struct Page {
    name: String,
    about: Vec<String>,
    shown: Vec<Shown>,
    given: Vec<String>,
}

/// The `##` lines just above line `at`, past any decorator, without their `##`.
fn doc_above(lines: &[&str], at: usize) -> Vec<String> {
    let mut start = at;
    while start > 0 && lines.get(start - 1).is_some_and(|line| line.trim_start().starts_with('@')) {
        start -= 1;
    }
    let mut first = start;
    while first > 0 && lines.get(first - 1).is_some_and(|line| line.trim_start().starts_with("##")) {
        first -= 1;
    }
    lines.get(first..start).unwrap_or_default().iter().map(|line| doc_text(line)).collect()
}

/// A doc comment line's text, without its indentation and its `##`.
fn doc_text(line: &str) -> String {
    let text = line.trim_start().trim_start_matches("##");
    text.strip_prefix(' ').unwrap_or(text).to_owned()
}

/// A declaration's first word after `export`, and its name: `("def", "loads")`.
fn declaration(line: &str) -> Option<(&str, &str)> {
    let mut words = line.split_whitespace();
    let first = words.next()?;
    let keywords = ["def", "struct", "enum", "error", "shared", "interface", "type", "extend"];
    let (keyword, rest) = if keywords.contains(&first) { (first, words.next()?) } else { ("", first) };
    let name_end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len());
    let name = rest.get(..name_end)?;
    let operator = keyword == "def" && name.is_empty();
    if name.is_empty() && !operator {
        return None;
    }
    Some((keyword, if operator { rest.split('(').next().unwrap_or(rest) } else { name }))
}

/// A declaration as it's shown: its lines up to its `:` or the end of its signature, joined.
fn signature(lines: &[&str], at: usize) -> String {
    let mut text = String::new();
    let mut depth = 0usize;
    for line in lines.iter().skip(at) {
        let line = line.trim();
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(line);
        depth = (depth + line.matches(['(', '[']).count()).saturating_sub(line.matches([')', ']']).count());
        if depth == 0 {
            break;
        }
    }
    let text = text
        .strip_prefix("export ")
        .unwrap_or(&text)
        .replace("( ", "(")
        .replace(" )", ")")
        .replace(",)", ")")
        .replace(",]", "]");
    text.strip_suffix(':').unwrap_or(&text).trim_end().to_owned()
}

/// What's declared inside the block that line `at` opens: its public fields and methods, each
/// with its comment. A name starting with `_` is the type's own.
fn members(lines: &[&str], at: usize) -> Vec<Shown> {
    let mut found = Vec::new();
    for (index, line) in lines.iter().enumerate().skip(at + 1) {
        if !line.is_empty() && !line.starts_with(' ') {
            break;
        }
        let Some(inner) = line.strip_prefix("    ") else { continue };
        if inner.starts_with(' ') || inner.starts_with('#') || inner.starts_with('@') || inner.is_empty() {
            continue;
        }
        if let Some(method) = inner.strip_prefix("def ") {
            // An index method is named by its brackets, `[]` or `[]=`, up to its parameters.
            let name = if method.starts_with('[') {
                method.split('(').next().unwrap_or(method).trim()
            } else {
                method.split(['(', '[']).next().unwrap_or(method).trim()
            };
            if name.starts_with('_') {
                continue;
            }
            found.push(Shown {
                name: name.to_owned(),
                declared: signature(lines, index),
                doc: doc_above(lines, index),
                members: Vec::new(),
            });
        } else if inner.starts_with(|c: char| c.is_ascii_uppercase()) {
            // A case of an enum or an error, as `Missing(hash: str)`.
            let name = inner.split(['(', ' ', ':']).next().unwrap_or(inner);
            found.push(Shown {
                name: name.to_owned(),
                declared: inner.trim().to_owned(),
                doc: doc_above(lines, index),
                members: Vec::new(),
            });
        } else if let Some((name, _)) = inner.split_once([':', '=']) {
            let name = name.trim();
            let field = !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_');
            if field && !name.starts_with('_') {
                found.push(Shown {
                    name: name.to_owned(),
                    declared: inner.trim().to_owned(),
                    doc: doc_above(lines, index),
                    members: Vec::new(),
                });
            }
        }
    }
    found
}

/// What a module's Fennec source exports, or for a built-in type's file, every `extend` block.
fn shown(source: &str, extends: bool) -> Vec<Shown> {
    let lines: Vec<&str> = source.lines().collect();
    let mut found = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let declared =
            if extends { line.starts_with("extend ").then_some(*line) } else { line.strip_prefix("export ") };
        let Some((keyword, name)) = declared.and_then(declaration) else { continue };
        let has_body = line.trim_end().ends_with(':') && keyword != "def";
        found.push(Shown {
            name: name.to_owned(),
            declared: signature(&lines, index),
            doc: if extends { Vec::new() } else { doc_above(&lines, index) },
            members: if has_body { members(&lines, index) } else { Vec::new() },
        });
    }
    found
}

/// What a module's `extend` blocks add to `shown`, what it exports. A type it exports gets their
/// methods among its own. A type it extends without exporting, as `std.time` gives `Clock` its
/// methods, is shown by itself, with the comment above its first block and the methods of all.
fn add_extended(source: &str, shown: &mut Vec<Shown>) {
    let lines: Vec<&str> = source.lines().collect();
    for (index, line) in lines.iter().enumerate() {
        let Some(("extend", name)) = declaration(line).filter(|_| line.starts_with("extend ")) else {
            continue;
        };
        let methods = members(&lines, index);
        if let Some(item) = shown.iter_mut().find(|item| item.name == name) {
            item.members.extend(methods);
        } else {
            shown.push(Shown {
                name: name.to_owned(),
                declared: format!("extend {name}"),
                doc: doc_above(&lines, index),
                members: methods,
            });
        }
    }
}

/// Whether `name` is one of a module's own names: one starting with `_`, or one its Fennec
/// source declares without `export`. The checker's `kept_inside` says the same, so a program
/// can import only the rest.
fn kept_inside(source: &str, name: &str) -> bool {
    if name.starts_with('_') || name.starts_with("native_") {
        return true;
    }
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    source.lines().any(|line| {
        let declared = ["def ", "struct ", "enum ", "error ", "shared ", "interface ", "type "]
            .iter()
            .find_map(|keyword| line.strip_prefix(keyword))
            .unwrap_or(line);
        declared.strip_prefix(name).is_some_and(|after| after.starts_with(|c: char| !word(c)))
    })
}

/// The names a module's `.rs` file says it gives, and the line it opens with, which says what
/// it's for.
fn names_and_about(rust: &str) -> (Vec<String>, String) {
    let about = rust
        .lines()
        .map_while(|line| line.strip_prefix("//!"))
        .map(str::trim)
        .take_while(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let names = rust
        .split_once("names: &[")
        .and_then(|(_, rest)| rest.split_once(']'))
        .map(|(list, _)| list.split('"').skip(1).step_by(2).map(str::to_owned).collect())
        .unwrap_or_default();
    (names, about)
}

/// The modules `stdlib.rs` lists, in its order.
fn module_names(root: &Path) -> Result<Vec<String>, String> {
    let list = read(&root.join("crates/syntax/src/stdlib.rs"))?;
    let (_, body) =
        list.split_once("modules! {").ok_or("crates/syntax/src/stdlib.rs has no `modules!` list")?;
    let (body, _) = body.split_once('}').ok_or("crates/syntax/src/stdlib.rs's `modules!` list has no end")?;
    Ok(body.split(',').map(str::trim).filter(|name| !name.is_empty()).map(str::to_owned).collect())
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|err| format!("couldn't read {}: {err}", path.display()))
}

/// A module's page, from its two files.
fn module_page(root: &Path, name: &str) -> Result<Page, String> {
    let folder = root.join(STDLIB);
    let (names, about) = names_and_about(&read(&folder.join(format!("{name}.rs")))?);
    let source = std::fs::read_to_string(folder.join(format!("{name}.fen"))).unwrap_or_default();
    // A comment at the top of the Fennec source that opens with the module's name, as
    // "`std.io`: what any stream of bytes can do", is the module's own. Any other comment there
    // is about the code under it.
    let marker = format!("## `std.{name}`");
    let lead: Vec<String> = if source.starts_with(&marker) {
        source.lines().take_while(|line| line.starts_with("##")).map(doc_text).collect()
    } else {
        Vec::new()
    };
    let mut shown = shown(&source, false);
    add_extended(&source, &mut shown);
    let given = names
        .into_iter()
        .filter(|given| !kept_inside(&source, given) && !shown.iter().any(|item| item.name == *given))
        .collect();
    let about = if lead.is_empty() { vec![about] } else { lead };
    Ok(Page { name: name.to_owned(), about, shown, given })
}

/// A doc comment as Markdown: an `output` fence is text, and a `fennec check` fence Fennec.
fn write_doc(page: &mut String, doc: &[String]) {
    for line in doc {
        let line = match line.as_str() {
            "```output" => "```text",
            "```fennec check" => "```fennec",
            other => other,
        };
        page.push_str(line);
        page.push('\n');
    }
}

fn write_shown(page: &mut String, item: &Shown, level: &str) {
    let _ = writeln!(page, "\n{level} `{}`\n\n```fennec\n{}\n```\n", item.name, item.declared);
    write_doc(page, &item.doc);
    let (fields, methods): (Vec<&Shown>, Vec<&Shown>) =
        item.members.iter().partition(|member| !member.declared.starts_with("def "));
    let cases = fields.iter().any(|field| field.name.starts_with(|c: char| c.is_ascii_uppercase()));
    if !fields.is_empty() {
        page.push_str(if cases { "\nIts cases:\n\n" } else { "\nIts fields:\n\n" });
        for field in fields {
            let said = field.doc.join(" ");
            let _ = writeln!(page, "- `{}`{}{said}", field.declared, if said.is_empty() { "" } else { ": " });
        }
    }
    for method in methods {
        let _ = writeln!(
            page,
            "\n{level}# `{}.{}`\n\n```fennec\n{}\n```\n",
            item.name, method.name, method.declared
        );
        write_doc(page, &method.doc);
    }
}

fn header(title: &str, description: &str) -> String {
    header_from(
        title,
        description,
        "the standard library's own source, its `##` comments and what each module exports. Change the source",
    )
}

/// A page's front matter, and a note saying what it's written from, `from`, which ends with
/// what to change instead of the page.
fn header_from(title: &str, description: &str, from: &str) -> String {
    let description = description.replace('`', "").replace('"', "'");
    format!(
        "---\nlayout: ../../layouts/Doc.astro\ntitle: {title}\ndescription: \"{description}\"\n---\n\n\
         > Written by `fennec dev reference` from {from}, not this page.\n"
    )
}

/// The first sentence of a page's description, for the index and the page's own header.
fn first_sentence(about: &[String]) -> String {
    let text =
        about.iter().take_while(|line| !line.starts_with("```")).cloned().collect::<Vec<_>>().join(" ");
    let text = text
        .split_once(": ")
        .filter(|(lead, _)| lead.starts_with('`'))
        .map_or(text.as_str(), |(_, rest)| rest);
    let end = text.find(". ").map_or(text.len(), |at| at + 1);
    let sentence = text.get(..end).unwrap_or(text).trim();
    let mut letters = sentence.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

fn module_markdown(module: &Page) -> String {
    let mut page = header(&format!("std.{}", module.name), &first_sentence(&module.about));
    let _ = writeln!(page, "\n# `std.{}`\n", module.name);
    write_doc(&mut page, &module.about);
    for item in &module.shown {
        write_shown(&mut page, item, "##");
    }
    if !module.given.is_empty() {
        page.push_str("\n## Given by the compiler\n\n");
        let names: Vec<String> = module.given.iter().map(|name| format!("`{name}`")).collect();
        let _ = writeln!(
            page,
            "{}: given by the compiler, with no Fennec declaration to show here. [The language page](https://github.com/fennec-language/fennec/blob/main/docs/language.md) says what each does.",
            names.join(", ")
        );
    }
    page
}

/// The built-in types' page: each one's methods written in Fennec, under what its file says of
/// the methods the compiler gives.
fn built_in_markdown(root: &Path) -> Result<String, String> {
    let mut page =
        header("Built-in types", "The methods of str, list, dict, set and Fennec's other built-in types.");
    page.push_str("\n# Built-in types\n\nThe methods of `str`, `list`, `dict`, `set` and the rest, which need no import.\n");
    for name in BUILT_IN {
        let source = read(&root.join(STDLIB).join(format!("{name}.fen")))?;
        let lead: Vec<String> =
            source.lines().take_while(|line| line.starts_with("##")).map(doc_text).collect();
        let _ = writeln!(page, "\n## `{name}`\n");
        write_doc(&mut page, &lead);
        for block in shown(&source, true) {
            for method in &block.members {
                let _ = writeln!(page, "\n### `{}`\n\n```fennec\n{}\n```\n", method.name, method.declared);
                write_doc(&mut page, &method.doc);
            }
        }
    }
    Ok(page)
}

/// The builtins' page: each builtin a program writes, with each way it's called and what it
/// does, in the table's order. `Ok`, `Err` and `replace`, which no program writes, aren't on it.
fn builtins_markdown() -> String {
    let mut page = header_from(
        "Builtins",
        "The functions every Fennec program has with no import, as len, sorted and parallel.",
        "the checker's table of builtins, in `crates/check/src/builtins.rs`, which an editor's hover \
         and completion read too. Change the table",
    );
    page.push_str(
        "\n# Builtins\n\nThe functions every program has, with no import. [The built-in types](/std/built-in/) \
         have the methods of `str`, `list`, `dict` and the rest.\n",
    );
    for builtin in fennec_check::builtins().iter().filter(|builtin| builtin.offered) {
        let forms: Vec<String> = builtin.signatures().collect();
        let _ = writeln!(
            page,
            "\n## `{}`\n\n```fennec\n{}\n```\n\n{}",
            builtin.name,
            forms.join("\n"),
            builtin.doc
        );
    }
    page
}

fn index_markdown(modules: &[Page]) -> String {
    let mut page =
        header("Standard library API", "Every module of Fennec's standard library, and what it gives.");
    page.push_str(
        "\n# Standard library API\n\nEvery module, written from its source. [The library page](/library/) says what each is \
         for, [the built-in types](/std/built-in/) have the methods of `str`, `list`, `dict` and the rest, and \
         [the builtins](/std/builtins/) are the functions every program has, as `len` and `sorted`.\n\n\
         | Module | What it's for |\n| --- | --- |\n",
    );
    for module in modules {
        let _ = writeln!(
            page,
            "| [`std.{0}`](/std/{0}/) | {1} |",
            module.name,
            first_sentence(&module.about).replace('|', "\\|")
        );
    }
    page
}

/// Every page, by the file it's written to under `site/src/pages/std`.
pub(crate) fn pages(root: &Path) -> Result<Vec<(String, String)>, String> {
    let mut modules = Vec::new();
    for name in module_names(root)? {
        if !OWN.contains(&name.as_str()) {
            modules.push(module_page(root, &name)?);
        }
    }
    let mut written: Vec<(String, String)> =
        modules.iter().map(|module| (format!("{}.md", module.name), module_markdown(module))).collect();
    written.push(("built-in.md".to_owned(), built_in_markdown(root)?));
    written.push(("builtins.md".to_owned(), builtins_markdown()));
    written.push(("index.md".to_owned(), index_markdown(&modules)));
    Ok(written)
}

/// Writes the pages into `site/src/pages/std`, replacing what was there.
pub(crate) fn write(root: &Path) -> Result<(), String> {
    let made = pages(root)?;
    let folder = root.join(PAGES);
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).map_err(|err| format!("couldn't make {PAGES}: {err}"))?;
    for (file, text) in made {
        std::fs::write(folder.join(&file), text)
            .map_err(|err| format!("couldn't write {PAGES}/{file}: {err}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{add_extended, builtins_markdown, kept_inside, shown};

    const SOURCE: &str = "## A die.
export struct Die:
    ## How many sides it has.
    sides = 6
    _rolled: int

    ## A roll.
    @intrinsic
    def roll(ref self) -> int

    def _seed(self) -> int:
        return 1

def helper() -> int:
    return 2

## How a roll fails.
export error RollError:
    ## It fell off the table.
    Lost
    Cracked(at: int)

## Every die's roll.
export def roll_all(
    dice: list[Die],
) -> list[int]:
    return []
";

    #[test]
    fn what_a_module_exports_is_shown_with_its_comments_and_public_members() {
        let found = shown(SOURCE, false);
        let names: Vec<&str> = found.iter().map(|item| item.name.as_str()).collect();
        assert_eq!(names, ["Die", "RollError", "roll_all"]);
        let die = found.first().unwrap();
        assert_eq!(die.declared, "struct Die");
        assert_eq!(die.doc, ["A die."]);
        let members: Vec<(&str, &str)> =
            die.members.iter().map(|member| (member.name.as_str(), member.declared.as_str())).collect();
        assert_eq!(members, [("sides", "sides = 6"), ("roll", "def roll(ref self) -> int")]);
        assert_eq!(
            die.members.last().unwrap().doc,
            ["A roll."],
            "a decorator stands between a method and its comment"
        );
        let cases: Vec<&str> =
            found.get(1).unwrap().members.iter().map(|case| case.declared.as_str()).collect();
        assert_eq!(cases, ["Lost", "Cracked(at: int)"]);
        assert_eq!(found.get(2).unwrap().declared, "def roll_all(dice: list[Die]) -> list[int]");
    }

    /// A `shared` type is shown by its name, not as `shared` (net's `Connection` was). A type the
    /// module extends without exporting is shown with its methods, as `std.time`'s `Clock` is, and
    /// an exported type's `extend` blocks add their methods to its own. An index method is named
    /// `[]`, where it had no name.
    #[test]
    fn shared_types_and_extended_ones_are_shown_with_their_methods() {
        let source = "## A connection.
export shared Conn:
    _handle: int

    ## Closes it.
    def close(self)

    ## The byte at `at`.
    def [](self, at: int) -> int

## The clock, given to `main`.
extend Clock:
    ## The moment now.
    @intrinsic
    def now(self) -> Instant

extend Conn:
    ## Whether it's open.
    def open(self) -> bool

extend Clock:
    def sleep(self, duration: Duration)
";
        let mut found = shown(source, false);
        add_extended(source, &mut found);
        let shown: Vec<(&str, &str, Vec<&str>)> = found
            .iter()
            .map(|item| {
                let methods = item.members.iter().map(|member| member.name.as_str()).collect();
                (item.name.as_str(), item.declared.as_str(), methods)
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("Conn", "shared Conn", vec!["close", "[]", "open"]),
                ("Clock", "extend Clock", vec!["now", "sleep"]),
            ]
        );
        assert_eq!(found.get(1).unwrap().doc, ["The clock, given to `main`."]);
    }

    #[test]
    fn the_builtins_page_shows_each_builtin_a_program_writes_from_the_checkers_table() {
        let page = builtins_markdown();
        let offered: Vec<_> = fennec_check::builtins().iter().filter(|builtin| builtin.offered).collect();
        assert!(offered.iter().any(|builtin| builtin.name == "parallel"));
        for builtin in offered {
            let forms: Vec<String> = builtin.signatures().collect();
            let entry = format!(
                "\n## `{}`\n\n```fennec\n{}\n```\n\n{}\n",
                builtin.name,
                forms.join("\n"),
                builtin.doc
            );
            assert!(page.contains(&entry), "{} isn't shown as\n{entry}", builtin.name);
        }
        // A builtin with more than one form shows each, one to a line.
        assert!(
            page.contains("```fennec\nround(x: float) -> int\nround(x: float, places: int) -> float\n```")
        );
        // What no program writes isn't offered.
        for hidden in ["Ok", "Err", "replace"] {
            assert!(!page.contains(&format!("## `{hidden}`")), "{hidden}");
        }
    }

    #[test]
    fn a_name_the_source_declares_without_export_is_kept_inside() {
        assert!(kept_inside(SOURCE, "helper"));
        assert!(kept_inside(SOURCE, "_seed"));
        assert!(!kept_inside(SOURCE, "Die"));
        assert!(!kept_inside(SOURCE, "loads"));
    }
}
