//! What each lint flags, and what `fennec fix` makes of it.

use fennec_lint::{Lint, Severity, across_files, lint, positional_arguments, within_files};
use fennec_syntax::{Module, Sources, apply_fixes, parse_at};

/// A file to put beside each test's, with lints and definitions of its own, an `extend` among them.
const BESIDE: &str = "from std.math import sqrt\n\ndef helper(value: int) -> int:\n    return value + 1\n\n\
extend Point:\n    def norm(self) -> float:\n        x = 1\n        return sqrt(2.0)\n\n\
def f(x: int) -> int:\n    if x == True:\n        return 1\n    return 2\n";

/// What a lint says and where, to compare lints found two ways.
fn said(lints: &[Lint]) -> Vec<(u32, u32, &'static str, String)> {
    let mut said: Vec<_> = lints
        .iter()
        .map(|lint| {
            (lint.diagnostic.span.start, lint.diagnostic.span.end, lint.rule, lint.diagnostic.message.clone())
        })
        .collect();
    said.sort();
    said
}

/// Holds that the lints of one file at a time find in each of two files, linted on its own, what
/// linting both together finds there, with the source first and then second.
fn alone_as_together(source: &str) {
    for files in
        [[("game.fen", source), ("beside.fen", BESIDE)], [("beside.fen", BESIDE), ("game.fen", source)]]
    {
        let mut sources = Sources::new();
        let mut module = Module::default();
        for (path, text) in files {
            let base = sources.add(path, text);
            let Ok(parsed) = parse_at(text, base) else { return };
            module.items.extend(parsed.items);
        }
        // Each file's span, as the kit loader lists them, so each file's imports are its own.
        module.files = sources.spans();
        let mut parts = across_files(&module, &sources);
        for (path, _) in files {
            parts.extend(within_files(&module, &sources, false, &|wanted| wanted == path));
        }
        assert_eq!(said(&parts), said(&lint(&module, &sources)), "linting {source:?} beside another file");
    }
}

fn found(source: &str) -> Result<Vec<Lint>, String> {
    let mut sources = Sources::new();
    let base = sources.add("game.fen", source);
    let module = parse_at(source, base).map_err(|problem| problem.message)?;
    alone_as_together(source);
    // Positional arguments are a compile error now, kept with the lints they began as.
    let mut found = lint(&module, &sources);
    found.extend(positional_arguments(&module, &sources));
    Ok(found)
}

/// The rules about names, which most tests' short names would set off: `name_rules` has them.
const NAME_RULES: [&str; 3] = ["short-name", "naming-case", "shadowed-builtin"];

/// The rule about parameters, which most tests' small functions would set off: `fixed_params`
/// makes its fixes.
const PARAM_RULES: [&str; 1] = ["unused-param"];

/// The rule about items nothing uses, which most tests' small programs would set off too, since
/// they define a function and nothing calls it.
const ITEM_RULES: [&str; 1] = ["unused-item"];

/// The lints' names, which won't match anything a test expects if the source doesn't parse.
fn all_rules(source: &str) -> Vec<&'static str> {
    found(source)
        .map_or_else(|_| vec!["it doesn't parse"], |found| found.iter().map(|lint| lint.rule).collect())
}

fn rules(source: &str) -> Vec<&'static str> {
    all_rules(source)
        .into_iter()
        .filter(|rule| {
            !NAME_RULES.contains(rule) && !PARAM_RULES.contains(rule) && !ITEM_RULES.contains(rule)
        })
        .collect()
}

fn name_rules(source: &str) -> Vec<&'static str> {
    all_rules(source).into_iter().filter(|rule| NAME_RULES.contains(rule)).collect()
}

/// The source with every fix made but `PARAM_RULES`' and `ITEM_RULES`', which has to parse.
fn fixed(source: &str) -> String {
    fixed_by(source, &|rule| !PARAM_RULES.contains(&rule) && !ITEM_RULES.contains(&rule))
}

/// The source with only `PARAM_RULES`' fixes made.
fn fixed_params(source: &str) -> String {
    fixed_by(source, &|rule| PARAM_RULES.contains(&rule))
}

fn fixed_by(source: &str, made: &dyn Fn(&str) -> bool) -> String {
    let lints = found(source).unwrap_or_default();
    fixed_in_brackets(source, made);
    fixed_beside_comments(source, made);
    apply(source, lints, made)
}

/// The source with the fixes `made` picks, or that it doesn't parse with them.
fn apply(source: &str, lints: Vec<Lint>, made: &dyn Fn(&str) -> bool) -> String {
    let diagnostics: Vec<_> =
        lints.into_iter().filter(|lint| made(lint.rule)).map(|lint| lint.diagnostic).collect();
    let fixed = apply_fixes(source, 0, &diagnostics).unwrap_or_default();
    if fennec_syntax::parse(&fixed).is_err() { format!("this doesn't parse: {fixed}") } else { fixed }
}

/// What a program is read as, wherever each thing in it stands.
fn shape(source: &str) -> String {
    let read = fennec_syntax::parse(source).map(|module| format!("{module:?}")).unwrap_or_default();
    let mut parts = read.split("Span { ");
    let first = parts.next().unwrap_or_default().to_owned();
    parts.fold(first, |shape, part| shape + part.split_once('}').map_or(part, |(_, after)| after))
}

/// Holds that the fixes give a program that means the same with each expression in it put in brackets of its own, one at
/// a time, as `(a + b).len()`: a fix that took such a call to start after its bracket left it open.
fn fixed_in_brackets(source: &str, made: &dyn Fn(&str) -> bool) {
    let Ok(module) = fennec_syntax::parse(source) else { return };
    let lints = found(source).unwrap_or_default();
    let plain_lints = lints.len();
    let plain = apply(source, lints, made);
    let mut spans = std::collections::BTreeSet::new();
    fennec_syntax::read::exprs(&module, &mut |expr| {
        spans.insert((expr.span.start as usize, expr.span.end as usize));
    });
    // Brackets around a `case`'s value make a tuple of it.
    fennec_syntax::read::exprs(&module, &mut |expr| {
        if let fennec_syntax::ExprKind::Match { arms, .. } = &expr.kind {
            for arm in arms {
                let case =
                    arm.span.start as usize..arm.body.first().map_or(0, |stmt| stmt.span.start as usize);
                spans.retain(|(start, _)| !case.contains(start));
            }
        }
    });
    for (start, end) in spans {
        let (Some(before), Some(inside), Some(after)) =
            (source.get(..start), source.get(start..end), source.get(end..))
        else {
            continue;
        };
        let bracketed = format!("{before}({inside}){after}");
        let Ok(lints) = found(&bracketed) else { continue };
        let as_many = lints.len() == plain_lints;
        let fixed = apply(&bracketed, lints, made);
        assert!(!fixed.starts_with("this doesn't parse"), "{fixed}\nwas\n{bracketed}");
        if as_many && fixed != bracketed {
            assert_eq!(shape(&fixed), shape(&plain), "{fixed}\nwas\n{bracketed}");
        }
    }
}

/// Holds that the fixes keep a comment, and give the same program, with one at the end of each line or
/// above it, one at a time. What nothing uses or reaches takes the comments in it along.
fn fixed_beside_comments(source: &str, made: &dyn Fn(&str) -> bool) {
    let made = |rule: &str| made(rule) && !["unused-import", "unused-item", "unreachable"].contains(&rule);
    let lints = found(source).unwrap_or_default();
    let plain_lints = lints.len();
    let plain = shape(&apply(source, lints, &made));
    let rows: Vec<&str> = source.split_inclusive('\n').collect();
    for (at, line) in rows.iter().enumerate() {
        let indent = line.len() - line.trim_start_matches(' ').len();
        let beside = format!("{}  # kept (\n", line.trim_end());
        let above = format!("{}# kept (\n{line}", " ".repeat(indent));
        for commented in [beside, above] {
            let put =
                |(row, was): (usize, &&str)| if row == at { commented.clone() } else { (*was).to_owned() };
            let written: String = rows.iter().enumerate().map(put).collect();
            if shape(&written) != shape(source) || !written.contains("# kept (") {
                continue;
            }
            let lints = found(&written).unwrap_or_default();
            let as_many = lints.len() == plain_lints;
            let fixed = apply(&written, lints, &made);
            if fixed.is_empty() {
                continue;
            }
            assert!(!fixed.starts_with("this doesn't parse"), "{fixed}\nwas\n{written}");
            assert!(fixed.contains("# kept ("), "{fixed}\nwas\n{written}");
            if as_many {
                assert_eq!(shape(&fixed), plain, "{fixed}\nwas\n{written}");
            }
        }
    }
}

/// No lints, as `rules` gives them.
const NONE: [&str; 0] = [];

fn in_function(body: &str) -> String {
    format!("def f(a: int, ready: bool, x: int?) -> bool:\n    {body}\n")
}

#[test]
fn comparing_with_a_bool_or_none_has_a_plain_form() {
    for (written, plain) in [
        ("ready == True", "ready"),
        ("ready == False", "not ready"),
        ("ready != True", "not ready"),
        ("ready != False", "ready"),
    ] {
        let source = in_function(written);
        assert_eq!(rules(&source), ["bool-compare"], "{written}");
        assert_eq!(fixed(&source), in_function(plain), "{written}");
    }
    for (written, plain) in [("x == None", "x is None"), ("x != None", "x is not None")] {
        assert_eq!(rules(&in_function(written)), ["none-compare"]);
        assert_eq!(fixed(&in_function(written)), in_function(plain));
    }
    assert_eq!(rules(&in_function("a == 1")), NONE);
}

#[test]
fn only_what_is_surely_a_bool_loses_its_comparison_with_true() {
    let head = "def f(a: int, ready: bool, maybe: bool?, p: P, flags: list[bool]) -> bool:\n    ";
    for (written, plain) in [("ready == True", "ready"), ("ready != True", "not ready")] {
        let source = format!("{head}{written}\n");
        assert_eq!(rules(&source), ["bool-compare"], "{written}");
        assert_eq!(fixed(&source), format!("{head}{plain}\n"), "{written}");
    }
    // A `bool?` compared with `True` is `False` when it's `None`, which `maybe` alone isn't.
    for kept in [
        "maybe == True",
        "maybe != False",
        "p.alive == True",
        "any(ready == True for ready in flags)",
        "g(a) == True",
    ] {
        assert_eq!(rules(&format!("{head}{kept}\n")), NONE, "{kept}");
    }
}

#[test]
fn a_negated_comparison_says_the_opposite() {
    for (written, plain) in [
        ("not a == 1", "a != 1"),
        ("not a != 1", "a == 1"),
        ("not x is None", "x is not None"),
        ("not x is not None", "x is None"),
        ("not a in [1]", "a not in [1]"),
    ] {
        assert_eq!(rules(&in_function(written)), ["negated-compare"], "{written}");
        assert_eq!(fixed(&in_function(written)), in_function(plain), "{written}");
    }
    assert_eq!(rules(&in_function("not ready")), NONE);
    assert_eq!(rules(&in_function("not a < 1")), NONE, "NaN makes that not the same as `a >= 1`");
}

#[test]
fn an_operand_keeps_the_brackets_its_meaning_needs() {
    assert_eq!(fixed(&in_function("(a > 1 or ready) == False")), in_function("not (a > 1 or ready)"));
    assert_eq!(fixed(&in_function("not (a + 1) == 2")), in_function("(a + 1) != 2"));
}

#[test]
fn an_fstring_with_nothing_to_fill_in_is_a_string() {
    let source = "x = f\"ready\"\n";
    assert_eq!(rules(source), ["plain-fstring"]);
    assert_eq!(fixed(source), "x = \"ready\"\n");
    assert_eq!(rules("x = f\"{1}\"\n"), NONE);
    assert_eq!(rules("x = f\"{{\"\n"), NONE, "the braces would read differently");
}

#[test]
fn text_built_with_plus_and_str_is_one_fstring() {
    let source = "def f(hp: int, top: int, name: str) -> str:\n    return \"HP: \" + str(hp) + \"/\" + str(top) + name\n";
    assert_eq!(rules(source), ["concat-to-fstring"], "one lint for the whole chain");
    assert_eq!(
        fixed(source),
        "def f(hp: int, top: int, name: str) -> str:\n    return f\"HP: {hp}/{top}{name}\"\n"
    );
    let source = "x = \"{a}\\n\\\"\" + str(1.5)\n";
    assert_eq!(
        fixed(source),
        "x = f\"{{a}}\\n\\\"{1.5}\"\n",
        "braces, escapes and quotes stay what they were"
    );
    assert_eq!(rules("x = \"a\" + name\n"), NONE, "no `str(...)` to save");
    assert_eq!(rules("x = str(a) + str(b)\n"), NONE, "nothing says the `+` joins text");
    assert_eq!(rules("x = \"a\" + str(d[\"k\"])\n"), NONE, "a quote can't go inside the braces");
    assert_eq!(rules("x = \"a\" + str(xs[1:2])\n"), NONE, "a `:` would start a format");
}

#[test]
fn a_path_to_a_name_imported_already_is_the_name() {
    let source = "import std.math\nfrom std.math import sqrt\n\ndef f(x: float) -> float:\n    return std.math.sqrt(x) + sqrt(x)\n";
    assert!(rules(source).contains(&"full-path"), "{:?}", rules(source));
    assert_eq!(
        fixed(source),
        "import std.math\nfrom std.math import sqrt\n\ndef f(x: float) -> float:\n    return sqrt(x) + sqrt(x)\n"
    );
    let aliased = "from std import json\nfrom std.json import loads as parse\n\ndef f(text: str):\n    json.loads(text)\n";
    assert!(fixed(aliased).contains("    parse(text)\n"), "{}", fixed(aliased));
    let renamed =
        "import game.physics as physics\nfrom game.physics import step\n\ndef f():\n    physics.step()\n";
    assert!(fixed(renamed).contains("    step()\n"), "{}", fixed(renamed));
    let other = "import std.math\nfrom std.math import sqrt\n\ndef f(x: float) -> float:\n    return std.math.floor(x)\n";
    assert!(!rules(other).contains(&"full-path"), "a name that isn't imported by itself");
}

#[test]
fn assert_is_for_tests() {
    let source = "def heal(hp: int) -> int:\n    assert hp > 0\n    return hp + 1\n";
    assert_eq!(rules(source), ["assert-outside-tests"]);
    let nested = "def f(n: int):\n    if n > 0:\n        match n:\n            case 1:\n                assert n == 1\n            case _:\n                pass\n";
    assert_eq!(rules(nested), ["assert-outside-tests"], "inside blocks and cases");
    let method = "struct Pool:\n    size: int\n\n    def check(self):\n        assert self.size > 0\n";
    assert_eq!(rules(method), ["assert-outside-tests"]);
    let test = "test \"adding\":\n    def twice(n: int) -> int:\n        assert n >= 0\n        n * 2\n    assert twice(2) == 4\n";
    assert_eq!(rules(test), NONE, "a test, and the functions in it");
}

#[test]
fn an_if_chain_comparing_one_name_with_values_is_a_match() {
    let source = "def name(n: int) -> str:\n    if n == 1:\n        return \"one\"\n    elif 2 == n:\n        x = \"two\"\n        return x\n    elif n == 3: return \"three\"\n    else:\n        return \"many\"\n";
    // Every branch returns, so the `else` is needless too.
    assert_eq!(rules(source), ["elif-to-match", "needless-else"]);
    assert_eq!(
        fixed(source),
        "def name(n: int) -> str:\n    match n:\n        case 1:\n            return \"one\"\n        case 2:\n            x = \"two\"\n            return x\n        case 3:\n            return \"three\"\n        case _:\n            return \"many\"\n"
    );
    let open = "def f(text: str):\n    if text == \"a\":\n        g()\n    elif text == \"b\":\n        h()\n    elif text == \"c\":\n        k()\n";
    assert!(
        fixed(open).ends_with("        case _:\n            pass\n"),
        "no `else` does nothing: {}",
        fixed(open)
    );
    let nested = "def f(n: int):\n    if n == 1:\n        if g():\n            h()\n    elif n == 2:\n        h()\n    elif n == 3:\n        k()\n    g()\n";
    assert_eq!(
        fixed(nested),
        "def f(n: int):\n    match n:\n        case 1:\n            if g():\n                h()\n        case 2:\n            h()\n        case 3:\n            k()\n        case _:\n            pass\n    g()\n",
        "a block inside keeps its lines, and what follows the chain stays on its own"
    );
    let two = "def f(n: int):\n    if n == 1:\n        g()\n    elif n == 2:\n        h()\n";
    assert_eq!(rules(two), NONE, "two branches read fine as they are");
    let mixed = "def f(n: int, m: int):\n    if n == 1:\n        g()\n    elif m == 2:\n        h()\n    elif n == 3:\n        k()\n";
    assert_eq!(rules(mixed), NONE, "two names");
    let commented = "def f(n: int):\n    if n == 1:\n        g()\n    # the rare one\n    elif n == 2:\n        h()\n    elif n == 3:\n        k()\n";
    assert_eq!(rules(commented), NONE, "a comment the rewrite would lose");
}

/// What a `lend ... except:` block does counts as what the rest of its function does: a `mut`
/// only it needs stays, where taking it off left a program that didn't compile, and one it
/// doesn't need goes.
#[test]
fn what_a_lends_except_block_does_is_looked_at() {
    let source = |mut_needed: &str| {
        format!(
            "def opening(stdout: Stdout) -> with int:\n    mut state = 1\n    lend state except:\n        {mut_needed}\n        stdout.print(state)\n    stdout.print(state)\n"
        )
    };
    assert!(!rules(&source("state = 2")).contains(&"needless-mut"));
    assert_eq!(rules(&source("stdout.print(1)")), ["needless-mut"]);
    let inside = source("mut left = 2\n        stdout.print(left)");
    assert!(fixed(&inside).contains("\n        left = 2\n"), "{}", fixed(&inside));
}

/// A type whose only `[]` is a `def [](ref self, ...)` is read by position only from a `mut` value,
/// so that `mut` stays: taking it off left a program that didn't compile. A list beside one still
/// loses its own, and so does a `Deque`, which has a plain `[]` too.
#[test]
fn a_mut_that_reading_by_position_needs_stays() {
    let read = |ring: &str, at: &str| {
        format!(
            "struct Ring:\n    items: list[int]\n\n    def [](ref self, at: int) -> int:\n        return self.items[at % len(self.items)]\n\ndef main(stdout: Stdout):\n    mut waiting = {ring}\n    mut rows = [[1], [2]]\n    stdout.print(waiting{at}[1], rows[0])\n"
        )
    };
    for (ring, at) in [("Ring(items=[1, 2])", ""), ("[Ring(items=[1, 2])]", "[0]")] {
        let source = read(ring, at);
        assert_eq!(fixed(&source), source.replace("mut rows", "rows"));
    }
    let deque = "from std.collections import Deque\n\ndef main(stdout: Stdout):\n    mut waiting = Deque.of([1, 2])\n    stdout.print(waiting[1])\n";
    assert_eq!(fixed(deque), deque.replace("mut waiting", "waiting"));
    // One the program declares, held in a field, and read through a `mut` name for it.
    let own = "struct Ring:\n    items: list[int]\n\n    def [](ref self, at: int) -> int:\n        return self.items[at % len(self.items)]\n\nstruct Game:\n    turns: Ring\n\ndef main(stdout: Stdout):\n    mut game = Game(turns=Ring(items=[1, 2]))\n    mut turns = game.turns\n    stdout.print(turns[5])\n";
    assert_eq!(rules(own), NONE);
    // With no such type, reading by position changes nothing.
    let list = "def main(stdout: Stdout):\n    mut rows = list(range(3))\n    stdout.print(rows[1])\n";
    assert_eq!(fixed(list), list.replace("mut rows", "rows"));
}

#[test]
fn a_parameter_nothing_reads_goes_with_its_arguments() {
    let source = "def damage(power: int, target: str, bonus: int = 1) -> int:\n    return power * 2 + bonus\n\ndef main(stdout: Stdout):\n    stdout.print(damage(3, \"rat\"), damage(power=4, target=\"bat\", bonus=2))\n";
    assert!(all_rules(source).contains(&"unused-param"), "{:?}", all_rules(source));
    assert_eq!(
        fixed_params(source),
        "def damage(power: int, bonus: int = 1) -> int:\n    return power * 2 + bonus\n\ndef main(stdout: Stdout):\n    stdout.print(damage(3), damage(power=4, bonus=2))\n"
    );
    // What comes after it starts at `ref`, not at its value.
    let source = "def f(unused: int, ref items: list[int]):\n    items.append(1)\n\ndef g():\n    mut xs = [1]\n    f(2, ref xs)\n";
    assert_eq!(
        fixed_params(source),
        "def f(ref items: list[int]):\n    items.append(1)\n\ndef g():\n    mut xs = [1]\n    f(ref xs)\n"
    );
    let last = "def f(n: int, unused: int) -> int:\n    return n\n\ndef g() -> int:\n    return f(1, 2)\n";
    assert_eq!(
        fixed_params(last),
        "def f(n: int) -> int:\n    return n\n\ndef g() -> int:\n    return f(1)\n"
    );
    let held = "def f(n: int, unused: int) -> int:\n    return n\n\ndef g(h: (int, int) -> int) -> int:\n    return h(1, 2)\n\ndef k() -> int:\n    return g(f)\n";
    assert!(!all_rules(held).contains(&"unused-param"), "held as a value, it has to take two");
    let public = "export def f(n: int, unused: int) -> int:\n    return n\n";
    assert!(!all_rules(public).contains(&"unused-param"), "another kit may call it");
    let method =
        "struct Dog:\n    age: int\n\n    def speak(self, loud: bool) -> str:\n        return \"woof\"\n";
    assert!(!all_rules(method).contains(&"unused-param"), "an interface may need it");
    let written = "def f(ref place: int, value: int):\n    place = value\n\ndef g() -> int:\n    mut n = 1\n    f(ref n, 2)\n    return n\n";
    assert!(!all_rules(written).contains(&"unused-param"), "what a `ref` one is given is the caller's");
    let read_inside = "def f(n: int, scale: int) -> list[int]:\n    return [x * scale for x in range(n)]\n";
    assert!(!all_rules(read_inside).contains(&"unused-param"), "read in a comprehension");
    // An argument that does something when it's worked out, as a call that prints or bumps a
    // counter through `ref` does, isn't taken out: the lint stays, with no fix (fennec#2940).
    for argument in ["counted(stdout)", "bump(ref counter)", "-1", "items[0]"] {
        let does_something = format!(
            "def f(n: int, unused: int) -> int:\n    return n\n\ndef g(stdout: Stdout) -> int:\n    return f(1, {argument})\n"
        );
        let lints = found(&does_something).unwrap_or_default();
        let unused: Vec<_> = lints
            .iter()
            .filter(|lint| lint.diagnostic.message.contains("`f` never reads `unused`"))
            .collect();
        assert!(
            unused.len() == 1 && unused.iter().all(|lint| lint.diagnostic.fixes.is_empty()),
            "{argument}: {unused:?}"
        );
    }
}

/// What a kit is held to beyond `lint`.
fn kit_rules(source: &str) -> Vec<&'static str> {
    let mut sources = Sources::new();
    let base = sources.add("game.fen", source);
    let Ok(module) = parse_at(source, base) else { return vec!["it doesn't parse"] };
    fennec_lint::kit_lints(&module).iter().map(|lint| lint.rule).collect()
}

#[test]
fn a_kit_gives_failures_back_rather_than_expecting() {
    let source = "def load(text: str) -> int:\n    return int.parse(text).expect(\"it's a number\")\n\nstruct Save:\n    level: int\n\n    def parsed(self, text: str) -> int:\n        def inner() -> int:\n            return int.parse(text).expect(\"a number\")\n        return inner()\n";
    assert_eq!(
        kit_rules(source),
        ["expect-in-kit", "expect-in-kit"],
        "a function, and one nested in a method"
    );
    let main = "def main(stdout: Stdout):\n    stdout.print(int.parse(\"1\").expect(\"it's a number\"))\n\ntest \"parses\":\n    assert int.parse(\"2\").expect(\"a number\") == 2\n";
    assert_eq!(kit_rules(main), Vec::<&str>::new(), "`main` and tests decide for the program");
    let own = "struct Check:\n    ok: bool\n\n    def expect(self, why: str) -> bool:\n        return self.ok\n\ndef f(check: Check) -> bool:\n    return check.expect(\"fine\")\n";
    assert_eq!(kit_rules(own), Vec::<&str>::new(), "a method of its own named `expect`");
    assert_eq!(all_rules(source).iter().filter(|rule| **rule == "expect-in-kit").count(), 0, "only a kit");
}

/// How many conversions change nothing in a program, and the program with them taken out.
fn needless_conversions(source: &str) -> (usize, String) {
    let mut sources = Sources::new();
    let base = sources.add("game.fen", source);
    let Ok(module) = parse_at(source, base) else { return (0, "it doesn't parse".to_owned()) };
    let found = fennec_lint::needless_conversions(&module, &sources);
    let diagnostics: Vec<_> = found.iter().map(|lint| lint.diagnostic.clone()).collect();
    (found.len(), apply_fixes(source, 0, &diagnostics).unwrap_or_else(|| source.to_owned()))
}

#[test]
fn a_conversion_to_what_a_value_is_already_goes() {
    let text = "def f(name: str, n: int, x: float) -> str:\n    a = str(name)\n    b = int(n)\n    c = float(x)\n    return f\"{a}{b}{c}\"\n";
    assert_eq!(
        needless_conversions(text),
        (3, "def f(name: str, n: int, x: float) -> str:\n    a = name\n    b = n\n    c = x\n    return f\"{a}{b}{c}\"\n".to_owned())
    );
    let shown = "def f(n: int) -> str:\n    return f\"{str(n)} left\"\n";
    assert_eq!(
        needless_conversions(shown),
        (1, "def f(n: int) -> str:\n    return f\"{n} left\"\n".to_owned()),
        "an f-string shows anything"
    );
    let bracketed = "def f(a: str, b: str) -> int:\n    return len(str(a + b))\n";
    assert_eq!(
        needless_conversions(bracketed),
        (1, "def f(a: str, b: str) -> int:\n    return len(a + b)\n".to_owned())
    );
    let sized = "def f(n: int, x: float) -> float:\n    y = i64(n)\n    return f64(x) + float(y)\n";
    assert_eq!(
        needless_conversions(sized),
        (2, "def f(n: int, x: float) -> float:\n    y = n\n    return x + float(y)\n".to_owned()),
        "`i64` is `int` and `f64` is `float`"
    );
    let widened = "def f(small: u8) -> int:\n    return i64(small) + 1\n";
    assert_eq!(needless_conversions(widened).0, 0, "widening changes the type");
    let converts = "def f(n: int, x: float) -> str:\n    y = int(x)\n    return str(n + y)\n";
    assert_eq!(needless_conversions(converts).0, 0, "these change what the value is");
    let formatted = "def f(n: float) -> str:\n    return f\"{str(n):>8}\"\n";
    assert_eq!(needless_conversions(formatted).0, 0, "a format reads the text, not the number");
    let own = "def str(n: int) -> int:\n    return n + 1\n\ndef f(n: int) -> int:\n    return str(n)\n";
    assert_eq!(needless_conversions(own).0, 0, "the program's own `str`");
}

#[test]
fn a_conversion_that_makes_a_value_of_a_names_own_stays() {
    let named = "def f(s: str) -> str:\n    mut y = str(s)\n    y += \"!\"\n    return y\n";
    assert_eq!(needless_conversions(named).0, 0, "`mut y = s` would make `y` stand for `s`");
    let in_a_case = "def f(s: str, n: int) -> str:\n    match n:\n        case 1:\n            mut y = str(s)\n            y += \"!\"\n            return y\n        case _:\n            return s\n";
    assert_eq!(needless_conversions(in_a_case).0, 0, "in a case of a `match` too");
    let test_body = "test \"a name of its own\":\n    s = \"a\"\n    mut y = str(s)\n    y += \"!\"\n    assert s == \"a\"\n";
    assert_eq!(needless_conversions(test_body).0, 0, "in a test too");
    let in_a_loop = "def f(n: int) -> int:\n    mut h = \"a\"\n    mut total = 0\n    for _ in range(n):\n        k = str(h)\n        h += \"b\"\n        total += len(k)\n    return total\n";
    let (count, fixed) = needless_conversions(in_a_loop);
    assert_eq!(
        (count, fixed),
        (1, in_a_loop.replace("str(h)", "h")),
        "text changes without a copy each pass"
    );
}

/// Counting by hand in a dict says how a `Counter` would, wherever it's written, and only where the
/// dict and the key are the same ones, read by name, and it starts from 0.
#[test]
fn counting_by_hand_in_a_dict_is_a_hint_to_a_counter() {
    let hints = |body: &str| {
        let source =
            format!("def f(ref counts: dict[str, int], ref other: dict[str, int], keys: list[str]):\n{body}");
        let mut sources = Sources::new();
        let base = sources.add("game.fen", source.as_str());
        let module = parse_at(&source, base).unwrap();
        lint(&module, &sources)
            .into_iter()
            .filter(|lint| lint.rule == "counted-by-hand")
            .map(|lint| lint.message().to_owned())
            .collect::<Vec<_>>()
    };
    let said = |short: &str| vec![format!("this counts by hand: on a `Counter`, it's `{short}`")];
    assert_eq!(hints("    counts[\"a\"] = (counts.get(\"a\") else 0) + 1\n"), said("counts[\"a\"] += 1"));
    assert_eq!(
        hints("    for key in keys:\n        counts[key] = (counts.get(key) else 0) + len(key)\n"),
        said("counts[key] += len(key)")
    );
    assert_eq!(
        hints(
            "    match len(keys):\n        case 1:\n            counts[keys[0]] = (counts.get(keys[0]) else 0) + 1\n        case _:\n            pass\n"
        ),
        said("counts[keys[0]] += 1")
    );
    for other in [
        "counts[\"a\"] = (counts.get(\"a\") else 1) + 1",
        "counts[\"a\"] = (counts.get(\"b\") else 0) + 1",
        "counts[\"a\"] = (other.get(\"a\") else 0) + 1",
        "counts[\"a\"] = (counts.get(\"a\") else 0) - 1",
        "counts[name()] = (counts.get(name()) else 0) + 1",
        "counts[\"a\"] = counts[\"a\"] + 1",
    ] {
        assert_eq!(hints(&format!("    {other}\n")), Vec::<String>::new(), "{other}");
    }
}

/// `double-lookup`'s findings in a source, and the source with its fixes made until none are left.
fn double_lookups(source: &str) -> (usize, String) {
    let mut text = source.to_owned();
    let mut first = None;
    for _ in 0..4 {
        let mut sources = Sources::new();
        let base = sources.add("game.fen", text.as_str());
        let Ok(module) = parse_at(&text, base) else { return (0, "it doesn't parse".to_owned()) };
        let diagnostics: Vec<_> =
            fennec_lint::double_lookups(&module, &sources).into_iter().map(|lint| lint.diagnostic).collect();
        first.get_or_insert(diagnostics.len());
        match apply_fixes(&text, base, &diagnostics) {
            Some(next) if next != text => text = next,
            _ => break,
        }
    }
    (first.unwrap_or(0), text)
}

#[test]
fn a_key_looked_up_after_asking_for_it_is_looked_up_once() {
    let wrap = |expr: &str| format!("def f(counts: dict[str, int], key: str) -> int:\n    return {expr}\n");
    for (written, fixed) in [
        ("counts[key] if key in counts else 0", "counts.get(key) else 0"),
        ("0 if key not in counts else counts[key]", "counts.get(key) else 0"),
        ("counts[\"a\"] if \"a\" in counts else 1 + 2", "counts.get(\"a\") else 1 + 2"),
        ("counts[\"a\"] if \"a\" in counts else (1 + 2)", "counts.get(\"a\") else 1 + 2"),
    ] {
        assert_eq!(double_lookups(&wrap(written)), (1, wrap(fixed)), "{written}");
    }
    let field = "struct Tally:\n    counts: dict[str, int]\n\n    def of(self, key: str) -> int:\n        return self.counts[key] if key in self.counts else 0\n";
    assert_eq!(
        double_lookups(field),
        (1, field.replace("self.counts[key] if key in self.counts else 0", "self.counts.get(key) else 0")),
    );
    let none = "def f(counts: dict[str, int], key: str) -> int?:\n    return counts[key] if key in counts else None\n";
    assert_eq!(
        double_lookups(none),
        (1, none.replace("counts[key] if key in counts else None", "counts.get(key)")),
        "a missing value stays one"
    );
    let two = "def f(one: dict[str, int], other: dict[str, int], key: str) -> int:\n    return one[key] if key in one else other[key] if key in other else 0\n";
    assert_eq!(
        double_lookups(two).1,
        two.replace(
            "one[key] if key in one else other[key] if key in other else 0",
            "one.get(key) else other.get(key) else 0"
        ),
        "one inside another"
    );
}

#[test]
fn a_lookup_that_would_mean_something_else_stays() {
    for source in [
        // A list's `in` asks about its values, not its positions.
        "def f(xs: list[int], at: int) -> int:\n    return xs[at] if at in xs else 0\n",
        // Another key, or another table.
        "def f(counts: dict[str, int], key: str, other: str) -> int:\n    return counts[other] if key in counts else 0\n",
        "def f(one: dict[str, int], two: dict[str, int], key: str) -> int:\n    return one[key] if key in two else 0\n",
        // A call may give something else the second time.
        "def next_key() -> str:\n    return \"a\"\n\ndef f(counts: dict[str, int]) -> int:\n    return counts[next_key()] if next_key() in counts else 0\n",
        // A type of its own may mean anything by these.
        "struct Odd:\n    size: int\n\n    def in(self, key: int) -> bool:\n        return key < self.size\n\n    def [](self, key: int) -> int:\n        return key\n\ndef f(odd: Odd, key: int) -> int:\n    return odd[key] if key in odd else 0\n",
        // The index runs where the key isn't there, which stops the program, as `get` wouldn't.
        "def f(counts: dict[str, int], key: str) -> int:\n    return counts[key] if key not in counts else 0\n",
        "def f(counts: dict[str, int], key: str) -> int:\n    return 0 if key in counts else counts[key]\n",
    ] {
        let module = parse_at(source, 0).map_err(|problem| problem.message).unwrap();
        assert!(fennec_check::check_typed(&module).is_ok(), "it has to check to say anything: {source}");
        assert_eq!(double_lookups(source), (0, source.to_owned()), "{source}");
    }
}

/// `self-compare`'s messages in a source.
fn self_compares(source: &str) -> Vec<String> {
    let mut sources = Sources::new();
    let base = sources.add("game.fen", source);
    let Ok(module) = parse_at(source, base) else { return vec!["it doesn't parse".to_owned()] };
    assert!(fennec_check::check_typed(&module).is_ok(), "it has to check to say anything: {source}");
    fennec_lint::self_compares(&module, &sources).iter().map(|lint| lint.message().to_owned()).collect()
}

#[test]
fn comparing_a_value_with_itself_is_a_mistake() {
    for (ty, op, always) in [
        ("int", "==", "True"),
        ("str", "!=", "False"),
        ("bool", "==", "True"),
        // `==` treats NaN as equal to NaN, so this doesn't rule one out. `!=` is the checker's.
        ("float", "==", "True"),
    ] {
        let source = format!("def f(amount: {ty}) -> bool:\n    amount {op} amount\n");
        assert_eq!(self_compares(&source), [format!("`amount {op} amount` is always {always}")], "{source}");
    }
    let field =
        "struct Unit:\n    size: int\n\ndef f(unit: Unit) -> bool:\n    return unit.size == unit.size\n";
    assert_eq!(self_compares(field), ["`unit.size == unit.size` is always True"]);
}

/// How many `unused-else` finds in a function's body, given `names`, `counts`, `held` and `at`.
fn unused_elses(body: &str) -> usize {
    let source = format!(
        "def f(names: list[str], counts: dict[str, int], held: list[int?], at: int) -> int:\n    {body}\n"
    );
    let Ok(module) = parse_at(&source, 0) else { return usize::MAX };
    assert!(fennec_check::check_typed(&module).is_ok(), "it has to check to say anything: {source}");
    fennec_lint::unused_elses(&module).len()
}

#[test]
fn an_else_after_what_is_never_none_is_a_mistake() {
    for body in [
        "return counts[\"a\"] else 0",
        "return len(names[at] else \"\")",
        "return max(counts.values()) else 0",
        "return len(min(names, key=(name) => len(name)) else return 0)",
        "first = names[0] else return 0\n    return len(first)",
    ] {
        assert_eq!(unused_elses(body), 1, "{body}");
    }
    for body in [
        "return counts.get(\"a\") else 0",
        "return held[at] else 0",
        "return max(at, 1)",
        "return counts[\"a\"] if \"a\" in counts else 0",
    ] {
        assert_eq!(unused_elses(body), 0, "{body}");
    }
}

#[test]
fn comparing_what_may_differ_says_nothing() {
    for source in [
        "def f(one: int, other: int) -> bool:\n    return one == other\n",
        "struct Unit:\n    size: int\n    cost: int\n\ndef f(unit: Unit) -> bool:\n    return unit.size == unit.cost\n",
        // A call may give something else the second time.
        "def next_one() -> int:\n    return 1\n\ndef f() -> bool:\n    return next_one() == next_one()\n",
        // A type of its own may mean anything by `==`.
        "struct Odd:\n    size: int\n\n    def ==(self, other: Odd) -> bool:\n        return False\n\ndef f(odd: Odd) -> bool:\n    return odd == odd\n",
        // An optional is something else, and so is any other comparison.
        "def f(maybe: int?) -> bool:\n    return maybe == maybe\n",
        "def f(amount: int) -> bool:\n    return amount <= amount\n",
    ] {
        assert_eq!(self_compares(source), Vec::<String>::new(), "{source}");
    }
}

#[test]
fn an_exported_item_says_what_it_is_for() {
    let missing = |source: &str| all_rules(source).iter().filter(|rule| **rule == "missing-doc").count();
    for source in [
        "export def spawn() -> int:\n    return 1\n",
        "export enum Mood:\n    Calm\n",
        "export type Size = int\n",
        "export LIMIT = 8\n",
        // Nothing but a `##` line just above it counts.
        "# A plain comment.\nexport def spawn() -> int:\n    return 1\n",
        "## A comment on nothing.\n\nexport def spawn() -> int:\n    return 1\n",
    ] {
        assert_eq!(missing(source), 1, "{source}");
    }
    // An exported type shows its fields and methods, apart from `_name` ones, and each needs a doc too.
    for source in [
        "export struct Unit:\n    size: int\n",
        "export error Lost:\n    reason: str\n",
        "export interface Named:\n    def name(self) -> str\n",
    ] {
        assert_eq!(missing(source), 2, "{source}");
    }
    let inside = "## A unit.\nexport struct Unit:\n    size: int\n    _hidden = 0\n\n    def grown(self) -> int:\n        return self.size + 1\n";
    assert_eq!(missing(inside), 1, "its method: the type's doc covers its fields");
    let undocumented = "export struct Note:\n    title: str\n    body: str\n";
    assert_eq!(missing(undocumented), 3, "a type with no doc, and each of its fields");
}

#[test]
fn a_private_item_or_one_with_a_doc_says_nothing() {
    for source in [
        "def spawn() -> int:\n    return 1\n",
        "struct Unit:\n    size: int\n",
        "## Spawns one.\nexport def spawn() -> int:\n    return 1\n",
        "## Spawns one.\n## It's always the same one.\nexport def spawn() -> int:\n    return 1\n",
        "## Spawns one.\n@inline\nexport def spawn() -> int:\n    return 1\n",
        "## A unit.\nexport struct Unit:\n    ## How big it is.\n    size: int\n\n    ## How big it would be.\n    def grown(self) -> int:\n        return self.size + 1\n",
        // A documented type covers its fields.
        "## A note someone wrote.\nexport struct Note:\n    title: str\n    body: str\n",
        // `export` inside text says nothing.
        "def spawn() -> str:\n    return \"export def\"\n",
    ] {
        assert!(!all_rules(source).contains(&"missing-doc"), "{source}");
    }
}

#[test]
fn an_item_nothing_uses_goes_with_its_doc() {
    let source = "## Says hello.\ndef greet() -> str:\n    return \"hi\"\n\n## A spare.\nstruct Spare:\n    size: int\n\n    def grow(self) -> int:\n        return self.size + 1\n\ndef main(stdout: Stdout):\n    stdout.print(greet())\n";
    assert_eq!(
        all_rules(source).iter().filter(|rule| **rule == "unused-item").count(),
        1,
        "{:?}",
        all_rules(source)
    );
    assert_eq!(
        fixed_by(source, &|rule| rule == "unused-item"),
        "## Says hello.\ndef greet() -> str:\n    return \"hi\"\n\ndef main(stdout: Stdout):\n    stdout.print(greet())\n"
    );
    let cases = "enum Mood:\n    Calm\n    Angry\n\ndef main(stdout: Stdout):\n    mood = .Calm\n    stdout.print(mood == .Angry)\n";
    assert!(!all_rules(cases).contains(&"unused-item"), "an enum used through its cases");
    let typed = "struct Point:\n    x: int\n\ndef origin(p: Point) -> int:\n    return p.x\n\ndef main(stdout: Stdout):\n    stdout.print(1)\n";
    let flagged: Vec<String> = found(typed)
        .unwrap()
        .iter()
        .filter(|lint| lint.rule == "unused-item")
        .map(|lint| lint.message().to_owned())
        .collect();
    assert_eq!(flagged, ["nothing uses the function `origin`"], "a type named in a parameter is used");
    let public = "export def greet() -> str:\n    return \"hi\"\n";
    assert!(!all_rules(public).contains(&"unused-item"), "another kit may use it");
    let recursive = "def countdown(n: int) -> int:\n    if n == 0: return 0\n    return countdown(n - 1)\n\ndef main(stdout: Stdout):\n    stdout.print(1)\n";
    assert!(all_rules(recursive).contains(&"unused-item"), "calling itself isn't a use");
}

/// What's inside an item can be at the left margin, where the next item would start.
#[test]
fn an_unused_item_goes_whole_whatever_is_at_the_margin() {
    let main = "def main(stdout: Stdout):\n    stdout.print(1)\n";
    let unused = [
        "def add(\n    a: int,\n    b: int,\n) -> int:\n    return a + b\n",
        "def text() -> str:\n    return \"\"\"\none\ndef two\n\"\"\"\n",
        "def pick(n: int) -> int:\n    if n == 0:\n# none at all\n        return 1\n# or some\n    return n\n",
        "@hot\ndef quick(n: int) -> int:\n    return n\n",
        "## Fast.\n@hot\ndef quick(n: int) -> int:\n    return n\n",
        "struct Pair:\n    a: int\n\n# Both.\n    b: int\n\n    def sum(\n        self,\n) -> int:\n        return self.a + self.b\n",
        "def short() -> int: return 1\n",
        "def short() -> int:\n    return 1  # why\n",
    ];
    for item in unused {
        let fixed = |source: &str| fixed_by(source, &|rule| rule == "unused-item");
        assert_eq!(fixed(&format!("{item}\n{main}")), main, "{item}");
        assert_eq!(
            fixed(&format!("{item}\n# Runs.\n@hot\n{main}")),
            format!("# Runs.\n@hot\n{main}"),
            "{item}"
        );
    }
    // The last line of the string above isn't the doc of the item below it, nor what's marked on it,
    // and neither is an item on the line above.
    for above in [
        "def main(stdout: Stdout):\n    stdout.print(\"\"\"\n## a\n## b\"\"\")\n",
        "def main(stdout: Stdout):\n    stdout.print(\"\"\"\n@a\n@b\"\"\")\n",
        "def main(stdout: Stdout):\n    stdout.print(MOST)\n\nMOST = 3\n",
    ] {
        assert_eq!(
            fixed_by(&format!("{above}def spare() -> int:\n    return 1\n"), &|rule| rule == "unused-item"),
            above
        );
    }
}

/// A span leaves out a bracket its expression starts or ends with, so a fix that puts something in
/// that expression's place, or moves it, has to count its brackets.
#[test]
fn a_fix_keeps_every_bracket_with_its_other_half() {
    let fixes = [
        ("if (x >= 0) == False:\n        return False\n    return True", "return not ((x >= 0) == False)"),
        ("if not (x < 0 or x > 2):\n        return True\n    return False", "return not (x < 0 or x > 2)"),
        (
            "if (x + 1) * 2 > (x - 1):\n        return False\n    return True",
            "return not ((x + 1) * 2 > (x - 1))",
        ),
        (
            "if x > 0 and text != \"(\":\n        return True\n    return False",
            "return x > 0 and text != \"(\"",
        ),
    ];
    for (body, want) in fixes {
        let source = |body: &str| format!("def small(x: int, text: str) -> bool:\n    {body}\n");
        assert_eq!(fixed_by(&source(body), &|rule| rule == "return-bool"), source(want), "{body}");
    }
    let counted = "def total(n: int) -> int:\n    mut sum = 0\n    mut i = 0\n    while (i < n):\n        sum += (i * n)\n        i += (1)\n    return sum\n";
    assert_eq!(
        fixed_by(counted, &|rule| rule == "counted-while"),
        "def total(n: int) -> int:\n    mut sum = 0\n    for i in range(n):\n        sum += (i * n)\n    return sum\n"
    );
    let added = "def total(xs: list[int]) -> int:\n    mut sum = 0\n    for i, x in enumerate(xs):\n        sum += (x + 1)\n    return sum\n";
    let summed = fixed_by(added, &|_| true);
    assert!(found(&summed).is_ok(), "{summed}");
}

/// An empty dict or list says nothing about what it holds, so the type written with it is kept.
#[test]
fn an_unused_name_keeps_the_type_written_with_it() {
    let source = "def main(stdout: Stdout):\n    mut seen: dict[str, int] = {}\n    nums: list[int] = []\n    plain = 1 + 2\n    stdout.print(1)\n";
    let fixed = fixed_by(source, &|rule| rule == "unused-name");
    assert_eq!(
        fixed,
        "def main(stdout: Stdout):\n    _: dict[str, int] = {}\n    _: list[int] = []\n    _ = 1 + 2\n    stdout.print(1)\n"
    );
    assert!(found(&fixed).is_ok(), "{fixed}");
}

#[test]
fn a_use_is_a_whole_word_whatever_letters_are_around_it() {
    let unused = |source: &str| -> Vec<String> {
        found(source)
            .unwrap()
            .iter()
            .filter(|lint| lint.rule == "unused-item")
            .map(|lint| lint.message().to_owned())
            .collect()
    };
    // A letter that isn't ASCII is part of the word, so `éhelper` isn't `helper`.
    let inside = "def helper() -> int:\n    return 1\n\ndef main(stdout: Stdout):\n    # éhelper\n    stdout.print(2)\n";
    assert_eq!(unused(inside), ["nothing uses the function `helper`"]);
    // Marks that aren't letters end it, so `«helper»` is.
    let marked = "def helper() -> int:\n    return 1\n\ndef main(stdout: Stdout):\n    # «helper»\n    stdout.print(2)\n";
    assert!(unused(marked).is_empty(), "{:?}", unused(marked));
    // Names longer than 63 bytes share a length, and are still told apart by what they say.
    let long = "a".repeat(70);
    let longer = "b".repeat(80);
    let both = format!(
        "def {long}() -> int:\n    1\n\ndef {longer}() -> int:\n    2\n\ndef main(stdout: Stdout):\n    stdout.print({long}())\n"
    );
    assert_eq!(unused(&both), [format!("nothing uses the function `{longer}`")]);
}

#[test]
fn pass_is_only_for_an_empty_block() {
    assert_eq!(rules("def f():\n    pass\n"), NONE);
    let source = "def f():\n    pass\n    g()\n";
    assert_eq!(rules(source), ["needless-pass"]);
    assert_eq!(fixed(source), "def f():\n    \n    g()\n");
    // A block of nothing else keeps one.
    let source = "def f():\n    pass\n    pass\n";
    assert_eq!(rules(source), ["needless-pass"]);
    assert_eq!(fixed(source), "def f():\n    pass\n    \n");
}

/// A parameter that's all that says what a type parameter stands for isn't taken out: no call
/// could be built without it. One beside another that says it is.
#[test]
fn a_parameter_that_says_a_type_isnt_taken_out() {
    let only = "def size[T](item: list[T], count: int) -> int:\n    return count\n\n\
        def main():\n    g(size([1], 2))\n";
    assert_eq!(all_rules(only), ["unused-param"]);
    assert_eq!(fixed_params(only), "");
    let beside = "def last[T](item: T, other: T) -> T:\n    return other\n\n\
        def main():\n    g(last(1, 2))\n";
    let after = "def last[T](other: T) -> T:\n    return other\n\n\
        def main():\n    g(last(2))\n";
    assert_eq!(fixed_params(beside), after);
}

/// A `def` gives its value with `return`, its last line's too, so no lint flags one there or
/// takes it off.
#[test]
fn a_last_line_keeps_its_return() {
    for source in [
        "def f() -> int:\n    return 1\n",
        "def f(a: bool) -> int:\n    if a:\n        return 1\n    return 2\n",
    ] {
        assert_eq!(rules(source), NONE, "{source}");
    }
}

#[test]
fn sizes_have_limits() {
    let lines = "    g()\n".repeat(80);
    assert_eq!(rules(&format!("def f():\n{}", "    g()\n".repeat(79))), NONE, "80 lines is allowed");
    assert_eq!(rules(&format!("def f():\n{lines}")), ["long-function"]);

    assert_eq!(rules(&"x = 1\n".repeat(800)), NONE);
    assert_eq!(rules(&"x = 1\n".repeat(801)), ["long-file"]);

    let six = "a: int, b: str, c: int, d: str, e: int, f: str";
    assert_eq!(rules(&format!("def g({six}, out: Stdout):\n    pass\n")), NONE, "capabilities don't count");
    assert_eq!(rules(&format!("def g({six}, h: int):\n    pass\n")), ["too-many-params"]);

    let deep = |levels: usize| {
        let mut source = "def f(a: bool):\n".to_owned();
        for level in 1..=levels {
            source += &"    ".repeat(level);
            source += "if a:\n";
        }
        source += &"    ".repeat(levels + 1);
        source += "pass\n";
        source
    };
    assert_eq!(rules(&deep(4)), NONE);
    assert_eq!(rules(&deep(5)), ["deep-nesting"]);
}

const CALLEES: &str = "def spawn(name: str, hostile: bool):\n    pass\n\n\
    def show(visible: bool, label: str):\n    pass\n\n\
    def between(low: int, high: int):\n    pass\n\n\
    def place(name: str, x: int, y: int):\n    pass\n\n\
    def one(a: int):\n    pass\n\n\
    def toggle(on: bool):\n    pass\n\n\
    def mixed(a: int, b: str):\n    pass\n\n\
    struct Point:\n    x: int\n    y: int\n\n    def moved(self, by: int, up: int):\n        pass\n\n";

fn calling(call: &str) -> String {
    format!("{CALLEES}def main():\n    {call}\n")
}

/// When a call passes two or more arguments by position, a bare `True` or `False` among them is
/// passed by name, the first argument too, and so is what follows it (2026-12-07).
#[test]
fn a_bare_bool_among_positional_arguments_needs_a_name() {
    for (call, named) in [
        ("spawn(\"fox\", True)", "spawn(\"fox\", hostile=True)"),
        ("show(False, \"x\")", "show(visible=False, label=\"x\")"),
    ] {
        assert_eq!(rules(&calling(call)), ["positional-arguments"], "{call}");
        assert_eq!(fixed(&calling(call)), calling(named), "{call}");
    }
}

/// Neighbors of one type passed by position are a hint, which a build never fails on, saying the
/// name to write. It has no fix: `fennec fix` makes every fix, and a hint isn't a change asked for.
#[test]
fn neighbors_of_one_type_are_a_hint() {
    for (call, name) in [
        ("between(1, 2)", "high"),
        ("place(\"fox\", 1, 2)", "x"),
        ("Point(1, 2)", "y"),
        ("p.moved(1, 2)", "up"),
    ] {
        let found = found(&calling(call)).unwrap();
        let hint = found.iter().find(|lint| lint.rule == "same-typed-arguments").expect(call);
        assert_eq!(hint.severity, Severity::Hint, "{call}");
        assert!(hint.diagnostic.message.contains(&format!("as `{name}=`")), "{call}: {hint:?}");
        assert!(hint.diagnostic.fixes.is_empty(), "{call}: {hint:?}");
    }
}

/// What two arguments both take is named as it's written: `shared Account`, `list[int]`.
#[test]
fn a_swap_names_the_type_as_its_written() {
    let program = "struct Account:\n    balance = 0\n\n\
        def transfer(source: shared Account, target: shared Account):\n    pass\n\n\
        def both(kept: list[int], dropped: list[int]):\n    pass\n\ndef main():\n    transfer(x, y)\n    both(x, y)\n";
    let said: Vec<String> =
        found(program).unwrap().iter().map(|lint| lint.diagnostic.message.clone()).collect();
    assert!(
        said.iter()
            .any(|said| said.contains("`source` and `target` both take `shared Account`, so swapping")),
        "{said:?}"
    );
    assert!(
        said.iter().any(|said| said.contains("`kept` and `dropped` both take `list[int]`, so swapping")),
        "{said:?}"
    );
}

#[test]
fn an_argument_that_can_be_read_stays_as_it_is() {
    for call in [
        "one(1)",
        "one(a=1)",
        "toggle(True)",
        "mixed(1, \"a\")",
        "between(low=1, high=2)",
        "between(1, high=2)",
        "spawn(\"fox\", hostile=True)",
        "len(1, 2, 3)",
    ] {
        assert_eq!(rules(&calling(call)), NONE, "{call}");
    }
}

/// The hint has no exemption by a parameter's name: `dot(a, b)` gets it as `at(x, y)` does.
#[test]
fn parameters_named_only_for_their_place_get_the_hint_too() {
    let defs = "def dot(a: Vec3, b: Vec3) -> float:\n    return 0.0\n\ndef at(x: int, y: int):\n    pass\n\n";
    for call in ["dot(u, v)", "at(1, 2)"] {
        assert_eq!(rules(&format!("{defs}def main():\n    {call}\n")), ["same-typed-arguments"], "{call}");
    }
}

/// Three or more arguments get the hint only where two neighbors take the same type: how many
/// there are doesn't count (2026-11-29, fennec#2796).
#[test]
fn three_arguments_get_the_hint_only_beside_one_of_their_type() {
    let types = "struct World:\n    size: int\n\nstruct Board:\n    wide: int\n\n\
        interface Named:\n    def name(self) -> str\n\ntype Meters = int\n\n";
    let program = |def: &str, call: &str| format!("{types}{def}\n    pass\n\ndef main():\n    {call}\n");
    let twice = "def report(out: Stdout, world: World, again: World):";
    assert_eq!(rules(&program(twice, "report(stdout, world, other)")), ["same-typed-arguments"]);
    for (def, call) in [
        ("def report(out: Stdout, world: World, board: Board):", "report(stdout, world, board)"),
        ("def place[T](at: T, x: int, label: str):", "place(1, 2, \"a\")"),
        ("def place(at: Named, x: World, label: str):", "place(world, world, \"a\")"),
        ("def place(at: Meters, x: int, label: str):", "place(1, 2, \"a\")"),
        ("def place(at: int?, x: int, label: str):", "place(1, 2, \"a\")"),
    ] {
        assert_eq!(rules(&program(def, call)), NONE, "{def}");
    }
}

/// Neighbors each written as its own parameter's name say which is which already, as in
/// `spawn(count, seed)`, and get no hint. Anything else beside one of the same type does.
#[test]
fn arguments_named_as_their_parameters_get_no_hint() {
    let program = |call: &str| {
        format!("def spawn(count: int, seed: int, label: str):\n    pass\n\ndef main():\n    {call}\n")
    };
    assert_eq!(rules(&program("spawn(count, seed, \"a\")")), NONE);
    for call in ["spawn(seed, count, \"a\")", "spawn(count, other, \"a\")", "spawn(total, seed, \"a\")"] {
        assert_eq!(rules(&program(call)), ["same-typed-arguments"], "{call}");
    }
}

/// A method two types have with different parameters: which type isn't known here, so a bare
/// `True` or `False` is refused whichever it is, and the fix writes the name only when both take
/// the same one there. The hint, which needs to know the parameters' types, says nothing.
#[test]
fn a_method_with_two_shapes_refuses_a_bare_bool_either_way() {
    let types = "struct A:\n    def go(self, x: int, y: int):\n        pass\n\n    \
        def mark(self, label: str, loud: bool):\n        pass\n\n\
        struct B:\n    def go(self, x: str, y: str):\n        pass\n\n    \
        def mark(self, label: str, loud: bool, fast: bool):\n        pass\n\n\
        struct C:\n    def put(self, at: int, now: bool):\n        pass\n\n\
        struct D:\n    def put(self, at: int, later: bool):\n        pass\n\n";
    let program = |call: &str| format!("{types}def main():\n    {call}\n");
    assert_eq!(rules(&program("a.go(1, 2)")), NONE);
    assert_eq!(rules(&program("a.mark(\"x\", True)")), ["positional-arguments"]);
    assert_eq!(fixed(&program("a.mark(\"x\", True)")), program("a.mark(\"x\", loud=True)"));
    let said = found(&program("c.put(1, False)")).unwrap();
    let refused = said.iter().find(|lint| lint.rule == "positional-arguments").unwrap();
    assert!(refused.diagnostic.message.ends_with("doesn't say what it's for: name it"), "{refused:?}");
    assert!(refused.diagnostic.fixes.is_empty(), "the names differ, so no fix: {refused:?}");
}

#[test]
fn an_enum_case_refuses_a_bare_bool_too() {
    let enumerated = "enum Shape:\n    Rect(wide: int, filled: bool)\n    Dot\n\n";
    for (call, named) in
        [("Shape.Rect(1, True)", "Shape.Rect(1, filled=True)"), (".Rect(1, True)", ".Rect(1, filled=True)")]
    {
        let source = format!("{enumerated}def main():\n    x = {call}\n");
        assert_eq!(rules(&source), ["positional-arguments"], "{call}");
        assert_eq!(fixed(&source), format!("{enumerated}def main():\n    x = {named}\n"), "{call}");
    }
}

#[test]
fn the_standard_librarys_types_count_unless_the_program_replaces_them() {
    let library = "def main():\n    x = Vec3(1.0, 2.0, 3.0)\n";
    assert_eq!(rules(library), ["same-typed-arguments"], "std.math's Vec3");
    let replaced = "def Vec3(a: int, b: str):\n    pass\n\ndef main():\n    x = Vec3(1, \"a\")\n";
    assert_eq!(rules(replaced), NONE, "the program's own parameters are what matter");
}

#[test]
fn a_name_a_function_binds_itself_isnt_flagged() {
    let source = "def between(low: int, high: bool):\n    pass\n\n\
                  def main(between: (int, bool) -> int):\n    between(1, True)\n";
    assert_eq!(rules(source), NONE, "a parameter");
    let source = "def between(low: int, high: bool):\n    pass\n\n\
                  def main():\n    between = other\n    between(1, True)\n";
    assert_eq!(rules(source), NONE, "a local");
}

#[test]
fn a_case_that_leaves_nothing_for_one_below_it_goes_last() {
    let source = |cases: &str| {
        let cases = cases.replace('\n', ": g()\n        case ");
        format!("def f(shape: Shape):\n    match shape:\n        case {cases}: g()\n")
    };
    for cases in [
        "_\n.Flat",
        "shape_now\n.Flat",
        ".Flat\n.Flat\n_",
        ".Round(_)\n.Round(3)\n_",
        ".Round(size)\n.Round(3) | .Flat\n.Round(4)\n_",
        "3\n4 | 3\n3\n_",
        "(_, \"a\")\n(1, \"a\")\n_",
        "LIMIT\nLIMIT\n_",
    ] {
        assert_eq!(rules(&source(cases)), ["unreachable"], "{cases}");
    }
    for cases in [
        ".Flat\n_",
        "_ if ready()\n.Flat\n_",
        ".Round(3)\n.Round(_)\n_",
        ".Round(3)\n.Round(4)\n_",
        "LIMIT\nOTHER\n_",
        "1\n\"1\"\n_",
        "Dog(3)\n.Dog(3)\n_",
        "(1, _)\n(_, 1)\n_",
    ] {
        assert_eq!(rules(&source(cases)), NONE, "{cases}");
    }
    let help = |cases: &str| {
        let lints = found(&source(cases)).expect("it parses");
        lints.into_iter().find_map(|lint| lint.diagnostic.help).unwrap_or_default()
    };
    assert_eq!(help("_\n.Flat"), "a case above it takes everything: put that one last");
    // Meant to compare with a name from above, as nothing in the case's own line says it doesn't.
    assert_eq!(
        help("wanted\n.Flat"),
        "`case wanted:` takes everything, and calls it `wanted`: put it last, or to compare with a `wanted` \
         from above, write `case other if other == wanted:`"
    );
}

#[test]
fn code_after_leaving_a_block_cant_run() {
    let source = "def f(a: int) -> int:\n    return a\n    return a + 1\n";
    assert!(rules(source).contains(&"unreachable"));
    assert_eq!(rules("def f():\n    while True:\n        break\n        g()\n"), ["unreachable"]);
    assert_eq!(
        fixed("def f():\n    while True:\n        break\n        g()\n"),
        "def f():\n    while True:\n        break\n        \n"
    );
}

#[test]
fn an_else_after_branches_that_leave_goes() {
    let head = "def f(a: int, xs: list[int]) -> int:\n";
    for (written, plain) in [
        (
            "    if a < 0:\n        return 0\n    else:\n        g(a)\n        a + 1\n",
            "    if a < 0:\n        return 0\n    g(a)\n    a + 1\n",
        ),
        (
            "    if a < 0:\n        fail Bad()\n    elif a == 0:\n        return 1\n    else:\n        for x in xs:\n            g(x)\n\n        a\n",
            "    if a < 0:\n        fail Bad()\n    elif a == 0:\n        return 1\n    for x in xs:\n        g(x)\n\n    a\n",
        ),
        ("    if a < 0: return 0\n    else: a\n", "    if a < 0: return 0\n    a\n"),
        (
            "    for x in xs:\n        if x < 0:\n            continue\n        else:\n            g(x)\n    a\n",
            "    for x in xs:\n        if x < 0:\n            continue\n        g(x)\n    a\n",
        ),
        (
            "    if a < 0:\n        if a < -9:\n            return 2\n        else:\n            return 1\n    else:\n        a\n",
            "    if a < 0:\n        if a < -9:\n            return 2\n        return 1\n    a\n",
        ),
    ] {
        let source = format!("{head}{written}");
        assert!(rules(&source).iter().all(|rule| *rule == "needless-else"), "{written}");
        assert!(rules(&source).contains(&"needless-else"), "{written}");
        assert_eq!(fixed(&source), format!("{head}{plain}"), "{written}");
    }
    for kept in [
        "    if a < 0:\n        g(a)\n    else:\n        return 1\n    a\n",
        "    if a < 0:\n        return 0\n    elif a == 0:\n        g(a)\n    else:\n        return 1\n    a\n",
        "    if a < 0:\n        return 0\n    else:  # the usual case\n        a\n",
        "    if a < 0:\n        return 0\n    a\n",
    ] {
        let source = format!("{head}{kept}");
        assert!(!rules(&source).contains(&"needless-else"), "{kept}");
    }
}

/// A fix that writes several lines as one keeps their comments, above it.
#[test]
fn a_fix_that_joins_lines_keeps_their_comments() {
    assert_eq!(
        fixed(
            "def f(n: int):\n    mut i = 0  # from the first\n    # To the last.\n    while i < n:\n        g(i)\n        i += 1  # on\n"
        ),
        "def f(n: int):\n    # from the first\n    # To the last.\n    # on\n    for i in range(n):\n        g(i)\n"
    );
    assert_eq!(
        fixed(
            "def f(ps: list[P]) -> list[str]:\n    mut names = []\n    for p in ps:\n        # Only those alive.\n        if p.alive:\n            names.append(p.name)\n    return names\n"
        ),
        "def f(ps: list[P]) -> list[str]:\n    # Only those alive.\n    mut names = [p.name for p in ps if p.alive]\n    return names\n"
    );
}

/// A fix that moves lines in or out leaves alone a text of several lines that holds the spaces its
/// lines start with. One whose `"""` closes on a line of its own reads the same wherever it is, so
/// it moves with the rest.
#[test]
fn a_fix_that_moves_lines_keeps_what_a_text_says() {
    let needless = |text: &str| {
        format!("def f(a: int) -> str:\n    if a < 0:\n        return \"\"\n    else:\n        {text}\n")
    };
    assert_eq!(rules(&needless("return \"\"\"one\n            two\"\"\"")), NONE);
    assert_eq!(rules(&needless("return f\"\"\"one\n            {a}\"\"\"")), NONE);
    assert_eq!(
        fixed(&needless("return \"\"\"\n        one\n          two\n        \"\"\"")),
        "def f(a: int) -> str:\n    if a < 0:\n        return \"\"\n    return \"\"\"\n    one\n      two\n    \"\"\"\n"
    );
    let chain = |text: &str| {
        format!(
            "def f(a: int) -> str:\n    if a == 1:\n        x = {text}\n    elif a == 2:\n        x = \"b\"\n    elif a == 3:\n        x = \"c\"\n    else:\n        x = \"d\"\n    return x\n"
        )
    };
    assert_eq!(rules(&chain("\"\"\"one\n    two\"\"\"")), NONE);
    assert_eq!(rules(&chain("\"\"\"\n        one\n        \"\"\"")), ["elif-to-match"]);
}

#[test]
fn an_if_that_only_gives_back_its_condition_is_its_condition() {
    for (written, plain) in [
        ("    if a > 0: return True\n    False\n", "    return a > 0\n"),
        ("    if a > 0: return False\n    return True\n", "    return not (a > 0)\n"),
        ("    if a > 0:\n        return True\n    else:\n        return False\n", "    return a > 0\n"),
    ] {
        let source = format!("def f(a: int) -> bool:\n{written}");
        assert!(rules(&source).contains(&"return-bool"), "{written}");
        assert_eq!(
            fixed(&source).replace("\n    \n", "\n"),
            format!("def f(a: int) -> bool:\n{plain}"),
            "{written}"
        );
    }
    assert_eq!(rules("def f(a: int) -> bool:\n    if a > 0: return True\n    return True\n"), NONE);
}

/// A write to standard output or error inside a `parallel` loop's body is a hint: its tasks
/// print in whatever order they get there. It's found however deep in the body, by whatever name
/// the stream has, once even inside two loops, and never outside one or in a plain loop.
#[test]
fn printing_inside_a_parallel_loop_is_a_hint_about_order() {
    let head = "def main(stdout: Stdout, stderr: Stderr):\n";
    for body in [
        "    for x in parallel([1, 2]):\n        stdout.print(x)\n    return\n",
        "    for x in parallel([1, 2]):\n        if x > 1:\n            stderr.write(f\"{x}\")\n    return\n",
        "    for x in parallel([1, 2]):\n        for y in parallel([3, 4]):\n            stdout.print(x, y)\n    return\n",
        "    for at, x in enumerate(parallel([1, 2])):\n        stdout.print(at, x)\n    return\n",
    ] {
        let source = format!("{head}{body}");
        let found = found(&source).unwrap();
        let hints: Vec<_> = found.iter().filter(|lint| lint.rule == "parallel-print").collect();
        assert_eq!(hints.len(), 1, "{body}");
        assert_eq!(hints[0].severity, Severity::Hint, "{body}");
        assert!(hints[0].diagnostic.message.contains("no fixed order"), "{}", hints[0].diagnostic.message);
        let help = hints[0].diagnostic.help.as_deref().unwrap_or_default();
        assert!(help.contains("for line in (render(x) for x in parallel(xs)): stdout.print(line)"), "{help}");
    }
    let renamed =
        "def main(out: Stdout):\n    for x in parallel([1, 2]):\n        out.print(x)\n    return\n";
    assert!(all_rules(renamed).contains(&"parallel-print"));
    for clean in [
        "    for x in [1, 2]:\n        stdout.print(x)\n    return\n",
        "    for line in (f\"{x}\" for x in parallel([1, 2])):\n        stdout.print(line)\n    return\n",
        "    total = sum([x for x in parallel([1, 2])])\n    stdout.print(total)\n    return\n",
    ] {
        let source = format!("{head}{clean}");
        assert!(!all_rules(&source).contains(&"parallel-print"), "{clean}");
    }
}

#[test]
fn a_condition_tested_twice_cant_run_the_second_time() {
    let source = "def f(a: int):\n    if a > 0:\n        g()\n    elif a < 0:\n        h()\n    elif a > 0:\n        i()\n";
    assert_eq!(rules(source), ["duplicate-condition"]);
    let calls = "def f():\n    if g():\n        h()\n    elif g():\n        i()\n";
    assert_eq!(rules(calls), NONE, "a call can give something else the second time");
}

#[test]
fn branches_that_do_the_same_are_flagged() {
    assert_eq!(
        rules("def f(a: bool):\n    if a:\n        g()\n    else:\n        g()\n"),
        ["identical-branches"]
    );
    assert_eq!(rules("def f(a: bool):\n    if a:\n        g()\n    else:\n        h()\n"), NONE);
}

#[test]
fn a_range_test_is_one_chain() {
    for (written, plain) in [("0 <= a and a <= 10", "0 <= a <= 10"), ("10 > a and a >= 0", "10 > a >= 0")] {
        assert_eq!(rules(&in_function(written)), ["chained-compare"], "{written}");
        assert_eq!(fixed(&in_function(written)), in_function(plain), "{written}");
    }
    assert_eq!(rules(&in_function("0 <= a and a >= 10")), NONE, "they point different ways");
    assert_eq!(rules(&in_function("0 <= a and x <= 10")), NONE, "they test different things");
    assert_eq!(rules(&in_function("0 <= a < 10")), NONE, "it's a chain already");
    assert_eq!(rules(&in_function("0 <= a < 10 and a > 2")), NONE, "and so is this, with more after");
    for (written, plain) in [
        ("a >= 0 and a <= 10", "0 <= a <= 10"),
        ("a < 10 and a >= -1", "-1 <= a < 10"),
        ("0 < a and b > a", "0 < a < b"),
        ("a.x >= \"0\" and a.x <= \"9\"", "\"0\" <= a.x <= \"9\""),
        ("b and a >= 0 and a <= 10", "b and 0 <= a <= 10"),
        ("a >= 0 and a <= 10 and b", "0 <= a <= 10 and b"),
        ("f(b) <= a and a <= g(b)", "f(b) <= a <= g(b)"),
        ("(a + 1) < b and b <= 10", "a + 1 < b <= 10"),
        ("0 <= a and a <= (b + 1)", "0 <= a <= b + 1"),
    ] {
        assert_eq!(rules(&in_function(written)), ["chained-compare"], "{written}");
        assert_eq!(fixed(&in_function(written)), in_function(plain), "{written}");
    }
    assert_eq!(rules(&in_function("a >= f(b) and a <= g(b)")), NONE, "the calls would change places");
    assert_eq!(rules(&in_function("a >= 0 and a >= b")), NONE, "nothing is between two ends");
    assert_eq!(rules(&in_function("f(b) >= 0 and f(b) <= 10")), NONE, "`f` is called twice");
    assert_eq!(rules(&in_function("(b and a >= 0) and a <= 10")), NONE, "the bracket is in between");
}

#[test]
fn longer_spellings_of_what_has_a_short_one_are_hints() {
    let hints = |source: &str| {
        let mut sources = Sources::new();
        let base = sources.add("game.fen", source);
        let module = parse_at(source, base).unwrap();
        let found = lint(&module, &sources).into_iter().filter(|lint| lint.severity == Severity::Hint);
        found.map(|lint| (lint.rule, lint.message().to_owned())).collect::<Vec<_>>()
    };
    let head = "def f(ref units: list[Unit], at: int):\n";
    assert_eq!(
        hints(&format!("{head}    units[at].x = 1\n    units[at].pos.y += 2\n    units[0].x = 3\n")),
        [("repeated-place", "`units[at]` is written out for each of these 2 lines".to_owned())]
    );
    assert_eq!(hints(&format!("{head}    units[at].x = 1\n    g()\n    units[at].y = 2\n")), []);
    assert_eq!(hints(&format!("{head}    units[g()].x = 1\n    units[g()].y = 2\n")), []);
    assert_eq!(hints(&format!("{head}    units[0].x = 1\n    units[1].x = 2\n")), [], "two items");
    assert_eq!(hints(&format!("{head}    units[at] = 1\n    units[at] = 2\n")), []);
    assert_eq!(
        hints("def f() -> str:\n    return \"say \\\"hi\\\" twice\"\n"),
        [("escaped-quotes", "this string has 2 quotes written `\\\"`".to_owned())]
    );
    assert_eq!(hints("def f() -> str:\n    return \"one \\\" alone\"\n"), []);
    let two = "def f() -> str:\n    return \"one \\\" here\" + \"one \\\" there\"\n";
    assert_eq!(hints(two), [], "they're in two strings");
    assert_eq!(hints("def f() -> str:\n    return \"say \\\"hi\\\"\"\n"), [], "it ends in a quote");
}

#[test]
fn a_return_the_function_ends_at_anyway_goes() {
    let before = "def f(a: int):\n    g(a)\n    if a > 1:\n        g(1)\n        return\n    elif a > 0:\n        return\n";
    let after =
        "def f(a: int):\n    g(a)\n    if a > 1:\n        g(1)\n        \n    elif a > 0:\n        return\n";
    assert_eq!(rules("def f():\n    g()\n    return\n"), ["needless-return"]);
    assert_eq!(rules(before), ["needless-return"]);
    assert_eq!(fixed(before), after, "one alone in its block stays");
    let before = "def f(a: int):\n    match a:\n        case 1:\n            g(1)\n            return\n        case _: return\n";
    let after = "def f(a: int):\n    match a:\n        case 1:\n            g(1)\n            \n        case _: return\n";
    assert_eq!(rules(before), ["needless-return"]);
    assert_eq!(fixed(before), after);
    let kept = "def f(a: int):\n    if a > 1:\n        g(1)\n        return\n    g(2)\n";
    assert_eq!(rules(kept), NONE, "more comes after the `if`");
    let kept = "def f(a: int):\n    while a > 1:\n        g(1)\n        return\n";
    assert_eq!(rules(kept), NONE, "it ends the loop too");
}

#[test]
fn a_default_for_none_has_its_own_form() {
    for written in ["x if x is not None else 1", "1 if x is None else x"] {
        assert_eq!(rules(&in_function(written)), ["manual-default"], "{written}");
        assert_eq!(fixed(&in_function(written)), in_function("x else 1"), "{written}");
    }
    assert_eq!(rules(&in_function("a if x is not None else 1")), NONE);
}

#[test]
fn an_import_nothing_uses_goes() {
    let source = "from std.math import PI, sqrt\n\ndef f() -> float:\n    return sqrt(2.0)\n";
    assert_eq!(rules(source), ["unused-import"]);
    assert_eq!(fixed(source), "from std.math import sqrt\n\ndef f() -> float:\n    return sqrt(2.0)\n");
    let whole = "import std.json\nfrom std.math import PI\n\ndef f() -> float:\n    return PI\n";
    assert_eq!(fixed(whole), "from std.math import PI\n\ndef f() -> float:\n    return PI\n");
    let renamed = "from std.math import sqrt as root, PI\n\ndef f() -> float:\n    return root(PI)\n";
    assert_eq!(rules(renamed), NONE);
}

#[test]
fn a_name_in_an_fstring_or_a_type_is_a_use() {
    assert_eq!(rules("from std.math import PI\n\ndef f() -> str:\n    return f\"{PI}\"\n"), NONE);
    assert_eq!(rules("from std.math import Vec3\n\ndef f(v: Vec3) -> int:\n    return 1\n"), NONE);
    assert_eq!(
        rules("from std.math import PI\n\ndef f(at: int) -> str:\n    return f\"PI {at.PI}\"\n"),
        ["unused-import"],
        "a text's word and a field are no use"
    );
    assert_eq!(rules("import std.json\n\ndef f() -> str:\n    return std.json.dumps([1])\n"), NONE);
    assert_eq!(rules("from std import json\n\ndef f() -> str:\n    return json.dumps([1])\n"), NONE);
}

#[test]
fn a_local_nothing_reads_keeps_what_its_value_does() {
    let source = "def f() -> int:\n    damage = attack()\n    return 1\n";
    assert_eq!(rules(source), ["unused-name"]);
    // As `_ = `: a value nobody uses, left on its own, doesn't compile (fennec#2940).
    assert_eq!(fixed(source), "def f() -> int:\n    _ = attack()\n    return 1\n");
    let read = [
        "def f() -> int:\n    damage = attack()\n    return damage\n",
        "def f() -> int:\n    mut total = 0\n    total += 1\n    return 2\n",
        "def f() -> int:\n    xs = [1]\n    xs.append(2)\n    return 3\n",
        "def f() -> str:\n    name = \"a\"\n    return f\"{name}\"\n",
        "def f() -> int:\n    n = 1\n    def g() -> int:\n        return n\n    return g()\n",
        "def f() -> int:\n    _skip = attack()\n    return 1\n",
    ];
    for source in read {
        assert_eq!(rules(source), NONE, "{source}");
    }
}

#[test]
fn a_ref_case_changes_what_the_match_is_over() {
    let kinds = "enum Kind:\n    Button(clicks: int)\n    Label\n\nstruct Widget:\n    kind: Kind\n\n";
    for (made, over) in [
        ("kind = Kind.Button(clicks=1)", "kind"),
        ("widgets = [Widget(kind=Kind.Button(clicks=1))]", "widgets[0].kind"),
    ] {
        let source = format!(
            "{kinds}def main(stdout: Stdout):\n    mut {made}\n    match {over}:\n        case .Button(ref clicks):\n            clicks += 1\n            stdout.print(clicks)\n        case .Label:\n            pass\n"
        );
        assert!(!rules(&source).contains(&"needless-mut"), "{over}");
    }
}

/// `for ref` changes the items of what it goes over, whatever that's in.
#[test]
fn a_loop_that_changes_a_names_items_needs_its_mut() {
    for (item, over) in [
        ("ref item", "items"),
        ("at, ref item", "enumerate(items)"),
        ("ref item", "parallel(items)"),
        ("at, ref item", "enumerate(parallel(items))"),
    ] {
        let source = format!(
            "def f(sizes: list[int]) -> list[int]:\n    mut items = [size for size in sizes]\n    for {item} in {over}:\n        item += 1\n    return items\n"
        );
        assert!(!rules(&source).contains(&"needless-mut"), "{over}");
    }
}

/// A name that stands for a place gives it what it's given, so nothing has to read the name.
/// `fennec fix` made `row = 4` into `_ = 4`, and the program printed something else.
#[test]
fn a_new_value_for_a_ref_name_isnt_unused() {
    let types = "enum Slot:\n    Empty\n    Full(at: int)\n\nstruct Held:\n    size: int\n    rows: list[int]\n    slot: Slot\n\ndef lent(ref place: int) -> with int:\n    lend place\n\n";
    for body in [
        "for ref row in held.rows:\n        row = 4\n        shown.append(1)",
        "for at, ref row in enumerate(held.rows):\n        row = at\n        shown.append(1)",
        "ref size = held.size\n    size = 7",
        "with lent(ref held.size) as ref left:\n        left = 9\n        shown.append(1)",
        "shared count = 3\n    lock count as ref inside:\n        inside = 8\n        shown.append(1)",
        "match held.slot:\n        case .Full(ref at):\n            at = 5\n            shown.append(1)\n        case .Empty: pass",
    ] {
        let source = format!(
            "{types}def change(ref held: Held, ref shown: list[int]):\n    {body}\n    shown.append(2)\n"
        );
        assert!(!rules(&source).contains(&"unused-name"), "{body}");
    }
    let given = "def reset(ref size: int, ref shown: list[int]):\n    size = 0\n    shown.append(1)\n";
    assert!(!rules(given).contains(&"unused-name"));
    // One that nothing gives a value, or reads, is unused as any is.
    let unused = "def f(ref held: list[int]) -> int:\n    ref first = held[0]\n    return 1\n";
    assert_eq!(rules(unused), ["unused-name"]);
}

/// A `with` source's cleanup changes a name as any block does. The lints passed over it, so
/// `fennec fix` took off a `mut` it needs.
#[test]
fn a_change_in_a_sources_cleanup_counts() {
    let source = "def given(stdout: Stdout) -> with int:\n    mut count = 1\n    stdout.print(count)\n    lend 4 except:\n        count = 2\n        stdout.print(count)\n";
    assert_eq!(rules(source), NONE);
}

#[test]
fn mut_on_a_local_nothing_changes_goes() {
    let source = "def f() -> int:\n    mut speed = 4\n    return speed + 1\n";
    assert_eq!(rules(source), ["needless-mut"]);
    assert_eq!(fixed(source), "def f() -> int:\n    speed = 4\n    return speed + 1\n");
    let changed = [
        "def f() -> int:\n    mut n = 0\n    n += 1\n    return n\n",
        "def f() -> int:\n    mut n = 0\n    n = 2\n    return n\n",
        "def f() -> int:\n    mut xs = [1]\n    xs.append(2)\n    return len(xs)\n",
        "def f() -> int:\n    mut xs = [1]\n    xs[0] = 2\n    return xs[0]\n",
        "def f(p: P) -> int:\n    mut q = p\n    q.pos.x = 1\n    return q.pos.x\n",
        "def f() -> int:\n    mut xs = [1]\n    g(ref xs)\n    return xs[0]\n",
        "def f() -> int:\n    mut xs = [1]\n    for ref x in xs:\n        x += 1\n    return xs[0]\n",
        "def f() -> int:\n    mut n = 0\n    def bump():\n        n += 1\n    bump()\n    return n\n",
        "def f() -> int:\n    mut n = 0\n    m, n = pair()\n    return m + n\n",
        "def f() -> int:\n    mut w = W(xs=[1])\n    mut part = w.xs\n    mut deeper = part\n    deeper[0] = 2\n    return w.xs[0]\n",
        "def f(s: S) -> int:\n    mut at = s\n    match at:\n        case .A(inner):\n            at = inner\n        case _:\n            pass\n    return 1\n",
        "def f(s: S) -> int:\n    mut src = s\n    return src.next[int]() else 0\n",
    ];
    for source in changed {
        assert_eq!(rules(source), NONE, "{source}");
    }
}

/// The source, with `fennec fix`'s blank lines left by removed lines taken out.
fn fixed_tidy(source: &str) -> String {
    let text = fixed(source);
    let kept: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).collect();
    kept.join("\n") + "\n"
}

#[test]
fn an_unused_index_needs_no_enumerate() {
    let source = "def f(xs: list[int]):\n    for i, x in enumerate(xs):\n        g(x)\n";
    assert_eq!(rules(source), ["needless-enumerate"]);
    assert_eq!(fixed(source), "def f(xs: list[int]):\n    for x in xs:\n        g(x)\n");
    assert_eq!(rules("def f(xs: list[int]):\n    for i, x in enumerate(xs):\n        g(i, x)\n"), NONE);
}

#[test]
fn a_loop_that_leaves_with_else_stays_a_loop() {
    let source = "def f(texts: list[str]) -> list[int]:\n    mut found = []\n    for text in texts:\n        found.append(int.parse(text) else continue)\n    return found\n";
    assert_eq!(rules(source), NONE);
}

#[test]
fn a_loop_that_only_appends_is_a_comprehension() {
    let source = "def f(ps: list[P]) -> list[str]:\n    mut names = []\n    for p in ps:\n        if p.alive:\n            names.append(p.name)\n    return names\n";
    assert_eq!(rules(source), ["manual-comprehension"]);
    assert_eq!(
        fixed(source),
        "def f(ps: list[P]) -> list[str]:\n    mut names = [p.name for p in ps if p.alive]\n    return names\n"
    );
    let more = "def f(ps: list[P]) -> list[str]:\n    mut names = []\n    for p in ps:\n        names.append(p.name)\n        g()\n    return names\n";
    assert_eq!(rules(more), NONE, "the loop does something else too");
    let started = "def f(ps: list[P]) -> list[str]:\n    mut names = [\"a\"]\n    for p in ps:\n        names.append(p.name)\n    return names\n";
    assert_eq!(rules(started), NONE, "it didn't start empty");
    let bracketed = "def f(ps: list[int]) -> list[int]:\n    mut out = []\n    for p in ps:\n        out.append(p + (p if p > 0 else 0))\n    return out\n";
    assert_eq!(
        fixed(bracketed),
        "def f(ps: list[int]) -> list[int]:\n    mut out = [p + (p if p > 0 else 0) for p in ps]\n    return out\n"
    );
}

#[test]
fn a_loop_that_only_adds_is_a_sum() {
    let source = "def f(cart: list[I]) -> int:\n    mut total = 0\n    for item in cart:\n        total += item.price\n    return total\n";
    assert_eq!(rules(source), ["manual-builtin"]);
    assert_eq!(
        fixed(source),
        "def f(cart: list[I]) -> int:\n    mut total = sum(item.price for item in cart)\n    return total\n"
    );
    let uses_total = "def f(cart: list[I]) -> int:\n    mut total = 0\n    for item in cart:\n        total += total\n    return total\n";
    assert_eq!(rules(uses_total), NONE);
    // `sum` adds floats in another order than the loop, which can give another result, so a float
    // total stays a loop (fennec#2940).
    let floats = "def f(values: list[float]) -> float:\n    mut total = 0.0\n    for value in values:\n        total += value\n    return total\n";
    assert_eq!(rules(floats), NONE);
}

#[test]
fn a_loop_that_stops_at_the_first_match_is_any() {
    let source = "def f(ps: list[P]) -> bool:\n    mut found = False\n    for p in ps:\n        if p.health <= 0:\n            found = True\n            break\n    return found\n";
    assert_eq!(rules(source), ["manual-builtin"]);
    assert_eq!(
        fixed(source),
        "def f(ps: list[P]) -> bool:\n    mut found = any(p.health <= 0 for p in ps)\n    return found\n"
    );
    let every = "def f(ps: list[P]) -> bool:\n    mut found = False\n    for p in ps:\n        if check(p):\n            found = True\n    return found\n";
    assert_eq!(rules(every), NONE, "without `break` it checks every item, and `any` stops at the first");
    let read = "def f(ps: list[P]) -> bool:\n    mut found = False\n    for p in ps:\n        if found or p.dead:\n            found = True\n            break\n    return found\n";
    assert_eq!(rules(read), NONE, "the loop reads the flag");
}

#[test]
fn a_loop_that_keeps_the_largest_is_max() {
    let source = "def f(xs: list[int]) -> int:\n    mut best = xs[0]\n    for x in xs[1:]:\n        if x > best:\n            best = x\n    return best\n";
    assert_eq!(rules(source), ["manual-builtin"]);
    assert_eq!(fixed(source), "def f(xs: list[int]) -> int:\n    mut best = max(xs)\n    return best\n");
    let smallest = "def f(words: list[str]) -> str:\n    mut first = words[0]\n    for word in words:\n        if first > word:\n            first = word\n    return first\n";
    assert_eq!(
        fixed(smallest),
        "def f(words: list[str]) -> str:\n    mut first = min(words)\n    return first\n"
    );
    let floats = source.replace("list[int]", "list[float]").replace("-> int", "-> float");
    assert_eq!(rules(&floats), NONE, "`max` and `>` order NaN differently");
    let elsewhere = "def f(xs: list[int], ys: list[int]) -> int:\n    mut best = xs[0]\n    for y in ys:\n        if y > best:\n            best = y\n    return best\n";
    assert_eq!(rules(elsewhere), NONE, "it starts from another list");
}

#[test]
fn a_counted_while_is_a_for() {
    let source = "def f(n: int):\n    mut i = 0\n    while i < n:\n        g(i)\n        i += 1\n";
    assert_eq!(rules(source), ["counted-while"]);
    assert_eq!(fixed_tidy(source), "def f(n: int):\n    for i in range(n):\n        g(i)\n");
    for (why, source) in [
        (
            "it skips a step",
            "def f(n: int):\n    mut i = 0\n    while i < n:\n        if i == 2:\n            continue\n        i += 1\n",
        ),
        (
            "it's used after",
            "def f(n: int) -> int:\n    mut i = 0\n    while i < n:\n        i += 1\n    return i\n",
        ),
        (
            "the limit moves",
            "def f(ref n: int):\n    mut i = 0\n    while i < n:\n        n -= 1\n        i += 1\n",
        ),
        (
            "it moves elsewhere too",
            "def f(n: int):\n    mut i = 0\n    while i < n:\n        i += 2\n        i += 1\n",
        ),
    ] {
        assert_eq!(rules(source), NONE, "{why}");
    }
}

#[test]
fn an_index_that_only_indexes_is_an_item() {
    let source = "def f(enemies: list[E]):\n    for i in range(len(enemies)):\n        draw(enemies[i])\n";
    assert_eq!(rules(source), ["range-len"]);
    assert_eq!(fixed(source), "def f(enemies: list[E]):\n    for enemy in enemies:\n        draw(enemy)\n");
    // As it's written now, with the builtin, too.
    let builtin = "def f(enemies: list[E]):\n    for i in range(len(enemies)):\n        draw(enemies[i])\n";
    assert_eq!(rules(builtin), ["range-len"]);
    assert_eq!(fixed(builtin), "def f(enemies: list[E]):\n    for enemy in enemies:\n        draw(enemy)\n");
    for (why, source) in [
        ("it's used for more", "def f(xs: list[int]):\n    for i in range(len(xs)):\n        g(i, xs[i])\n"),
        (
            "it writes the list",
            "def f(ref xs: list[int]):\n    for i in range(len(xs)):\n        xs[i] = xs[i] + 1\n",
        ),
        (
            "a dict's keys aren't its items",
            "def f(xs: dict[int, int]):\n    for i in range(len(xs)):\n        g(xs[i])\n",
        ),
        (
            "the name is taken",
            "def f(points: list[int]):\n    point = 1\n    for i in range(len(points)):\n        g(points[i], point)\n",
        ),
    ] {
        assert_eq!(rules(source), NONE, "{why}");
    }
}

#[test]
fn each_kind_of_name_is_written_its_own_way() {
    assert_eq!(name_rules("def DoThing():\n    pass\n"), ["naming-case"]);
    assert_eq!(name_rules("struct my_point:\n    x: int\n"), ["naming-case"]);
    assert_eq!(name_rules("limit = 3\n"), ["naming-case"]);
    assert_eq!(
        name_rules(
            "LIMIT = 3\n\ndef count_it(start: int) -> int:\n    total_now = start\n    return total_now\n"
        ),
        NONE
    );
    assert_eq!(
        name_rules(
            "struct Point:\n    _secret: int\n\n    def +(self, other: Point) -> Point:\n        return other\n"
        ),
        NONE,
        "a private field and an operator"
    );
}

/// A short name refused says the rule, so whoever wrote it sees why `x` passes and `nm` doesn't. In
/// the first hour's trial (2026-11-30), two agents met `short-name` with no rule to go by.
#[test]
fn a_short_name_refused_says_the_rule() {
    let lints = found("def area(nm: int) -> int:\n    return nm\n").unwrap();
    let said: Vec<_> = lints
        .iter()
        .filter(|lint| lint.rule == "short-name")
        .map(|lint| lint.diagnostic.message.clone())
        .collect();
    // Each name it allows is listed, so a name like `nm` doesn't look as fine as `x` (first-hour
    // trial 2, #8).
    assert_eq!(
        said,
        ["short-name: `nm` is too short to say what it is: a name of one or two letters is one of \
             `i`, `j`, `k`, `n`, `x`, `y`, `z`, `w`, `dt`, `dx`, `dy`, `dz`, `vx`, `vy`, `vz`, `id`, `db`, \
             `tx` and `ch`, or a two-letter word like `to`, so write a word"]
    );
}

#[test]
fn a_short_name_is_flagged_unless_it_says_enough() {
    assert_eq!(name_rules("def area(q: int) -> int:\n    return q\n"), ["short-name"]);
    assert_eq!(
        name_rules("def f(hp: int) -> int:\n    return hp\n")
            .iter()
            .filter(|rule| **rule == "short-name")
            .count(),
        2,
        "and `f`"
    );
    for fine in [
        "def area(x: int, y: int, n: int) -> int:\n    return x + y + n\n",
        "def step(dt: float, at: int) -> float:\n    return dt\n",
        "def nearer(me: int, foe: int) -> bool:\n    return me < foe\n",
        "def read(fs: Fs) -> int:\n    return 1\n",
        "enum Light:\n    On\n    Off\n",
        "def total(items: list[int]) -> int:\n    return sum(item for item in items)\n",
    ] {
        assert_eq!(name_rules(fine), NONE, "{fine}");
    }
    assert_eq!(
        name_rules("from std.json import loads as j\n\ndef read() -> int:\n    return j(\"1\")\n"),
        NONE,
        "kept apart, see below"
    );
}

/// `ch` for a character, as a loop over text names it, is short enough: newcomers wrote it in their
/// first hour (a first-hour pass, 2026-12-03). Another `c` name isn't.
#[test]
fn ch_for_a_character_is_short_enough() {
    let counting = "def letters(text: str) -> int:\n    mut count = 0\n    for ch in text:\n        if ch != \" \":\n            count += 1\n    return count\n";
    assert_eq!(name_rules(counting), NONE);
    assert_eq!(name_rules("def first(cr: str) -> str:\n    return cr\n"), ["short-name"], "`cr` still isn't");
}

/// A change in each coordinate and a speed along it, `dx` to `vz`, are short enough, as `dt` is:
/// game and physics code is full of them (Chris, 2026-12-02). Another `d` or `v` name isn't.
#[test]
fn a_change_and_a_speed_along_each_coordinate_are_short_enough() {
    let moving = "struct Body:\n    vx = 0.0\n    vy = 0.0\n    vz = 0.0\n\ndef step(body: Body, dt: float) -> float:\n    dx = body.vx * dt\n    dy = body.vy * dt\n    dz = body.vz * dt\n    return dx + dy + dz\n";
    assert_eq!(name_rules(moving), NONE, "`vx` to `vz` fields and `dx` to `dz` locals");
    for other in ["dw", "vw", "du", "vt"] {
        assert_eq!(
            name_rules(&format!("def step({other}: float) -> float:\n    return {other}\n")),
            ["short-name"],
            "`{other}` still isn't"
        );
    }
}

#[test]
fn a_fourth_coordinate_is_short_enough_as_x_y_and_z_are() {
    let point = "struct Point:\n    x = 0.0\n    w = 1.0\n\ndef weight(point: Point) -> float:\n    w = point.w\n    return w\n";
    assert_eq!(name_rules(point), NONE, "a `w` field and a `w` local");
    assert_eq!(
        name_rules("def weight(q: float) -> float:\n    return q\n"),
        ["short-name"],
        "another letter still isn't"
    );
}

#[test]
fn a_parameter_saying_only_which_comes_first_is_short_enough() {
    // A parameter that says only which comes first, as in `dot(a, b)`, needs no more of a name.
    assert_eq!(name_rules("def dot(a: int, b: int) -> int:\n    return a * b\n"), NONE);
    assert_eq!(
        name_rules("def mixed(c: int, d: int) -> int:\n    return c - d\n"),
        NONE,
        "`c` and `d` as well"
    );
    assert_eq!(
        name_rules("def total(items: list[int]) -> int:\n    a = len(items)\n    return a\n"),
        ["short-name"],
        "a local isn't a placeholder"
    );
    assert_eq!(name_rules("def area(e: int) -> int:\n    return e\n"), ["short-name"], "nor is any letter");
}

#[test]
fn a_local_named_like_a_builtin_is_flagged() {
    assert_eq!(
        name_rules("def count_them(items: list[int]) -> int:\n    sum = 0\n    return sum\n"),
        ["shadowed-builtin"]
    );
    assert_eq!(name_rules("def count_them(range: int) -> int:\n    return range\n"), ["shadowed-builtin"]);
}

#[test]
fn an_alias_that_changes_nothing_goes() {
    let source = "from std import json as json\n\ndef read() -> str:\n    return json.dumps([1])\n";
    assert_eq!(rules(source), ["needless-alias"]);
    assert_eq!(fixed(source), "from std import json\n\ndef read() -> str:\n    return json.dumps([1])\n");
    let module = "import std.json as json\n\ndef read() -> str:\n    return json.dumps([1])\n";
    assert_eq!(fixed(module), "from std import json\n\ndef read() -> str:\n    return json.dumps([1])\n");
    let twice =
        "from std.math import sqrt, sqrt as root\n\ndef side() -> float:\n    return sqrt(root(2.0))\n";
    assert_eq!(rules(twice), ["needless-alias"]);
}

#[test]
fn the_file_put_beside_each_tests_parses_and_has_lints_of_its_own() {
    let mut sources = Sources::new();
    let base = sources.add("beside.fen", BESIDE);
    let module = parse_at(BESIDE, base).map_err(|problem| problem.message);
    let rules: Vec<&str> = module
        .map(|module| lint(&module, &sources).iter().map(|lint| lint.rule).collect())
        .unwrap_or_default();
    assert!(rules.contains(&"unused-name"), "{rules:?}");
}

/// What the linter finds in the standard library that std truly needs, each with why, matched by
/// its file and the start of its message.
fn std_exceptions() -> Vec<(&'static str, String, &'static str)> {
    let sent = "the checker sends calls here, as for `blake3(chunks)`, so nothing written names it";
    let mut exceptions = vec![
        (
            "math.fen",
            "nothing uses the function `fixed_sum`".to_owned(),
            "the checker sends a sum of floats here",
        ),
        ("fs.fen", "`Fs` is too short".to_owned(), "the capability's public name"),
        ("uuid.fen", "`v4` is too short".to_owned(), "the UUID version's own name, and public"),
        ("uuid.fen", "`v7` is too short".to_owned(), "the UUID version's own name, and public"),
    ];
    for hash in ["blake3", "sha256"] {
        for form in ["", "_digest"] {
            for chunk in ["str", "bytes"] {
                for given in ["chunks", "list"] {
                    let message = format!("nothing uses the function `{hash}{form}_of_{chunk}_{given}`");
                    exceptions.push(("crypto.fen", message, sent));
                }
            }
        }
    }
    // A workaround, not a need: a std module is one file, so a long one can't be split yet (#2241).
    for file in [
        "collections.fen",
        "concurrent.fen",
        "json.fen",
        "math.fen",
        "net.fen",
        "pack.fen",
        "postgres.fen",
        "serialize.fen",
        "sized.fen",
        "toml.fen",
    ] {
        exceptions.push((
            file,
            "this file is ".to_owned(),
            "a std module is one file, so it can't be split yet",
        ));
    }
    exceptions
}

/// What the linter finds in std that's left to fix, by file and message: the list only shrinks.
const STD_FINDINGS: &str = "tests/std_findings.txt";

/// The standard library, linted as a kit of its own is: each of its files, but the intrinsics a
/// program can't write, as a file of the kit. What it truly needs is excepted with why, and
/// what's left to fix is in `std_findings.txt`, which only shrinks: with `FENNEC_PIN_OUTPUTS` set,
/// it's written as it is now, which its diff then has to show only shrinking.
#[test]
fn the_standard_library_is_linted_as_a_kit_is() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../syntax/src/stdlib");
    let mut paths: Vec<_> = std::fs::read_dir(&folder)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "fen"))
        .filter(|path| path.file_stem().is_some_and(|stem| stem != "intrinsics"))
        .collect();
    paths.sort();
    let mut sources = Sources::new();
    let mut module = Module::default();
    for path in &paths {
        let text = std::fs::read_to_string(path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let base = sources.add(name.clone(), text.clone());
        let parsed = parse_at(&text, base).unwrap_or_else(|problem| panic!("{name}: {}", problem.message));
        module.items.extend(parsed.items);
    }
    module.files = sources.spans();
    // Hints, as same-typed arguments are, never fail a kit's lint, so the list leaves them out.
    let mut lints: Vec<Lint> =
        lint(&module, &sources).into_iter().filter(|found| found.severity == Severity::Error).collect();
    lints.extend(fennec_lint::typed_lints(&module, &sources, true));
    let exceptions = std_exceptions();
    let mut excepted = vec![0; exceptions.len()];
    let mut found: Vec<String> = Vec::new();
    for found_lint in &lints {
        let file = sources.locate(found_lint.diagnostic.span).map_or("?", |(path, ..)| path);
        // A lint's message starts with its rule's name, which the list says once, in brackets.
        let message = &found_lint.diagnostic.message;
        let message = message.strip_prefix(&format!("{}: ", found_lint.rule)).unwrap_or(message);
        match exceptions
            .iter()
            .position(|(in_file, starts, _)| file == *in_file && message.starts_with(starts.as_str()))
        {
            Some(at) => excepted[at] += 1,
            None => found.push(format!("{file}: [{}] {message}", found_lint.rule)),
        }
    }
    let unused: Vec<&str> = exceptions
        .iter()
        .zip(&excepted)
        .filter(|(_, count)| **count == 0)
        .map(|((_, starts, _), _)| starts.as_str())
        .collect();
    assert!(unused.is_empty(), "these exceptions match nothing now, so take them out: {unused:?}");
    found.sort();
    let list = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(STD_FINDINGS);
    let mut held = held_to(&found, &std::fs::read_to_string(&list).unwrap());
    if std::env::var_os("FENNEC_PIN_OUTPUTS").is_some() {
        let mut text = String::from(
            "# What the linter finds in the standard library, linted as a kit is, by file and message,\n\
             # held by crates/lint/tests/lints.rs: fix one and it leaves this list, which only shrinks.\n\
             # A function's length and how deep code goes may only fall. Written with FENNEC_PIN_OUTPUTS=1.\n",
        );
        for line in &held.pinned {
            text.push_str(line);
            text.push('\n');
        }
        std::fs::write(&list, &text).unwrap();
        held = held_to(&found, &text);
    }
    let Held { new, fixed, grew, .. } = held;
    assert!(
        new.is_empty(),
        "{} new in std, which a kit's lint would find: fix each\n{}",
        new.len(),
        new.join("\n")
    );
    assert!(
        grew.is_empty(),
        "{} grew past what {STD_FINDINGS} holds them to\n{}",
        grew.len(),
        grew.join("\n")
    );
    assert!(fixed.is_empty(), "{} fixed, so take them off {STD_FINDINGS}\n{}", fixed.len(), fixed.join("\n"));
}

/// The rules whose message says how far past its limit something is, as `long-function`'s
/// "`step` is 120 lines": the list holds each by its message with that number taken out, and the
/// number may only fall, so a function that grows can't be pinned again unnoticed.
const MEASURED: [&str; 2] = ["long-function", "deep-nesting"];

/// Stands for a measured finding's number in what it's matched by.
const MEASURE: &str = "#N#";

/// A line of the list as it's matched, and its number if its rule is one of `MEASURED`: the first
/// number after " is " in its message, as the 120 in "`step` is 120 lines".
fn keyed(line: &str) -> (String, Option<u64>) {
    if !MEASURED.iter().any(|rule| line.contains(&format!("[{rule}] "))) {
        return (line.to_owned(), None);
    }
    let Some((before, after)) = line.split_once(" is ") else { return (line.to_owned(), None) };
    let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
    let (Ok(measure), Some(rest)) = (digits.parse::<u64>(), after.get(digits.len()..)) else {
        return (line.to_owned(), None);
    };
    (format!("{before} is {MEASURE}{rest}"), Some(measure))
}

/// What the found lines make of the list's: what's new, what was fixed, what grew past its
/// listed number, and the list as it's pinned, where one that grew keeps the number it had.
struct Held {
    new: Vec<String>,
    fixed: Vec<String>,
    grew: Vec<String>,
    pinned: Vec<String>,
}

fn held_to(found: &[String], listed: &str) -> Held {
    let listed: Vec<(String, Option<u64>)> =
        listed.lines().filter(|line| !line.is_empty() && !line.starts_with('#')).map(keyed).collect();
    let found: Vec<(String, Option<u64>)> = found.iter().map(|line| keyed(line)).collect();
    // How many more times each is found than listed: more is new, fewer was fixed.
    let mut more: std::collections::BTreeMap<&str, i64> = std::collections::BTreeMap::new();
    for (key, _) in &found {
        *more.entry(key.as_str()).or_default() += 1;
    }
    for (key, _) in &listed {
        *more.entry(key.as_str()).or_default() -= 1;
    }
    let shown = |key: &str, measure: Option<u64>| {
        measure.map_or_else(|| key.to_owned(), |measure| key.replacen(MEASURE, &measure.to_string(), 1))
    };
    let was: std::collections::BTreeMap<&str, u64> =
        listed.iter().filter_map(|(key, measure)| Some((key.as_str(), (*measure)?))).collect();
    let now: std::collections::BTreeMap<&str, u64> =
        found.iter().filter_map(|(key, measure)| Some((key.as_str(), (*measure)?))).collect();
    let mut held = Held { new: Vec::new(), fixed: Vec::new(), grew: Vec::new(), pinned: Vec::new() };
    for (key, count) in &more {
        if *count > 0 {
            held.new.push(shown(key, now.get(key).copied()));
        } else if *count < 0 {
            held.fixed.push(shown(key, was.get(key).copied()));
        }
    }
    for (key, measure) in &found {
        let kept = match (measure, was.get(key.as_str())) {
            (Some(now), Some(then)) if now > then => {
                held.grew.push(format!("{} (listed at {then})", shown(key, Some(*now))));
                Some(*then)
            }
            _ => *measure,
        };
        held.pinned.push(shown(key, kept));
    }
    held
}

/// A mistake is found, and fixed, wherever a statement can be: in a `match`'s case, what an
/// `except` or an `else` gives instead, and a cleanup, as in a function's body.
#[test]
fn a_block_in_a_line_is_linted_like_any_other() {
    let mistakes = [
        ("mut total = 3\ng(total)", "needless-mut"),
        ("g(1)\npass", "needless-pass"),
        ("unread = 3\ng(1)", "unused-name"),
        ("return\ng(1)", "unreachable"),
        ("if a: g(1)\nelse: g(1)", "identical-branches"),
        ("if a: g(1)\nelif a: g(2)", "duplicate-condition"),
        ("mut at = 0\nwhile at < 9:\n    g(at)\n    at += 1", "counted-while"),
        ("mut total = 0\nfor item in items: total += item\ng(total)", "manual-builtin"),
        ("for at, item in enumerate(items): g(item)", "needless-enumerate"),
    ];
    let places = [
        ("", "    "),
        ("    match a:\n        case True:\n", "            "),
        ("    kept = match a:\n        case True:\n", "            "),
        ("    kept = read() except why:\n", "        "),
        ("    kept = seen else:\n", "        "),
        ("    lend a except:\n", "        "),
    ];
    for (mistake, rule) in mistakes {
        for (before, indent) in places {
            let lines = format!("{indent}{}\n", mistake.replace('\n', &format!("\n{indent}")));
            let source =
                format!("def f(a: bool, items: list[int], seen: int?):\n{before}{lines}{indent}g(kept)\n");
            assert_eq!(rules(&source), [rule], "{source}");
            assert!(!fixed(&source).starts_with("this doesn't parse"), "{source}");
        }
    }
}

/// `break` in `receive() else break` is no deeper than its line, but an `if` in a case is.
#[test]
fn a_block_in_a_line_is_as_deep_as_its_line() {
    let inside = |line: &str| {
        let mut source = "def f(a: bool):\n".to_owned();
        for level in 1..=4 {
            source += &"    ".repeat(level);
            source += "if a:\n";
        }
        source + &format!("{}{line}\n", "    ".repeat(5))
    };
    assert_eq!(rules(&inside("g(receive() else 3)")), NONE);
    assert_eq!(rules(&inside("item = receive() else break")), NONE);
    let deeper = "match a:\n                        case True:\n                            if a: g(1)";
    assert_eq!(rules(&inside(deeper)), ["deep-nesting"]);
}
