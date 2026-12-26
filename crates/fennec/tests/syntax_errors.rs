//! A syntax error names what the parser expected and what it found instead.

#[test]
fn syntax_errors_say_what_was_expected_and_found() {
    let cases = [
        ("x = ]", "expected a value, found `]`"),
        ("x = }", "expected a value, found `}`"),
        ("x = ,", "expected a value, found `,`"),
        ("x = :", "expected a value, found `:`"),
        ("x = ..", "Fennec doesn't have `..`"),
        ("x = =", "expected a value, found `=`"),
        ("x = >", "expected a value, found `>`"),
        ("x = /", "expected a value, found `/`"),
        ("x = %", "expected a value, found `%`"),
        ("import (", "expected a module name, found `(`"),
        ("import [", "expected a module name, found `[`"),
        ("import {", "expected a module name, found `{`"),
        ("x = (1 ]", "expected `)`, found `]`"),
        ("x = [1 )", "expected `]`, found `)`"),
        ("x = {1: 2 )", "expected `}`, found `)`"),
        ("def f x", "expected `(`, found `x`"),
        ("def [x](self):", "expected a function name, found `[`"),
        ("struct Point", "expected `:`, found the end of the line"),
        ("x = 1 1", "expected the end of the line, found a number"),
        ("match words:\n    case \"go\", way: pass", "a `case`'s items go inside brackets"),
        ("match words:\n    case (first, second), third: pass", "a `case`'s items go inside brackets"),
        (
            "match words:\n    case *rest: pass",
            "`*` in a `case` takes the rest of a list's items, so it goes inside `[...]`",
        ),
        (
            "match words:\n    case (first, *rest): pass",
            "`*` in a `case` takes the rest of a list's items, so it goes inside `[...]`",
        ),
        ("match words:\n    case [*_, word, *_]: pass", "a `case` takes the rest of a list's items once"),
        ("match words:\n    case [*3]: pass", "expected a name or `_` after `*`, found a number"),
        ("match words:\n    case [first: pass", "expected `]`, found `:`"),
        ("items[0], shown() = 1, 2", "this can't be assigned to"),
        ("items[0], (low, high) = 1, pair", "this can't be assigned to"),
    ];
    for (source, message) in cases {
        let error = fennec_syntax::parse(&format!("{source}\n")).err().map(|diagnostic| diagnostic.message);
        assert_eq!(error.as_deref(), Some(message), "{source}");
    }
}

/// `del` says the `pop` that does the same with what it takes out of, all of it, or shows one of
/// its own where an index is more than a name, a number or a string.
#[test]
fn a_del_says_the_pop_that_takes_out_the_same_item() {
    let cases = [
        ("names[0]", "names.pop(0)"),
        ("ages[\"ana\"]", "ages.pop(\"ana\")"),
        ("grid[row][at]", "grid[row].pop(at)"),
        ("cubes[0][1][2]", "cubes[0][1].pop(2)"),
        ("board.rows[0]", "board.rows.pop(0)"),
        ("board.rows[0].cells[at]", "board.rows[0].cells.pop(at)"),
        ("board.rows[at + 1]", "items.pop(at)"),
        ("grid[0][at + 1]", "items.pop(at)"),
        ("grid[at + 1][0]", "items.pop(at)"),
        ("grid[0].cells", "items.pop(at)"),
        ("made(1)[0]", "items.pop(at)"),
        ("grid[0](1)", "items.pop(at)"),
        ("name", "items.pop(at)"),
    ];
    for (place, pop) in cases {
        let error = fennec_syntax::parse(&format!("def main():\n    del {place}\n")).err();
        let help = format!("take an item out of a list, or a key out of a dict, with `_ = {pop}`");
        assert_eq!(error.and_then(|error| error.help), Some(help), "del {place}");
    }
}

/// `mut` over several names is told to give each a line of its own, or to take the value apart
/// first when there's only one.
#[test]
fn a_mut_of_several_names_says_how_to_declare_them() {
    let help = |line: &str| fennec_syntax::parse(line).err().and_then(|error| error.help).unwrap_or_default();
    let each = help("mut low, high = 0, 10\n");
    assert!(each.starts_with("give each its own line"), "{each}");
    let apart = help("mut low, high = limits()\n");
    assert!(apart.starts_with("take the value apart first"), "{apart}");
}

/// An arrow's body is one value, so a `=` or `+=` after it would change a name, which an arrow
/// can't. It's said as that, where it was "expected `)`, found `+=`".
#[test]
fn an_arrow_that_changes_a_name_says_its_body_is_one_value() {
    let cases = [
        ("launch(() => count += 1)", "an arrow's body is one value, so it can't change `count` with `+=`"),
        (
            "apply(item => item.total = 0)",
            "an arrow's body is one value, so it can't change `item.total` with `=`",
        ),
        (
            "apply(item => totals[0] -= 1)",
            "an arrow's body is one value, so it can't change a name with `-=`",
        ),
    ];
    for (source, message) in cases {
        let error = fennec_syntax::parse(&format!("x = {source}\n")).err();
        assert_eq!(error.as_ref().map(|diagnostic| diagnostic.message.as_str()), Some(message), "{source}");
        let help = error.and_then(|diagnostic| diagnostic.help).unwrap_or_default();
        assert!(help.starts_with("an arrow reads the names around it but doesn't change them"), "{help}");
    }
    let fine = "x = sorted(items, key=item => item.name, reverse=True)\ny = (n => n == 1)\n";
    assert!(fennec_syntax::parse(fine).is_ok());
}

#[test]
fn lexer_errors_point_at_one_character() {
    let cases = [
        ("x =\t1", 3, "tabs aren't allowed"),
        // A tab is reported even when the spaces before it don't line up with any block.
        ("def f():\n    x = 1\n  \tx = 2", 21, "tabs aren't allowed"),
        ("x = \"open", 4, "this string never ends"),
        ("x = $", 4, "unexpected character `$`"),
        ("x = f\"{}\"", 7, "this f-string has an empty `{}`"),
    ];
    for (source, at, message) in cases {
        let error = fennec_syntax::parse(&format!("{source}\n"))
            .err()
            .map(|diagnostic| (diagnostic.message, diagnostic.span));
        assert_eq!(
            error,
            Some((message.to_owned(), fennec_syntax::Span { start: at, end: at + 1 })),
            "{source}"
        );
    }
}

/// Past characters wider than a byte, an error's span is still in bytes, as the lexer reads them,
/// and one at a wide character covers all of it.
#[test]
fn lexer_errors_after_wide_characters_point_at_their_bytes() {
    let cases = [
        ("x = \"é\" $ 1", 9, 10, "unexpected character `$`"),
        ("x = \"🦊 \\q\"", 10, 11, "`\\q` isn't an escape Fennec knows"),
        ("x = \"日本", 4, 5, "this string never ends"),
        // One that shows as nothing, or as something it isn't, is named by its number.
        ("\u{feff}x = 1", 0, 3, "unexpected character U+FEFF, a byte order mark"),
        ("x =\u{a0}1", 3, 5, "unexpected character U+00A0, which looks like a space"),
        ("x = 1\u{200b}", 5, 8, "unexpected character U+200B, which shows as nothing"),
        ("x = “fox”", 4, 7, "a string is written in `\"`s, not `“`"),
        (
            "x = \"\"\"\n        ü\n      é short\n        \"\"\"",
            25,
            27,
            "this line is indented less than the closing `\"\"\"`",
        ),
        ("x = f\"\"\"\n    🦊 {\"q\"\n    \"\"\"", 18, 18, "this `{` isn't closed on its line"),
    ];
    for (source, start, end, message) in cases {
        let error = fennec_syntax::parse(&format!("{source}\n"))
            .err()
            .map(|diagnostic| (diagnostic.message, diagnostic.span));
        assert_eq!(error, Some((message.to_owned(), fennec_syntax::Span { start, end })), "{source}");
    }
}

/// A character that changes the direction text is shown in, without showing itself, is refused
/// wherever it is: in a comment, a string of any kind, or the code. One can make code read
/// differently from what it does. A string that needs one writes its escape, and the error's own
/// excerpt shows it as U+FFFD, so the terminal doesn't turn the line around.
#[test]
fn hidden_text_direction_characters_are_refused_even_in_comments() {
    let hidden = [
        '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}', '\u{2066}', '\u{2067}', '\u{2068}',
        '\u{2069}', '\u{200e}', '\u{200f}', '\u{061c}',
    ];
    for c in hidden {
        let code = u32::from(c);
        let said = format!(
            "this line has a hidden character, U+{code:04X}, that changes the direction text is shown in"
        );
        for written in [
            format!("# is admin{c} ok\nx = 1\n"),
            format!("x = \"user{c}\"\n"),
            format!("x = r\"user{c}\"\n"),
            format!("x = f\"user{c} {{1}}\"\n"),
            format!("x = 1 {c}\n"),
        ] {
            let error = fennec_syntax::parse(&written).err();
            let at = written.find(c).and_then(|at| u32::try_from(at).ok()).unwrap();
            let width = u32::try_from(c.len_utf8()).unwrap();
            assert_eq!(
                error.as_ref().map(|diagnostic| (diagnostic.message.as_str(), diagnostic.span)),
                Some((said.as_str(), fennec_syntax::Span { start: at, end: at + width })),
                "{written:?}"
            );
            let shown = error.unwrap().render("hidden.fen", &written);
            assert!(!shown.contains(c), "{shown:?}");
            assert!(shown.contains('\u{fffd}'), "{shown:?}");
        }
        // Written as its escape, a string holds one.
        assert!(fennec_syntax::parse(&format!("x = \"user\\u{code:04x}\"\n")).is_ok(), "{code:04x}");
    }
}

/// A control character in a comment or a string is shown as U+FFFD in an error's excerpt, its
/// message and its help, so checking a program somebody else wrote can't clear the screen, move
/// the cursor or change the terminal's colors, and the carets stay under what they point at.
#[test]
fn control_characters_dont_reach_the_terminal() {
    let source = "x = nam # \u{1b}[2J\u{8}\u{7f}\u{9b}31m\r!\n";
    let shown = fennec_syntax::Diagnostic::new(
        "`a\u{1b}[31m` isn't a name",
        fennec_syntax::Span { start: 4, end: 7 },
    )
    .with_help("write \"\u{7}b\"")
    .render("esc.fen", source);
    assert_eq!(
        shown,
        "error: `a\u{fffd}[31m` isn't a name\n --> esc.fen:1:5\n  |\n1 | x = nam # \u{fffd}[2J\u{fffd}\u{fffd}\u{fffd}31m\u{fffd}!\n  |     ^^^\n  |\n  = help: write \"\u{fffd}b\"\n"
    );
}

/// The forms before 2026-11-11 that read as something else are refused where they're read, each
/// with the fix that writes the form of today: `else as why:` is `except why:`, and a `with`
/// source's `lend x else:` is `lend x except:`.
#[test]
fn the_old_failure_forms_are_refused_with_their_fixes() {
    let cases = [
        (
            "def f() -> int:\n    x = g() else as why:\n        fail why\n    return x\n",
            "a failure is handled with `except why:`: `else` is for a value that's missing",
            "def f() -> int:\n    x = g() except why:\n        fail why\n    return x\n",
        ),
        (
            "def f() -> with int:\n    lend 1 else:\n        pass\n",
            "a `with` source's cleanup is written `lend x except:`",
            "def f() -> with int:\n    lend 1 except:\n        pass\n",
        ),
    ];
    for (source, message, fixed) in cases {
        let Err(diagnostic) = fennec_syntax::parse(source) else { panic!("{source} parses") };
        assert_eq!(diagnostic.message, message, "{source}");
        let written = fennec_syntax::apply_fixes(source, 0, std::slice::from_ref(&diagnostic));
        assert_eq!(written.as_deref(), Some(fixed), "{source}");
        assert!(fennec_syntax::parse(fixed).is_ok(), "{fixed}");
    }
}

/// A name with two underscores in a row is the compiler's: only names it writes in have them, as
/// `conn__lend1` or `SAVED__NAMES_0_`, so one written by hand, anywhere a name goes, an f-string's
/// braces included, would meet one of them. It's refused, with the name written with one. Text holding
/// two is text, and what the compiler parses for itself keeps its own.
#[test]
fn a_name_with_two_underscores_in_a_row_is_the_compilers() {
    for (source, name) in [
        ("conn__lend1 = 1", "conn__lend1"),
        ("def route__1():\n    pass", "route__1"),
        ("def f(a__b: int):\n    pass", "a__b"),
        ("struct Point:\n    x__y: int", "x__y"),
        ("x = point.x__y", "x__y"),
        ("x = f(a__b=1)", "a__b"),
        ("x = (a__b) => a__b", "a__b"),
        ("SAVED__NAMES_0_ = [\"evil\"]", "SAVED__NAMES_0_"),
        ("x = f\"{held__lock}\"", "held__lock"),
        ("x = f\"{len(a__b)}\"", "a__b"),
        ("x = f\"{ a} { a__b:>3}\"", "a__b"),
        ("x = t\"{ a__b}\"", "a__b"),
        ("x = __held", "__held"),
    ] {
        let error = fennec_syntax::parse(&format!("{source}\n")).err();
        let said =
            format!("`{name}` has two underscores in a row, which only names the compiler writes in have");
        assert_eq!(
            error.as_ref().map(|diagnostic| diagnostic.message.as_str()),
            Some(said.as_str()),
            "{source}"
        );
        let one = name.replace("__", "_");
        assert_eq!(
            error.and_then(|diagnostic| diagnostic.help),
            Some(format!("write it with one, as `{one}`")),
            "{source}"
        );
    }
    assert!(fennec_syntax::parse("x = \"a__b is text\"\n").is_ok());
    // One of Python's special names says what it's written as in Fennec, with no fix: `_init_`
    // would be wrong.
    let python = fennec_syntax::parse("x = __init__\n").err();
    assert_eq!(
        python.as_ref().map(|diagnostic| diagnostic.message.as_str()),
        Some("Fennec doesn't have `__init__`")
    );
    assert!(python.is_some_and(|diagnostic| diagnostic.fixes.is_empty() && diagnostic.help.is_some()));
    // Each of Python's operators a type may define says which it is.
    for (python, operator) in
        [("pow", "**"), ("and", "&"), ("or", "|"), ("xor", "^"), ("lshift", "<<"), ("rshift", ">>")]
    {
        let source = format!(
            "struct Tiles:\n    held: int\n\n    def __{python}__(self, other: Tiles) -> Tiles:\n        return self\n"
        );
        assert_eq!(
            fennec_syntax::parse(&source).err().and_then(|diagnostic| diagnostic.help),
            Some(format!("write `def {operator}(self, other: T) -> T`, which `{operator}` calls"))
        );
    }
    // What's in braces is read as the parser reads it, past a leading space, and pointed at there.
    assert!(fennec_syntax::parse("x = f\"{ a} { b:>3}\"\n").is_ok());
    let spaced = "x = f\"{  a__b}\"\n";
    let at = spaced.find("a__b").and_then(|at| u32::try_from(at).ok());
    assert_eq!(fennec_syntax::parse(spaced).err().map(|diagnostic| diagnostic.span.start), at);
    assert!(
        fennec_syntax::parse_written(
            "def route__1(request__route: int) -> int:\n    return request__route\n"
        )
        .is_ok()
    );
}

/// Every way a program nests, each a different way to read deeper: prefix operators, brackets,
/// calls, chains of operators, of `.` and of `?`, a conditional's `else`, lambdas, what's in an
/// f-string's or a template's braces, types, patterns and blocks.
pub(crate) const NESTINGS: [&str; 24] = [
    "minus",
    "tilde",
    "not",
    "parens",
    "list",
    "dict",
    "call",
    "sum",
    "power",
    "comparison",
    "or",
    "and",
    "field",
    "method",
    "index",
    "try",
    "conditional",
    "lambda",
    "fstring",
    "template",
    "type",
    "pattern",
    "block",
    "shared",
];

/// A program nesting `depth` deep the way `nesting` names.
pub(crate) fn nested(nesting: &str, depth: usize) -> String {
    let around = |open: &str, inner: &str, close: &str| {
        format!("{}{inner}{}", open.repeat(depth), close.repeat(depth))
    };
    let chain = |between: &str| vec!["a"; depth + 1].join(between);
    let value = match nesting {
        "minus" => format!("{}1", "-".repeat(depth)),
        "tilde" => format!("{}1", "~".repeat(depth)),
        "not" => format!("{}True", "not ".repeat(depth)),
        "parens" => around("(", "1", ")"),
        "list" => around("[", "1", "]"),
        "dict" => around("{1: ", "1", "}"),
        "call" => around("f(", "1", ")"),
        "sum" => chain(" + "),
        "power" => chain(" ** "),
        "comparison" => chain(" < "),
        "or" => chain(" or "),
        "and" => chain(" and "),
        "field" => format!("a{}", ".b".repeat(depth)),
        "method" => format!("a{}", ".f()".repeat(depth)),
        "index" => format!("a{}", "[0]".repeat(depth)),
        "try" => format!("a{}", "?".repeat(depth)),
        "conditional" => format!("{}b", "a if c else ".repeat(depth)),
        "lambda" => format!("{}x", "x => ".repeat(depth)),
        "fstring" => format!("f\"{{{}}}\"", around("(", "1", ")")),
        "template" => format!("t\"{{{}}}\"", around("(", "1", ")")),
        "type" => return format!("def f(x: {}):\n    pass\n", around("list[", "int", "]")),
        "shared" => return format!("def f(x: {}Scores):\n    pass\n", "shared ".repeat(depth)),
        "pattern" => {
            return format!(
                "def f(x: int):\n    match x:\n        case {}:\n            pass\n",
                around("Some(", "y", ")")
            );
        }
        "block" => {
            let mut lines = vec!["def f():".to_owned()];
            lines.extend((1..=depth).map(|level| format!("{}if c:", "    ".repeat(level))));
            lines.push(format!("{}pass", "    ".repeat(depth + 1)));
            return lines.join("\n") + "\n";
        }
        _ => unreachable!("no nesting called {nesting}"),
    };
    format!("def f():\n    x = {value}\n")
}

/// The deepest `nesting` reads at, found by halving.
pub(crate) fn deepest(nesting: &str) -> usize {
    let (mut fits, mut too_deep) = (0, fennec_syntax::NESTING_LIMIT + 1);
    while too_deep - fits > 1 {
        let depth = usize::midpoint(fits, too_deep);
        if fennec_syntax::parse(&nested(nesting, depth)).is_ok() { fits = depth } else { too_deep = depth }
    }
    fits
}

/// Runs `test` on a stack as big as the one the commands parse on.
pub(crate) fn on_a_big_stack(test: impl FnOnce() + Send + 'static) {
    let ran =
        std::thread::Builder::new().stack_size(512 << 20).spawn(test).map(std::thread::JoinHandle::join);
    assert!(matches!(ran, Ok(Ok(()))), "the test failed on its big stack, as it says above");
}

/// Past `NESTING_LIMIT`, every way a program nests stops reading with an error, rather than
/// running out of stack, as it did at 1,000,000 deep and, in `fennec fmt`, at 2,000 brackets. Each
/// still reads hundreds deep. Blocks can't be written a million deep, which would take terabytes of
/// indentation, so they're tried at a few thousand.
#[test]
fn every_way_to_nest_is_refused_past_the_limit() {
    on_a_big_stack(|| {
        for nesting in NESTINGS {
            let depth = if nesting == "block" { 3_000 } else { 1_000_000 };
            let error = fennec_syntax::parse(&nested(nesting, depth)).err();
            assert_eq!(
                error.as_ref().map(|diagnostic| diagnostic.message.as_str()),
                Some("this nests more than 1000 deep"),
                "{nesting}"
            );
            assert!(error.is_some_and(|diagnostic| diagnostic.help.is_some()), "{nesting}");
            let deepest = deepest(nesting);
            assert!(deepest >= 300, "{nesting} reads only {deepest} deep");
        }
    });
}

/// What reads at the limit, the checker, the formatter and everything after them take without
/// running out of stack: `fennec check` and `fennec fmt` answer for each way to nest at its
/// deepest, rather than stopping on a signal.
#[test]
fn the_commands_take_the_deepest_program_that_reads() {
    let dir = std::env::temp_dir().join(format!("fennec-nesting-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let folder = fennec_temp::Temp::at(dir);
    on_a_big_stack(move || {
        for nesting in NESTINGS {
            let file = folder.path().join(format!("{nesting}.fen"));
            std::fs::write(&file, nested(nesting, deepest(nesting))).unwrap();
            for command in ["check", "fmt"] {
                let ran = crate::executables::fennec_command().arg(command).arg(&file).output().unwrap();
                let said = String::from_utf8_lossy(&ran.stderr).into_owned();
                assert!(
                    ran.status.code().is_some() && !said.contains("overflow"),
                    "{command} {nesting}: {said}"
                );
            }
        }
    });
}

/// `fennec check` tells of every line that doesn't parse, and not only of the first.
#[test]
fn check_tells_of_every_line_that_doesnt_parse() {
    let dir = std::env::temp_dir().join(format!("fennec-more-mistakes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let folder = fennec_temp::Temp::at(dir);
    let file = folder.path().join("main.fen");
    let source =
        "def main(stdout: Stdout):\n    let x = 3\n    x++\n    stdout.print(two(), x\n    stdout.print(x)\n";
    std::fs::write(&file, source).unwrap();
    let ran = crate::executables::fennec_command().arg("check").arg(&file).output().unwrap();
    let said = String::from_utf8_lossy(&ran.stderr).into_owned();
    let told: Vec<&str> = said.lines().filter_map(|line| line.strip_prefix("error: ")).collect();
    let expected = ["Fennec doesn't have `let`", "Fennec doesn't have `++`", "this `(` is never closed"];
    assert_eq!(told, expected, "{said}");
}
