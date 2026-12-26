//! Errors as values: `fail` needs an error, and the result of something that can fail has to
//! be dealt with by `?`, `else` or `match` before it's used.

use crate::{helps, problems};

/// A program with the fixes of its problems made, the way `fennec fix` makes them.
fn fixed(source: &str) -> String {
    let Ok(module) = fennec_syntax::parse(source) else { return source.to_owned() };
    let diagnostics = fennec_check::check(&module).err().unwrap_or_default();
    fennec_syntax::apply_fixes(source, 0, &diagnostics).unwrap_or_else(|| source.to_owned())
}

/// The same, with the fixes worked out from the program's text too, as one that dots a case is.
fn fixed_from_text(source: &str) -> String {
    let mut sources = fennec_syntax::Sources::new();
    let base = sources.add("program.fen", source);
    let Ok(mut module) = fennec_syntax::parse_at(source, base) else { return source.to_owned() };
    module.files = sources.spans();
    let diagnostics = fennec_check::check(&module).err().unwrap_or_default();
    let diagnostics = fennec_check::with_fixes(diagnostics, &module, &sources);
    fennec_syntax::apply_fixes(source, base, &diagnostics).unwrap_or_else(|| source.to_owned())
}

const RISKY: &str = "
error Oops:
    why: str

struct Player:
    name: str

def risky(n: int):
    if n > 1:
        fail Oops('big')
    n

def player(name: str):
    if name == '':
        fail Oops('empty')
    Player(name=name)

def names():
    if False:
        fail Oops('never')
    ['a']
";

fn with_risky(body: &str) -> Vec<String> {
    crate::in_main_after(RISKY, body)
}

#[test]
fn fail_needs_an_error() {
    let program = "
        error Oops:
            why: str

        struct NotAnError:
            why: str

        def f(n: int):
            if n == 1:
                fail Oops('x')
            if n == 2:
                fail NotAnError('x')
            if n == 3:
                fail 'text'
            fail mystery
    ";
    assert_eq!(
        problems(program),
        [
            "`fail` needs an error, but this is a NotAnError @ NotAnError('x')".replace('\'', "\"").as_str(),
            "`fail` needs an error, but this is a str @ 'text'".replace('\'', "\"").as_str(),
            "`mystery` doesn't exist @ mystery",
        ]
    );
    assert_eq!(helps("def f():\n    fail 1\n"), ["declare error types with `error`, like `error NotFound:`"]);
}

/// A struct or an enum of the program's own that's failed with is told to be declared as an `error`.
/// It was told to give `fail` what the function `fails` with, which it had.
#[test]
fn a_struct_failed_with_is_told_to_be_an_error() {
    let bad = "a failure is an `error`: write `error Bad:`, not `struct Bad:`";
    let go = "def go(n: int) -> int fails Bad:\n    if n > 2: fail Bad(why=\"x\")\n    return n\n";
    assert_eq!(helps(&format!("struct Bad:\n    why: str\n\n{go}")), [bad, bad]);
    let go = "def go(n: int) -> int:\n    if n > 2: fail Color.Red\n    return n\n";
    assert_eq!(
        helps(&format!("enum Color:\n    Red\n    Blue\n\n{go}")),
        ["a failure is an `error`: write `error Color:`, not `enum Color:`"]
    );
    let go = "error Late:\n    by: int\n\ndef go(n: int) -> int fails Late:\n    if n > 2: fail Bad(why=\"x\")\n    return n\n";
    assert_eq!(
        helps(&format!("struct Bad:\n    why: str\n\n{go}")),
        ["give it what the function `fails` with, as `fail Late(...)`"]
    );
}

/// `Bad` is a case of an error in the standard library too, which `fail .Bad(why)` was taken to mean.
#[test]
fn an_error_is_failed_with_without_a_dot() {
    let program = "error Bad:\n    why: str\n\nerror Load:\n    Bad(at: int)\n\ndef f(n: int) fails Bad:\n    if n == 1: fail .Bad(why=\"x\")\n    fail .Bad\n\ndef g() fails Load:\n    fail .Bad(at=1)\n";
    assert_eq!(
        problems(program),
        ["`Bad` is an error, not a case of one @ .Bad", "`Bad` is an error, not a case of one @ .Bad"]
    );
    assert_eq!(helps(program), ["take out the dot: `fail Bad`", "take out the dot: `fail Bad`"]);
}

#[test]
fn results_are_dealt_with_before_use() {
    let program = "
        stdout.print(risky(1) + 1, 1 + risky(1), risky(1) < 2, -risky(1))
        stdout.print(player('a').name, player('a').name.upper(), names()[0])
        for name in names():
            pass
    ";
    assert_eq!(
        with_risky(program),
        [
            "this is the result of something that can fail @ risky(1)",
            "this is the result of something that can fail @ risky(1)",
            "this is the result of something that can fail @ risky(1)",
            "this is the result of something that can fail @ risky(1)",
            "this is the result of something that can fail @ player('a').name".replace('\'', "\"").as_str(),
            "this is the result of something that can fail @ player('a').name".replace('\'', "\"").as_str(),
            "this is the result of something that can fail @ names()[0]",
            "this is the result of something that can fail @ names()",
        ]
    );
}

#[test]
fn question_mark_and_else_get_the_value_out() {
    let program = "
        def total(n: int):
            a = risky(n)? + 1
            risky_value = risky(n) except Oops(): 0
            b = risky_value + 1
            c = (player('x')?).name.upper()
            d = risky(n) except oops:
                len(oops.why)
            e = risky(n).expect('small') + 1
            a + b + d + e
    ";
    assert_eq!(problems(&format!("{RISKY}\n{}", crate::dedent(program))), Vec::<String>::new());
}

/// A `match` over the failure `else as` names handles each of an error's cases, or has `case _`,
/// as any `match` over an enum does.
#[test]
fn a_match_over_a_failure_handles_each_case() {
    let one = "error Bad:\n    Empty\n    Long(size: int)\n\n\
        def load(n: int) -> int fails Bad:\n    if n == 1: fail .Empty\n    return n\n\n\
        def f(n: int) -> int:\n    return load(n) except why:\n        case .Empty: 1\n";
    assert_eq!(problems(one), ["this `except` doesn't handle `Bad.Long` @ why"]);
    let all = format!("{one}        case .Long(size): size\n");
    assert_eq!(problems(&all), Vec::<String>::new());
    let caught = format!("{one}        case _: len(str(why))\n");
    assert_eq!(problems(&caught), Vec::<String>::new());
}

/// `except` handles a failure as `else as` does, in its three forms: any failure named, `case`
/// arms under the name, and one case on the line. One case covers only a call that fails in no
/// other way, so one that leaves a case out is refused, as a `match` that does is.
#[test]
fn except_handles_a_failure_in_three_forms() {
    let declared = "error Bad:\n    Empty\n    Long(size: int)\n\n\
        def load(n: int) -> int fails Bad:\n    if n == 1: fail .Empty\n    return n\n\n\
        def only(n: int) -> int fails InvalidValue:\n    if n == 1: fail InvalidValue(reason='one')\n    return n\n\n\
        def act(n: int) fails InvalidValue:\n    if n == 1: fail InvalidValue(reason='one')\n\n";
    let fine = "def named(n: int) -> int:\n    x = load(n) except why:\n        return len(why.notes())\n    return x\n\n\
        def arms(n: int) -> int fails Bad:\n    x = load(n) except why:\n        case .Long(size):\n            size\n        case _:\n            fail why\n    return x\n\n\
        def one(n: int) -> int:\n    x = only(n) except InvalidValue(): 8080\n    y = only(n) except InvalidValue(): return 0\n    return x + y\n\n\
        def bare(n: int) -> str:\n    act(n) except why:\n        return why.message()\n    return \"\"\n";
    assert_eq!(problems(&format!("{declared}{fine}")), Vec::<String>::new());
    let one_of_two = "def f(n: int) -> int:\n    x = load(n) except .Empty: 0\n    return x\n";
    assert_eq!(
        problems(&format!("{declared}{one_of_two}")),
        ["this `except` doesn't handle `Bad.Long` @ except"]
    );
}

/// Leaving an `except why:` block without using `why`, on a call that fails with one error with no
/// cases, is shown the form that leaves without it: the error named on the line, which checks.
/// Before, the help said only to use it, and a newcomer put a parse error in a 404's body.
#[test]
fn leaving_without_the_failure_names_it_on_the_line() {
    let declared = "error NotFound:\n    why: str\n\n\
        def find(n: int) -> int fails NotFound:\n    if n == 1: fail NotFound(why=\"one\")\n    return n\n\n";
    let program =
        |handled: &str| format!("{declared}def f(n: int) -> str:\n    {handled}\n    return f\"{{x}}\"\n");
    assert_eq!(
        helps(&program("x = find(n) except why:\n        return \"not found\"")),
        [
            "pass it on with `fail why`, or show it with what the function was given; or, to leave without it, name it on the line: `except NotFound(): return ...`"
        ]
    );
    assert_eq!(
        problems(&program("x = find(n) except NotFound(): return \"not found\"")),
        Vec::<String>::new()
    );
}

/// What `except` names goes somewhere on every way out: read into an argument, an f-string, a
/// field read or `fail why`. Looking at it with `match` or `is`, or throwing it away with `_ =`,
/// drops it. A `case _:` under it uses it too, and nothing else may drop every failure.
#[test]
fn except_drops_no_failure_without_a_word() {
    let declared = "error Bad:\n    Empty\n    Long(size: int)\n\n\
        error Other:\n    why: str\n\n\
        def load(n: int) -> int fails Bad:\n    if n == 1: fail .Empty\n    return n\n\n\
        def plain(n: int) -> int:\n    return n\n\n\
        def maybe(n: int) -> int?:\n    return None\n\n";
    let body = |handled: &str| -> Vec<String> {
        let program = format!("{declared}def f(n: int) -> int fails Other:\n    {handled}\n    return 0\n");
        problems(&program)
            .into_iter()
            .map(|problem| problem.split(" @ ").next().unwrap_or_default().to_owned())
            .collect()
    };
    let dropped = "`why` isn't used on this way out, so it drops the failure";
    assert_eq!(body("x = load(n) except why:\n        return 0"), [dropped]);
    assert_eq!(body("x = load(n) except why:\n        _ = why\n        return 0"), [dropped]);
    let as_text = "x = load(n) except why:\n        _ = str(why)\n        return 0";
    assert_eq!(body(as_text), [dropped]);
    assert_eq!(
        body(
            "x = load(n) except why:\n        if n > 1:\n            return 0\n        return len(why.notes())"
        ),
        [dropped]
    );
    // A `match` over it is the arms under `except`, written another way.
    let matched =
        body("x = load(n) except why:\n        match why:\n            case _:\n                return 0");
    assert!(matched.contains(&"`match why:` goes away under `except`".to_owned()), "{matched:?}");
    let given = "x = load(n) except why:\n        said = match why:\n            case .Empty: 0\n            case .Long(size): size\n        return said";
    assert_eq!(body(given), [dropped]);
    let program = format!("{declared}def f(n: int) -> int fails Other:\n    {given}\n    return x\n");
    assert_eq!(
        helps(&program),
        [
            "a `match` on it doesn't count as using it: write its `case`s right under `except why:`, with what each does"
        ]
    );
    for used in [
        "x = load(n) except why:\n        return len(why.notes())",
        "x = load(n) except why:\n        fail Other(why=f\"{why}\")",
        // What a call was given went somewhere, whatever becomes of what it gives back.
        "x = load(n) except why:\n        _ = plain(len(why.notes()))\n        return 0",
        "x = load(n) except why:\n        fail Other(why=\"lost\")",
        "x = load(n) except why:\n        case .Empty:\n            0\n        case .Long(size):\n            size",
        "x = load(n) except why:\n        case .Empty:\n            0\n        case _:\n            fail Other(why=f\"{why}\")",
    ] {
        assert_eq!(body(used), Vec::<String>::new(), "{used}");
    }
    assert_eq!(
        body(
            "x = load(n) except why:\n        case .Empty:\n            0\n        case _:\n            return 1"
        ),
        ["`case _:` takes every other failure, so it uses `why`"]
    );
    assert_eq!(
        body(
            "x = load(n) except why:\n        case .Empty:\n            0\n        case other:\n            return 1"
        ),
        ["`case other:` names the failure again, which `why` already names"]
    );
    assert_eq!(body("x = load(n) except _: 0"), ["`except _` drops every failure"]);
    assert_eq!(
        body("x = load(n) except Bad(): 0"),
        ["`Bad()` takes every case of `Bad`, which drops them all"]
    );
    assert_eq!(
        body("x = plain(n) except why:\n        return len(why.notes())"),
        ["this can't fail, so `except` has nothing to handle"]
    );
    let optional = helps(&format!(
        "{declared}def f(n: int) -> int:\n    x = maybe(n) except why:\n        return 1\n    return 0\n"
    ));
    assert!(optional.iter().any(|help| help.contains("takes `else`")), "{optional:?}");
    // What can't fail is told only that, and what can, but isn't a call, where `except` goes.
    assert_eq!(
        body("x = n except why:\n        return len(why.notes())"),
        ["this can't fail, so `except` has nothing to handle"]
    );
    assert!(
        body("x = (load(n) if n > 0 else load(1)) except why:\n        return len(why.notes())")
            .contains(&"`except` goes right after the call it handles".to_owned())
    );
}

/// An `except _:` inside another's block is told what the outer one is, never about the name nobody
/// wrote that holds its failure.
#[test]
fn an_except_of_everything_inside_another_is_told_the_same() {
    let program = "def main(stdout: Stdout):\n    x = int.parse(\"a\") except _:\n        \
        y = int.parse(\"b\") except _:\n            return\n        y\n    stdout.print(x)\n";
    let found = problems(program);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.iter().all(|one| one.starts_with("`except _` drops every failure @ ")), "{found:?}");
}

/// A function that can fail says so in its signature, with `fails`, and `fennec fix` writes
/// it: with its return type, with nothing given back, and with several errors. `main` doesn't,
/// since nothing calls it.
#[test]
fn a_function_that_can_fail_says_fails() {
    let program = "error TooBig:\n    limit: int\n\nerror Empty:\n    pass\n\n\
        def word(n: int) -> str:\n    if n > 2: fail TooBig(limit=2)\n    return \"w\"\n\n\
        def check(n: int):\n    if n > 2: fail TooBig(limit=2)\n\n\
        def both(n: int) -> int:\n    if n == 0: fail Empty()\n    _ = word(n)?\n    return n\n\n\
        def main(stdout: Stdout):\n    stdout.print(word(1)?)\n";
    assert_eq!(
        crate::problems_as_written(program),
        [
            "`word` can fail with TooBig, so its signature says `fails TooBig` @ def word(n: int) -> str",
            "`check` can fail with TooBig, so its signature says `fails TooBig` @ def check(n: int)",
            "`both` can fail with Empty | TooBig, so its signature says `fails Empty | TooBig` @ def both(n: int) -> int",
        ]
    );
    let module = fennec_syntax::parse(program).unwrap();
    let diagnostics = fennec_check::check(&module).err().unwrap_or_default();
    let fixed = fennec_syntax::apply_fixes(program, 0, &diagnostics).unwrap();
    for written in ["-> str fails TooBig:", "def check(n: int) fails TooBig:", "-> int fails Empty | TooBig:"]
    {
        assert!(fixed.contains(written), "{fixed}");
    }
    assert_eq!(crate::problems_as_written(&fixed), Vec::<String>::new());
}

/// Every `error` type carries notes, as Python's exceptions do: `notes()` reads them and
/// `add_note(text)` adds one, which changes the error, so it needs a mut name. Other types have
/// neither.
#[test]
fn an_error_carries_notes() {
    let found = |body: &str| crate::in_main_after(RISKY, body);
    let empty: [&str; 0] = [];
    assert_eq!(
        found(
            "_ = risky(5) except failure:\n    mut noted = failure\n    noted.add_note('while loading')\n    texts: list[str] = noted.notes()\n    _ = texts\n    0\n"
        ),
        empty
    );
    assert_eq!(
        found("_ = risky(5) except failure:\n    failure.add_note('x')\n    0\n"),
        ["`failure` isn't mut @ failure"]
    );
    assert_eq!(
        found("_ = risky(5) except failure:\n    mut noted = failure\n    noted.add_note(3)\n    0\n"),
        ["`add_note` takes the note's text, a str, but this is an int @ 3"]
    );
    assert_eq!(found("p = player('a')?\n_ = p.notes()\n").len(), 1);
}

/// Every error has words, `message()`, and `with_note(text)`, a copy carrying one more note, as a
/// failure that's one of several does. Its words come only from `def message(self) -> str`: a
/// `def str` on an error is refused, as is a `def message` of another shape, and `.message` on an
/// error with no field of that name is refused with a fix that calls it.
#[test]
fn every_error_has_words() {
    let found = |body: &str| crate::in_main_after(RISKY, body);
    let empty: [&str; 0] = [];
    assert_eq!(
        found(
            "_ = risky(5) except failure:\n    words: str = failure.message()\n    noted = failure.with_note('while loading')\n    texts: list[str] = noted.notes()\n    _ = words\n    _ = texts\n    0\n"
        ),
        empty
    );
    let several = "error Gone:\n    name: str\n\ndef either(n: int) -> int fails Oops | Gone:\n    if n > 1:\n        fail Oops('big')\n    fail Gone('x')\n";
    let both = format!("{RISKY}\n{several}");
    assert_eq!(
        crate::in_main_after(
            &both,
            "_ = either(5) except failure:\n    words: str = failure.message()\n    _ = words\n    _ = failure.with_note('again')\n    0\n"
        ),
        empty
    );
    assert_eq!(
        found(
            "_ = risky(5) except failure:\n    noted = failure.with_note(3)\n    texts: list[str] = noted.notes()\n    _ = texts\n    0\n"
        ),
        ["`with_note` takes the note's text, a str, but this is an int @ 3"]
    );
    // A bound asking for `message()` or `notes()` is met by every failure: one that writes no
    // `def message`, and several at once (#2343).
    let bounded = format!(
        "{both}\ninterface Spoken:\n    def message(self) -> str\n\ninterface Noted:\n    def notes(self) -> list[str]\n\n\
         def said[T: Spoken](value: T) -> str:\n    return value.message()\n\n\
         def noted[T: Noted](value: T) -> list[str]:\n    return value.notes()\n"
    );
    assert_eq!(
        crate::in_main_after(
            &bounded,
            "_ = risky(5) except failure:\n    words = said(failure)\n    texts = noted(failure)\n    _ = words\n    _ = texts\n    0\n_ = either(5) except failure:\n    words = said(failure)\n    _ = words\n    0\n_ = said(Gone('y'))\n"
        ),
        empty
    );
    let written = "_ = risky(5) except failure:\n    words: str = failure.message\n    _ = words\n    0\n";
    assert_eq!(found(written), ["`Oops` has no field `message`: its words are a method @ failure.message"]);
    let in_main = "error Oops:\n    why: str\n\ndef risky(n: int) -> int fails Oops:\n    if n > 1:\n        fail Oops(\"big\")\n    return n\n\ndef main(stdout: Stdout):\n    _ = risky(5) except failure:\n        stdout.print(failure.message)\n        0\n";
    assert!(fixed(in_main).contains("stdout.print(failure.message())"), "{}", fixed(in_main));
    let with_str =
        "error Late:\n    hours: int\n\n    def str(self, ref out: StrWriter):\n        out.write('late')\n";
    assert_eq!(
        problems(with_str),
        [
            "`Late` is an error, so its words come from `def message`, not `def str` @ def str(self, ref out: StrWriter)"
        ]
    );
    let taking =
        "error Late:\n    hours: int\n\n    def message(self, long: bool) -> str:\n        return 'late'\n";
    assert_eq!(
        problems(taking),
        [
            "`Late`'s `def message` takes only `self` and gives back its words @ def message(self, long: bool) -> str"
        ]
    );
    let own = "error Late:\n    hours: int\n\n    def message(self) -> str:\n        return f'{self.hours} hours late'\n";
    assert_eq!(problems(own), empty);
}

/// Inside `except why:`, a new failure carries `why`'s words, so raising one uses `why`: a call to
/// a type, a helper's result, `New(...).with_note(...)`, each side of a condition. One made
/// already, held in a name, doesn't, so raising an unrelated one with `why` unused is refused, as a
/// `return` there is (`Expr::made_already`).
#[test]
fn only_a_new_failure_raised_in_except_uses_the_one_handled() {
    let empty: [&str; 0] = [];
    let raising = |body: &str| {
        problems(&format!(
            "error Oops:\n    why: str\n\ndef risky(n: int) -> int fails Oops:\n    if n > 1:\n        fail Oops('big')\n    return n\n\n\
             def made(why: str) -> Oops:\n    return Oops(why)\n\n\
             def again(kept: Oops, first: bool) -> int fails Oops:\n    got = risky(5) except failure:\n{body}\n    return got\n"
        ))
    };
    for new in [
        "        fail Oops('new')",
        "        fail made('a helper')",
        "        fail Oops('new').with_note('while loading')",
        "        fail Oops('one') if first else Oops('two')",
        "        fail failure.with_note('passing up')",
        "        fail failure",
        "        fail failure if failure.why == 'big' else kept",
        "        fail kept if failure.why == 'big' else failure",
    ] {
        assert_eq!(raising(new), empty, "{new}");
    }
    assert_eq!(
        raising("        fail kept"),
        ["`failure` isn't used on this way out, so it drops the failure @ fail kept"]
    );
    assert_eq!(
        raising("        fail Oops('one') if first else kept"),
        [
            "`failure` isn't used on this way out, so it drops the failure @ fail Oops(\"one\") if first else kept"
        ]
    );
}

#[test]
fn ignored_results_are_mistakes() {
    let program = "
        risky(3)
        if True:
            risky(3)
        for n in [1]:
            risky(n)
        _ = risky(3)
        _ = risky(3)?
        stdout.print('done')
    ";
    assert_eq!(
        with_risky(program),
        [
            "this can fail, but nothing handles it @ risky(3)",
            "this can fail, but nothing handles it @ risky(3)",
            "this can fail, but nothing handles it @ risky(n)",
            "`_ =` would drop this failure @ risky(3)",
        ]
    );
    let help = helps(&format!("{RISKY}\ndef f():\n    risky(3)\n    1\n"));
    // In the forms of 2026-11-11: `except` handles a failure, and `?` passes it up.
    assert_eq!(
        help,
        [
            "`risky` can fail with `Oops`: pass it up with `?` from a function that says `fails Oops`, handle it with `except why:` and a block that uses `why`, or give a value in its place with `except`"
        ]
    );
}

/// What can fail beside values it doesn't mix with, or where a number or a bool goes, is said as
/// a failure to handle: no conversion makes it the value it would be.
#[test]
fn what_can_fail_among_other_values_is_a_failure_to_handle() {
    let program = "
        mut items = [1]
        stdout.print([1, risky(3)])
        items[risky(3)] = 1
        stdout.print(items[0:risky(3)])
        if risky(3) and True: pass
        stdout.print(max(risky(3), 1), [1].get(0) else risky(3), risky(3) if True else 'a')
        for ref item in items: item = risky(3)
        stdout.print(risky(3) in [1])
        items += [risky(3)]
    ";
    let said = with_risky(program);
    assert!(
        said.iter().all(|problem| problem.starts_with("this ") && problem.contains("can fail")),
        "{said:#?}"
    );
    assert_eq!(said.len(), 10, "{said:#?}");
}

#[test]
fn a_function_passes_a_failure_up_only_with_a_question_mark() {
    let program = "
        def passthrough(n: int) -> int fails Oops:
            return risky(n)

        def early(n: int) -> int fails Oops:
            if n > 0:
                return risky(n)
            return risky(n)?
    ";
    let program = format!("{}\n{}", crate::dedent(RISKY), crate::dedent(program));
    assert_eq!(
        problems(&program),
        [
            "this can fail, and a failure passes up only with `?` @ risky(n)",
            "this can fail, and a failure passes up only with `?` @ risky(n)"
        ]
    );
    let module = fennec_syntax::parse(&program).unwrap();
    let diagnostics = fennec_check::check(&module).err().unwrap_or_default();
    let fixed = fennec_syntax::apply_fixes(&program, 0, &diagnostics).unwrap();
    assert_eq!(fixed.matches("risky(n)?").count(), 3, "{fixed}");
}

/// A last line that passes a failure up with no `?`, as `jobs.send(1)`, is said once, with the
/// `fails` the signature needs where it says none. It isn't also said to give back "a result of
/// nothing" whose return type has to be written, with a help repeating the `fails` the signature
/// has: it's read with the `?` it's told to have. A last line in the `with` block a function
/// ends with is the function's last, and is said the same, where it was said only as that.
#[test]
fn a_last_line_missing_its_question_mark_is_said_once() {
    let unsaid = "
        from std.concurrent import Sender

        def send_one(jobs: Sender[int]):
            jobs.send(1)
    ";
    assert_eq!(
        crate::problems_as_written(unsaid),
        [
            "`send_one` can fail with Closed, so its signature says `fails Closed` @ def send_one(jobs: Sender[int])",
            "this can fail, and a failure passes up only with `?` @ jobs.send(1)",
        ]
    );
    let in_a_with = crate::dedent(
        "
        from std.concurrent import Closed, Crashed, Inbox

        def work(inbox: Inbox[int]):
            for job in inbox:
                pass

        def main() fails Crashed | Closed:
            with launch((inbox) => work(inbox))? as jobs:
                jobs.send(1)
        ",
    );
    assert_eq!(
        crate::problems_as_written(&in_a_with),
        ["this can fail, and a failure passes up only with `?` @ jobs.send(1)"]
    );
    let module = fennec_syntax::parse(&in_a_with).unwrap();
    let diagnostics = fennec_check::check(&module).err().unwrap_or_default();
    let fixed = fennec_syntax::apply_fixes(&in_a_with, 0, &diagnostics).unwrap();
    assert!(fixed.contains("jobs.send(1)?"), "{fixed}");
    assert_eq!(crate::problems_as_written(&fixed), Vec::<String>::new());
}

/// What can fail, given where a plain value goes, is said with where it goes. An `except` on the
/// call it's given to handles only that call's own failure, which the help says: before, the
/// headline said only "this is the result of something that can fail".
#[test]
fn passing_a_result_where_a_value_is_wanted_is_a_mistake() {
    let program = "
        def double(n: int):
            n * 2

        def main(stdout: Stdout):
            _ = double(risky(1))
            stdout.print(risky(1))
            total = risky(double(risky(2))) except why:
                stdout.print(f\"{why}\")
                0
            stdout.print(total)
    ";
    let program = format!("{RISKY}\n{}", crate::dedent(program));
    assert_eq!(
        problems(&program),
        [
            "`n` should be an int, but this can fail, and nothing handles that here @ risky(1)",
            "`n` should be an int, but this can fail, and nothing handles that here @ risky(2)",
        ]
    );
    assert_eq!(
        helps(&program),
        ["write `?` after it to pass the failure up, from a function that says `fails`, or give it a line of its own with `except`: an `except` after the call it's given to handles only that call's own failure";
            2]
    );
}

/// Building a value with `where` rules can't fail: one that breaks a rule stops the program, as a
/// bug, so `?` and `except` after it are refused, the latter saying why.
#[test]
fn building_a_value_with_where_rules_cant_fail() {
    let program = |body: &str| {
        problems(&format!(
            "struct Score:\n    value: int where value >= 0\n\ndef main(stdout: Stdout):\n    n = 5\n{body}"
        ))
    };
    let empty: [&str; 0] = [];
    assert_eq!(program("    stdout.print(Score(value=5).value, Score(value=n).value)\n"), empty);
    assert_eq!(
        program(
            "    score = Score(value=n) except why:\n        stdout.print(why)\n        return\n    stdout.print(score)\n"
        ),
        [
            "building a `Score` can't fail, so `except` has nothing to handle: a value that breaks a `where` rule stops the program @ Score(value=n)"
        ]
    );
}

/// A load builds what it reads in the `deserialize` the compiler writes, where a broken rule fails
/// the load. A default for one of its fields, built there too, is built as anywhere else, so it
/// isn't a result where its plain value goes.
#[test]
fn a_rule_bearing_field_default_builds_plainly_in_a_load() {
    let program = "
        from std import json

        struct Gauge:
            level: int where level >= 0

        struct Kept:
            mark: int
            gauge = Gauge(level=0)

        def main(stdout: Stdout) fails ParseError:
            stdout.print(json.loads[Kept](\"{\\\"mark\\\": 1}\")?.gauge.level)
            stdout.print(json.loads[Gauge](\"{\\\"level\\\": 2}\")?.level)
    ";
    assert_eq!(problems(program), Vec::<String>::new());
}

#[test]
fn files_can_fail_to_read() {
    let program = "
        error Unreadable:
            path: str

        def read(fs: Fs, path: str):
            text = fs.read_text(path)? from Unreadable(path)
            if fs.exists(path)?:
                fs.write_text(path, text)?
            text.strip()

        def main(stdout: Stdout, fs: Fs):
            stdout.print(fs.read_text('x').upper(), read(fs, 'x') else '')
    ";
    assert_eq!(
        problems(program),
        ["this is the result of something that can fail @ fs.read_text('x')".replace('\'', "\"")]
    );
}

#[test]
fn builtins_need_values_not_results() {
    assert_eq!(
        with_risky("stdout.print(len(names()), abs(risky(1)))"),
        [
            "this is the result of something that can fail @ names()",
            "this is the result of something that can fail @ risky(1)",
        ]
    );
}

const NET_ERROR: &str =
    "error DialError:\n    NotFound(host: str)\n    Refused(host: str, port: int)\n    Closed\n\n";

#[test]
fn an_error_with_cases_fails_and_is_matched_like_an_enum() {
    let text = format!(
        "{NET_ERROR}def connect(host: str, port: int) -> int fails DialError:\n    if host == \"\":\n        \
         fail .NotFound(host)\n    if port == 0:\n        fail .Closed\n    return port\n\n\
         def described(port: int) -> str:\n    got = connect(\"db\", port) except why:\n        case .Refused(host, port): return f\"refused {{host}}:{{port}}\"\n        case .NotFound(host): return f\"no {{host}}\"\n        case _: return f\"failed: {{why}}\"\n    return f\"port {{got}}\"\n"
    );
    assert_eq!(problems(&text), Vec::<String>::new());
}

#[test]
fn an_error_with_cases_is_made_from_one_and_matched_whole() {
    let in_main = |body: &str| problems(&format!("{NET_ERROR}def main(stdout: Stdout):\n{body}"));
    assert_eq!(
        in_main("    problem = DialError(host=\"x\")\n    stdout.print(problem)\n"),
        ["`DialError` has cases, so pick one of its cases @ DialError(host=\"x\")"]
    );
    assert_eq!(
        in_main("    problem = DialError.Refused(\"x\", 1)\n    stdout.print(problem.host)\n"),
        ["`DialError` has cases, so its fields depend on its case @ problem.host"]
    );
    assert_eq!(
        in_main(
            "    problem = DialError.Closed\n    match problem:\n        case .Closed: stdout.print(\"closed\")\n        \
             case .NotFound(host): stdout.print(host)\n"
        ),
        ["this `match` doesn't handle `DialError.Refused` @ problem"]
    );
    assert_eq!(
        problems("error LoadError:\n    path: str\n    NotFound(path: str)\n"),
        ["parse: `LoadError` has both fields and cases"]
    );
}

const LOAD_ERROR: &str =
    "error LoadError:\n    NotFound(path: str)\n    BadRow(line: int)\n\nerror Other:\n    why: str\n\n";

#[test]
fn fails_names_the_one_error_a_function_can_fail_with() {
    let text = format!(
        "{LOAD_ERROR}def load(path: str) -> float fails LoadError:\n    if path == \"\":\n        \
         fail .NotFound(path)\n    if path == \"bad\":\n        fail .BadRow(3)\n    return 1.5\n\n\
         def total(paths: list[str]) -> float fails LoadError:\n    mut total = 0.0\n    for path in paths:\n        \
         total += load(path)?\n    return total\n\ndef check(path: str) fails LoadError:\n    if load(path)? < 0.0:\n        \
         fail .BadRow(0)\n"
    );
    assert_eq!(problems(&text), Vec::<String>::new());
}

#[test]
fn fails_can_name_several_errors_and_question_mark_passes_any_up() {
    let text = format!(
        "{LOAD_ERROR}error ParseError:\n    Bad(text: str)\n\n\
         def parse(text: str) -> int fails ParseError:\n    if text == \"\":\n        fail .Bad(text)\n    return 1\n\n\
         def load(path: str) -> int fails LoadError | ParseError:\n    if path == \"\":\n        \
         fail .NotFound(path)\n    return parse(path)?\n\n\
         def apply(read: (str) -> int fails LoadError | ParseError, path: str) -> int fails LoadError | ParseError:\n    return read(path)?\n\n\
         def main(stdout: Stdout):\n    n = load(\"a\") except why:\n        case .NotFound(path):\n            stdout.print(path)\n            -1\n        case .Bad(text):\n            stdout.print(text)\n            -1\n        case _:\n            stdout.print(why)\n            -1\n    stdout.print(n)\n    applied = apply(path => load(path)?, \"b\") except .NotFound() | .BadRow() | .Bad(): 0\n    stdout.print(applied)\n    \
         reader: (str) -> int fails LoadError | ParseError = path => load(path)?\n    \
         stdout.print(said(() => reader(\"c\")?))\n\n\
         def said(run: () -> int fails LoadError | ParseError) -> int:\n    return run() except .NotFound() | .BadRow() | .Bad(): -1\n"
    );
    assert_eq!(problems(&text), Vec::<String>::new());
    assert_eq!(
        problems(&format!(
            "{LOAD_ERROR}def load(path: str) -> int fails LoadError | int:\n    return 1\n\n\
             def read(path: str) -> int fails LoadError | Other:\n    if path == \"\":\n        fail .Gone(path)\n    return 1\n\n\
             def other() -> int fails Other:\n    fail Other(why=\"no\")\n\n\
             def check(path: str) -> int fails LoadError:\n    return other()?\n"
        )),
        [
            "`|` joins errors, but `int` is an int @ int",
            "no enum has a case called `Gone` @ .Gone(path)",
            "`check` says it fails with `LoadError`, but it can fail with `Other` too @ LoadError",
        ]
    );
}

/// A function that can't fail goes where one that `fails E` is wanted, as a handler that can't
/// fail goes where a server's `(Request) -> Response fails E` does: given by name or written as an
/// arrow, to a generic `E`, which is then nothing, or to a named error, for a field too, and with a
/// type parameter bound by `Worded`. A generic's call through it then can't fail, so an `except` on
/// it is refused as on any call that can't fail. One that fails with another error, or gives back
/// another type, is still refused.
#[test]
fn a_function_that_cant_fail_goes_where_one_that_fails_does() {
    let errors = "error Broken:\n    reason: str\n\nerror Other:\n    reason: str\n\n";
    let functions = "def run_it[T, E](run: () -> T fails E) -> T fails E:\n    return run()?\n\n\
                     def fixed(make: () -> int fails Broken) -> int:\n    got = make() except Broken():\n        return -2\n    return got\n\n\
                     def worded[E: Worded](make: () -> int fails E) -> int:\n    got = make() except why:\n        return len(why.message())\n    return got\n\n\
                     def five() -> int:\n    return 5\n\n\
                     struct Holder:\n    make: () -> int fails Broken\n\n";
    let fine = format!(
        "{errors}{functions}def main(stdout: Stdout):\n    plain = run_it(() => 7)\n    \
         stdout.print(plain + 1, run_it(five), fixed(five), fixed(() => 3), worded(() => 4))\n    \
         holder = Holder(make=five)\n    stdout.print(fixed(holder.make))\n"
    );
    assert_eq!(problems(&fine), Vec::<String>::new());
    let refused = format!(
        "{errors}{functions}def other() -> int fails Other:\n    fail Other(reason=\"no\")\n\n\
         def words() -> str:\n    return \"a\"\n\n\
         def main(stdout: Stdout):\n    caught = run_it(() => 7) except why:\n        stdout.print(why)\n        return\n    \
         stdout.print(caught, fixed(other), fixed(words))\n"
    );
    assert_eq!(
        problems(&refused),
        [
            "this can't fail, so `except` has nothing to handle @ run_it(() => 7)",
            "`make` should be a () -> int fails Broken, but this is a () -> int fails Other @ other",
            "`make` should be a () -> int fails Broken, but this is a () -> str @ words",
        ]
    );
    // Only where it's copied: a list of them changed through `ref` could be given one that fails.
    let changed = format!(
        "{errors}def add_failing(ref makers: list[() -> int fails Broken]):\n    \
         makers.append(() => 1)\n    return\n\n\
         def main(stdout: Stdout):\n    mut makers: list[() -> int] = [() => 2]\n    \
         add_failing(ref makers)\n    stdout.print(len(makers))\n"
    );
    assert_eq!(
        problems(&changed),
        ["`add_failing` changes `makers`, a list[() -> int fails Broken], so it could put in a function \
             that fails, which this, a list[() -> int], can't hold @ makers"]
    );
}

/// A leading-dot case that more than one of the errors it could be has, as `.NotFound` where
/// `DiskError | NetError` both have one, names each and shows each written out, matched or built.
/// Written with its type, it's fine.
#[test]
fn a_case_that_several_errors_have_names_each() {
    let errors = "error DiskError:\n    NotFound(path: str)\n    Full\n\n\
                  error NetError:\n    NotFound(path: str)\n    Refused\n\n\
                  error CacheError:\n    NotFound(path: str)\n\n";
    let both = "`.NotFound` is a case of both `DiskError` and `NetError`, so say which";
    let matched = format!(
        "{errors}def load(path: str) -> str fails DiskError | NetError:\n    if path == \"\": fail DiskError.Full()\n    return path\n\n\
         def main(stdout: Stdout):\n    text = load(\"a\") except why:\n        case .NotFound(path):\n            \
         stdout.print(path)\n            return\n        case _:\n            stdout.print(why)\n            return\n    stdout.print(text)\n"
    );
    let found = problems(&matched);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found.iter().all(|one| one.starts_with(&format!("{both} @ case .NotFound(path):"))), "{found:?}");
    let built = format!(
        "{errors}def load(path: str) -> str fails DiskError | NetError | CacheError:\n    fail .NotFound(path)\n"
    );
    assert_eq!(
        problems(&built),
        ["`.NotFound` is a case of `CacheError`, `DiskError` and `NetError`, so say which @ .NotFound"]
    );
    let written = matched.replace("case .NotFound(path):", "case DiskError.NotFound(path):");
    assert_eq!(problems(&written), Vec::<String>::new());
}

#[test]
fn only_the_error_fails_names_can_escape() {
    assert_eq!(
        problems(&format!(
            "{LOAD_ERROR}def load(path: str) -> int fails LoadError:\n    if path == \"\":\n        \
             fail Other(why=\"empty\")\n    return 1\n"
        )),
        ["`load` says it fails with `LoadError`, but it can fail with `Other` too @ LoadError"]
    );
    assert_eq!(
        problems("struct Point:\n    x = 0\n\ndef load() -> int fails Point:\n    return 1\n"),
        ["`fails` names an error, but `Point` is a struct @ Point"]
    );
}

/// A `fails` that leaves out an error its body can fail with says how to add it, beside how to
/// handle it: with the one error it names, with several, and with more than one left out.
#[test]
fn a_fails_that_leaves_an_error_out_says_how_to_add_it() {
    let empty = "    if path == \"\":\n        fail Other(why=\"empty\")\n";
    assert_eq!(
        helps(&format!("{LOAD_ERROR}def load(path: str) -> int fails LoadError:\n{empty}    return 1\n")),
        [
            "handle `Other` where it happens, fail with a `LoadError` in its place, or add it: `fails LoadError | Other`"
        ]
    );
    let parse = "error ParseError:\n    Bad(text: str)\n\ndef parse(text: str) -> int fails ParseError:\n    \
                 fail .Bad(text)\n\n";
    assert_eq!(
        helps(&format!(
            "{LOAD_ERROR}{parse}def load(path: str) -> int fails LoadError:\n{empty}    return parse(path)?\n"
        )),
        [
            "handle `Other` or `ParseError` where it happens, fail with a `LoadError` in its place, or add them: `fails LoadError | Other | ParseError`"
        ]
    );
    assert_eq!(
        helps(&format!(
            "{LOAD_ERROR}{parse}def load(path: str) -> int fails LoadError | ParseError:\n{empty}    \
             return parse(path)?\n"
        )),
        ["handle `Other` where it happens, or add it: `fails LoadError | ParseError | Other`"]
    );
}

#[test]
fn a_result_passed_on_adds_its_errors_to_the_functions() {
    let program = "error Bad:\n    why: str\n\nerror Worse:\n    why: str\n\ndef inner(n: int) -> int:\n    \
                   if n < 0:\n        fail Bad(why=\"neg\")\n    return n\n\ndef outer(n: int) -> int:\n    if n > 9:\n        \
                   fail Worse(why=\"big\")\n    return inner(n)?\n";
    let errors = fennec_check::Type::Errors(vec!["Bad".to_owned(), "Worse".to_owned()]);
    assert_eq!(
        crate::returns(program, "outer"),
        Ok(fennec_check::Type::Result(Box::new(fennec_check::Type::Int), Box::new(errors)))
    );
}

const LOOKUPS: &str = "
error Missing:
    name: str

def add_up(names: list[str], ages: dict[str, int]) -> int:
    mut total = 0
    for name in names:
        age: int = ages.get(name) else continue
        total += age
    return total

def age_of(ages: dict[str, int], name: str) -> int:
    age: int = ages.get(name) else return -1
    return age

def show(ages: dict[str, int], name: str, stdout: Stdout):
    age: int = ages.get(name) else return
    stdout.print(age)

def must(ages: dict[str, int], name: str) -> int fails Missing:
    age: int = ages.get(name) else fail Missing(name=name)
    return age

def parse(text: str) -> int:
    return int.parse(text) except InvalidValue(): return 0
";

#[test]
fn else_can_leave_and_what_it_gives_is_whats_inside() {
    assert_eq!(problems(LOOKUPS), Vec::<String>::new());
}

#[test]
fn leaving_with_else_is_checked_like_the_statement() {
    let wrong_value = "def age_of(ages: dict[str, int]) -> int:\n    age = ages.get('a') else return 'old'\n    return age\n";
    assert_eq!(
        problems(wrong_value).len(),
        1,
        "the value `else return` gives has to fit the function: {:?}",
        problems(wrong_value)
    );
    let cant_fail = "def age_of(ages: dict[str, int]) -> int:\n    return ages.get('a') else fail 'nope'\n";
    assert_eq!(problems(cant_fail).len(), 1, "{:?}", problems(cant_fail));
}

/// A failure passes up from an arrow function only with `?`, as from a `def`, and `fennec fix`
/// adds it. What it passes up is the arrow's own failure, not one more way the function around it
/// fails. An arrow that can fail is refused where a builtin takes a function, as `sorted`'s
/// `key=`: nothing there is told to expect a failure. Where this got through, the program once
/// ended there with no error and an exit code of 0.
#[test]
fn an_arrow_function_passes_a_failure_up_only_with_question_mark() {
    let unmarked = "error Bad:\n    why: str\n\ndef half(n: int) -> int fails Bad:\n    if n < 0:\n        fail Bad(why=\"neg\")\n    return n // 2\n\ntest \"half\":\n    assert failure_of(() => half(-1)) is not None\n";
    assert_eq!(problems(unmarked), ["this can fail, and a failure passes up only with `?` @ half(-1)"]);
    assert!(fixed(unmarked).contains("failure_of(() => half(-1)?)"), "{}", fixed(unmarked));
    assert_eq!(problems(&fixed(unmarked)), Vec::<String>::new());
    // The arrow's `?`s, with `from` too, pass up its own failures, and a `def` takes it as one
    // that fails.
    let marked = "error Bad:\n    why: str\n\ndef twice(run: () -> int fails Bad | InvalidValue) -> int fails Bad | InvalidValue:\n    return run()? + run()?\n\ndef main(stdout: Stdout):\n    twice_value = twice(() => int.parse(\"1\")? + (int.parse(\"2\")? from Bad(why=\"no\"))) except Bad() | InvalidValue(): 0\n    stdout.print(twice_value)\n";
    assert_eq!(problems(marked), Vec::<String>::new());
    let said = "this arrow function can fail, but where it's passed takes one that can't";
    for body in [
        "kept = sorted(['1'], key=text => int.parse(text)?)\nstdout.print(kept)",
        "kept = sorted(['1'], key=text => [int.parse(part)? for part in [text]][0])\nstdout.print(kept)",
    ] {
        let source = format!(
            "error Bad:\n    why: str\n\ndef main(stdout: Stdout):\n    {}\n",
            body.replace('\n', "\n    ")
        );
        let found = problems(&source);
        assert_eq!(found.iter().filter(|one| one.starts_with(said)).count(), 1, "{body}: {found:?}");
        assert_eq!(found.len(), 1, "{body}: {found:?}");
    }
    // Nor one passed by its name, which got through and then didn't build.
    let named = "error Bad:\n    why: str\n\nstruct Rule:\n    checks: (int) -> bool fails Bad\n\ndef rank(item: int) -> int fails Bad:\n    if item == 2:\n        fail Bad(why='two')\n    return item\n\n";
    for (line, shown) in [
        (
            "stdout.print(sorted(items, key=rank))",
            "`rank` can fail, but `sorted` takes a function that can't @ rank",
        ),
        (
            "stdout.print(max(items, key=rank))",
            "`rank` can fail, but `max` takes a function that can't @ rank",
        ),
        ("items.sort(key=rank)", "`rank` can fail, but `sort` takes a function that can't @ rank"),
        (
            "items.remove_where(rule.checks)",
            "`rule.checks` can fail, but `remove_where` takes a function that can't @ rule.checks",
        ),
    ] {
        let source = format!(
            "{named}def main(stdout: Stdout):\n    mut items = [1, 2]\n    rule = Rule((item) => item > 1)\n    {line}\n    sure = rule.checks(1) except Bad(): False\n    stdout.print(items, sure)\n"
        );
        assert_eq!(problems(&source), [shown], "{line}");
    }
    // The failure is the arrow's, not one more way the function around it fails.
    let around = "def around() -> list[str]:\n    return sorted(['1'], key=text => int.parse(text)?)\n";
    let found = problems(around);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found.iter().all(|one| one.starts_with(said)), "{found:?}");
    // After an arrow, `?` is as it was.
    let after = "def after(text: str) -> int fails InvalidValue:\n    kept = sorted(['1'], key=one => one)\n    return int.parse(text)? + len(kept)\n\ndef main(stdout: Stdout):\n    after_value = after(\"1\") except InvalidValue(): 0\n    stdout.print(after_value)\n";
    assert_eq!(problems(after), Vec::<String>::new());
    // `?` still leaves from a comprehension, and a function an arrow is given for can still give
    // a value instead.
    let fine = "def parsed(texts: list[str]) -> list[int] fails InvalidValue:\n    return [int.parse(text)? for text in texts]\n\ndef number(text: str) -> int:\n    found = int.parse(text) except InvalidValue(): 0\n    return found\n\ndef main(stdout: Stdout):\n    stdout.print(sorted(['1'], key=number))\n";
    assert_eq!(problems(fine), Vec::<String>::new());
}

/// An arrow function that can fail is a value `append` keeps, so it goes into a list of arrows
/// that fail as it does, the list's type written or worked out later, as into a list literal; into
/// a list of arrows that can't fail it's refused for its type. A function a builtin calls, as
/// `remove_where`'s, is still refused one that can fail (#2730).
#[test]
fn an_arrow_function_that_can_fail_is_appended_as_a_value() {
    let prelude = "error Shut:\n    name: str\n\ndef number(name: str) -> int fails Shut:\n    if name == \"\":\n        fail Shut(name=name)\n    return 3\n\n";
    for main in [
        "def main(stdout: Stdout) fails Shut:\n    mut makers: list[() -> int fails Shut] = []\n    makers.append(() => number(\"a\")?)\n    make = makers[0]\n    stdout.print(make()?)\n",
        "def first_of(makers: list[() -> int fails Shut]) -> int fails Shut:\n    make = makers[0]\n    return make()?\n\ndef main(stdout: Stdout) fails Shut:\n    mut makers = []\n    makers.append(() => number(\"a\")?)\n    stdout.print(first_of(makers)?)\n",
    ] {
        let source = format!("{prelude}{main}");
        assert_eq!(problems(&source), Vec::<String>::new(), "{main}");
    }
    let plain = format!(
        "{prelude}def main(stdout: Stdout):\n    mut makers: list[() -> int] = []\n    makers.append(() => number(\"a\")?)\n    stdout.print(len(makers))\n"
    );
    assert_eq!(
        problems(&plain),
        [
            "`append`'s argument should be a () -> int, but this is a () -> int fails Shut @ () => number(\"a\")?"
        ]
    );
    let called = format!(
        "{prelude}def main(stdout: Stdout):\n    mut items = [1, 2]\n    items.remove_where((item) => number(\"a\")? > item)\n    stdout.print(items)\n"
    );
    assert_eq!(
        problems(&called),
        ["this arrow function can fail, but where it's passed takes one that can't @ number(\"a\")? > item"]
    );
}

#[test]
fn an_arrow_function_or_comprehension_cant_leave_with_else() {
    let said = "an arrow function or comprehension can't leave with `else`";
    for body in [
        "ages = {'a': 1}\nkept = [ages.get(name) else continue for name in ['a', 'b']]\nstdout.print(kept)",
        "ages = {'a': 1}\nkept = [ages.get(name) else return 0 for name in ['a', 'b']]\nstdout.print(kept)",
        "ages = {'a': 1}\nkept = sorted(['a'], key=name => ages.get(name) else return 0)\nstdout.print(kept)",
    ] {
        let found = crate::in_main(body);
        assert!(found.iter().any(|one| one.starts_with(said)), "{body}: {found:?}");
    }
}

/// `except` after a text, a call or a sum that holds the call that can fail names that call, and
/// isn't told that nothing fails.
#[test]
fn except_round_a_call_that_can_fail_names_the_call() {
    let program = |value: &str| {
        format!(
            "error Slipped:\n    Once\n\ndef cross(at: float) -> float fails Slipped:\n    \
             if at == 1.0: fail .Once\n    return at\n\n\
             def told(at: float) -> str:\n    return {value} except why: f\"{{why}}\"\n"
        )
    };
    for (value, call) in [
        ("f\"at {cross(at)}\"", "`cross(at)`"),
        ("str(cross(1.0))", "`cross(1.0)`"),
        ("[\"a\", str(cross(at))][0]", "`cross(at)`"),
        ("str(cross(at * 2.0 + 1.0))", "the call to `cross`"),
    ] {
        let found = problems(&program(value));
        assert!(
            found[0].starts_with("`except` goes right after the call it handles @ "),
            "{value}: {found:?}"
        );
        let help = format!(
            "{call} in this can fail: give it a line of its own, as `got = f() except why:`, and use `got` here"
        );
        assert_eq!(helps(&program(value))[0], help, "{value}");
    }
    // One in a function made there leaves nothing for the `except` after the list.
    let found = problems(&program("str(len([() => cross(at)]))"));
    assert!(found[0].starts_with("this can't fail, so `except` has nothing"), "{found:?}");
}

#[test]
fn else_as_is_for_what_can_fail_and_its_block_leaves() {
    let found = problems(
        "def main(stdout: Stdout):\n    held: int? = None\n    value = held except failure:\n        stdout.print(failure)\n        return\n    stdout.print(value)\n",
    );
    assert_eq!(found, ["this can't fail, so `except` has nothing to handle @ held"]);
    let ends_on_nothing = problems(
        "error Oops:\n    pass\n\ndef risky() -> int fails Oops:\n    fail Oops()\n\ndef main(stdout: Stdout):\n    value = risky() except failure:\n        stdout.print(failure)\n    stdout.print(value)\n",
    );
    assert_eq!(
        ends_on_nothing,
        [
            "this `except` block must give an `int` or leave; its last line `stdout.print(...)` gives nothing @ stdout.print(failure)"
        ]
    );
}

/// An `else:` block, or `except why:`, leaves or gives the value in place of what failed or was
/// `None`, as its last line, of that one's type. One that ends on nothing says what it must give
/// and what its last line is.
#[test]
fn an_else_block_gives_a_value_or_leaves() {
    let declared = "error Oops:\n    why: str\n\nstruct World:\n    size: int\n\ndef load(n: int) -> World fails Oops:\n    if n > 1:\n        fail Oops('big')\n    return World(size=n)\n\ndef find(n: int) -> int?:\n    if n > 1:\n        return None\n    return n\n";
    let fine = format!(
        "{declared}\ndef main(stdout: Stdout):\n    world = load(3) except why:\n        stdout.print(why.why)\n        World(size=0)\n    kept = load(1) except Oops():\n        World(size=-1)\n    found = find(5) else:\n        stdout.print('none')\n        0\n    for at in range(2):\n        held = load(at) except Oops():\n            continue\n        stdout.print(held.size)\n    stdout.print(world.size, kept.size, found)\n"
    );
    assert_eq!(problems(&fine), Vec::<String>::new());
    let set = format!(
        "{declared}\ndef main(stdout: Stdout):\n    mut total = 0\n    world = load(3) except Oops():\n        total = 1\n    stdout.print(world.size, total)\n"
    );
    assert_eq!(
        problems(&set),
        [
            "this `except` block must give a `World` or leave; its last line `total = ...` gives nothing @ total = 1"
        ]
    );
    let wrong = format!(
        "{declared}\ndef main(stdout: Stdout):\n    found = find(5) else:\n        'none'\n    stdout.print(found)\n"
    );
    assert_eq!(problems(&wrong).len(), 1, "{:?}", problems(&wrong));
}

/// On `_ = f() except why:`, nothing reads the value, so the block needn't give one, as
/// language.md says (#2923). Given to a name, it still must.
#[test]
fn an_except_on_a_value_given_to_underscore_needs_no_value() {
    let declared = "error Oops:\n    pass\n\ndef load(n: int) -> int fails Oops:\n    if n > 1:\n        fail Oops()\n    return n\n";
    let fine = format!(
        "{declared}\ndef main(stdout: Stdout):\n    _ = load(3) except why:\n        stdout.print(why)\n    _ = load(2) except why:\n        stdout.print(why)\n        0\n    _ = load(1) except Oops():\n        stdout.print('none')\n"
    );
    assert_eq!(problems(&fine), Vec::<String>::new());
    let named = format!(
        "{declared}\ndef main(stdout: Stdout):\n    kept = load(3) except why:\n        stdout.print(why)\n    stdout.print(kept)\n"
    );
    assert_eq!(
        problems(&named),
        [
            "this `except` block must give an `int` or leave; its last line `stdout.print(...)` gives nothing @ stdout.print(why)"
        ]
    );
}

/// A one-line `if` and a fallback `else` in one expression read two ways, so they need
/// parentheses, and the fix writes them where they're read now. In parentheses they're fine,
/// and a side of a one-line `if` that can fail says that's the problem.
#[test]
fn a_one_line_if_and_a_fallback_else_need_parentheses_to_mix() {
    let said = "a one-line `if` and a fallback `else` need parentheses to share an expression";
    for (body, fixed) in [
        ("int.parse(text) else 80 if given else 8080", "int.parse(text) else (80 if given else 8080)"),
        (
            "8080 if not given else int.parse(text) else 80",
            "8080 if not given else (int.parse(text) else 80)",
        ),
    ] {
        let source = format!("def port(text: str, given: bool) -> int:\n    {body}\n");
        let problem = fennec_syntax::parse(&source).err();
        assert_eq!(problem.as_ref().map(|problem| problem.message.as_str()), Some(said), "{body}");
        let written = fennec_syntax::apply_fixes(&source, 0, problem.as_slice());
        assert_eq!(written, Some(format!("def port(text: str, given: bool) -> int:\n    {fixed}\n")));
    }
    let parenthesized = "def port(text: str, given: bool) -> int:\n    int_value = int.parse(text) except InvalidValue(): 80\n    return (int_value) if given else 8080\n";
    assert!(fennec_syntax::parse(parenthesized).is_ok());
    let chained = "def size(n: int) -> int:\n    return 1 if n < 1 else 2 if n < 2 else 3\n";
    assert!(fennec_syntax::parse(chained).is_ok());
    let unhandled =
        "def port(text: str, given: bool) -> int:\n    return int.parse(text) if given else 8080\n";
    assert_eq!(problems(unhandled), ["this can fail, but nothing handles it @ int.parse(text)"]);
}

/// On `T? fails E`, a plain `else` would handle the failure and the `None` alike, so it's refused,
/// on one line or in a chain, with `?` first as the fix to make by hand. `?` then `else`, and
/// `except why:`, which handles only the failure, check.
#[test]
fn a_plain_else_cant_handle_a_failure_and_a_none_alike() {
    let declared = "error Bad:\n    why: str\n\ndef cached(n: int) -> int? fails Bad:\n    if n > 5:\n        fail Bad('broken')\n    if n > 2:\n        return None\n    return n\n";
    let said = "this can fail as well as give `None`, and a plain `else` would handle both";
    for line in [
        "found = cached(7) else 0",
        "found = cached(1) else None else 0",
        "found = cached(1) else:\n        0",
    ] {
        let program = format!("{declared}\ndef main(stdout: Stdout):\n    {line}\n    stdout.print(found)\n");
        assert_eq!(
            problems(&program),
            [format!("{said} @ cached({})", if line.contains('7') { 7 } else { 1 })],
            "{line}"
        );
    }
    let fine = format!(
        "{declared}\ndef first(n: int) -> int fails Bad:\n    return cached(n)? else 0\n\ndef main(stdout: Stdout):\n    held = cached(7) except why:\n        stdout.print(why.why)\n        None\n    first_value = first(1) except Bad(): 2\n    stdout.print(held, first_value)\n"
    );
    assert_eq!(problems(&fine), Vec::<String>::new());
}

/// A block gives a value to a name only as `x = match`, `x = lock ... as`, or `x = f() else as
/// why:`. An `if` over several lines doesn't, and says what to write instead.
#[test]
fn an_if_over_several_lines_gives_no_value() {
    let parsed = fennec_syntax::parse(
        "def f(n: int) -> int:\n    x = if n > 2:\n        1\n    else:\n        2\n    x\n",
    );
    let problem = parsed.err();
    assert_eq!(
        problem.as_ref().map(|problem| problem.message.as_str()),
        Some("`if` doesn't give a value over several lines")
    );
    assert!(
        problem
            .and_then(|problem| problem.help)
            .is_some_and(|help| help.contains("x = a if condition else b"))
    );
    let locked = "def f(scores: shared list[int]) -> int:\n    total = lock scores as current:\n        sum(current)\n    return total\n";
    assert_eq!(problems(locked), Vec::<String>::new());
}

/// `assert value fails Pattern` is for what can fail, with a pattern of what it fails with, and
/// `fails` checks a failure only there.
#[test]
fn an_assert_that_something_fails_takes_what_can_fail() {
    let declared = "error Oops:\n    line: int\n\ndef load(n: int) -> int fails Oops:\n    if n > 1:\n        fail Oops(line=n)\n    return n\n\ndef plain(n: int) -> int:\n    return n\n";
    let fine = format!(
        "{declared}\ntest \"load\":\n    assert load(3) fails Oops(line=3)\n    assert load(3) fails Oops()\n"
    );
    assert_eq!(problems(&fine), Vec::<String>::new());
    let plain = format!("{declared}\ntest \"plain\":\n    assert plain(3) fails Oops()\n");
    assert_eq!(problems(&plain), ["this can't fail, so `assert ... fails` has nothing to check @ plain(3)"]);
    let parsed = fennec_syntax::parse(&format!(
        "{declared}\ndef main():\n    if load(3) fails Oops():\n        pass\n"
    ));
    assert_eq!(
        parsed.err().map(|problem| problem.message),
        Some("`fails` checks a failure only in `assert`".to_owned())
    );
}

/// What `except why:` names when a call can fail several ways is matched as any union is: each
/// error has a case or `_` catches the rest, a later case holds what the earlier ones left, and
/// what can fail can't be compared as it is.
#[test]
fn a_failure_of_several_kinds_is_matched_case_by_case() {
    let declared = "error Gone:\n    path: str\n\nerror Bad:\n    line: int\n\n    def said(self) -> str:\n        f\"line {self.line}\"\n\ndef load(n: int) -> int fails Gone | Bad:\n    if n == 1:\n        fail Gone(path='x')\n    if n == 2:\n        fail Bad(line=2)\n    n\n";
    let missing = format!(
        "{declared}\ndef main(stdout: Stdout):\n    got = load(1) except why:\n        case Gone(path):\n            stdout.print(path)\n            0\n    stdout.print(got)\n"
    );
    assert_eq!(problems(&missing), ["this `except` doesn't handle `Bad` @ why"]);
    let narrowed = format!(
        "{declared}\ndef main(stdout: Stdout):\n    got = load(2) except why:\n        case Gone(path):\n            stdout.print(path)\n            0\n        case _:\n            rest = why\n            stdout.print(rest.said())\n            0\n    stdout.print(got)\n"
    );
    assert_eq!(problems(&narrowed), Vec::<String>::new());
    let compared = format!("{declared}\ndef main(stdout: Stdout):\n    stdout.print(load(1) == load(2))\n");
    assert_eq!(problems(&compared), ["this is the result of something that can fail @ load(1) == load(2)"]);
}

/// `case _: fail why` passes up only what the earlier cases left, so a function needn't say it
/// fails with what it handled: of three errors, one taken leaves two and two leave one, an error
/// with cases is taken once each of its cases is, and what a later `?` fails with is still the
/// function's to say.
#[test]
fn fail_why_passes_up_only_what_the_earlier_cases_left() {
    let declared = "error Finished:\n    at: int\n\nerror Gone:\n    path: str\n\nerror Bad:\n    line: int\n\n\
        error Net:\n    Closed\n    Timeout(seconds: int)\n\n\
        def load(n: int) -> int fails Finished | Gone | Bad:\n    if n == 1:\n        fail Finished(at=1)\n    \
        if n == 2:\n        fail Gone(path='x')\n    if n == 3:\n        fail Bad(line=3)\n    return n\n\n\
        def read(n: int) -> int fails Net | Bad:\n    if n == 1:\n        fail .Closed\n    \
        if n == 2:\n        fail .Timeout(seconds=2)\n    if n == 3:\n        fail Bad(line=3)\n    return n\n\n";
    let fine = "def first(n: int) -> int fails Gone | Bad:\n    x = load(n) except why:\n        case Finished(at):\n            \
        at\n        case _:\n            fail why\n    return x\n\n\
        def both(n: int) -> int fails Bad:\n    x = load(n) except why:\n        case Finished(at):\n            at\n        \
        case Gone(_):\n            0\n        case _:\n            fail why\n    return x\n\n\
        def either(n: int) -> int fails Bad:\n    x = load(n) except why:\n        case Finished(_) | Gone(_):\n            \
        0\n        case _:\n            fail why\n    return x\n\n\
        def cases(n: int) -> int fails Bad:\n    x = read(n) except why:\n        case .Closed:\n            0\n        \
        case .Timeout(seconds):\n            seconds\n        case _:\n            fail why\n    return x\n\n\
        def after(n: int) -> int fails Gone | Bad:\n    x = load(n) except why:\n        case Finished(at):\n            \
        at\n        case _:\n            fail why\n    y = first(x)?\n    return x + y\n";
    assert_eq!(problems(&format!("{declared}{fine}")), Vec::<String>::new());
    // What's left is still the function's to say, and so is what a `?` after the handler fails with.
    for (refused, says) in [
        (
            "def short(n: int) -> int fails Gone:\n    x = load(n) except why:\n        case Finished(at):\n            at\n        \
         case _:\n            fail why\n    return x\n",
            "`short` says it fails with `Gone`, but it can fail with `Bad` too @ Gone",
        ),
        (
            "def one_case(n: int) -> int fails Bad:\n    x = read(n) except why:\n        case .Closed:\n            0\n        \
         case _:\n            fail why\n    return x\n",
            "`one_case` says it fails with `Bad`, but it can fail with `Net` too @ Bad",
        ),
        (
            "def guarded(n: int) -> int fails Gone | Bad:\n    x = load(n) except why:\n        case Finished(at) if at > 0:\n            \
         at\n        case _:\n            fail why\n    return x\n",
            "`guarded` says it fails with `Gone | Bad`, but it can fail with `Finished` too @ Gone | Bad",
        ),
        (
            "def after(n: int) -> int fails Bad:\n    x = load(n) except why:\n        case Finished(at):\n            at\n        \
         case Gone(_):\n            0\n        case _:\n            fail why\n    y = load(x)?\n    return x + y\n",
            "`after` says it fails with `Bad`, but it can fail with `Finished` or `Gone` too @ Bad",
        ),
    ] {
        assert_eq!(problems(&format!("{declared}{refused}")), [says], "{refused}");
    }
}

/// `Ok`, `Err` and `Result` are gone. Where a program writes one, it's refused with what to write
/// instead, and the fix writes `return Err(e)` as `fail e` and `Ok(x)` as `x`. What lowering
/// writes of them, for `?` and `else`, still checks.
#[test]
fn ok_err_and_result_are_refused_with_what_to_write() {
    let program = "error Bad:\n    why: str\n\ndef half(n: int) -> int fails Bad:\n    if n < 0:\n        return Err(Bad(\"small\"))\n    return Ok(n - 1)\n\ndef show(n: int) -> str:\n    match half(n):\n        case Ok(value): return str(value)\n        case Err(problem): return problem.why\n\ndef held(found: Result[int, Bad]) -> int:\n    return 0\n";
    assert_eq!(
        crate::problems_as_written(program),
        [
            "`Err` is gone: a function fails with `fail error` @ Err(Bad(\"small\"))",
            "`Ok` is gone: a value is given as it is @ Ok(n - 1)",
            "`Ok` and `Err` are gone: a failure is handled with `except why:` @ case Ok(value):",
            "`Result` is gone: what can fail says so with `fails` @ Result[int, Bad]",
        ]
    );
    let module = fennec_syntax::parse(program).unwrap();
    let diagnostics = fennec_check::check(&module).err().unwrap_or_default();
    let fixed = fennec_syntax::apply_fixes(program, 0, &diagnostics).unwrap();
    for written in ["        fail Bad(\"small\")\n", "    return n - 1\n"] {
        assert!(fixed.contains(written), "{fixed}");
    }
    let lowered = "error Bad:\n    why: str\n\ndef half(n: int) -> int fails Bad:\n    if n < 0:\n        fail Bad(\"small\")\n    return n - 1\n\ndef twice(n: int) -> int fails Bad:\n    half_value = half(n) except Bad(): 0\n    return half(n)? + half_value\n";
    assert_eq!(crate::problems_as_written(lowered), Vec::<String>::new());
}

/// `failure_of` is only for tests. Anywhere else, in `main` or in a helper a test calls, it's
/// refused, and the help points at `except why:`, which names a failure where it happens.
#[test]
fn failure_of_is_only_for_tests() {
    let declared = "error Bad:\n    why: str\n\ndef half(n: int) -> int fails Bad:\n    if n < 0:\n        fail Bad(\"small\")\n    return n - 1\n";
    let said = "`failure_of` is only for tests @ failure_of(() => half(-1)?)";
    let help = "outside a test, name a failure where it happens with `x = f() except why:`; a test checks one with `assert f() fails Oops()`";
    let in_main =
        format!("{declared}\ndef main(stdout: Stdout):\n    stdout.print(failure_of(() => half(-1)?))\n");
    assert_eq!(problems(&in_main), [said]);
    assert_eq!(helps(&in_main), [help]);
    let helper = format!("{declared}\ndef problem() -> Bad?:\n    return failure_of(() => half(-1)?)\n");
    assert_eq!(problems(&helper), [said]);
    let in_test = format!("{declared}\ntest \"half\":\n    assert failure_of(() => half(-1)?) is not None\n");
    assert_eq!(problems(&in_test), Vec::<String>::new());
}

/// What can fail is read only through `?`, `else`, `.expect` or `assert ... fails`: held, printed,
/// compared, put in a collection or handed on as a plain value, it's refused. An arrow function
/// may give one back, for `failure_of`.
#[test]
fn what_can_fail_is_never_a_plain_value() {
    let declared = "error Bad:\n    why: str\n\ndef half(n: int) -> int fails Bad:\n    if n < 0:\n        fail Bad(\"small\")\n    return n - 1\n\ndef keep[T](x: T) -> T:\n    return x\n";
    let said = "this can fail, but nothing handles it";
    for line in [
        "stdout.print(half(3))",
        "held = half(3)",
        "items = [half(3)]",
        "stdout.print(f\"{half(3)}\")",
        "stdout.print(keep(half(3)))",
        "pair = (half(3), 1)",
        "counts = {\"a\": half(3)}",
        "stdout.print(str(half(3)))",
        "stdout.print(half(3) is None)",
        "stdout.print([half(n) for n in [1, 2]])",
    ] {
        let program = format!("{declared}\ndef main(stdout: Stdout):\n    {line}\n");
        let call = if line.contains("half(n)") { "half(n)" } else { "half(3)" };
        assert_eq!(crate::problems_as_written(&program), [format!("{said} @ {call}")], "{line}");
    }
    let fine = format!(
        "{declared}\ntest \"half\":\n    assert half(-1) fails Bad()\n    assert half(3)? == 2\n\ndef main(stdout: Stdout):\n    half_value = half(3) except Bad(): 0\n    stdout.print(half_value, half(3).expect(\"3 is big enough\"))\n    held = half(3) except why:\n        stdout.print(why.why)\n        0\n    stdout.print(held)\n\ntest \"its failure\":\n    problem = failure_of(() => half(-1)?)\n    assert problem is not None\n"
    );
    assert_eq!(crate::problems_as_written(&fine), Vec::<String>::new());
    // In a function that fails with what the call does, the fix passes the failure up.
    let passing = format!("{declared}\ndef shown(n: int) -> str fails Bad:\n    return str(half(n))\n");
    let module = fennec_syntax::parse(&passing).unwrap();
    let diagnostics = fennec_check::check(&module).err().unwrap_or_default();
    let fixed = fennec_syntax::apply_fixes(&passing, 0, &diagnostics).unwrap();
    assert!(fixed.contains("    return str(half(n)?)\n"), "{fixed}");
    assert_eq!(crate::problems_as_written(&fixed), Vec::<String>::new());
}

/// A failure nothing handles has the fix that passes it up: `?` after it, and the `fails` its
/// function then needs, in the one change, so making it gives a function that checks. `main`
/// needs no `fails`. One whose `fails` names another error keeps it as written: widening it, or
/// failing with its own error, is the writer's.
#[test]
fn a_failure_nothing_handles_is_given_the_fix_that_passes_it_up() {
    let fixed = |source: &str| {
        let module = fennec_syntax::parse(source).unwrap();
        let diagnostics = fennec_check::check(&module).err().unwrap_or_default();
        fennec_syntax::apply_fixes(source, 0, &diagnostics).unwrap_or_default()
    };
    assert_eq!(
        fixed("def port(text: str) -> int:\n    return int.parse(text)\n"),
        "def port(text: str) -> int fails InvalidValue:\n    return int.parse(text)?\n"
    );
    let closed = "error Closed:\n    why: str\n\ndef port(text: str) -> int fails Closed:\n    return int.parse(text)\n";
    assert!(fixed(closed).contains("def port(text: str) -> int fails Closed:\n"), "{}", fixed(closed));
    assert_eq!(
        fixed("def main(stdout: Stdout):\n    stdout.print(int.parse(\"1\"))\n"),
        "def main(stdout: Stdout):\n    stdout.print(int.parse(\"1\")?)\n"
    );
    // Not inside an arrow function: a `?` there makes the arrow one that fails, which what it's
    // given to doesn't take.
    let arrow = "def each_twice(names: list[str], count: (str) -> int) -> int:\n    return sum([count(name) * 2 for name in names])\n\ndef total(names: list[str]) -> int:\n    return each_twice(names, name => int.parse(name) + 1)\n";
    let module = fennec_syntax::parse(arrow).unwrap();
    let diagnostics = fennec_check::check(&module).err().unwrap_or_default();
    assert!(diagnostics.iter().all(|diagnostic| diagnostic.fixes.is_empty()), "{diagnostics:?}");
    // Not where another change meets it, the round it's made: `fennec fix` makes
    // `return Err(...)` into `fail ...` and `-> Result[int, Bad]` into `-> int fails Bad`, and a
    // `fails Bad` written here too came out twice.
    let gone = "error Bad:\n    why: str\n\ndef lower(n: int) -> Result[int, Bad]:\n    if n < 1:\n        return Err(Bad(\"small\"))\n    return n - 1\n";
    let module = fennec_syntax::parse(gone).unwrap();
    let diagnostics = fennec_check::check(&module).err().unwrap_or_default();
    let returned =
        diagnostics.iter().find(|diagnostic| diagnostic.message.ends_with("doesn't say it `fails`"));
    assert!(returned.is_some_and(|diagnostic| diagnostic.fixes.is_empty()), "{diagnostics:?}");
    // A call whose value nothing uses keeps it unused.
    assert_eq!(
        fixed("def main(stdout: Stdout):\n    int.parse(\"1\")\n    stdout.print(1)\n"),
        "def main(stdout: Stdout):\n    _ = int.parse(\"1\")?\n    stdout.print(1)\n"
    );
}

/// An `else` on the line of an `except` that gives a case's value is refused, as it reads as if it
/// were for the call's own `None`. One on an indented line under it is plainly the case's.
#[test]
fn an_else_is_refused_only_on_the_line_of_its_except() {
    let source = "
error LookupError:
    reason: str

def find(name: str) -> str? fails LookupError:
    if name == '':
        fail LookupError(reason='no name')
    return None

def main(stdout: Stdout):
    one = find('a') except LookupError(): None else 'nobody'
    two = find('b') except LookupError():
        None else 'either'
    three = find('c') except LookupError():
        four = find('d') except LookupError(): None else 'none'
        four
    stdout.print(one, two, three)
"
    .replace('\'', "\"");
    assert_eq!(
        problems(&source),
        [
            "`except` and `else` don't go on one line @ None else \"nobody\"",
            "`except` and `else` don't go on one line @ None else \"none\""
        ]
    );
}

/// A whole number written after `else` is a float where it stands in for one, and that's all: an int
/// and a float still don't mix, whether what's before the `else` is known to be `None` or not.
#[test]
fn an_int_and_a_float_dont_mix_across_an_else() {
    let source = "
def whole(at: int) -> int?:
    return None if at == 0 else at

def part(at: int) -> float?:
    return None if at == 0 else 1.5

def main(stdout: Stdout):
    stdout.print(whole(0) else 1.5)
    stdout.print(part(0) else 1)
    half: float? = None
    stdout.print(half else 1)
    count = 1
    stdout.print(part(0) else count)
    stdout.print(half else count)
";
    assert_eq!(
        problems(source),
        [
            "the two sides of this `else` give an int and a float @ whole(0) else 1.5",
            "the two sides of this `else` give a float and an int @ part(0) else count",
            "the two sides of this `else` give a float and an int @ half else count",
        ]
    );
}

/// A one-line `except`'s case that needs a dot is shown, and fixed, where it's written. Its fix once
/// went into the value after it: `Bad(): pick(0)` became `Bad(): pic..k(0)`.
#[test]
fn a_one_line_excepts_case_is_dotted_where_it_is() {
    let source = "error Oops:\n    Bad(why: str)\n    Worse\n\n\
                  def risky(count: int) -> int fails Oops:\n    \
                  if count == 3: fail .Bad(\"three\")\n    return count\n\n\
                  def main(stdout: Stdout):\n    \
                  first = risky(3) except Bad(why=_) | Worse: abs(100)\n    \
                  second = risky(3) except Oops.Bad(why=_) | .Worse: abs(100)\n    \
                  stdout.print(first, second)\n";
    let said = problems(source);
    let undotted: Vec<&str> = said
        .iter()
        .filter(|one| one.starts_with("the type here is known"))
        .filter_map(|one| one.split(" @ ").nth(1))
        .collect();
    assert_eq!(
        undotted,
        ["except Bad(why=_) | Worse", "except Bad(why=_) | Worse", "except Oops.Bad(why=_) | .Worse"],
        "{said:?}"
    );
    let made = fixed_from_text(source);
    assert!(made.contains("except .Bad(why=_) | .Worse: abs(100)\n    second = risky(3) except .Bad(why=_) | .Worse: abs(100)"), "{made}");
}

/// A pattern that names a type the value never is, or one that isn't there at all, can't match: it
/// was taken as matching everything where it had no parts.
#[test]
fn a_case_of_a_type_the_value_never_is_cant_match() {
    let source = "
        error Mine:
            x: int

        error Other:
            y: int

        error Cased:
            Bad(x: int)
            Worse

        struct Point:
            x: int

        struct Square:
            side: int

        type Shape = Point | Square

        def mine() -> int fails Mine: fail Mine(x=1)

        def either() -> int fails Mine | Other: fail Other(y=1)

        def cased() -> int fails Cased: fail .Worse

        def main(stdout: Stdout):
            one = mine() except Other(): 6
            two = mine() except Mispelled(): 6
            stdout.print(one, two)
            point = Point(x=1)
            match point:
                case Other(): stdout.print(1)
                case _: stdout.print(2)
            shape: Shape = Square(side=2)
            match shape:
                case Cased(): stdout.print(3)
                case Point(x): stdout.print(x)
                case Square(side): stdout.print(side)
    ";
    assert_eq!(
        problems(source),
        [
            "this case can't match: the value is a Mine, never `Other` @ except Other()",
            "this case can't match: the value is a Mine, never `Mispelled` @ except Mispelled()",
            "this case can't match: the value is a Point, never `Other` @ case Other():",
            "this case can't match: the value is a Point | Square, never `Cased` @ case Cased():",
        ]
    );
    let taken = "
        error Mine:
            x: int

        error Other:
            y: int

        error Cased:
            Bad(x: int)
            Worse

        def mine() -> int fails Mine: fail Mine(x=1)

        def either() fails Mine | Cased: fail .Worse

        def main(stdout: Stdout):
            one = mine() except Mine(): 6
            stdout.print(one)
            either() except why:
                case Mine(x): stdout.print(x)
                case .Bad(x): stdout.print(x)
                case .Worse: stdout.print(0)
    ";
    assert_eq!(problems(taken), Vec::<String>::new());
}

/// `why is Bad` of a failure that's one of two said it was "always a Bad | Worse".
#[test]
fn a_failure_of_several_errors_is_told_apart_by_a_match() {
    let program = "
        error Bad:
            row: int

        error Worse:
            code: int

        def run(n: int) -> int fails Bad | Worse:
            if n == 1: fail Bad(1)
            if n == 2: fail Worse(2)
            return n

        def main(stdout: Stdout):
            got = run(3) except why:
                if why is Bad: stdout.print('bad')
                stdout.print(why)
                return
            stdout.print(got)
    ";
    assert_eq!(problems(program), ["`is Bad` can't tell which failure this is @ why"]);
    assert_eq!(
        helps(program),
        ["ask with a `match` and `case Bad():`, or put the `case` right under `except why:`"]
    );
}

/// A `?` left out inside a comprehension, or on what's looked in or unpacked, is asked for there,
/// where a `list[result of int]` in the wrong place was all that was said.
#[test]
fn a_forgotten_question_mark_is_asked_for_where_it_goes() {
    for (line, at) in [
        ("stdout.print(total([amount(text) for text in texts]))", "amount(text)"),
        ("stdout.print(sum(amount(text) for text in texts))", "amount(text)"),
        ("stdout.print(max([amount(text) for text in texts]))", "amount(text)"),
        ("stdout.print(\", \".join([name(text) for text in texts]))", "name(text)"),
        (
            "held: dict[str, int] = {text: amount(text) for text in texts}\n    stdout.print(held)",
            "amount(text)",
        ),
        ("held: set[int] = {amount(text) for text in texts}\n    stdout.print(held)", "amount(text)"),
    ] {
        let program = failing_calls(line);
        assert_eq!(problems(&program), [format!("this can fail, but nothing handles it @ {at}")], "{line}");
    }
    for (line, at) in [
        ("stdout.print(\"a\" in names())", "names()"),
        ("low, high = pair()\n    stdout.print(low, high)", "pair()"),
    ] {
        let program = failing_calls(line);
        let said = [format!("this is the result of something that can fail @ {at}")];
        assert_eq!(problems(&program), said, "{line}");
    }
}

fn failing_calls(line: &str) -> String {
    format!(
        "
def amount(text: str) -> int fails InvalidValue:
    return int.parse(text)?

def name(text: str) -> str fails InvalidValue:
    return f\"{{amount(text)?}}\"

def names() -> list[str] fails InvalidValue:
    return [name(\"1\")?]

def pair() -> (int, int) fails InvalidValue:
    return amount(\"1\")?, 2

def total(counts: list[int]) -> int:
    return sum(counts)

def main(stdout: Stdout):
    texts = [\"1\", \"2\"]
    {line}
"
    )
}

/// `fail .NotFound(path)` takes the case from the function's `fails`. With none it was looked for
/// among the enums, which said that none has it, or found one of the standard library's own.
#[test]
fn a_case_to_fail_with_needs_a_fails_to_be_of() {
    let program = |signature: &str, line: &str| {
        format!(
            "
error LoadError:
    NotFound(path: str)
    Closed

error SendError:
    Closed

def load(path: str){signature}:
    if path == \"\": {line}
    return 1
"
        )
    };
    let said = |case: &str| {
        format!("`.{case}` is a case of what the function `fails` with, and this one doesn't say @ .{case}")
    };
    let not_found = program(" -> int", "fail .NotFound(path)");
    assert_eq!(problems(&not_found), [said("NotFound")]);
    assert_eq!(
        helps(&not_found),
        [
            "write `fails LoadError` after the return type of `load`, or name it here, as `fail LoadError.NotFound(...)`"
        ]
    );
    // `main` says no `fails`.
    let in_main = "error LoadError:\n    Closed\n\ndef main():\n    fail .Closed\n";
    assert_eq!(helps(in_main), ["name it, as `fail LoadError.Closed`"]);
    let closed = program(" -> int", "fail .Closed");
    assert_eq!(problems(&closed), [said("Closed")]);
    assert_eq!(helps(&closed), ["name the one it's of: `fail LoadError.Closed` or `fail SendError.Closed`"]);
    // `BodyRead`, in the standard library's own code, has a `Refused`.
    let refused = program(" -> int", "fail .Refused(path, 3)");
    assert_eq!(problems(&refused), [said("Refused")]);
    assert_eq!(helps(&refused), ["name the error it's a case of, as `fail SaveError.Refused(...)`"]);
    assert_eq!(problems(&program(" -> int fails LoadError", "fail .NotFound(path)")), Vec::<String>::new());
}

/// One mistake is told once, not again by what it leads to, nor in the compiler's own names.
#[test]
fn a_mistake_is_told_once_in_the_programs_words() {
    for (program, said) in [
        ("def main(stdout: Screen):\n    pass\n", "`Screen` isn't a type @ Screen"),
        (
            "def limit(size: int, low: int?) -> int:\n    return max(low, size)\n",
            "`max` compares its items with `<`, but an item might be None @ max(low, size)",
        ),
        (
            "def shout(words: dict[str, str]):\n    mut held = words\n    for word, ref item in held.items:\n        item += \"!\"\n",
            "a dict has no field `items` @ held.items",
        ),
        (
            "from std import json\n\nstruct Seat:\n    name: str? = 7\n\ndef saved(seat: Seat) -> str:\n    return json.dumps(seat)\n",
            "`name` should be a str?, but this is an int @ 7",
        ),
        (
            "struct Units:\n    _items: list[int]\n\n    def [](ref self, i: int):\n        return self._items[i]\n\ndef main():\n    mut units = Units(_items=[1])\n    units[0] = 2\n",
            "`[]` gives back an int, so its return type has to be written @ def [](ref self, i: int)",
        ),
    ] {
        assert_eq!(crate::problems_as_written(program), [said], "{program}");
    }
}

/// An `except` handles what the last call before it fails with. An earlier one in the chain that can
/// fail too is told so once, and not of an `else` nobody wrote.
#[test]
fn an_except_after_a_chain_that_fails_on_the_way_is_told_once() {
    for (line, call) in [
        ("opened().send(5) except why: stdout.print(why)", "`opened()`"),
        ("size = opened().size() except Stuck(): 0\n    stdout.print(size)", "`opened()`"),
        ("size = opened().next().size() except Stuck(): 0\n    stdout.print(size)", "`opened()`"),
        ("size = opened().count except Stuck(): 0\n    stdout.print(size)", "`opened()`"),
    ] {
        let program = format!(
            "
error Stuck:
    why: str

struct Box:
    count: int

    def send(self, more: int) fails Stuck:
        if more > self.count: fail Stuck(\"full\")

    def size(self) -> int:
        return self.count

    def next(self) -> Box fails Stuck:
        if self.count == 0: fail Stuck(\"last\")
        return self

def opened() -> Box fails Stuck:
    return Box(count=1).next()?

def main(stdout: Stdout):
    {line}
"
        );
        let found = crate::problems_as_written(&program);
        assert_eq!(found.len(), 1, "{line}: {found:?}");
        assert!(
            found[0].starts_with("`except` goes right after the call it handles @ "),
            "{line}: {found:?}"
        );
        let help = format!(
            "{call} in this can fail: give it a line of its own, as `got = f() except why:`, and use `got` here"
        );
        assert_eq!(helps(&program), [help], "{line}");
    }
}

/// `1 + risky() except why:`: the call in it is what can fail, so it's told to go on a line of its
/// own, and not to add a `?`, after which the `except` would have nothing to handle.
#[test]
fn an_except_after_an_operator_says_which_call_it_handles() {
    let program = |line: &str| {
        format!(
            "
def risky(at: int) -> int fails InvalidValue:
    if at == 0: fail InvalidValue(\"zero\")
    return at

def main(stdout: Stdout) fails InvalidValue:
    {line}
    stdout.print(total)
"
        )
    };
    for (line, call) in [
        ("total = 1 + risky(1) except InvalidValue(): return", "risky(1)"),
        ("total = -risky(2) except InvalidValue(): return", "risky(2)"),
        ("total = risky(3)? + 2 * risky(4) except InvalidValue(): return", "risky(4)"),
    ] {
        let help = format!(
            "`{call}` in this can fail: give it a line of its own, as `got = f() except why:`, and use `got` here"
        );
        assert_eq!(helps(&program(line)), [help], "{line}");
    }
}

/// What's passed with `ref` is changed where it is, so no advice to convert it, or to give a
/// default, could be followed: either makes a new value.
#[test]
fn what_is_passed_with_ref_is_never_told_to_be_converted() {
    let program = r#"
struct Box:
    size: int?

def grow(ref size: float):
    size += 1

def more(ref size: int):
    size += 1

def add(ref sizes: list[int]):
    sizes.append(1)

def main(stdout: Stdout):
    mut speed = 3
    grow(ref speed)
    mut box = Box(size=1)
    more(ref box.size)
    mut every: list[int?] = [None]
    more(ref every[0])
    add(ref every)
    mut words = ["one"]
    more(ref words[0])
    stdout.print(speed, box, every, words)
"#;
    let in_place = "`ref` changes a value where it is, so it can't be converted on the way: ";
    assert_eq!(
        helps(program),
        [
            format!("{in_place}make `speed` a float where it's declared, or pass a name that holds a float"),
            "check it first, as `if box.size is not None:`".to_owned(),
            "give it a name, as `ref found = every[0]`, and check that with `if found is not None:`"
                .to_owned(),
            format!(
                "{in_place}make `every` a list[int] where it's declared, or pass a name that holds a list[int]"
            ),
            format!("{in_place}pass a name that holds an int"),
        ]
    );
    // Neither can a `?` after it, nor a generic type made to hold another type.
    let program = r#"
from std.collections import Deque

def made() -> int fails InvalidValue:
    return int.parse("1")?

def more(ref size: int):
    size += 1

def refill(ref counts: Deque[int]):
    counts.append(1)

def main(stdout: Stdout):
    mut got = made()
    more(ref got)
    mut words = Deque[str]()
    refill(ref words)
    stdout.print(words)
"#;
    assert_eq!(
        helps(program),
        [
            "handle the failure where the value is made, with `?` or `except why:`, so that what's passed with `ref` is the value alone",
            "a generic type's arguments have to be the same on both sides, since a `shared` value or a channel's end is one value, read and written through every name for it: make both a Deque[int], or both a Deque[str]",
        ]
    );
}

/// What a program is sent and what a request sends are text or bytes, and what's neither is told
/// what each is for.
#[test]
fn what_a_program_reads_and_a_request_sends_is_text_or_bytes() {
    let program = |given: &str| {
        format!(
            "
def main(process: Process, net: Net, stdout: Stdout):
    ran = process.run(\"cat\", [], input={given}) except why: return stdout.print(why)
    sent = net.post(\"http://localhost\", body={given}) except why: return stdout.print(why)
    stdout.print(ran, sent)
"
        )
    };
    for fine in ["\"text\"", "\"text\".encode()"] {
        assert_eq!(problems(&program(fine)), [""; 0], "{fine}");
    }
    assert_eq!(
        helps(&program("3")),
        [
            "`input=` is what the program reads from its standard input, as a `str` or `bytes`",
            "a request sends `bytes`, or a `str` as its UTF-8 bytes",
        ]
    );
    // A misspelt name is told once.
    assert_eq!(problems(&program("texxt")).len(), 2);
}

/// The values of a `t"..."` that have no one type are said to be a t-string's, not a list's, and
/// only where something could take them.
#[test]
fn a_template_that_mixes_types_is_said_to_be_one() {
    let program = |line: &str| format!("def main(stdout: Stdout):\n    name = \"ann\"\n    {line}\n");
    let mixed = program("both = t\"{1} and {name}\"\n    stdout.print(len(both.values))");
    let found = problems(&mixed);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("this t-string mixes an int and a str @ "), "{found:?}");
    assert_eq!(
        helps(&mixed),
        [
            "a value has one type: say each one it may hold, as `query: Template[int | str] = ...`, or convert one side, as `str(count)`"
        ]
    );
    let said = program("both: Template[int | str] = t\"{1} and {name}\"\n    stdout.print(len(both.values))");
    assert_eq!(problems(&said), Vec::<String>::new());
    let missing = problems(&program("stdout.prnt(t\"{1} and {name}\")"));
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert!(missing[0].starts_with("`Stdout` has no method `prnt`"), "{missing:?}");
    let inside = problems(&program("stdout.prnt(t\"{1} and {nme}\")"));
    assert_eq!(inside.len(), 2, "{inside:?}");
}

/// The `?` for a name that holds what can fail goes where the name is given it, once. After each
/// use of the name instead, the next round put one there too, and those at the uses were left with
/// nothing to pass up.
#[test]
fn a_question_mark_goes_where_a_name_is_given_what_can_fail() {
    let program = "struct Player:\n    name: str\n    level: int\n\ndef found(name: str) -> Player fails InvalidValue:\n    if name == \"\":\n        fail InvalidValue(\"nobody\")\n    return Player(name=name, level=3)\n\ndef told(name: str) -> str fails InvalidValue:\n    player = found(name)\n    if player.level < 5:\n        return player.name\n    return f\"{player.name}: {player.level}\"\n";
    let mended = fixed(program);
    assert_eq!(mended, program.replace("player = found(name)", "player = found(name)?"));
    assert_eq!(problems(&mended), Vec::<String>::new());
}

/// What to write in place of a `case` that names a constant, or has brackets round its one pattern.
#[test]
fn a_case_for_a_constant_or_in_brackets_says_what_to_write() {
    let program = |case: &str| {
        format!(
            "LIMIT = 3\n\ndef main(stdout: Stdout):\n    count = LIMIT + 1\n    match count:\n        case {case}: stdout.print(1)\n        case _: stdout.print(2)\n"
        )
    };
    let constant = program("LIMIT");
    assert_eq!(
        problems(&constant),
        ["this case can't match: the value is an int, never `LIMIT` @ case LIMIT:"]
    );
    assert_eq!(helps(&constant), ["to compare with a constant, write `case other if other == LIMIT:`"]);
    let bracketed = program("(4 | 5)");
    assert_eq!(problems(&bracketed), ["this pattern is a tuple, but the value is an int @ case (4 | 5):"]);
    assert_eq!(helps(&bracketed), ["brackets around one pattern make a tuple of it: write it without them"]);
}
