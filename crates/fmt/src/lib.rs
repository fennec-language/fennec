//! `fennec fmt`: Fennec's one style, with no options.
//!
//! The formatter works on tokens, so it can only change the space between them: it never
//! adds, drops or reorders code, apart from a trailing comma on a list it breaks across
//! lines. Comments are kept word for word. After formatting, it parses the result and checks
//! the syntax tree and the comments are the same as before, and refuses to change the file
//! if they aren't.

mod blocks;
mod comments;
mod layout;
mod output;
mod spacing;
mod tree;

use fennec_syntax::Diagnostic;

/// The widest a line gets before a bracketed list in it breaks across lines.
pub const WIDTH: usize = 100;

/// Spaces per level of indentation.
pub const INDENT: usize = 4;

/// Why a file couldn't be formatted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The file doesn't parse, so there's nothing safe to format.
    Syntax(Diagnostic),
    /// Formatting would have changed the file's meaning or comments. This is a bug in the
    /// formatter; the file is left alone.
    WouldChange(&'static str),
    /// Formatted, the file would nest deeper than one that parses may, as the brackets around a
    /// line that breaks are one level more. The file is left alone.
    TooDeep,
}

/// Formats a whole `.fen` file.
pub fn format(source: &str) -> Result<String, Error> {
    let before = fennec_syntax::parse(source).map_err(Error::Syntax)?;
    // Every line ends in `\n`, those between `"""`s too, which read the same either way.
    let unix = source.replace("\r\n", "\n");
    let source = unix.as_str();
    let lexed = fennec_syntax::lex_source(source).map_err(Error::Syntax)?;
    // Each pair the language writes two ways that read the same is written one way first, which
    // leaves the syntax tree as it was, so the check after formatting holds it too.
    let written = one_form(source, &lexed.tokens);
    let lexed =
        if written == source { lexed } else { fennec_syntax::lex_source(&written).map_err(Error::Syntax)? };
    let source = written.as_str();
    let comments = comments::Comments::attach(source, &lexed.tokens, &lexed.comments);
    let mut driver = blocks::Driver::new(source, &lexed.tokens, comments);
    driver.run();
    let formatted = output::render(&driver.writer.lines);
    check_same(source, &before, &formatted)?;
    Ok(formatted)
}

/// The source with each pair the language writes two ways written the one way: a test block's
/// name with no empty brackets after it, `test "adds":`, and an arrow's one parameter in
/// brackets, `(x) => x.upper()`. Each way parses to the same tree.
fn one_form(source: &str, tokens: &[fennec_syntax::SourceToken]) -> String {
    use fennec_syntax::TokenKind::{Dedent, Keyword, Name, Newline, Punct, Str};
    let text = |at: usize| {
        tokens.get(at).and_then(|token| {
            let (start, end) =
                (usize::try_from(token.span.start).ok()?, usize::try_from(token.span.end).ok()?);
            source.get(start..end)
        })
    };
    let kind = |at: usize| tokens.get(at).map(|token| token.kind);
    let place = |at: usize, end: bool| {
        tokens
            .get(at)
            .and_then(|token| usize::try_from(if end { token.span.end } else { token.span.start }).ok())
    };
    // Edits as (where, how much to take out, what to put in), in source order.
    let mut edits: Vec<(usize, usize, &str)> = Vec::new();
    for at in 0..tokens.len() {
        // `test` isn't a kept word, so a test block is one that starts a line.
        let starts_line =
            at == 0 || matches!(kind(at - 1), Some(Newline | fennec_syntax::TokenKind::Indent | Dedent));
        let empty_brackets = text(at) == Some("test")
            && matches!(kind(at), Some(Keyword | Name))
            && starts_line
            && kind(at + 1) == Some(Str)
            && text(at + 2) == Some("(")
            && text(at + 3) == Some(")")
            && text(at + 4) == Some(":");
        if empty_brackets && let (Some(start), Some(end)) = (place(at + 2, false), place(at + 3, true)) {
            edits.push((start, end - start, ""));
        }
        // `lock` isn't a kept word either: it starts a `lock` statement only before a name, so an
        // arrow right after it keeps its parameter bare. In brackets it would be a call of `lock`.
        let after_lock = at > 0 && kind(at - 1) == Some(Name) && text(at - 1) == Some("lock");
        let lone_parameter = kind(at) == Some(Name)
            && kind(at + 1) == Some(Punct)
            && text(at + 1) == Some("=>")
            && !after_lock;
        if lone_parameter && let (Some(start), Some(end)) = (place(at, false), place(at, true)) {
            edits.push((start, 0, "("));
            edits.push((end, 0, ")"));
        }
    }
    let mut written = String::with_capacity(source.len() + edits.len());
    let mut from = 0;
    for (at, taken, put) in edits {
        written.push_str(source.get(from..at).unwrap_or(""));
        written.push_str(put);
        from = at + taken;
    }
    written.push_str(source.get(from..).unwrap_or(""));
    written
}

/// Checks formatting kept the syntax tree and every comment. A failure here is a bug in the
/// formatter, so the file is left alone.
fn check_same(source: &str, before: &fennec_syntax::Module, formatted: &str) -> Result<(), Error> {
    let after = fennec_syntax::parse(formatted).map_err(|problem| {
        if fennec_syntax::nests_too_deep(&problem) { Error::TooDeep } else { Error::WouldChange("meaning") }
    })?;
    if !same_shape(before, &after) {
        return Err(Error::WouldChange("meaning"));
    }
    if comment_texts(source) != comment_texts(formatted) {
        return Err(Error::WouldChange("comments"));
    }
    Ok(())
}

/// Whether two modules hold the same items, wherever each part of them is: the hash of each's
/// encoding with every span left out, its imports first and sorted, names included, since their
/// order means nothing. Each tree is walked once, into its hash, so neither's encoding is held.
fn same_shape(one: &fennec_syntax::Module, other: &fennec_syntax::Module) -> bool {
    use fennec_syntax::Item;
    use fennec_syntax::codec::{Encode, Writer};
    let shape = |module: &fennec_syntax::Module| {
        // The imports alone are copied, to sort: they're a few lines of a file.
        let mut imports: Vec<_> = module
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Import(import) => {
                    let mut import = import.clone();
                    let mut pairs: Vec<_> =
                        import.names.drain(..).zip(std::mem::take(&mut import.aliases)).collect();
                    pairs.sort();
                    (import.names, import.aliases) = pairs.into_iter().unzip();
                    import.span = fennec_syntax::Span::default();
                    Some(import)
                }
                _ => None,
            })
            .collect();
        imports.sort_by_key(|import| format!("{import:?}"));
        let mut writer = Writer::hashing_without_spans();
        imports.encode(&mut writer);
        for item in module.items.iter().filter(|item| !matches!(item, Item::Import(_))) {
            item.encode(&mut writer);
        }
        writer.into_hash()
    };
    shape(one) == shape(other)
}

/// A syntax tree written out with every position left out, so trees from differently laid
/// out sources compare equal.
pub fn without_spans(module: &fennec_syntax::Module) -> String {
    const MARK: &str = "Span { start: ";
    let debug = format!("{module:?}");
    let mut out = String::with_capacity(debug.len());
    let mut rest = debug.as_str();
    while let Some(at) = rest.find(MARK) {
        out.push_str(rest.get(..at).unwrap_or(""));
        out.push_str("Span");
        let after = rest.get(at..).unwrap_or("");
        rest = after.find('}').and_then(|end| after.get(end + 1..)).unwrap_or("");
    }
    out.push_str(rest);
    out
}

/// Every comment, as the formatter writes it, sorted: sorting imports moves their comments.
fn comment_texts(source: &str) -> Vec<String> {
    let mut texts: Vec<String> = fennec_syntax::lex_source(source)
        .map(|lexed| {
            lexed
                .comments
                .iter()
                .map(|span| layout::spaced(comments::text(source, *span).trim_end()))
                .collect()
        })
        .unwrap_or_default();
    texts.sort();
    texts
}

#[cfg(test)]
mod tests {
    use super::{Error, check_same, comment_texts, without_spans};

    fn parse(source: &str) -> fennec_syntax::Module {
        fennec_syntax::parse(source).unwrap()
    }

    #[test]
    fn trees_compare_without_their_positions() {
        let tree = without_spans(&parse("def f():\n    pass\n"));
        assert_eq!(
            tree,
            "Module { items: [Function(FnDef { name: \"f\", generics: [], params: [], ret: None, arrow: None, fails: None, \
             body: [Stmt { kind: Pass, span: Span }], annotations: [], span: Span })], std_rewritten: [], \
             holds: Holds { accepted: [], only_worked_out: false, moved: [] }, files: [], copied: [], std_calls: [], own_calls: [] }"
        );
        assert_eq!(tree, without_spans(&parse("def  f( ):\n\n        pass\n")));
        assert_ne!(tree, without_spans(&parse("def g():\n    pass\n")));
    }

    #[test]
    fn comments_are_listed_sorted_with_their_space_after_the_hash() {
        assert_eq!(comment_texts("x = 1  #two\n# one  \n"), ["# one", "# two"]);
        assert_eq!(comment_texts("x = 1\n"), Vec::<String>::new());
    }

    #[test]
    fn a_result_that_changes_the_file_is_refused() {
        let source = "def f():\n    pass  # why\n";
        let before = parse(source);
        assert_eq!(check_same(source, &before, "def f():\n    pass  # why\n"), Ok(()));
        assert_eq!(
            check_same(source, &before, "def g():\n    pass  # why\n"),
            Err(Error::WouldChange("meaning"))
        );
        assert_eq!(check_same(source, &before, "def f(:\n"), Err(Error::WouldChange("meaning")));
        // A difference deep in a body, and one in a literal, are differences too.
        let deep = "def f():\n    if go:\n        x = 1 + 2\n";
        assert_eq!(
            check_same(deep, &parse(deep), "def f():\n    if go:\n        x = 2 + 1\n"),
            Err(Error::WouldChange("meaning"))
        );
        assert_eq!(
            check_same(deep, &parse(deep), "def f():\n    if go:\n        x = 1 + 3\n"),
            Err(Error::WouldChange("meaning"))
        );
        // Imports and the names they bring in may be sorted.
        let imports = "from b import y, x\nfrom a import z\n";
        assert_eq!(check_same(imports, &parse(imports), "from a import z\nfrom b import x, y\n"), Ok(()));
        assert_eq!(check_same(source, &before, "def f():\n    pass\n"), Err(Error::WouldChange("comments")));
    }
}
