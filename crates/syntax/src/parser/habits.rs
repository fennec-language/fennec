//! What's written another way in other languages, as `let count = 3` and `count++`: named where the
//! parser meets it, with what Fennec writes. Each is an error already, so this only says more.

use super::Parser;
use crate::diagnostic::Diagnostic;
use crate::token::Tok;

/// The tokens around the one the parser stopped at, as text: a name, a keyword or a mark as it's
/// written, and nothing for any other.
struct Near<'a> {
    /// The one two before, and the one before.
    earlier: &'a str,
    before: &'a str,
    here: &'a str,
    next: &'a str,
    /// The word its line starts with.
    line: &'a str,
    /// Whether the one before starts its line, and whether this one does.
    starts: bool,
    at_start: bool,
    /// Whether this one can start a value, a type or a name.
    goes_on: bool,
}

/// What to say and what to write instead.
type Habit = Option<(String, String)>;

impl Parser {
    /// The error for a spelling from another language, where the parser expected `expected`, or
    /// `None` for any other mistake.
    pub(super) fn habit(&self, expected: &str) -> Option<Diagnostic> {
        let back =
            |by: usize| self.pos.checked_sub(by).and_then(|at| self.tokens.get(at)).map(|token| &token.tok);
        let near = Near {
            earlier: back(2).map_or("", written),
            before: back(1).map_or("", written),
            here: written(self.peek()),
            next: written(self.peek_at(1)),
            line: self.line_word(),
            starts: back(2).is_none_or(ends_line),
            at_start: back(1).is_none_or(ends_line),
            goes_on: matches!(
                self.peek(),
                Tok::Name(_) | Tok::Int(_) | Tok::Float(_) | Tok::Str(_) | Tok::FStr(_)
            ) || written(self.peek()) == "mut",
        };
        if near.at_start {
            let (message, help) = at_line_start(&near, expected)?;
            return Some(Diagnostic::new(message, self.span()).with_help(help));
        }
        if is_text(self.peek()) && back(1).is_some_and(is_text) {
            return Some(
                Diagnostic::new("two strings side by side aren't joined", self.span())
                    .with_help("write `+` between them"),
            );
        }
        let odd = self.number_or_quoted_type(expected);
        if let Some((message, help)) = odd
            .or_else(|| self.default_after_in(expected))
            .or_else(|| in_type(&near, expected))
            .or_else(|| made(&near, expected))
            .or_else(|| in_case(&near, expected))
            .or_else(|| names(&near, expected))
            .or_else(|| values(&near, expected))
            .or_else(|| defined(&near, expected))
            .or_else(|| ampersand_or_bar(&near, expected))
            .or_else(|| mark(&near, expected))
        {
            return Some(Diagnostic::new(message, self.span()).with_help(help));
        }
        if !near.goes_on || expected != "the end of the line" {
            return None;
        }
        // `mut` and a type may come between: `let mut count`, `final int count`.
        let between_them = near.here == "mut" || is_type(near.here) && is_word(near.next);
        let for_a_type = near.before == "impl" && near.next == "for";
        let named = match (between_them, for_a_type) {
            (true, _) => near.next,
            (_, true) => written(self.peek_at(2)),
            _ => near.here,
        };
        let (message, help) =
            declared(&near, named).or_else(|| word(&near, named)).or_else(|| between(&near))?;
        Some(Diagnostic::new(message, self.prev_span()).with_help(help))
    }
}

impl Parser {
    /// A number with nothing on one side of its `.`, and a type written as text.
    fn number_or_quoted_type(&self, expected: &str) -> Habit {
        let whole = |by: usize| {
            let at = self.pos.checked_sub(by).and_then(|at| self.tokens.get(at));
            matches!(at.map(|token| &token.tok), Some(Tok::Int(_)))
        };
        let (message, help) = match self.peek() {
            Tok::Int(_) | Tok::Float(_) if expected == "an enum case after `.`" => {
                ("a number has a digit before its `.`", "write `0.5`")
            }
            Tok::Str(_) if expected == "a type" => (
                "a type has no quotes around it",
                "take them out: a type can be used above where it's declared",
            ),
            here if expected == "a name after `.`" && whole(2) && written(here) != "." => {
                ("a number has a digit after its `.`", "write `5.0`")
            }
            _ => return None,
        };
        Some((message.to_owned(), help.to_owned()))
    }

    /// `[name for name in found else []]`: an `else` after a `for` in brackets, with no `if` since.
    fn default_after_in(&self, expected: &str) -> Habit {
        if written(self.peek()) != "else" || !matches!(expected, "`]`" | "`}`" | "`)`") {
            return None;
        }
        let mut closed = 0_usize;
        for token in self.tokens.get(..self.pos)?.iter().rev() {
            match written(&token.tok) {
                ")" | "]" | "}" => closed += 1,
                "(" | "[" | "{" => closed = closed.checked_sub(1)?,
                "if" if closed == 0 => return None,
                "for" if closed == 0 => break,
                _ => {}
            }
        }
        Some((
            "a default for what a `for` goes over needs brackets of its own".to_owned(),
            "write `[name for name in (found else [])]`".to_owned(),
        ))
    }

    /// The word the line being read starts with, or nothing.
    pub(super) fn line_word(&self) -> &str {
        let before = self.tokens.get(..self.pos).unwrap_or_default();
        let start = before.iter().rposition(|token| ends_line(&token.tok)).map_or(0, |at| at + 1);
        let word = |at: usize| self.tokens.get(at).map_or("", |token| written(&token.tok));
        if word(start) == "if" && word(start + 1) == "let" { "if let" } else { word(start) }
    }
}

fn written(tok: &Tok) -> &str {
    match tok {
        Tok::Name(name) => name,
        Tok::Kw(kw) => kw.text(),
        Tok::P(punct) => punct.text(),
        _ => "",
    }
}

fn ends_line(tok: &Tok) -> bool {
    matches!(tok, Tok::Newline | Tok::Indent | Tok::Dedent)
}

fn is_text(tok: &Tok) -> bool {
    matches!(tok, Tok::Str(_) | Tok::FStr(_))
}

fn is_type(word: &str) -> bool {
    matches!(word, "int" | "float" | "bool" | "str")
}

/// Whether a mark or a word stands between two values.
fn joins_two(mark: &str) -> bool {
    matches!(mark, "+" | "-" | "*" | "/" | "//" | "%" | "and" | "or" | "==" | "!=" | "<" | ">" | "<=" | ">=")
}

fn is_word(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
}

fn no(word: &str) -> String {
    format!("Fennec doesn't have `{word}`")
}

/// A line that starts with what no line can.
fn at_line_start(near: &Near<'_>, expected: &str) -> Habit {
    let (message, help) = match (near.here, near.next) {
        ("else" | "default" | "otherwise" | "_", _) if expected == "`case`" => {
            ("a `match`'s last case takes what the others leave".to_owned(), "write `case _:`")
        }
        _ if expected == "`case`" => (
            "each line here starts with `case`".to_owned(),
            "write `case 1:`, with what it does after the `:`, or under it",
        ),
        ("/", "*") => (no("/*"), "start each line of a comment with `#`"),
        ("//" | "/", _) => ("a comment starts with `#`".to_owned(), "write `# what it says`"),
        ("+", "+") => (no("++"), "write `count += 1`"),
        ("else", "if") => (no("else if"), "write `elif`"),
        // A name that can't be one, which is told as any other keyword is.
        ("else" | "elif" | "import" | "from", "=") => return None,
        ("else", _) => (
            "this `else` has no `if` above it".to_owned(),
            "put it right after the `if`'s lines, as far in as the `if` is; a loop has none, so a name set before its `break` says which way it ended",
        ),
        ("elif", _) => (
            "this `elif` has no `if` above it".to_owned(),
            "put it right after the `if`'s lines, as far in as the `if` is",
        ),
        ("import" | "from", _) => (
            "an import goes at the top of the file".to_owned(),
            "move it above everything that isn't an import",
        ),
        ("}", _) => braces(),
        _ => return None,
    };
    Some((message, help.to_owned()))
}

fn braces() -> (String, &'static str) {
    (
        "Fennec doesn't put a block in `{` and `}`".to_owned(),
        "end the line that starts the block with `:`, and indent the lines in it 4 spaces more",
    )
}

/// A type as other languages write it, as `[int]`, `Vec<int>` and `?int`.
fn in_type(near: &Near<'_>, expected: &str) -> Habit {
    let after_one = matches!(near.earlier, ":" | "->") && is_word(near.before);
    let (message, help) = match (near.before, near.here) {
        (_, "[") if near.earlier == "Callable" => {
            ("a function's type has no name", "write what it takes and what it gives back, as `(int) -> str`")
        }
        ("[", "]") | (_, "[") if expected == "a type" => (
            "a list's type is written with its name",
            "write `list[int]`, with what it holds in the brackets",
        ),
        (_, "{") if expected == "a type" => (
            "a dict's type is written with its name",
            "write `dict[str, int]`, with its keys' type and then its values', or `set[int]` for a set",
        ),
        (_, "?") if expected == "a type" => ("a type's `?` goes after it", "write `int?`"),
        (":", "ref" | "mut") if expected == "a type" => (
            "what a function changes has `ref` before its name, not in its type",
            "write `ref scores: list[int]`",
        ),
        ("(" | ",", "ref" | "mut") if expected == "a type" => (
            "a function that changes what it's given has no type to write",
            "take one that gives the changed value back, as `(list[int]) -> list[int]`",
        ),
        (name, ":") if is_word(name) && expected == "`)`" && matches!(near.earlier, "(" | ",") => {
            if near.line == "def" {
                (
                    "a function's type doesn't name what it takes",
                    "write only the types, as `(int, str) -> bool`",
                )
            } else {
                ("an argument is given by name with `=`", "write `area(width=3)`")
            }
        }
        (_, "*") if expected == "a type" => (
            "Fennec has no pointers",
            "take out the `*`: a value is given as it is, and one that's changed goes as `ref`, as `def add(ref scores: list[int])`",
        ),
        ("fn" | "Fn" | "func" | "function" | "def", "(") if after_one => {
            ("a function's type has no name", "write what it takes and what it gives back, as `(int) -> str`")
        }
        (_, "or") if after_one && near.line == "def" => {
            ("a type that's one of several has `|` between them", "write `int | str`")
        }
        (_, "<") | ("list" | "set" | "dict" | "tuple", "(") if after_one => {
            ("what a type holds goes in `[` and `]`", "write it as `list[int]`, or `dict[str, int]`")
        }
        (before, "->") if is_type(before) || after_one && expected != "the end of the line" => {
            ("what a function takes has brackets around it in a type", "write `(int) -> str`")
        }
        _ => return None,
    };
    Some((message.to_owned(), help.to_owned()))
}

const NOT_MADE_FROM: &str = "a type isn't made from another";
const HOLDS_OTHERS: &str = "end the line with `:` after its own name: a type fits an interface by having its methods, and holds another type in a field";

/// What a function's or a type's own line says of its type parameters, and what a `shared` name or a
/// `lock` is made with, as another language does.
fn made(near: &Near<'_>, expected: &str) -> Habit {
    let (message, help) = match (near.earlier, near.before, near.here) {
        (kind @ ("def" | "struct" | "enum" | "error" | "interface"), name, "<") => (
            "type parameters go in `[` and `]`",
            format!("write `{kind} {name}[{}]`", if near.next.is_empty() { "T" } else { near.next }),
        ),
        (_, name, "extends" | "implements" | "super") if expected == "`]`" => (
            "a type parameter says what it has to be after a `:`",
            format!("write `[{name}: Ordered]`, with the interface it fits"),
        ),
        (_, _, "extends" | "implements") if expected == "`:`" => (NOT_MADE_FROM, HOLDS_OTHERS.to_owned()),
        (_, ":", case) if expected == "an indented block" && near.line == "enum" && is_word(case) => (
            "each case of an enum goes on a line of its own",
            format!(
                "put `{case}` under the `enum` line, 4 spaces further in, and each other case under that"
            ),
        ),
        ("fails", first, ",") if near.line == "def" => (
            "the errors a function can fail with have `|` between them",
            format!("write `fails {first} | {}`", if near.next.is_empty() { "SaveError" } else { near.next }),
        ),
        ("test", ":", "") if near.line == "test" && expected == "a type" => {
            ("a test has a name, which is text", "write `test \"adds up\":`".to_owned())
        }
        (_, ":", other) if expected == "an indented block" && is_word(other) && near.next.is_empty() => {
            (NOT_MADE_FROM, HOLDS_OTHERS.to_owned())
        }
        (_, "test", name) if near.starts && near.goes_on && !name.is_empty() => {
            ("a test's name is text", format!("write `test \"{name}\":`"))
        }
        (_, "from", ".") if near.starts => (
            "an import has no `.` before its module",
            format!(
                "write `from {} import ...`: a file beside this one is imported by its name",
                if near.next.is_empty() { "name" } else { near.next }
            ),
        ),
        (_, _, "=>" | "=") if expected == "`:`" && near.line == "def" => (
            "a `def` has its body after a `:`",
            "write `:` and `return` there, as `def twice(count: int) -> int: return count * 2`".to_owned(),
        ),
        (_, _, "*" | "/") if expected == "a parameter name" && matches!(near.next, "," | ")") => (
            "parameters have no `*` or `/` between them",
            "take it out: one with a default is always passed by its name, and the others by place or by name"
                .to_owned(),
        ),
        (_, "import", "*") => (
            "an import names each thing it brings in",
            "write `from std.math import sqrt, floor`, or `from std import math` and `math.sqrt(x)`"
                .to_owned(),
        ),
        (_, _, "(") if expected == "a name to import" => (
            "an import's names have no brackets around them",
            "take them out: write `from std import json, toml` on one line, or import some on a second line"
                .to_owned(),
        ),
        (_, _, ",") if expected == "the end of the line" && near.line == "import" => (
            "each file is imported on a line of its own",
            "write `import shapes`, then `import units` under it".to_owned(),
        ),
        (_, _, "where") if expected == "`:`" && near.line == "def" => (
            "a type parameter says what it has to be where it's declared",
            "write it in the brackets after the name, as `def total[T: Ordered](items: list[T])`".to_owned(),
        ),
        (_, "shared", "mut") | ("mut", "shared", _) => (
            "a `shared` name takes no `mut`: what it holds is changed inside a `lock`",
            "write `shared count = 0`, and change it under `lock ref count:`".to_owned(),
        ),
        (_, "shared", _) if near.goes_on => (
            "a `shared` value is made on a line of its own",
            "write `shared scores = Scores()`, then use `scores` here".to_owned(),
        ),
        ("with", "lock", _) if near.goes_on => (
            "a `lock` has no `with` before it",
            "write `lock scores:` to read, or `lock ref scores:` to change it".to_owned(),
        ),
        _ => return None,
    };
    Some((message.to_owned(), help))
}

/// What a `case` says, or what comes after a value, as another language writes it.
fn in_case(near: &Near<'_>, expected: &str) -> Habit {
    let (message, help) = match near.here {
        "{" if expected == "a pattern" => (
            "a `case` can't look inside a dict".to_owned(),
            "ask the dict for what it holds, as `found = scores.get(\"ann\")`, and `match` that",
        ),
        "else" if expected == "a pattern" => {
            ("a `match`'s last case takes what the others leave".to_owned(), "write `case _:`")
        }
        ">" | "<" | ">=" | "<=" | "==" | "!=" | "not" if expected == "a pattern" => (
            "a `case` has no comparison".to_owned(),
            "name the value and ask with `if`, as `case count if count > 2:`",
        ),
        ">" | "<" | ">=" | "<=" | "==" | "!=" if expected == "`:`" && near.line == "case" => (
            "a `case` has no comparison".to_owned(),
            "name the value and ask with `if`, as `case count if count > 2:`",
        ),
        "as" if near.line == "case" && matches!(expected, "`]`" | "`)`") => (
            "a `case` can't name a part it also tests".to_owned(),
            "take the part by a name and ask with `if`, as `case [kind, name] if kind in [\"d\", \"f\"]:`",
        ),
        "(" if near.line == "case" && is_type(near.before) => (
            "a `case` doesn't test for a built-in type".to_owned(),
            "take the value by a name and ask with `is`, as `case (left, right) if left is int:`",
        ),
        "." if matches!(expected, "`:`" | "`]`" | "`)`") && near.line == "case" => (
            "a `case` has no range".to_owned(),
            "name the value and ask with `if`, as `case count if 1 <= count < 5:`",
        ),
        "," if expected == "the end of the line" && near.line == "yield" => {
            ("`yield` gives one value".to_owned(), "put several in brackets, as `yield (name, age)`")
        }
        "," if expected == "`:`" && near.line == "match" => (
            "a `match` takes one value".to_owned(),
            "put several in brackets, as `match (left, right):`, with `case (1, 2):` under it",
        ),
        "," if expected == "`:`" && matches!(near.line, "if" | "while") => (
            format!("{} `{}` asks about one value", if near.line == "if" { "an" } else { "a" }, near.line),
            "compare several at once in brackets, as `(left, right) == (1, 2)`, or join two questions with `and`",
        ),
        "or" if expected == "`:`" && near.line == "case" => {
            ("a `case` for several values has `|` between them".to_owned(), "write `case 1 | 2:`")
        }
        "when" if expected == "`:`" && near.line == "case" => {
            (no("when"), "write `if`, as `case count if count > 2:`")
        }
        "=" if near.line == "if let" => (
            no("if let"),
            "write a `match` with a `case` for it, or `found = find(1) else return` for a value that may be None",
        ),
        "from" if near.before == "yield" => (no("yield from"), "write `for item in items: yield item`"),
        "finally" => (
            no("finally"),
            "what a `with` opens is closed where its block ends, however it ends: write `with open_box() as box:`",
        ),
        _ => return None,
    };
    Some((message, help.to_owned()))
}

const EQUALS: &str = "`=` gives a name its value, and `==` compares";

/// A value made, made another type or picked, as another language does it.
fn values(near: &Near<'_>, expected: &str) -> Habit {
    let line_ends = expected == "the end of the line";
    let (message, help) = match (near.earlier, near.before, near.here) {
        (_, _, leaves @ ("fail" | "return" | "break" | "continue")) if expected == "a value" => (
            "what leaves here gives no value",
            format!(
                "write it first, on a line of its own, as `if len(found) == 0: {leaves}{}`",
                match leaves {
                    "fail" => " Missing()",
                    "return" => " None",
                    _ => "",
                }
            ),
        ),
        (_, name, "{") if line_ends && name.starts_with(|first: char| first.is_ascii_uppercase()) => (
            "a value is made with `(` and `)`",
            format!("write `{name}(...)`, with `=` after each field's name, as `{name}(name=\"Ada\")`"),
        ),
        (kind, ")", _) if line_ends && near.goes_on && is_type(kind) => (
            "a value isn't made another type with brackets before it",
            format!("write the type as a call, as `{kind}(count)`"),
        ),
        (_, mark, "") if expected == "a value" && joins_two(mark) && near.earlier != mark => (
            "a line that ends with a mark doesn't go on to the next",
            format!(
                "put it all in brackets, which can span lines, as `total = (first {mark}` with `second)` on the next line"
            ),
        ),
        (_, "and" | "or", "<" | ">" | "<=" | ">=" | "==" | "!=") if expected == "a value" => (
            "a comparison has a value on each side",
            "name it again, as `count > 3 and count < 10`, or ask both at once, as `3 < count < 10`"
                .to_owned(),
        ),
        (_, _, "else") if matches!(expected, "`]`" | "`}`" | "`)`") => (
            "the `if` after a `for` picks which items to keep, with no `else`",
            "to choose what each becomes, write it in front, as `[x if x > 0 else 0 for x in items]`"
                .to_owned(),
        ),
        _ => return None,
    };
    Some((message.to_owned(), help))
}

/// The names a loop, a `with` or an arrow function gives, written as other languages take them.
fn names(near: &Near<'_>, expected: &str) -> Habit {
    let (message, help) = match (near.earlier, near.before, near.here, near.next) {
        (_, ",", "(" | "[", _) if expected == "a loop variable" => (
            "a pair inside a pair has one name in a loop".to_owned(),
            "write `for at, pair in enumerate(pairs):`, then take it apart in the loop, as `x, y = pair`, or read a part, as `pair[0]`",
        ),
        (_, _, "*", _) if expected == "a loop variable" => (
            "Fennec doesn't unpack with `*`".to_owned(),
            "name each part, as `for x, y in pairs:`, or give them one name and read its parts, as `pair[1:]`",
        ),
        (_, _, ":", _) if expected == "`in`" => (
            "a loop's name has no type written on it".to_owned(),
            "write `for x in items:`: `x` takes its type from the items",
        ),
        (_, kind, _, _) if expected == "`in`" && is_type(kind) => (
            "a loop's name has no type written on it".to_owned(),
            "write `for x in items:`: `x` takes its type from the items",
        ),
        (_, "as", "(" | "[", _) if expected == "a name after `as`" => (
            "the names after `as` have no brackets around them".to_owned(),
            "write `with left, right as x, y:`, or `with split() as x, y:` for one source that lends a pair",
        ),
        (_, ")", "=>", _) => (
            "an arrow function takes names alone, with nothing inside one".to_owned(),
            "give each value one name and read its parts, as `pair => pair[0]`, or `(at, pair) => pair[0]`",
        ),
        (_, "for", "(" | "[", _) => (
            "a loop's names have no brackets around them".to_owned(),
            "write `for x in items:`, or `for x, y in pairs:`, and take a pair inside a pair apart in the loop",
        ),
        _ => return None,
    };
    Some((message, help.to_owned()))
}

/// What another language defines after `def`, or leaves out there.
fn defined(near: &Near<'_>, expected: &str) -> Habit {
    if expected != "a function name" || near.before != "def" {
        return None;
    }
    let here = near.here;
    let (message, help) = match here {
        "(" => (
            "a function has a name".to_owned(),
            "write it after `def`, as `def area(self) -> float:`, or an arrow for one with no name, as `x => x + 1`",
        ),
        "!=" => (
            format!("a type doesn't define `{here}`"),
            "`!=` comes from `def ==(self, other: T) -> bool`: write that one alone",
        ),
        ">" | "<=" | ">=" => (
            format!("a type doesn't define `{here}`"),
            "`<=`, `>` and `>=` come from `def <(self, other: T) -> bool`: write that one alone",
        ),
        "+=" | "-=" | "*=" | "/=" | "//=" | "%=" | "**=" => (
            format!("a type doesn't define `{here}`"),
            "`x += y` comes from `def +(self, other: T) -> T`, which gives back a new value, and the others do as it does",
        ),
        "not" | "and" | "or" | "is" | "~" | "@" => (
            format!("a type doesn't define `{here}`"),
            "give the method a name, as `def joined(self, other: T) -> T`",
        ),
        _ => return None,
    };
    Some((message, help.to_owned()))
}

/// `&` and `|`, which other languages write more with than Fennec does.
fn ampersand_or_bar(near: &Near<'_>, expected: &str) -> Habit {
    let (message, help) = match (near.earlier, near.before, near.here) {
        (_, "&", "&") => ("Fennec writes `and`, not `&&`".to_owned(), "write `ready and open`"),
        (_, "|", "|") => ("Fennec writes `or`, not `||`".to_owned(), "write `ready or open`"),
        (":", kind, "&") if is_word(kind) => (
            "a parameter's type can't join two with `&`".to_owned(),
            "a type parameter can: write `def shown[T: Named & Priced](item: T) -> str:`",
        ),
        (_, _, "&") => (
            "Fennec has no `&` before a value or in a type".to_owned(),
            "take out the `&`: a value is given as it is, and one that's changed goes as `ref`, as `def add(ref scores: list[int])` called as `add(ref scores)`",
        ),
        (_, _, "|") if expected == "a value" => (
            "an arrow function has no `|`s around its parameters".to_owned(),
            "write `x => x + 1`, or `(x, y) => x + y`",
        ),
        _ => return None,
    };
    Some((message, help.to_owned()))
}

/// A mark other languages have, where the parser stopped inside it.
fn mark(near: &Near<'_>, expected: &str) -> Habit {
    let line_ends = expected == "the end of the line";
    let (message, help) = match (near.earlier, near.before, near.here, near.next) {
        (_, "lend", "ref", _) => (
            "`lend` takes no `ref`".to_owned(),
            "take it off: a block that changes what it's lent says so, as `with changing(...) as ref draft:`",
        ),
        (_, "parallel", "for", _) => (
            "a loop's rounds run at once when what it goes over is in `parallel(...)`".to_owned(),
            "write `for item in parallel(items):`",
        ),
        (_, word, "def", _) if near.starts => {
            (format!("a function has no `{word}` before its `def`"), "take it out")
        }
        (_, "+", "+", _) | (_, _, "+", "+") => (no("++"), "write `count += 1`"),
        (_, _, "+", _) if expected == "a value" => {
            ("a number has no `+` before it".to_owned(), "take out the `+`")
        }
        ("-", "-", "", _) => (no("--"), "write `count -= 1`"),
        (_, "==", "=", _) => ("Fennec writes `==`, not `===`".to_owned(), "take out one `=`"),
        (_, "!=", "=", _) => ("Fennec writes `!=`, not `!==`".to_owned(), "take out one `=`"),
        (_, "<", ">", _) => ("Fennec writes `!=`, not `<>`".to_owned(), "write `left != right`"),
        (_, ".", ".", ".") if near.line == "case" => {
            (no("..."), "write `*rest` for the others, or `*_`, as `case [first, *rest]:`")
        }
        (_, ".", ".", ".") => (no("..."), "write `pass` where there's nothing to do yet"),
        (_, ".", ".", _) => (
            no(".."),
            "a run of numbers is `range(0, 3)`, which stops before 3, and part of a list is `items[0:3]`",
        ),
        (_, _, ":", ":") => (no("::"), "write `.`, as `math.sqrt(x)`"),
        (_, _, "->", _) if line_ends => (no("->"), "a field is read with `.`, as `unit.name`"),
        ("?", "?", _, _) => (no("??"), "write `x else 0`, which gives 0 where `x` is None"),
        (_, "?", _, _) if near.goes_on && (line_ends || expected == "`)`") => {
            ("Fennec doesn't have `? :`".to_owned(), "write `left if ready else right`")
        }
        (_, _, "else" | "elif", _) if line_ends || near.before == "return" => (
            "an `if`'s `else` goes on a line of its own".to_owned(),
            "put `else:` under the `if`, as far in as the `if` is",
        ),
        (_, _, "{", _) if expected == "`:`" => braces(),
        (_, _, "=", _) if expected == "`:`" && near.line == "while" => (
            EQUALS.to_owned(),
            "write `==` to compare, or give a name its value inside the loop: `while True:`, then `line = ...`, and `break` where there's no more",
        ),
        (_, _, "=", _) if expected == "`:`" && matches!(near.line, "if" | "elif" | "match") => {
            (EQUALS.to_owned(), "write `==`, as `if count == 3:`")
        }
        (_, _, "=", _) if near.line == "assert" => (EQUALS.to_owned(), "write `==`, as `assert count == 3`"),
        (_, ")", "as", kind) if line_ends && kind.starts_with(|first: char| first.is_ascii_uppercase()) => (
            "a value isn't made another type with `as`".to_owned(),
            "say what to read where it's read, as `json.loads[Player](text)?`, and ask which type a value is with `is`, as `if unit is Archer:`",
        ),
        (_, _, "as", _) if line_ends => (
            "a value isn't made another type with `as`".to_owned(),
            "write the type as a call, as `float(count)`",
        ),
        (_, _, "then", _) if expected == "`:`" => (no("then"), "write `:`, as `if count == 3:`"),
        (_, ")", _, _)
            if expected == "`:`" && near.goes_on && matches!(near.line, "if" | "elif" | "while" | "for") =>
        {
            ("what a line does goes after a `:`".to_owned(), "write `:` after the `)`, as `if count == 3:`")
        }
        (_, _, "throws" | "raises", _) if expected == "`:`" => {
            (no(near.here), "write `fails`, as `def load(path: str) -> str fails IoError:`")
        }
        (_, _, "of", _) if expected == "`in`" => (no("of"), "write `for x in items:`"),
        ("loop" | "do", ":", here, _) if here.is_empty() || near.line == near.earlier => {
            (no(near.earlier), "write `while True:`, and `break` where it ends")
        }
        _ => return None,
    };
    Some((message, help.to_owned()))
}

/// A name declared as another language does, with a word or its type before it: `let count = 3`,
/// `int count = 3`, `fn add(x: int)`.
fn declared(near: &Near<'_>, named: &str) -> Habit {
    if !near.starts && !matches!(near.earlier, "export" | "static" | "public" | "private" | "const" | "final")
    {
        return None;
    }
    let named = if named.is_empty() { "count" } else { named };
    let word = near.before;
    let help = match word {
        "let" | "var" | "val" | "auto" | "local" => {
            format!("a name is made by giving it a value: write `{named} = ...`, or `mut {named} = ...` if it changes")
        }
        "const" | "final" | "static" => {
            format!("write `{named} = ...`: a name keeps its value unless it's made with `mut`")
        }
        _ if is_type(word) => {
            return Some((
                "a type goes after its name".to_owned(),
                format!("write `{named}: {word} = ...`, or `{named} = ...`, which takes its type from its value"),
            ));
        }
        "fn" | "func" | "function" | "fun" => format!("write `def {named}(...):`"),
        "trait" | "protocol" => format!("write `interface {named}:`"),
        "impl" => format!("a type's methods go under its fields in its `struct`: to add some elsewhere, write `extend {named}:`"),
        "public" | "private" | "protected" => {
            "take it out: `export` before a top-level name shows it to other kits, and a field or method whose name starts with `_` is private to its file".to_owned()
        }
        "alias" | "typedef" => {
            "write `type`, as `type Names = list[str]`, at the left edge of the file".to_owned()
        }
        "namespace" | "package" | "module" => "take it out: a file's own name is what others import it by".to_owned(),
        "use" | "using" | "include" | "require" => {
            "write `from std import json`, or `from std.collections import Table`, at the top of the file".to_owned()
        }
        "type" => "a type is declared at the top of the file, as `type Pair = (int, int)`".to_owned(),
        "struct" | "enum" | "interface" | "error" => {
            format!("move `{word} {named}:` out of the function, to the left edge of the file")
        }
        _ => return None,
    };
    if matches!(word, "type" | "struct" | "enum" | "interface" | "error") {
        return Some(("a type can't be declared inside a function".to_owned(), help));
    }
    Some((no(word), help))
}

/// A word other languages have before a value.
fn word(near: &Near<'_>, named: &str) -> Habit {
    let named = if named.is_empty() { "x" } else { named };
    let help = match near.before {
        "new" => format!("a type's name makes one: write `{named}(...)`"),
        "await" if near.next == "." => {
            "take it out: a call waits where it's written, and `launch` runs work beside it".to_owned()
        }
        "await" => {
            format!("a call waits where it's written, and `launch` runs work beside it: write `{named}(...)`")
        }
        "async" => {
            "take it out: a call waits where it's written, and `launch` runs work beside it".to_owned()
        }
        "typeof" => format!("a type is tested with `is`, as `{named} is int`"),
        "throw" => format!("write `fail {named}(...)`, where `{named}` is declared with `error {named}:`"),
        "switch" => format!("write `match {named}:`, with a `case` for each"),
        "launch" | "go" | "spawn" => {
            return Some((
                "a task is launched for a block, with `with`".to_owned(),
                format!("write `with launch(() => {named}(...))?:`: the task has ended when the block does"),
            ));
        }
        "elseif" | "elsif" => "write `elif`".to_owned(),
        "unless" => "write `if not ...:`".to_owned(),
        "until" => "write `while not ...:`".to_owned(),
        "foreach" => format!("write `for {named} in ...:`"),
        "repeat" => "write `for _ in range(3):`".to_owned(),
        "print" | "println" | "echo" | "puts" => {
            "write `stdout.print(...)`, with `stdout: Stdout` among the parameters".to_owned()
        }
        "delete" => "take an item out of a list, or a key out of a dict, with `_ = items.pop(at)`".to_owned(),
        _ => return None,
    };
    Some((no(near.before), help))
}

/// A word other languages have between two values.
fn between(near: &Near<'_>) -> Habit {
    let help = match near.here {
        "instanceof" => "a type is tested with `is`, as `shape is Circle`",
        "xor" => "write `^` between numbers, and `!=` between bools",
        "mod" => "write `%`",
        "div" => "write `//`",
        "ms" | "milliseconds" | "s" | "second" | "seconds" | "minute" | "minutes" | "hour" | "hours"
            if near.before.is_empty() =>
        {
            return Some((
                "a length of time has its unit right after the number".to_owned(),
                "write `200ms`, `5s`, `10min` or `2h`".to_owned(),
            ));
        }
        _ => return None,
    };
    Some((no(near.here), help.to_owned()))
}

#[cfg(test)]
mod tests {
    /// Every spelling in `habits.txt`, each with what's said and the help, in the body of `main`, or
    /// at the left edge of the file after a `^`. A `\n` in one ends its line.
    #[test]
    fn spellings_from_other_languages_say_what_fennec_writes() {
        let mut lines = include_str!("habits.txt").lines();
        let mut tried = 0;
        while let (Some(code), Some(message), Some(help)) = (lines.next(), lines.next(), lines.next()) {
            let source = match code.strip_prefix('^') {
                Some(code) => format!("{}\n", code.replace("\\n", "\n")),
                None => format!("def main():\n    {}\n", code.replace("\\n", "\n    ")),
            };
            let said = crate::parse(&source).err();
            let said = said.map(|said| (said.message, said.help.unwrap_or_default()));
            assert_eq!(said, Some((message.trim().to_owned(), help.trim().to_owned())), "{code}");
            tried += 1;
        }
        assert!(tried > 60, "only {tried}");
    }
}
