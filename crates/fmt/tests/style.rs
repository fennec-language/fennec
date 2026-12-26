//! The style itself: each case is messy input and the one way it's formatted.

/// Checks `input` formats to `expected`, and that `expected` is already formatted.
#[track_caller]
pub(crate) fn check(input: &str, expected: &str) {
    assert_eq!(fennec_fmt::format(input), Ok(expected.to_owned()));
    assert_eq!(fennec_fmt::format(expected), Ok(expected.to_owned()), "formatting twice changed it");
}

#[test]
fn spaces_go_around_operators_and_after_commas() {
    check(
        "def f(a:int,b:int)->int:\n    x=-a+b*2**-3//4%5\n    y = a  if a>b  else -(b)\n    x+=1\n    return x\n",
        "def f(a: int, b: int) -> int:\n    x = -a + b * 2 ** -3 // 4 % 5\n    y = a if a > b else -(b)\n    x += 1\n    return x\n",
    );
    check(
        "def f(ref x: int):\n    x//=2\n    x%=3\n    x**=2\n    x<<=1\n    x^=1\n",
        "def f(ref x: int):\n    x //= 2\n    x %= 3\n    x **= 2\n    x <<= 1\n    x ^= 1\n",
    );
    check(
        "def f(xs: list[int]):\n    ok = not xs and 3 not in xs or xs is not None\n",
        "def f(xs: list[int]):\n    ok = not xs and 3 not in xs or xs is not None\n",
    );
}

#[test]
fn calls_indexes_and_attributes_hug() {
    check(
        "def f(xs: list[int]):\n    g (xs [0], xs [1 : 3], xs[-2 :], xs[: 2]) . h ( )\n",
        "def f(xs: list[int]):\n    g(xs[0], xs[1:3], xs[-2:], xs[:2]).h()\n",
    );
    check(
        "def f(p: Player?):\n    p ?. name\n    load() ? from Failed(why = \"x\")\n",
        "def f(p: Player?):\n    p?.name\n    load()? from Failed(why=\"x\")\n",
    );
}

#[test]
fn keyword_arguments_hug_their_equals() {
    check(
        "def f():\n    Vec3(x = 1.0, y = 2.0)\n    sorted(names, key = name => len(name))\n",
        "def f():\n    Vec3(x=1.0, y=2.0)\n    sorted(names, key=(name) => len(name))\n",
    );
}

#[test]
fn literals_lambdas_and_comprehensions() {
    check(
        "def f(xs: list[int]):\n    a = [ 1,2 ]\n    b = {1:2,3:4}\n    c = {1,2}\n    d = ( 1, )\n    e = (a,b)=>a+b\n    [x*x for x in xs if x>0]\n",
        "def f(xs: list[int]):\n    a = [1, 2]\n    b = {1: 2, 3: 4}\n    c = {1, 2}\n    d = (1,)\n    e = (a, b) => a + b\n    [x * x for x in xs if x > 0]\n",
    );
}

#[test]
fn operator_methods_and_generics_are_written_tight() {
    check(
        "struct Grid[T :Shape]:\n    cells: list[T]\n\n    def + (self, other: Grid[T]):\n        self\n\n    def [] = (ref self, at: int, value: T):\n        pass\n",
        "struct Grid[T: Shape]:\n    cells: list[T]\n\n    def +(self, other: Grid[T]):\n        self\n\n    def []=(ref self, at: int, value: T):\n        pass\n",
    );
}

/// A method named by a keyword, like `def in`, is written tight like an operator's.
#[test]
fn a_keyword_method_name_is_written_tight() {
    check(
        "struct Span:\n    low: int\n\n    def in (self, n: int) -> bool:\n        return self.low <= n\n",
        "struct Span:\n    low: int\n\n    def in(self, n: int) -> bool:\n        return self.low <= n\n",
    );
}

/// A keyword after a `.` is a name, written tight as one: `u8.from(x)`, and `def from` too.
#[test]
fn a_keyword_after_a_dot_is_written_as_a_name() {
    check(
        "extend u8:\n    def from (x: int) -> u8:\n        return u8(x)\n\ndef f() -> u8:\n    return u8.from (3) else u8.from(4)\n",
        "extend u8:\n    def from(x: int) -> u8:\n        return u8(x)\n\ndef f() -> u8:\n    return u8.from(3) else u8.from(4)\n",
    );
}

#[test]
fn short_match_arms_sit_on_one_line() {
    check(
        "def area(shape: Shape):\n    match shape :\n        case .Circle(radius):PI*radius*radius\n        case -1 : 0.0\n        case _:\n            0.0\n",
        "def area(shape: Shape):\n    match shape:\n        case .Circle(radius): PI * radius * radius\n        case -1: 0.0\n        case _: 0.0\n",
    );
}

/// What keeps a `case` with one statement a block: a comment in it, a `:` of the statement's own, a
/// second statement, or a line that doesn't fit.
#[test]
fn a_case_that_reads_badly_on_one_line_stays_a_block() {
    let head = "def f(x: int):\n    match x:\n";
    for body in [
        "        case 1:\n            # Said here.\n            one()\n        case _: two()\n",
        "        case 1:  # Said here.\n            one()\n        case _: two()\n",
        "        case 1:\n            one()\n            # Said after.\n        case _: two()\n",
        "        case _:\n            one()\n            # Said after.\n",
        "        case 1:\n            if ready: return\n        case _: two()\n",
        "        case 1:\n            one() except .Gone(): return\n        case _: two()\n",
        "        case 1:\n            one()\n            two()\n        case _: two()\n",
        "        case 1:\n            match y:\n                case _: two()\n        case _: two()\n",
    ] {
        check(&format!("{head}{body}"), &format!("{head}{body}"));
    }
    // A comment about the next `case` isn't in the one above it, and one after the statement stays
    // after it.
    check(
        &format!(
            "{head}        case 1:\n            one()  # why\n        # The rest.\n        case _:\n            two()\n"
        ),
        &format!("{head}        case 1: one()  # why\n        # The rest.\n        case _: two()\n"),
    );
}

/// A comment between a `case`'s column and its body's isn't in the body, so the body joins its
/// `case` the first time, and formatting again changes nothing.
#[test]
fn a_comment_short_of_the_body_is_after_it() {
    let head = "def main(stdout: Stdout):\n    match x:\n        case _:\n            one()\n";
    check(
        &format!("{head}          # short\n"),
        "def main(stdout: Stdout):\n    match x:\n        case _: one()\n        # short\n",
    );
}

/// A line as deep as a program may nest can't break: the brackets it breaks in are one level more.
/// That's said for what it is, not as a bug in the formatter.
#[test]
fn a_line_with_no_room_to_nest_is_left_alone() {
    let source =
        |depth: usize| format!("def main():\n    _ = world {}enemies.remove(near)\n", "- ".repeat(depth));
    let deepest = (900..fennec_syntax::NESTING_LIMIT)
        .rev()
        .map(source)
        .find(|source| fennec_syntax::parse(source).is_ok())
        .expect("one of these parses");
    assert_eq!(fennec_fmt::format(&deepest), Err(fennec_fmt::Error::TooDeep));
}

/// `case` arms under `except why:` are a match's arms, formatted exactly as they are under
/// `match`, and each form of `except` keeps its form, spaced as the rest are.
#[test]
fn except_arms_format_as_match_arms() {
    let head = "def main(stdout: Stdout):\n";
    check(
        &format!(
            "{head}    got = risky(True)  except  why :\n        case .NotFound():0\n        case   _:\n            stdout.print(why)\n            -1\n    return\n"
        ),
        &format!(
            "{head}    got = risky(True) except why:\n        case .NotFound(): 0\n        case _:\n            stdout.print(why)\n            -1\n    return\n"
        ),
    );
    // The same arms under `match` come out the same.
    check(
        &format!(
            "{head}    got = match why :\n        case .NotFound():0\n        case   _:\n            -1\n    return\n"
        ),
        &format!("{head}    got = match why:\n        case .NotFound(): 0\n        case _: -1\n    return\n"),
    );
    // Any failure named, with a block; one case on the line, giving a value or leaving; a bare
    // call's; and a `with` source's cleanup.
    for (written, formatted) in [
        (
            "    small = risky(9) except why:\n        stdout.print(why.why)\n        0\n",
            "    small = risky(9) except why:\n        stdout.print(why.why)\n        0\n",
        ),
        ("    port = risky(7)except Big():8080\n", "    port = risky(7) except Big(): 8080\n"),
        ("    x = load(1)  except  .Empty() :  return\n", "    x = load(1) except .Empty(): return\n"),
        ("    x = load(1) except .Long(size): size\n", "    x = load(1) except .Long(size): size\n"),
        ("    act(2) except why :\n        _ = why.why\n", "    act(2) except why:\n        _ = why.why\n"),
        (
            "    lend 1 except :\n        stdout.print(\"rolled back\")\n",
            "    lend 1 except:\n        stdout.print(\"rolled back\")\n",
        ),
    ] {
        check(&format!("{head}{written}    return\n"), &format!("{head}{formatted}    return\n"));
    }
    // A line with `except` isn't broken at its operators, which would change what `except` covers,
    // as a line with `else` isn't.
    let long = "    total = load(3) + load(4) + load(5) + load(6) + load(7) + load(8) + load(9) + load(10) + load(11) except Bad(): 0\n";
    let split = "    total = load(3) + load(4) + load(5) + load(6) + load(7) + load(8) + load(9) + load(10) + load(\n        11,\n    ) except Bad(): 0\n";
    check(&format!("{head}{long}    return\n"), &format!("{head}{split}    return\n"));
}

#[test]
fn soft_keywords_get_their_spaces() {
    check(
        "struct Score:\n    value: int where(value >= 0)\n",
        "struct Score:\n    value: int where (value >= 0)\n",
    );
    check(
        "def f(x: int):\n    match -x:\n        case(a, b): a\n",
        "def f(x: int):\n    match -x:\n        case (a, b): a\n",
    );
    // What starts a value after `lend` is lent, whatever it starts with, and it's a name elsewhere.
    for value in ["(1, 2)", "[1]", "{1}", "-1", ".Open"] {
        let written = format!("def f() -> with int:\n    lend {value}\n");
        check(&written, &written);
        check(&written.replace("lend ", "lend"), &written);
    }
    check(
        "def f(lend: list[int]) -> int:\n    return lend [0]-lend.len()\n",
        "def f(lend: list[int]) -> int:\n    return lend[0] - lend.len()\n",
    );
}

#[test]
fn blocks_indent_four_spaces() {
    check(
        "def f(x: int):\n  if x > 0:\n          return 1\n  elif x < 0:\n   return -1\n  else:\n    return 0\n",
        "def f(x: int):\n    if x > 0:\n        return 1\n    elif x < 0:\n        return -1\n    else:\n        return 0\n",
    );
}

#[test]
fn declarations_get_one_blank_line_around_them() {
    check(
        "from std.math import Vec3\nfrom std.collections import Id\ntype EnemyId = Id[Enemy]\nstruct A:\n    x: int\n    def get(self):\n        self.x\n    def set(ref self, x: int):\n        self.x = x\n\n\n\nerror Gone:\n    id: int\ndef main(stdout: Stdout):\n    pass\ntest \"it works\":\n    pass\n",
        "from std.collections import Id\nfrom std.math import Vec3\ntype EnemyId = Id[Enemy]\n\nstruct A:\n    x: int\n\n    def get(self):\n        self.x\n\n    def set(ref self, x: int):\n        self.x = x\n\nerror Gone:\n    id: int\n\ndef main(stdout: Stdout):\n    pass\n\ntest \"it works\":\n    pass\n",
    );
}

/// An annotation goes right above what it's on: the blank line a declaration gets goes above
/// its annotations, and none comes between them.
#[test]
fn an_annotation_stays_on_the_line_above_its_def() {
    check(
        "from std.math import Vec3\n@hot\ndef step(n: int) -> int:\n    return n\n## Moves.\n@hot\ndef other(n: int) -> int:\n    return n\n",
        "from std.math import Vec3\n\n@hot\ndef step(n: int) -> int:\n    return n\n\n## Moves.\n@hot\ndef other(n: int) -> int:\n    return n\n",
    );
    check("struct S:\n    @skip\n    x = 0\n    y = 1\n", "struct S:\n    @skip\n    x = 0\n    y = 1\n");
}

#[test]
fn blank_lines_inside_blocks_are_kept_but_never_doubled() {
    check(
        "def f():\n\n\n    a = 1\n\n\n\n    b = 2\n    def inner():\n        pass\n    c = 3\n\n\n",
        "def f():\n    a = 1\n\n    b = 2\n    def inner():\n        pass\n    c = 3\n",
    );
}

#[test]
fn interfaces_keep_their_signatures_together() {
    check(
        "interface Shape:\n    def area(self) -> float\n    def name(self) -> str\n",
        "interface Shape:\n    def area(self) -> float\n    def name(self) -> str\n",
    );
}

#[test]
fn doc_comments_stay_with_what_they_document() {
    check(
        "## The module.\nimport std.collections\n## A point.\nstruct Point:\n    ## Across.\n    x: int\n    ## Moves it.\n    def move(ref self):\n        pass\n## Runs it.\ndef main(stdout: Stdout):\n    pass\n",
        "## The module.\nimport std.collections\n\n## A point.\nstruct Point:\n    ## Across.\n    x: int\n\n    ## Moves it.\n    def move(ref self):\n        pass\n\n## Runs it.\ndef main(stdout: Stdout):\n    pass\n",
    );
}

#[test]
fn comments_get_a_space_after_the_hash() {
    check(
        "#!odd   spacing  \n#no space\ndef f():  #   trailing   \n    pass\n",
        "#!odd   spacing\n# no space\ndef f():  #   trailing\n    pass\n",
    );
}

#[test]
fn trailing_comments_get_two_spaces_and_no_lining_up() {
    check(
        "def f():\n    x = 1 # one\n    longer = 2      # two\n\n    y = 3     # alone\n",
        "def f():\n    x = 1  # one\n    longer = 2  # two\n\n    y = 3  # alone\n",
    );
}

#[test]
fn own_line_comments_follow_their_column_between_blocks() {
    check(
        "def f(x: int):\n    if x:\n        a()\n        # still inside\n    # after the if\n    b()\n# after f\ndef g():\n    pass\n    # end of g\n# end of file\n",
        "def f(x: int):\n    if x:\n        a()\n        # still inside\n    # after the if\n    b()\n\n# after f\ndef g():\n    pass\n    # end of g\n# end of file\n",
    );
}

#[test]
fn long_lists_break_one_item_per_line_with_a_trailing_comma() {
    let long = "def f():\n    stdout.print(first_long_argument_name_here, second_long_argument_name_here, third_long_argument(1, 2, 3))\n";
    check(
        long,
        "def f():\n    stdout.print(\n        first_long_argument_name_here,\n        second_long_argument_name_here,\n        third_long_argument(1, 2, 3),\n    )\n",
    );
}

#[test]
fn breaking_starts_from_the_outside() {
    check(
        "def f():\n    outer(aaaaaaaaaaaaaaaaaaaaaaaaa, inner(bbbbbbbbbbbbbbbbbbbbbbbbbbbbb, ccccccccccccccccccccccccccccc, ddddddddddddddddddddddddd))\n",
        "def f():\n    outer(\n        aaaaaaaaaaaaaaaaaaaaaaaaa,\n        inner(\n            bbbbbbbbbbbbbbbbbbbbbbbbbbbbb,\n            ccccccccccccccccccccccccccccc,\n            ddddddddddddddddddddddddd,\n        ),\n    )\n",
    );
}

/// Two calls alike on a line too long for it: each breaks, not only the second, which crossed the
/// width, so the two still read alike. A part calling something else keeps to its line where it
/// fits, as `open` does.
#[test]
fn parts_of_a_line_written_alike_break_alike() {
    check(
        "def f():\n    with launch((inbox) => squares(inbox, answers.sender()))?, launch((inbox) => squares(inbox, answers.sender()))? as left, right:\n        pass\n",
        "def f():\n    with launch(\n        (inbox) => squares(inbox, answers.sender()),\n    )?, launch(\n        (inbox) => squares(inbox, answers.sender()),\n    )? as left, right:\n        pass\n",
    );
    check(
        "def f():\n    with open(path)?, launch((inbox) => squares(inbox, answers.sender(), file, more_arguments_here))? as file, left:\n        pass\n",
        "def f():\n    with open(path)?, launch(\n        (inbox) => squares(inbox, answers.sender(), file, more_arguments_here),\n    )? as file, left:\n        pass\n",
    );
}

/// A `with` or a `lock` of several values too long for a line goes in brackets, a line each, whether
/// it was written so or not, and with names or none.
#[test]
fn a_with_too_long_for_a_line_goes_in_brackets() {
    let broken = "def f():\n    with (\n        open(path)? as file,\n        launch((inbox) => squares(inbox, answers.sender(), file, more_arguments))? as left,\n    ):\n        pass\n";
    check(
        "def f():\n    with open(path)? as file, launch((inbox) => squares(inbox, answers.sender(), file, more_arguments))? as left:\n        pass\n",
        broken,
    );
    check(broken, broken);
    check(
        "def f():\n    with launch(() => work(1, jobs.inbox(), results.sender()))?, launch(() => work(2, jobs.inbox(), results.sender()))?:\n        pass\n",
        "def f():\n    with (\n        launch(() => work(1, jobs.inbox(), results.sender()))?,\n        launch(() => work(2, jobs.inbox(), results.sender()))?,\n    ):\n        pass\n",
    );
    check(
        "def f():\n    total = lock players_in_the_first_room as ref first_players, players_in_the_second_room as ref second_players:\n        pass\n",
        "def f():\n    total = lock (\n        players_in_the_first_room as ref first_players,\n        players_in_the_second_room as ref second_players,\n    ):\n        pass\n",
    );
}

/// One that fits has none, unless a comment in them needs the lines. Brackets that hold less than
/// all of it are a tuple's or a value's, and stay.
#[test]
fn a_with_that_fits_has_no_brackets() {
    check(
        "def f():\n    with (\n        open(a) as x,\n        open(b) as ref y,\n    ): pass\n    lock (a as x, b as ref y): pass\n    lock (ref a, b,): pass\n    lock ref a: pass\n    with (open(a) as x): pass\n",
        "def f():\n    with open(a) as x, open(b) as ref y:\n        pass\n    lock a as x, b as ref y:\n        pass\n    lock ref a, b:\n        pass\n    lock ref a:\n        pass\n    with open(a) as x:\n        pass\n",
    );
    let kept = "def f():\n    with (\n        open(a) as x,  # the first\n        # and the second\n        open(b) as y,\n    ):\n        pass\n    with (a, b) as pair:\n        pass\n    with (a,):\n        pass\n    lock (\n        a as x,  # the first\n        b as y,\n    ):\n        pass\n    lock(1)\n";
    check(kept, kept);
}

#[test]
fn long_signatures_break_their_parameters() {
    check(
        "def spawn_enemy(world: World, position: Vec3, velocity: Vec3, health: int, display_name: str) -> EnemyId?:\n    pass\n",
        "def spawn_enemy(\n    world: World,\n    position: Vec3,\n    velocity: Vec3,\n    health: int,\n    display_name: str,\n) -> EnemyId?:\n    pass\n",
    );
}

#[test]
fn lists_that_fit_join_even_with_a_trailing_comma() {
    check("def f():\n    g(\n        1,\n        2\n    )\n", "def f():\n    g(1, 2)\n");
    check("def f():\n    g(1, 2,)\n", "def f():\n    g(1, 2)\n");
    check("def f():\n    t = (\n        1,\n    )\n", "def f():\n    t = (1,)\n");
}

/// `xs[t,]` indexes with the tuple `(t,)`, so its comma stays, as a one-item tuple's does.
#[test]
fn an_index_by_a_one_item_tuple_keeps_its_comma() {
    check("def f():\n    xs[t,]\n", "def f():\n    xs[t,]\n");
    check("def f():\n    xs[t ,]\n", "def f():\n    xs[t,]\n");
    check("def f():\n    xs[\n        t,\n    ]\n", "def f():\n    xs[t,]\n");
    check("def f():\n    xs[t, u,]\n", "def f():\n    xs[t, u]\n");
    let long_name = "a".repeat(90);
    check(
        &format!("def f():\n    xs[{long_name}.count,]\n"),
        &format!("def f():\n    xs[\n        {long_name}.count,\n    ]\n"),
    );
}

#[test]
fn no_comma_is_added_where_the_parser_wouldnt_take_one() {
    let long_name = "a".repeat(90);
    check(
        &format!("def f():\n    [{long_name} for x in xs]\n"),
        &format!("def f():\n    [\n        {long_name}\n        for x in xs\n    ]\n"),
    );
    check(
        &format!("def f():\n    xs[{long_name}.count]\n"),
        &format!("def f():\n    xs[\n        {long_name}.count\n    ]\n"),
    );
    check(
        &format!("def f():\n    x = ({long_name}.count)\n"),
        &format!("def f():\n    x = (\n        {long_name}.count\n    )\n"),
    );
}

#[test]
fn comments_inside_brackets_keep_the_list_broken() {
    check(
        "def f():\n    xs = [  # numbers\n        1,  # one\n        2\n        # last\n    ]\n    g(a, # first\n      b)\n",
        "def f():\n    xs = [  # numbers\n        1,  # one\n        2,\n        # last\n    ]\n    g(\n        a,  # first\n        b,\n    )\n",
    );
}

#[test]
fn a_comment_inside_an_item_breaks_the_line_there() {
    check(
        "def f():\n    g(a +  # why\n      b)\n",
        "def f():\n    g(\n        a\n        +  # why\n        b,\n    )\n",
    );
}

#[test]
fn files_end_with_one_newline() {
    check("\n\n\ndef f():\n    pass", "def f():\n    pass\n");
    check("", "");
    check("# just a comment", "# just a comment\n");
}

#[test]
fn syntax_errors_are_reported_not_formatted() {
    assert!(matches!(fennec_fmt::format("def f(:\n"), Err(fennec_fmt::Error::Syntax(_))));
    assert!(matches!(fennec_fmt::format("def f():\n\tpass\n"), Err(fennec_fmt::Error::Syntax(_))));
}

#[test]
fn files_always_use_line_feeds() {
    check("def f():\r\n  pass\r\n", "def f():\n    pass\n");
    check(
        "def f():\r\n    x = \"\"\"\r\n        a\r\n\r\n        \"\"\"\r\n",
        "def f():\n    x = \"\"\"\n        a\n\n        \"\"\"\n",
    );
}

#[test]
fn a_lone_list_argument_hugs_its_call() {
    check(
        "def f():\n    text = \"\\n\".join([\"first line of the file\", \"second line of the file\", \"the third line of the file\"])\n",
        "def f():\n    text = \"\\n\".join([\n        \"first line of the file\",\n        \"second line of the file\",\n        \"the third line of the file\",\n    ])\n",
    );
}

#[test]
fn a_body_too_long_for_its_line_moves_below_it() {
    check(
        "def f(x: int):\n    match x:\n        case 1: stdout.print(f\"the problem is on line {line}, column {column}, look there right now!\")\n        case _: pass\n",
        "def f(x: int):\n    match x:\n        case 1:\n            stdout.print(f\"the problem is on line {line}, column {column}, look there right now!\")\n        case _: pass\n",
    );
}

#[test]
fn enum_case_defaults_keep_their_spaces() {
    check(
        "enum Move:\n    Wait(turns=1)\n    Step(dir: Dir, count: int=1)\n\ndef f():\n    Move.Wait(turns = 2)\n",
        "enum Move:\n    Wait(turns = 1)\n    Step(dir: Dir, count: int = 1)\n\ndef f():\n    Move.Wait(turns=2)\n",
    );
}

#[test]
fn guard_clauses_sit_on_one_line_and_other_bodies_dont() {
    check(
        "def f(x: int) -> int:\n    if x < 0:\n        return 0\n    if x > 9: fail TooBig(x)\n    if x == 5:\n        return 5\n    else:\n        return 6\n    if x == 3: return 3\n    elif x == 4: return 4\n    for i in range(3): print(i)\n    while True:\n        break\n    if x == 7:  # why\n        return 7\n    if x == 8:\n        # explain\n        return 8\n    return x\n",
        "def f(x: int) -> int:\n    if x < 0: return 0\n    if x > 9: fail TooBig(x)\n    if x == 5:\n        return 5\n    else:\n        return 6\n    if x == 3:\n        return 3\n    elif x == 4:\n        return 4\n    for i in range(3):\n        print(i)\n    while True:\n        break\n    if x == 7:  # why\n        return 7\n    if x == 8:\n        # explain\n        return 8\n    return x\n",
    );
}

#[test]
fn imports_are_sorted_with_std_first() {
    check(
        "## The module.\nfrom physics import Body, Air\nimport std.collections\n\n# about math\nfrom std.math import Vec3, Mat4  # vectors\nfrom enemies import Orc\ndef main(stdout: Stdout):\n    pass\n",
        "## The module.\nimport std.collections\n# about math\nfrom std.math import Mat4, Vec3  # vectors\n\nfrom enemies import Orc\nfrom physics import Air, Body\n\ndef main(stdout: Stdout):\n    pass\n",
    );
}

#[test]
fn long_statements_break_before_their_loosest_operators() {
    check(
        "def f(enemy: Enemy, world: World) -> int:\n    total_damage_dealt_this_frame = enemy.base_damage * enemy.level_multiplier + world.global_bonus_damage - enemy.armor\n    if enemy.health_points_remaining > 0 and enemy.is_visible_to_the_player and not world.paused_by_menu:\n        return enemy.base_damage * enemy.level_multiplier + world.global_bonus_damage - enemy.armor_value\n    x = [score for score in all_the_scores_in_this_world if score > minimum_score_needed_to_qualify_here]\n    return 0\n",
        "def f(enemy: Enemy, world: World) -> int:\n    total_damage_dealt_this_frame = (\n        enemy.base_damage * enemy.level_multiplier + world.global_bonus_damage - enemy.armor\n    )\n    if (\n        enemy.health_points_remaining > 0\n        and enemy.is_visible_to_the_player\n        and not world.paused_by_menu\n    ):\n        return (\n            enemy.base_damage * enemy.level_multiplier\n            + world.global_bonus_damage\n            - enemy.armor_value\n        )\n    x = [\n        score\n        for score in all_the_scores_in_this_world\n        if score > minimum_score_needed_to_qualify_here\n    ]\n    return 0\n",
    );
}

#[test]
fn lists_of_plain_literals_fill_their_lines() {
    check(
        "def f() -> list[float]:\n    m = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.5, -3.0, 4.25, 100.0]\n    names = [\"ash\", \"kit\", \"vex\", \"bramble\", \"fennec\", \"orc\", \"goblin\", \"troll\", \"dragon\", \"wyvern\", \"imp\"]\n    return m\n",
        "def f() -> list[float]:\n    m = [\n        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.5, -3.0,\n        4.25, 100.0,\n    ]\n    names = [\n        \"ash\", \"kit\", \"vex\", \"bramble\", \"fennec\", \"orc\", \"goblin\", \"troll\", \"dragon\", \"wyvern\",\n        \"imp\",\n    ]\n    return m\n",
    );
}

/// A list of literals with a comment of its own, after its last item or its `[`, goes one item a
/// line, keeping the comment, as filling its lines would leave it out.
#[test]
fn lists_of_plain_literals_with_a_comment_of_their_own_go_one_a_line() {
    check(
        "def f():\n    return [1, 2,\n    # x\n    ]\n",
        "def f():\n    return [\n        1,\n        2,\n        # x\n    ]\n",
    );
    check(
        "def f():\n    return [  # numbers\n        1, 2]\n",
        "def f():\n    return [  # numbers\n        1,\n        2,\n    ]\n",
    );
}

/// A line with a one-line `except` that doesn't fit moves the value after its `:` under it, as a
/// body goes under `if`, and an empty bracket never breaks: it broke as `.Other(` with `): []`
/// on the next line, the one place left to break a line with `except` on it (#3003). Both forms
/// are one tree.
#[test]
fn a_long_except_moves_its_value_under_it_and_an_empty_bracket_never_breaks() {
    check(
        "def sources(fs: Fs, folder: str) -> list[str]:\n    found = fs.walk(folder) except .NotFound() | .PermissionDenied() | .AlreadyExists() | .Other(\n    ): []\n    return found\n",
        "def sources(fs: Fs, folder: str) -> list[str]:\n    found = fs.walk(folder) except .NotFound() | .PermissionDenied() | .AlreadyExists() | .Other():\n        []\n    return found\n",
    );
    // A call broken before the `except` leaves it on a short line, where the value stays.
    let broken = "def due(stdout: Stdout):\n    moment = Time.of(\n        year=2026,\n        month=11,\n        day=30,\n        hour=21,\n        minute=55,\n        second=56,\n        nanosecond=0,\n    ) except InvalidValue(): Time()\n    stdout.print(moment)\n";
    check(broken, broken);
    // One that fits stays on its line.
    let fits = "def read(fs: Fs) -> str:\n    return fs.read_text(\"notes.txt\") except .NotFound(): \"\"\n";
    check(fits, fits);
}

/// A one-line body that moves under its `if` is written as it would be on a line of its own, so a
/// long `except` in it moves its value under it in the same pass. It went down whole, 101
/// characters wide, and only a second pass broke it.
#[test]
fn a_body_moved_under_its_if_breaks_its_long_except_in_one_pass() {
    check(
        "def ratio(text: str) -> float:\n    got = 1.0\n    if text == \"\": got = parse(text) except InvalidValue(): the_default_ratio_for_an_empty_text * the_scale_for_the_screen\n    return got\n",
        "def ratio(text: str) -> float:\n    got = 1.0\n    if text == \"\":\n        got = parse(text) except InvalidValue():\n            the_default_ratio_for_an_empty_text * the_scale_for_the_screen\n    return got\n",
    );
    // The case the fuzzer found.
    check(
        "def f(t: str) -> int:\n    if t == \"\": r(\"nan\") except Invae(): not not not not not not not not not not not not not not not not 10.0\n    return 0\n",
        "def f(t: str) -> int:\n    if t == \"\":\n        r(\"nan\") except Invae():\n            not not not not not not not not not not not not not not not not 10.0\n    return 0\n",
    );
}

/// Only a declaration with a body gets a blank line each side at the top level. A typed constant
/// has a `:` too, and was set apart from the constants around it, so a group of them couldn't be
/// kept together (#3003).
#[test]
fn typed_constants_stay_with_the_constants_around_them() {
    check(
        "READY = True\nNAME = \"fennec\"\nTYPED: float = 1.5\nWORDS = [\"a\", \"b\"]\n\ndef main(stdout: Stdout):\n    stdout.print(NAME)\n",
        "READY = True\nNAME = \"fennec\"\nTYPED: float = 1.5\nWORDS = [\"a\", \"b\"]\n\ndef main(stdout: Stdout):\n    stdout.print(NAME)\n",
    );
    check(
        "LIMIT: int = 3\nexport struct Point:\n    x = 0\nSCALE: float = 2.0\n",
        "LIMIT: int = 3\n\nexport struct Point:\n    x = 0\n\nSCALE: float = 2.0\n",
    );
}

/// The brackets around what a `return` gives, or what several names are given, come off, and go
/// around values too long for one line. They stay where they show where a value ends, around a
/// tuple of one, under one name, and where a comment is in them.
#[test]
fn values_a_return_or_several_names_are_given_need_no_brackets() {
    check(
        "def f():\n    # Swapped.\n    (front, back) = (back, front)\n    low, high = (\n        1,\n        2,\n    )\n    if a: return (1, (2, 3))\n    return (min(xs), {1: 2},)\n",
        "def f():\n    # Swapped.\n    front, back = back, front\n    low, high = 1, 2\n    if a: return 1, (2, 3)\n    return min(xs), {1: 2}\n",
    );
    let broken = "def f():\n    first, second = (\n        something_long_to_call(with_its, several, arguments),\n        something_long_to_call(with_its, other, arguments),\n    )\n    return (\n        something_long_to_call(with_its, several, arguments),\n        something_long_to_call(with_its, other, arguments),\n    )\n";
    check(broken, broken);
    check(
        "def f():\n    return something_long_to_call(with_its, several, arguments), something_long_to_call(with_its, other, arguments)\n",
        "def f():\n    return (\n        something_long_to_call(with_its, several, arguments),\n        something_long_to_call(with_its, other, arguments),\n    )\n",
    );
    let kept = "def f():\n    point = (3, 4)\n    (one,) = (1,)\n    a, b = (1 if c else 2, 3)\n    a, b = (g() else 1, 2)\n    a, b = f(1, 2)\n    x = g() else return (1, 2)\n    lines = (word for a, b in pairs)\n    a, b = (\n        1,  # the first\n        2,\n    )\n    return (1, 2)[0]\n";
    check(kept, kept);
}

/// The comment went in the brackets and after them, so the whole file was left as it was.
#[test]
fn several_values_keep_the_comment_after_them() {
    let (first, second) =
        ("made_this_out_of(many, different, things)", "and_this_one_out_of(quite, a, few, more)");
    check(
        &format!("def f():\n    left, right = {first}, {second}  # both\n    return\n"),
        &format!(
            "def f():\n    left, right = (\n        {first},\n        {second},\n    )  # both\n    return\n"
        ),
    );
}

/// `lend` is a statement, as `return` is, not a call: `lend (a, b)` lost its space, and one too long
/// for its line got a comma that made it a tuple, so the whole file was left as it was.
#[test]
fn lend_is_a_statement() {
    for line in ["lend (a, b)", "lend [a]", "lend {}", "lend .Red", "lend -3", "lend not a", "lend a except:"]
    {
        let source = format!("def f() -> with int:\n    {line}\n");
        let source = if line.ends_with(':') { format!("{source}        pass\n") } else { source };
        check(&source, &source);
    }
    let (many, few) = ("made_this_out_of(many, different, things)", "and_this_one_out_of(a, few)");
    check(
        &format!("def f() -> with int:\n    lend ({many} if many else {few}) except:\n        pass\n"),
        &format!(
            "def f() -> with int:\n    lend (\n        {many} if many else {few}\n    ) except:\n        pass\n"
        ),
    );
    check(
        &format!("def f() -> with int:\n    lend {many} + {few} + {many} except:\n        pass\n"),
        &format!(
            "def f() -> with int:\n    lend (\n        {many}\n        + {few}\n        + {many}\n    ) except:\n        pass\n"
        ),
    );
    check(
        "def f():\n    lend = 3\n    g(lend(a), lend[0])\n",
        "def f():\n    lend = 3\n    g(lend(a), lend[0])\n",
    );
}

/// A comprehension too long for a line has its `for` and its `if` on lines of their own, never
/// broken between the names its `for` gives. A long `if` breaks before its operators, a level deeper.
#[test]
fn a_long_comprehension_breaks_before_its_for_and_its_if() {
    check(
        "def f(items: list[int]):\n    first = [item + items[0] + (items[at - 1] if at > 0 else 0) for at, item in enumerate(items) if at % 3 > 0]\n",
        "def f(items: list[int]):\n    first = [\n        item + items[0] + (items[at - 1] if at > 0 else 0)\n        for at, item in enumerate(items)\n        if at % 3 > 0\n    ]\n",
    );
    // What fits on one line inside the brackets stays on it.
    check(
        "def f(items: list[int]):\n    second = {place: items[0] + (items[place - 1] if place > 0 else 0) for place, item in enumerate(items)}\n",
        "def f(items: list[int]):\n    second = {\n        place: items[0] + (items[place - 1] if place > 0 else 0) for place, item in enumerate(items)\n    }\n",
    );
    check(
        "def f(notes: list[Note], words: str):\n    show(note for _, note in notes.items() if words == \"\" or note.title.find(words) is not None or note.body.lower().find(words) is not None)\n",
        "def f(notes: list[Note], words: str):\n    show(\n        note\n        for _, note in notes.items()\n        if words == \"\"\n            or note.title.find(words) is not None\n            or note.body.lower().find(words) is not None\n    )\n",
    );
    // A comment between its names stays where it is.
    check(
        "def f(items: list[int]):\n    [at + item for at, # where it is\n    item in enumerate(items)]\n",
        "def f(items: list[int]):\n    [\n        at + item\n        for at,  # where it is\n        item in enumerate(items)\n    ]\n",
    );
}
