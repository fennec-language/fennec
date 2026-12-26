//! Working constants out while compiling, through the IR: what each gives, written back as a
//! literal, and what's left for the program to work out when it starts.

use fennec_ir::eval::{Worked, Written, constant_literal, work_out};

/// Each constant of `source`, worked out within `steps`, with its value written as a literal.
fn worked(source: &str, steps: u64) -> Vec<(String, String)> {
    let mut module = match fennec_syntax::parse(source) {
        Ok(module) => module,
        Err(problem) => return vec![("parsing".to_owned(), problem.message)],
    };
    let signatures = match fennec_check::check_and_resolve(&mut module) {
        Ok(signatures) => signatures,
        Err(problems) => return vec![("checking".to_owned(), format!("{problems:?}"))],
    };
    let program = fennec_ir::lower(&module, &signatures);
    let own: Vec<&str> = module
        .items
        .iter()
        .filter_map(|item| match item {
            fennec_syntax::Item::Struct(def) | fennec_syntax::Item::Enum(def) => Some(def.name.as_str()),
            _ => None,
        })
        .collect();
    let mut written = Written::new(&program, &own);
    work_out(&program, steps)
        .into_iter()
        .map(|(name, worked)| {
            let said = match worked {
                Worked::Value(value) => {
                    let constant = program.constants.iter().find(|constant| constant.name == name);
                    let ty = &constant.expect("a constant that's in the program").returns;
                    match constant_literal(&value, ty, &mut written) {
                        Some((expr, Some(ty))) => {
                            format!("{}: {}", fennec_syntax::written_type(&ty), shown(&expr))
                        }
                        Some((expr, None)) => shown(&expr),
                        None => "no literal".to_owned(),
                    }
                }
                Worked::TooLong => "too long".to_owned(),
                Worked::NotHere(what) => format!("not here: {what}"),
                Worked::Failed(problem) => format!("failed: {}", problem.message),
            };
            (name, said)
        })
        .collect()
}

/// A literal as it's written.
fn shown(expr: &fennec_syntax::Expr) -> String {
    use fennec_syntax::ExprKind;
    let all = |items: &[fennec_syntax::Expr]| items.iter().map(shown).collect::<Vec<_>>().join(", ");
    match &expr.kind {
        ExprKind::Int(n) => n.to_string(),
        ExprKind::Float(x) => fennec_syntax::dump::float(*x),
        ExprKind::Str(text) => format!("{text:?}"),
        ExprKind::Bool(b) => if *b { "True" } else { "False" }.to_owned(),
        ExprKind::None => "None".to_owned(),
        ExprKind::Unary { op: fennec_syntax::UnaryOp::BitNot, expr } => format!("~{}", shown(expr)),
        ExprKind::Unary { expr, .. } => format!("-{}", shown(expr)),
        ExprKind::List(items) => format!("[{}]", all(items)),
        ExprKind::Tuple(items) => format!("({})", all(items)),
        ExprKind::Set(items) => format!("{{{}}}", all(items)),
        ExprKind::Dict(pairs) => {
            let pairs: Vec<String> =
                pairs.iter().map(|(key, value)| format!("{}: {}", shown(key), shown(value))).collect();
            format!("{{{}}}", pairs.join(", "))
        }
        ExprKind::Name(name) => name.clone(),
        ExprKind::Attr { object, name, .. } => format!("{}.{name}", shown(object)),
        ExprKind::Call { callee, args } => {
            let args: Vec<String> = args
                .iter()
                .map(|arg| match &arg.name {
                    Some(name) => format!("{name}={}", shown(&arg.value)),
                    None => shown(&arg.value),
                })
                .collect();
            format!("{}({})", shown(callee), args.join(", "))
        }
        other => format!("{other:?}"),
    }
}

/// A literal alone says an `int` where the value is a `u8`, and a plain value where it may be
/// `None`, so the type is written beside it. A `u64` past the largest `int` has no digits to write.
#[test]
fn a_value_whose_literal_would_say_another_type_has_its_type_written() {
    let source = "struct Held:\n    big: u64\n    either: u8 | str\n    maybe: int?\n\n\
                  BYTE: u8 = 200\nBIG: u64 = 1\nCOPY = BYTE\nBYTES = [BYTE, 3]\nFLIPPED = [~BIG, BIG]\n\
                  PAIR = (BYTE, 1, False)\nMAYBE = found(4)\nMISSING = found(0)\nEITHER = either(4)\n\
                  WORD = either(0)\nHELD = Held(~BIG, either(5), found(2))\nROW: array[u8, 2] = [BYTE, 1]\n\
                  SAME = ROW\nNAMED = {\"a\": BYTE}\nPLAIN = [1 + 1]\n\n\
                  def found(n: int) -> int?: return n if n > 1 else None\n\n\
                  def either(n: int) -> u8 | str:\n    if n > 1: return BYTE\n    return \"none\"\n\n\
                  def main(stdout: Stdout):\n    stdout.print(HELD)\n";
    let all = worked(source, 1_000_000);
    let said = |name: &str| all.iter().find(|(own, _)| own == name).map(|(_, said)| said.clone()).unwrap();
    assert_eq!(said("COPY"), "u8: 200");
    assert_eq!(said("BYTES"), "list[u8]: [200, 3]");
    assert_eq!(said("FLIPPED"), "list[u64]: [~u64(1), 1]");
    assert_eq!(said("PAIR"), "(u8, int, bool): (200, 1, False)");
    assert_eq!(said("MAYBE"), "int?: 4");
    assert_eq!(said("MISSING"), "int?: None");
    assert_eq!(said("HELD"), "Held(big=~u64(1), either=u8(200), maybe=2)");
    assert_eq!(said("SAME"), "array[u8, 2]: [200, 1]");
    assert_eq!(said("PLAIN"), "[2]");
    // Whether a `str` in it is one written in the source can't be told by now, so what has to say
    // its type is worked out as the program starts.
    for name in ["EITHER", "WORD", "NAMED"] {
        assert_eq!(said(name), "no literal", "{name}");
    }
}

/// Numbers of a size of their own are moved about, compared and have their bits worked on, and
/// anything more is left for the program: a value here has no size, so `BYTE + BYTE` would be 400,
/// `~BYTE` -201 and `~BIG > BIG` false.
#[test]
fn what_a_number_of_its_own_size_needs_that_size_for_is_left_for_the_start() {
    let of = |value: &str| {
        let source = format!(
            "struct Held:\n    big: u64\n\nBYTE: u8 = 200\nBIG: u64 = 1\nHALF: f32 = 0.1\nWHAT = {value}\n\n\
             def main(stdout: Stdout):\n    stdout.print(WHAT)\n"
        );
        said(&source, "WHAT", 1_000_000)
    };
    for (value, worked) in [
        ("~BYTE", "u8: 55"),
        ("~i8(5)", "not here: `i8`"),
        ("BYTE & 15", "u8: 8"),
        ("~BIG", "u64: ~u64(1)"),
        ("~BIG | BIG", "u64: ~u64(0)"),
        ("[BYTE] + [BYTE]", "list[u8]: [200, 200]"),
        ("len([BYTE, 3])", "2"),
        ("[BYTE, 3][1]", "u8: 3"),
        ("BYTE in [BYTE, 3]", "True"),
        ("~BIG == BIG", "False"),
        ("[n for n in reversed([BIG, ~BIG])]", "list[u64]: [~u64(1), 1]"),
    ] {
        assert_eq!(of(value), worked, "{value}");
    }
    let native = "not here: arithmetic on a number of a size of its own";
    for value in [
        "BYTE + BYTE",
        "BYTE << 1",
        "~BIG > BIG",
        "~BIG // 2",
        "max(BIG, ~BIG)",
        "sorted([~BIG, BIG])",
        "sum([BYTE, BYTE])",
        "float(~BIG)",
        "int(BYTE) + 1",
        "f\"{~BIG}\"",
        "str(Held(~BIG))",
        "f\"{[HALF]}\"",
        "HALF * 3.0",
        "HALF == 0.1",
    ] {
        assert_eq!(of(value), native, "{value}");
    }
}

/// What constant `name` of `source` gave.
fn said(source: &str, name: &str, steps: u64) -> String {
    let all = worked(source, steps);
    all.iter().find(|(own, _)| own == name).map_or_else(|| format!("{all:?}"), |(_, said)| said.clone())
}

#[test]
fn collections_comprehensions_and_structs_are_worked_out() {
    let source = "from std.math import PI, sin\n\nstruct Point:\n    x: float\n    y: float\n\n\
                  SQUARES = {n: n * n for n in range(4)}\n\
                  CORNERS = [Point(x=float(at // 2), y=float(at % 2)) for at in range(2)]\n\
                  WAVE = [sin(float(i) * PI / 2.0) for i in range(2)]\n\
                  KEYS = [n for n in {30, 10}] + [n for n in SQUARES]\n\n\
                  def main(stdout: Stdout):\n    stdout.print(SQUARES, CORNERS, WAVE, KEYS)\n";
    let all = worked(source, 1_000_000);
    let said = |name: &str| all.iter().find(|(own, _)| own == name).map(|(_, said)| said.clone()).unwrap();
    assert_eq!(said("SQUARES"), "{0: 0, 1: 1, 2: 4, 3: 9}");
    assert_eq!(said("CORNERS"), "[Point(x=0.0, y=0.0), Point(x=0.0, y=1.0)]");
    assert_eq!(said("WAVE"), "[0.0, 1.0]");
    assert_eq!(said("KEYS"), "[30, 10, 0, 1, 2, 3]");
}

#[test]
fn a_constant_reads_another_and_calls_the_programs_functions() {
    let source = "LIMIT = 4\nWORDS = [\"a\", \"bb\"]\nDOUBLE = twice(LIMIT)\n\
                  LENGTHS = {word: len(word) for word in WORDS}\nGREETING = f\"{LIMIT} and {DOUBLE:.1f}\"\n\n\
                  def twice(n: int) -> int:\n    mut total = 0\n    for _ in range(2):\n        total += n\n    return total\n\n\
                  def main(stdout: Stdout):\n    stdout.print(DOUBLE, LENGTHS, GREETING)\n";
    let all = worked(source, 1_000_000);
    let said = |name: &str| all.iter().find(|(own, _)| own == name).map(|(_, said)| said.clone()).unwrap();
    assert_eq!(said("DOUBLE"), "8");
    assert_eq!(said("LENGTHS"), "{\"a\": 1, \"bb\": 2}");
    assert_eq!(said("GREETING"), "\"4 and 8.0\"");
}

#[test]
fn a_failure_is_the_programs_and_too_long_is_left_for_the_start() {
    let bad = "ITEMS = [1, 2]\nBAD = ITEMS[5]\n\ndef main(stdout: Stdout):\n    stdout.print(BAD)\n";
    assert_eq!(said(bad, "BAD", 1_000_000), "failed: index 5 is out of range for length 2");
    let slow = "SLOW = sum(i for i in range(10))\n\ndef main(stdout: Stdout):\n    stdout.print(SLOW)\n";
    assert_eq!(said(slow, "SLOW", 5), "too long");
    assert_eq!(said(slow, "SLOW", 1_000), "45");
}

#[test]
fn a_loop_over_a_split_is_worked_out_a_part_at_a_time() {
    let source = "SPLIT = parts_of(\"a,b,,\", separator=\",\")\n\
                  OVERLAPPING = parts_of(\"aaaaa\", separator=\"aa\")\n\
                  WIDE = parts_of(\"日本語の日本\", separator=\"日本\")\n\
                  WRITTEN = commas(\"x,y\")\nEMPTY = parts_of(\"abc\", separator=\"\")\n\n\
                  def parts_of(text: str, separator: str) -> list[str]:\n    mut parts = list[str]()\n    \
                  for part in text.split(separator):\n        parts.append(part)\n    return parts\n\n\
                  def commas(text: str) -> int:\n    mut count = 0\n    for _ in text.split(\",\"):\n        \
                  count += 1\n    return count\n\n\
                  def main(stdout: Stdout):\n    stdout.print(SPLIT, OVERLAPPING, WIDE, WRITTEN, EMPTY)\n";
    let all = worked(source, 1_000_000);
    let said = |name: &str| all.iter().find(|(own, _)| own == name).map(|(_, said)| said.clone()).unwrap();
    assert_eq!(said("SPLIT"), "[\"a\", \"b\", \"\", \"\"]");
    assert_eq!(said("OVERLAPPING"), "[\"\", \"\", \"a\"]");
    assert_eq!(said("WIDE"), "[\"\", \"語の\", \"\"]");
    assert_eq!(said("WRITTEN"), "2");
    // An empty separator is left for the program, where `split` fails for it.
    assert_eq!(said("EMPTY"), "not here: `str.split`");
}

#[test]
fn a_part_of_a_split_is_worked_out_where_it_is() {
    let source = "PATH = \"/users/12\".split(\"/\")[1]\nLAST = part_of(\"a,b,,c\", at=3)\n\
                  EMPTY_PART = part_of(\"a,b,,c\", at=2)\nOVERLAPPING = \"aaaaa\".split(\"aa\")[2]\n\
                  WIDE = \"日本語の日本\".split(\"日本\")[1]\nFROM_END = part_of(\"x,y\", at=-1)\n\
                  PAST = part_of(\"x,y\", at=2)\n\n\
                  def part_of(text: str, at: int) -> str:\n    return text.split(\",\")[at]\n\n\
                  def main(stdout: Stdout):\n    \
                  stdout.print(PATH, LAST, EMPTY_PART, OVERLAPPING, WIDE, FROM_END, PAST)\n";
    let all = worked(source, 1_000_000);
    let said = |name: &str| all.iter().find(|(own, _)| own == name).map(|(_, said)| said.clone()).unwrap();
    assert_eq!(said("PATH"), "\"users\"");
    assert_eq!(said("LAST"), "\"c\"");
    assert_eq!(said("EMPTY_PART"), "\"\"");
    assert_eq!(said("OVERLAPPING"), "\"a\"");
    assert_eq!(said("WIDE"), "\"語の\"");
    // A place from the end, or past the last part, is read from `split`'s list, as before.
    assert_eq!(said("FROM_END"), "\"y\"");
    assert_eq!(said("PAST"), "failed: index 2 is out of range for length 2");
}

#[test]
fn what_it_doesnt_do_is_left_for_the_start() {
    let found = "AT = \"abc\".find(\"b\")\n\ndef main(stdout: Stdout):\n    stdout.print(AT)\n";
    assert_eq!(said(found, "AT", 1_000_000), "not here: `str.find`");
}

/// `std.math`'s functions of two numbers and of ints, by the library native code uses. An int is
/// its own `floor` and `round`, past where floats skip some.
#[test]
fn std_maths_functions_of_ints_and_pairs_are_worked_out() {
    let source = "from std import math

WAY = math.atan2(1.0, -1.0)
FAR = math.hypot(3, 4)
POWERS = [math.log2(8), math.log10(100.0), math.asin(1.0), math.atan(1.0)]
BIG = [math.floor(1152921504606846977), math.ceil(1152921504606846977), round(1152921504606846977)]
";
    let given = |name: &str, value: &str| (name.to_owned(), value.to_owned());
    assert_eq!(
        worked(source, 10_000),
        [
            given("BIG", "[1152921504606846977, 1152921504606846977, 1152921504606846977]"),
            given("FAR", "5.0"),
            given("POWERS", "[3.0, 2.0, 1.5707963267948966, 0.7853981633974483]"),
            given("WAY", "2.356194490192345"),
        ]
    );
}
