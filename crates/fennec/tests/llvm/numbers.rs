//! Numbers: sized integers, floats, overflow, wrapping and saturating, and arithmetic as pinned.

use std::process::Command;

use crate::executables::Within;

use super::common::{
    apart_from, fennec, folder, outcome, pinned_outcome, printed_by, prints_holding_nothing,
    prints_in_both_builds, ready, same_as_expected_in_both_builds, same_as_pinned,
};

/// `isdigit`, native on headers, says what std's says: inline and in a block, empty, digits
/// outside ASCII, and a digit beside something that isn't.
#[test]
fn isdigit_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "isdigit",
        r#"def main(stdout: Stdout):
    long = "1234567890" * 5
    for text in ["", "0", "9", "5", "/", ":", "a", "12", "1a", "a1", " 1", "1 ", "٣", "１", "1٣", "é", "🦊", long, long + "x", "x" + long, long[:23], long[:24]]:
        stdout.print(text, text.isdigit())
    mut found = 0
    for at in range(len(long)):
        if long[at].isdigit():
            found += 1
    stdout.print(found)
"#,
    )
}

/// `isalpha`, `isalnum`, `isspace`, `isupper` and `islower` say what Python says: empty text,
/// letters of other languages, numbers that aren't 0 to 9, white space past ASCII, a title case
/// letter, and a mark or a symbol, which none of them take.
#[test]
fn letter_checks_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "letter_checks",
        r#"def main(stdout: Stdout):
    texts = ["", "a", "Z", "Zoë", "é", "ß", "漢字", "R2D2", "R2-D2", "7", "٣", "½", "Ⅻ", " ", " \t\n\r\u000b\u000c", "\u001c\u001f", "\u0085", "\u00a0", "\u3000", "\u2028", "\u200b", "x y", "HP 100", "Hp", "100", "level 3", "Level", "ÉCOLE", "école", "ǅ", "ΣΑΣ", "ς", "🦊", "a\u0301", "नमस्ते"]
    for at, text in enumerate(texts):
        stdout.print(at, text.isalpha(), text.isalnum(), text.isspace(), text.isupper(), text.islower())
"#,
    )
}

/// A remainder by a positive number is known to be from 0 up to it, which lets LLVM drop the work
/// for a sign it can't have: the remainders of either sign, by any positive or negative number,
/// still match, and so do ones fed back in, compared or cut again.
#[test]
fn a_remainder_kept_in_range_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("remainder_in_range", REMAINDER_IN_RANGE)
}

const REMAINDER_IN_RANGE: &str = r#"def stirred(n: int) -> int:
    mut x = n % 2_147_483_646 + 1
    for _ in range(100):
        x = x * 48_271 % 2_147_483_647
    return x % 1_000

def main(stdout: Stdout):
    lowest = -9223372036854775807 - 1
    highest = 9223372036854775807
    values = [0, 1, -1, 6, -6, 7, -7, 8, -8, 999, -999, 1000, -1000, 123456789, -123456789, lowest, lowest + 1, highest, highest - 1]
    for v in values:
        stdout.print(f"{v}: {v % 3} {v // 3} {v % 7} {v // 7} {v % 1000} {v // 1000} {v % -7} {v // -7} {v % 2147483647} {v // 2147483647} {v % highest} {v // highest}")
        stdout.print(f"{v % 7 < 0} {v % 7 >= 7} {v % 7 == 6} {v % 7 * 3 % 5} {(v % 1000 - 500) % 9}")
    mut total = 0
    for n in range(-500, 500):
        total += stirred(n)
        mut x = n
        for _ in range(5):
            x = x * 31 % 1_009 - 504
        total += x
    stdout.print(total)
"#;

/// Two ints that can't be negative are divided with no step for rounding down: the quotients and
/// remainders are the same, up to the highest int, by numbers written out and by ones that aren't.
#[test]
fn ints_that_cant_be_negative_divide_as_any_do() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("dividing_not_negative", DIVIDING_NOT_NEGATIVE, DIVIDED_NOT_NEGATIVE)
}

const DIVIDING_NOT_NEGATIVE: &str = r#"def quotient(at: int, size: int) -> int:
    return at // size

def remainder(at: int, size: int) -> int:
    return at % size

def by_numbers(at: int) -> str:
    return f"{at // 7} {at % 7} {at // 1000} {at % 1000} {at // 4611686018427387905} {at % 4611686018427387905} {at // 8} {at % 8}"

def main(stdout: Stdout):
    highest = 9223372036854775807
    by = [1, 3, 7, 1000, 4611686018427387904, 4611686018427387905, highest - 1, highest]
    for at in [0, 1, 6, 7, 8, 999, 123456789, 9223372036854775806, highest]:
        stdout.print(f"{at}: {[quotient(at, size) for size in by]} {[remainder(at, size) for size in by]}")
        stdout.print(by_numbers(at))
"#;

const DIVIDED_NOT_NEGATIVE: &str = "\
0: [0, 0, 0, 0, 0, 0, 0, 0] [0, 0, 0, 0, 0, 0, 0, 0]\n\
0 0 0 0 0 0 0 0\n\
1: [1, 0, 0, 0, 0, 0, 0, 0] [0, 1, 1, 1, 1, 1, 1, 1]\n\
0 1 0 1 0 1 0 1\n\
6: [6, 2, 0, 0, 0, 0, 0, 0] [0, 0, 6, 6, 6, 6, 6, 6]\n\
0 6 0 6 0 6 0 6\n\
7: [7, 2, 1, 0, 0, 0, 0, 0] [0, 1, 0, 7, 7, 7, 7, 7]\n\
1 0 0 7 0 7 0 7\n\
8: [8, 2, 1, 0, 0, 0, 0, 0] [0, 2, 1, 8, 8, 8, 8, 8]\n\
1 1 0 8 0 8 1 0\n\
999: [999, 333, 142, 0, 0, 0, 0, 0] [0, 0, 5, 999, 999, 999, 999, 999]\n\
142 5 0 999 0 999 124 7\n\
123456789: [123456789, 41152263, 17636684, 123456, 0, 0, 0, 0] [0, 0, 1, 789, 123456789, 123456789, 123456789, 123456789]\n\
17636684 1 123456 789 0 123456789 15432098 5\n\
9223372036854775806: [9223372036854775806, 3074457345618258602, 1317624576693539400, 9223372036854775, 1, 1, 1, 0] [0, 0, 6, 806, 4611686018427387902, 4611686018427387901, 0, 9223372036854775806]\n\
1317624576693539400 6 9223372036854775 806 1 4611686018427387901 1152921504606846975 6\n\
9223372036854775807: [9223372036854775807, 3074457345618258602, 1317624576693539401, 9223372036854775, 1, 1, 1, 1] [0, 1, 0, 807, 4611686018427387903, 4611686018427387902, 1, 0]\n\
1317624576693539401 0 9223372036854775 807 1 4611686018427387902 1152921504606846975 7\n";

/// `//` and `%` by a power of two are a shift and a mask, which round toward negative infinity
/// as Fennec's do: for every sign, from the lowest int to the highest, and the divisors from 1 up.
#[test]
fn dividing_by_a_power_of_two_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("power_of_two_division", POWER_OF_TWO_DIVISION)
}

const POWER_OF_TWO_DIVISION: &str = r#"def main(stdout: Stdout):
    lowest = -9223372036854775807 - 1
    highest = 9223372036854775807
    values = [0, 1, -1, 2, -2, 3, -3, 7, -7, 8, -8, 9, -9, 1023, -1023, 1024, -1024, 123456789, -123456789, lowest, lowest + 1, highest, highest - 1]
    mut lines = []
    for v in values:
        lines.append(f"{v}: {v // 1} {v % 1} {v // 2} {v % 2} {v // 4} {v % 4} {v // 8} {v % 8} {v // 1024} {v % 1024} {v // 16384} {v % 16384} {v // 4611686018427387904} {v % 4611686018427387904}")
    for line in lines:
        stdout.print(line)
    mut total = 0
    for n in range(-50, 50):
        total += n // 2 + n % 2 * 3 + n // 16 - n % 32
        if n % 2 == 0:
            total += n // 2
    stdout.print(total)
"#;

/// Sized integers natively: arithmetic, floor division and remainder as `int`'s, `~` within an
/// unsigned size's width, shifts by an `int`, conversions written out, lists of them, and `/`
/// giving a float. Nothing was pinned for sized numbers, so the outcomes are written here.
#[test]
fn sized_integers_work_out_as_their_sizes_say() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "sized_integers",
        "def mix(a: u8, b: u8) -> u8:
    return u8((u16(a) * 7 + u16(b)) % 251)

def main(stdout: Stdout):
    mut pixel: u8 = 250
    pixel += 5
    low: i8 = -100
    small: i32 = 70000
    big = small * 3
    stdout.print(pixel, low, small, big, ~pixel, -low, pixel >> 2, low // 3, low % 7)
    mut acc: u8 = 0
    for k in range(10):
        acc = mix(acc, b=u8(k))
    stdout.print(acc, int(acc) + 1000, u16(pixel) * 200, small / 7)
    octets: list[u8] = [1, 2, 255]
    stdout.print(octets, octets[2] == 255, i32(low) * 1000, 3 * i32(low) < 0)
",
    )?;
    assert_eq!(
        printed,
        "255 -100 70000 210000 0 100 63 -34 5\n22 1022 51000 10000.0\n[1, 2, 255] True -100000 True\n"
    );
    Ok(())
}

/// `i64(x)` and `f64(x)` build as `int(x)` and `float(x)`, the widening language.md writes as
/// `i64(small)` (#2307): each prints just what the plain name does for the same value.
#[test]
fn i64_and_f64_build_as_int_and_float_do() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "i64_f64",
        "def main(stdout: Stdout):
    small: u8 = 7
    half: f32 = 1.5
    stdout.print(i64(small) * 1000000000000, int(small) * 1000000000000)
    stdout.print(f64(half) / 4.0, float(half) / 4.0)
    stdout.print(i64(-2.7), int(-2.7), f64(small) + 0.25, float(small) + 0.25)
",
    )?;
    assert_eq!(printed, "7000000000000 7000000000000\n0.375 0.375\n-2 -2 7.25 7.25\n");
    Ok(())
}

/// A `u64` natively is unsigned all the way up: arithmetic, comparisons, shifts and `~` on its
/// 64 bits. An `f32` is rounded to 32 bits after each operation, and prints as the shortest text
/// that reads back as the same `f32`. Both go in structs, lists, f-strings with a format, `str`,
/// and conversions either way.
#[test]
fn u64_and_f32_work_out_as_their_sizes_say() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "u64_and_f32",
        "struct Pixel:
    hash: u64
    level: f32

def mixed(text: str) -> u64:
    mut hash = u64(7347990519673328018) * 2 + 1
    for c in text:
        hash = (hash ^ u64(c.code())) >> 1
    return hash

def scaled(by: f32) -> f32:
    return by * 2.0

def main(stdout: Stdout):
    half: u64 = 9223372036854775807
    top = half + half + 1
    stdout.print(top, top // 10, top % 10, top > half, top >> 60, ~top, top / 2)
    one: f32 = 1.0
    third = one / 3.0
    stdout.print(third, float(third), scaled(third), third * 3.0 == 1.0, -third, f32(16777217))
    p = Pixel(hash=top - 5, level=third)
    stdout.print(p, f\"{p.hash} {p.level:.3f} {p.hash:,} {p.level:.0f}\", [p.hash, u64(5)], [third, f32(2)])
    stdout.print(str(top), str(third), int(f32(2.75)), float(top), u8(u64(200)), mixed(\"hi\"))
",
    )?;
    assert_eq!(
        printed,
        "18446744073709551615 1844674407370955161 5 True 15 0 9.223372036854776e+18\n\
         0.33333334 0.3333333432674408 0.6666667 True -0.33333334 16777216.0\n\
         Pixel(hash=18446744073709551610, level=0.33333334) 18446744073709551610 0.333 \
         18,446,744,073,709,551,610 0 [18446744073709551610, 5] [0.33333334, 2.0]\n\
         18446744073709551615 0.33333334 2 1.8446744073709552e+19 200 3673995259836664039\n"
    );
    Ok(())
}

/// `f32(x)` of a float rounds it to the nearest `f32` without a word, even one past the largest
/// that rounds back to it. NaN and infinity convert as themselves, and arithmetic on `f32`s that
/// goes past the largest gives infinity, as a float's does: only a finite float that rounds to
/// infinity stops (`what_overflows_a_size_stops_the_program`). What it prints is what the reference
/// evaluator prints.
#[test]
fn f32_of_a_float_rounds_without_a_word_and_takes_nan_and_infinity_as_they_are() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "f32_of_floats",
        "from std.math import INFINITY, NAN

def main(stdout: Stdout):
    just_past = 3.4028235e38
    big = f32(3.0e38)
    stdout.print(f32(just_past), f32(-just_past), f32(NAN), f32(INFINITY), f32(-INFINITY))
    stdout.print(big * big, -big * big, f32(1e-50), f32(0.1))
",
    )?;
    assert_eq!(printed, "3.4028235e+38 -3.4028235e+38 nan inf -inf\ninf -inf 0.0 0.1\n");
    Ok(())
}

/// `std.math`'s `sqrt`, `sin`, `cos` and `acos` of an `f32` give an `f32`, worked out in `f32`, and
/// `abs` of one is one. `f32.parse` reads text straight to the nearest `f32`, rounded once, where
/// reading a `float` first rounds twice, and text that isn't a number fails as `float`'s does.
/// What it prints is what the reference evaluator prints.
#[test]
fn an_f32s_math_and_parse_work_out_in_f32() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "f32_math_and_parse",
        "from std import math

def main(stdout: Stdout):
    two = f32(2)
    stdout.print(math.sqrt(two), math.sin(f32(0.5)), math.cos(f32(0.5)), math.acos(f32(0.5)), abs(f32(-1.5)))
    once = f32.parse(\"1.00000005960464477539062501\") except InvalidValue(): f32(0)
    wide = float.parse(\"1.00000005960464477539062501\") except InvalidValue(): 0.0
    twice = f32(wide)
    bad = f32.parse(\"1,5\") except why:
        stdout.print(why)
        f32(0)
    spaced = f32.parse(\" -2e3 \") except InvalidValue(): f32(0)
    stdout.print(once, twice, once == twice, bad, spaced)
",
    )?;
    assert_eq!(
        printed,
        "1.4142135 0.47942555 0.87758255 1.0471976 1.5\n\"1,5\" isn't a float\n\
         1.0000001 1.0 False 0.0 -2000.0\n"
    );
    Ok(())
}

/// `math.atan2` and the functions beside it, of `float`s, of `f32`s, which give an `f32` worked out
/// in `f32`, and of an int, which counts as a float. A number written out beside an `f32` is one.
/// `floor`, `ceil` and `round` give an int, and of an int the same one, past where floats skip
/// some. What it prints is what the reference evaluator prints.
#[test]
fn std_maths_functions_take_every_size_of_number() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "from std import math

def each(y: float, x: float) -> list[float]:
    return [
        math.atan2(y, x), math.hypot(y, x), math.atan(y), math.asin(y), math.tan(y),
        math.exp(y), math.log(x), math.log2(x), math.log10(x),
    ]

def halves(y: f32, x: f32) -> list[f32]:
    return [
        math.atan2(y, x), math.hypot(y, x), math.atan(y), math.asin(y), math.tan(y),
        math.exp(y), math.log(x), math.log2(x), math.log10(x), math.atan2(y, 1.0), math.hypot(2, x),
    ]

def main(stdout: Stdout):
    big = 1152921504606846977
    stdout.print(each(-0.5, 0.7))
    stdout.print(halves(-0.5, 0.7))
    stdout.print(math.atan2(big, big), math.hypot(3, 4), math.log2(8), math.atan2(-1, -1.0))
    stdout.print(math.floor(big), math.ceil(big), round(big), round(1250, -2), round(3, 2))
    half = f32(-2.5)
    stdout.print(math.floor(half), math.ceil(half), round(half), math.asin(2.0), math.log2(-1.0))
";
    assert_eq!(
        printed_by("math_of_every_size", source)?,
        "[-0.6202494859828215, 0.8602325267042626, -0.4636476090008061, -0.5235987755982989, -0.5463024898437905, 0.6065306597126334, -0.35667494393873245, -0.5145731728297583, -0.1549019599857432]\n\
         [-0.6202495, 0.86023253, -0.4636476, -0.5235988, -0.5463025, 0.60653067, -0.35667497, -0.5145732, -0.15490197, -0.4636476, 2.118962]\n\
         0.7853981633974483 5.0 3.0 -2.356194490192345\n\
         1152921504606846977 1152921504606846977 1152921504606846977 1200.0 3.0\n\
         -3 -2 -2 nan nan\n"
    );
    Ok(())
}

/// A float written out takes `f32` where one goes: on the right of a type's own operator, with `*=`
/// too, beside an `f32` in `min` and `max`, and as a `case`. Each is the nearest `f32`, so `0.1`
/// matches a tenth held as an `f32`, and the arithmetic is `f32`'s. What it prints is what the
/// reference evaluator prints.
#[test]
fn a_float_written_out_takes_f32_by_an_operator_min_max_and_a_case() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "f32_literals_where_they_go",
        r#"struct Velocity:
    x: f32 = 0.0

    def *(self, scale: f32) -> Velocity:
        return Velocity(x=self.x * scale)

error TooFast:
    speed: f32

def check(speed: f32) fails TooFast:
    if speed > 0.25: fail TooFast(speed)

def named(speed: f32) -> str:
    match speed:
        case 0.1: return "a tenth"
        case _: return "other"

def main(stdout: Stdout):
    mut velocity = Velocity(x=0.1) * 3.0
    velocity *= 0.1
    tenth: f32 = 0.1
    stdout.print(velocity.x, min(tenth, 0.1) == tenth, max(-1.0, tenth, 0.05), named(tenth))
    check(0.3) except why:
        case TooFast(speed=0.3): stdout.print("matched", why)
        case _: stdout.print("missed", why)
"#,
    )?;
    assert_eq!(printed, "0.030000001 True 0.1 a tenth\nmatched TooFast(speed=0.3)\n");
    Ok(())
}

/// Numbers written out and joined by arithmetic, where a sized number goes, are worked out in that
/// size: `16.0 / 9.0` as an `f32` is `f32` 16 over `f32` 9, rounded to 32 bits, not the `float`
/// quotient rounded after. Beside a sized number, in a list of them and negated, too, and on a
/// type's own operator's right, in `min` and `max` beside an `f32` and after `else`.
#[test]
fn sums_of_literals_are_worked_out_in_the_size_they_go_into() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "literal_sums_sized",
        "struct Velocity:
    x: f32 = 0.0

    def *(self, scale: f32) -> Velocity:
        return Velocity(x=self.x * scale)

def scaled(by: f32) -> f32:
    return by * (1.0 + 0.5)

def picked(found: f32?) -> f32:
    return found else 16.0 / 9.0

def main(stdout: Stdout):
    aspect: f32 = 16.0 / 9.0
    back: f32 = -(1.5 + 2.0) * 2.0
    mut level: u8 = 200 + 55
    level -= 2 * 3
    low: i8 = -(64 // 2) - 1
    stdout.print(aspect, back, level, low, scaled(2.0 ** 3.0 - 1.0), aspect * (1.0 / 3.0))
    sized: list[f32] = [16.0 / 9.0, 0.5 - 0.25]
    stdout.print(sized, 16.0 / 9.0)
    speed: f32 = 0.1
    fast = Velocity(x=1.5) * (1.0 / 3.0)
    stdout.print(fast.x, max(speed, 1.0 / 3.0), min(-(0.5 + 0.25), speed), picked(None))
    stdout.print(max(3 if speed > 1 else 0.3, speed), min(1, 2 if speed > 1 else 3, speed))
",
    )?;
    assert_eq!(
        printed,
        "1.7777778 -7.0 249 -33 10.5 0.5925926\n[1.7777778, 0.25] 1.7777777777777777\n0.5 0.33333334 -0.75 1.7777778\n0.3 0.1\n"
    );
    Ok(())
}

/// A number written out beside a `u64` in `max` and `min` is a `u64`, first or last, and compared
/// as one past `int`'s top too.
#[test]
fn a_number_written_out_beside_a_u64_in_max_is_one() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "literal_beside_u64",
        "LIMIT: u64 = 5

def held(count: u64) -> (u64, u64, u64, u64):
    return max(count, 1), max(1, count), min(count, 9, 4), max(LIMIT, 3) + min(LIMIT, count)

def main(stdout: Stdout):
    zero: u64 = 0
    stdout.print(held(zero), held(~zero - 5), [min(each, 2) for each in [zero, 7]])
",
    )?;
    assert_eq!(printed, "(1, 1, 0, 5) (18446744073709551610, 18446744073709551610, 4, 10) [0, 2]\n");
    Ok(())
}

/// `**` on `u64`s, worked out by squaring and checked: `0 ** 0` is 1, `2 ** 63` is past `int`'s top,
/// `3 ** 40` takes most of the 64 bits, and `2 ** 64` doesn't fit, which stops the program.
#[test]
fn a_u64_to_a_power() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r"def main(stdout: Stdout):
    zero: u64 = 0
    one: u64 = 1
    two: u64 = 2
    three: u64 = 3
    forty: u64 = 40
    sixty_three: u64 = 63
    sixty_four: u64 = 64
    stdout.print(zero ** zero, two ** zero, zero ** two, one ** sixty_four, two ** sixty_three, three ** forty)
    stdout.print(two ** sixty_four)
";
    let dir = folder("u64_power")?;
    let program = dir.join("u64_power.fen");
    std::fs::write(&program, source)?;
    let (program, output) = (program.to_string_lossy().into_owned(), dir.join("u64_power"));
    let output = output.to_string_lossy().into_owned();
    for how in [&[][..], &["--release"][..]] {
        let args: Vec<&str> = ["build"]
            .into_iter()
            .chain(how.iter().copied())
            .chain([program.as_str(), "-o", &output])
            .collect();
        let built = fennec(&args, &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&output).output_within()?;
        let (out, err) = (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
        assert_eq!(out, "1 1 0 1 9223372036854775808 12157665459056928801\n", "{how:?}: {err}");
        assert!(!ran.status.success(), "{how:?}");
        assert!(err.contains("this calculation overflows a u64"), "{err}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A division's check against 0 only goes when the divisor can't become 0 after what proved it.
#[test]
fn a_divisor_written_again_is_still_checked() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "def n() -> int:\n    return 7\n\ndef main(stdout: Stdout):\n    v = (n() % 5) + 1\n    mut d = float(v)\n    d = 0.0\n    stdout.print(1.0 / d)\n";
    for how in [&[][..], &["--release"][..]] {
        let dir = folder("divisor_written_again")?;
        let program = dir.join("divides.fen");
        std::fs::write(&program, source)?;
        let output = dir.join("divides");
        let (from, to) = (program.to_string_lossy().into_owned(), output.to_string_lossy().into_owned());
        let args: Vec<&str> =
            ["build"].into_iter().chain(how.iter().copied()).chain([from.as_str(), "-o", &to]).collect();
        let built = fennec(&args, &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&output).output_within()?;
        std::fs::remove_dir_all(&dir)?;
        assert!(!ran.status.success(), "{how:?}: {}", String::from_utf8_lossy(&ran.stdout));
        assert!(
            String::from_utf8_lossy(&ran.stderr).contains("division by zero"),
            "{how:?}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }
    Ok(())
}

/// A number written on the left of a `u64` or an `f32` is that size, so what's worked out is too:
/// unsigned on all 64 bits, and rounded to 32.
#[test]
fn a_number_on_the_left_takes_the_size_on_the_right() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = "literal_left_of_a_size";
    let source = "def big() -> u64:
    half: u64 = 9223372036854775807
    return half + half

def large() -> f32:
    f: f32 = 16777216.0
    return f

def main(stdout: Stdout):
    b = big()
    stdout.print(100 // b, 100 % b, 100 / b, 100 < b, 100 == b)
    f = large()
    stdout.print(1.0 + f, 0.1 * f, 1.0 < f, 2.0 / f)
";
    prints_in_both_builds(
        dir,
        source,
        "0 100 5.421010862427522e-18 True False\n16777216.0 1677721.6 True 1.1920929e-07\n",
    )
}

/// `%` on floats is exact, however much bigger the left side is, with the sign of the right.
#[test]
fn a_float_remainder_is_exact() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "float_remainder",
        "def number(x: float) -> float:\n    return x\n\ndef main(stdout: Stdout):\n    stdout.print(number(1e17) % 3.0, number(5.5) % 0.1, number(-7.5) % 2.0, number(7.5) % -2.0)\n    stdout.print(number(6.0) % 3.0, number(1e300) % 7.0, number(0.3) % 0.1)\n",
        "1.0 0.0999999999999997 0.5 -0.5\n0.0 1.0 0.09999999999999998\n",
    )
}

/// `//` on floats agrees with that `%`, as Python's do: the floor of the true quotient, so
/// `1.0 // 0.1` is 9.0, not the 10.0 that flooring `1.0 / 0.1` gave. And anything `% -1` is 0,
/// the lowest int too, which stopped the program as past the top. Each as the program runs and as
/// a constant worked out while compiling, in dev and release (#2823).
#[test]
fn a_float_floor_division_agrees_with_its_remainder() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "floor_division",
        include_str!("../fixtures/floor_division.fen"),
        include_str!("../fixtures/floor_division.out"),
    )
}

/// `<<` drops the bits shifted past a size's top, as on `int` and `u64`: what's left is that size,
/// unsigned or with the sign of its top bit.
#[test]
fn a_shift_drops_bits_past_a_sizes_top() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "sized_shifts_drop_bits",
        "def main(stdout: Stdout):\n    a: u8 = 200\n    b: i8 = 100\n    c: u16 = 65535\n    d: i32 = 1\n    e: u32 = 3\n    stdout.print(a << 1, b << 1, c << 4, d << 31, e << 31, a << 7)\n",
        "144 -56 65520 -2147483648 2147483648 0\n",
    )
}

/// A `u64` too big, from text as long as it likes, is quoted by its first 20 digits and how many
/// it has, so a hostile number can't make a message as long as itself. One just past the top is
/// quoted whole, as before.
#[test]
fn a_u64_too_big_is_quoted_by_its_start_and_its_length() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "u64_too_big_quoted",
        r#"def said(run: () -> u64 fails InvalidValue) -> str:
    n = run() except why:
        return why.message()
    return f"{n}"

def main(stdout: Stdout):
    digits = "1234567890" * 500
    stdout.print(said(() => u64.parse(digits)?))
    stdout.print(said(() => u64.parse("18446744073709551616")?))
"#,
    )?;
    assert_eq!(
        printed,
        "12345678901234567890… (5,000 digits) doesn't fit in u64, which holds 0 to 18446744073709551615\n\
         18446744073709551616 doesn't fit in u64, which holds 0 to 18446744073709551615\n"
    );
    Ok(())
}

/// Each sized integer's `wrapping_add`, `wrapping_sub` and `wrapping_mul`, its `saturating_mul`, a
/// `u64`'s saturating `+` and `-`, and all six of `int`'s, are worked out natively: the operation on
/// the word cut to the size's bits, a product held to the size's ends, or LLVM's `*.sat`. A
/// saturating `+` or `-` below 64 bits stays the standard library's. Each gives what the standard
/// library's own Fennec for it gives, copied into the program as plain functions: every pair of a
/// size's edge values and a spread between, for every size, in dev and release.
#[test]
fn sized_wrapping_and_saturating_arithmetic_is_native_and_the_same() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "sized_native",
        include_str!("../fixtures/sized_wrapping.fen"),
        include_str!("../fixtures/sized_wrapping.out"),
    )
}

/// A `u64` from outside: `u64.from(x)?` and `u64.parse(text)?`, which reads what's past the
/// largest `int` a digit at a time, failing cleanly past the top, from the same text `int` reads:
/// with space around it and a `+` before it. And `u64`'s `wrapping_` and
/// `saturating_` methods, worked out on its 64 bits without going past them.
#[test]
fn a_u64_from_outside_and_its_wrapping_and_saturating_methods() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "u64_from_outside",
        "def said(run: () -> u64 fails InvalidValue) -> str:
    n = run() except why:
        return f\"[{why.message()}]\"
    return f\"{n}\"

def main(stdout: Stdout):
    top = u64.parse(\"18446744073709551615\") except InvalidValue(): u64(0)
    half = u64.parse(\"9223372036854775808\") except InvalidValue(): u64(0)
    stdout.print(top, half, said(() => u64.parse(\"42\")?), said(() => u64.from(7)?), said(() => u64.from(-1)?), said(() => u64.parse(\"18446744073709551616\")?), said(() => u64.parse(\"-3\")?), said(() => u64.parse(\"seven\")?))
    stdout.print(top.wrapping_add(2), u64(1).wrapping_sub(3), top.wrapping_mul(top), half.wrapping_mul(2), u64(3037000500).wrapping_mul(3037000500))
    stdout.print(top.saturating_add(1), u64(1).saturating_sub(2), half.saturating_mul(2), u64(6).saturating_mul(7), top.saturating_mul(0))
    stdout.print(i8(u64(100)), u32(half >> 33), top << 4, u64(3) << 63)
    stdout.print(said(() => u64.parse(\" 18446744073709551615\\n\")?), said(() => u64.parse(\"+18446744073709551615\")?), said(() => u64.parse(\"+ 18446744073709551615\")?), said(() => u64.parse(\" 18446744073709551616 \")?))
",
    )?;
    let too_big = |text: &str| format!("[{text} doesn't fit in u64, which holds 0 to 18446744073709551615]");
    assert_eq!(
        printed,
        format!(
            "18446744073709551615 9223372036854775808 42 7 {} {} {} [\"seven\" isn't an int]\n\
             1 18446744073709551614 1 0 9223372037000250000\n\
             18446744073709551615 0 18446744073709551615 42 0\n\
             100 1073741824 18446744073709551600 9223372036854775808\n\
             18446744073709551615 18446744073709551615 [\"+ 18446744073709551615\" isn't an int] {}\n",
            too_big("-1"),
            too_big("18446744073709551616"),
            too_big("-3"),
            too_big("18446744073709551616")
        )
    );
    Ok(())
}

/// `wrapping_` arithmetic goes round past either end, as the size's bits do, and `saturating_`
/// stops at the nearest end, for each size; a u32's product past what an int holds included.
#[test]
fn sized_integers_wrap_or_saturate_when_asked() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "sized_wrapping",
        "def main(stdout: Stdout):
    a: u8 = 250
    b: u8 = 10
    stdout.print(a.wrapping_add(b), a.saturating_add(b), b.wrapping_sub(a), b.saturating_sub(a), a.wrapping_mul(b))
    low: i8 = -128
    stdout.print(low.wrapping_sub(1), low.saturating_sub(1), low.wrapping_mul(-1), low.saturating_mul(-1))
    big: u32 = 4294967295
    stdout.print(big.wrapping_mul(big), big.saturating_mul(2), big.wrapping_add(1), u32(65536).wrapping_mul(65536))
    small: i32 = -2147483648
    stdout.print(small.wrapping_mul(small), small.saturating_mul(small), small.wrapping_sub(1))
    mut hash: u32 = 2166136261
    for byte in [104, 105]:
        hash = u32(int(hash) ^ byte).wrapping_mul(16777619)
    stdout.print(hash)
",
    )?;
    assert_eq!(
        printed,
        "4 255 16 0 196\n127 -128 -128 127\n1 4294967295 0 0\n0 2147483647 2147483647\n1748694682\n"
    );
    Ok(())
}

/// A `sum` of sized numbers is one of their size, starting at its zero: of `f32`s, of `u8`s, of
/// none, and of a generator's.
#[test]
fn a_sum_of_sized_numbers_is_of_their_size_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "sized_sums",
        "def main(stdout: Stdout):
    weights: list[f32] = [1.5, 2.25]
    counts: list[u8] = [200, 50]
    small: list[i16] = []
    total: u8 = sum(counts)
    stdout.print(sum(weights), total, sum(small), sum(count for count in counts), sum(counts, start=5))
",
    )?;
    assert_eq!(printed, "3.75 250 0 250 255\n");
    Ok(())
}

/// Floats have one equality, order and hash everywhere: `0.0` is `-0.0`, and NaN comes after
/// everything and is the same as any other NaN, whatever its sign. So this is held to what that
/// decision says, as pinned.
#[test]
fn floats_compare_and_hash_as_decided() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r"struct Pair:
    x: float
    y: float

def same(a: float, b: float) -> bool:
    return a == b

def different(a: float, b: float) -> bool:
    return a != b

def less(a: float, b: float) -> bool:
    return a < b

def most(a: float, b: float) -> bool:
    return a <= b

def more(a: float, b: float) -> bool:
    return a > b

def least(a: float, b: float) -> bool:
    return a >= b

def main(stdout: Stdout):
    zero = 0.0
    minus = -zero
    nan = 1e300 * 1e300 - 1e300 * 1e300
    other = -nan
    one = 1.0
    stdout.print(same(zero, b=minus), same(nan, b=nan), same(nan, b=other), same(nan, b=one), same(one, b=one))
    stdout.print(different(zero, b=minus), different(nan, b=other), different(nan, b=one))
    stdout.print(less(minus, b=zero), less(zero, b=minus), less(one, b=nan), less(nan, b=one), less(nan, b=other))
    stdout.print(most(minus, b=zero), most(nan, b=other), most(nan, b=one), most(one, b=nan))
    stdout.print(more(nan, b=one), more(one, b=nan), more(nan, b=other), more(zero, b=minus))
    stdout.print(least(nan, b=one), least(one, b=nan), least(nan, b=other), least(minus, b=zero))
    stdout.print(zero == -0.0, nan == 1.0, 1.0 == nan, nan != 1.0, 1.0 != nan)
    stdout.print(nan < 1.0, 1.0 < nan, nan <= 1.0, 1.0 <= nan, nan > 1.0, 1.0 > nan, nan >= 1.0, 1.0 >= nan)
    stdout.print(Pair(x=zero, y=nan) == Pair(x=minus, y=other), Pair(x=1.0, y=nan) == Pair(x=1.0, y=2.0))
    stdout.print((zero, 1.0) < (minus, 2.0), (zero, 2.0) < (minus, 1.0))
    stdout.print((zero, nan) == (minus, other), (nan, 1.0) > (1.0, 1.0))
    stdout.print(zero in [minus], other in [nan])
    stdout.print(max([1.0, nan, 2.0]) == nan, min([other, 1.0, nan]), max(other, 1.0) == nan, min(zero, 1.0))
    stdout.print(sorted([nan, 2.0, other, 1.0])[:2], sorted([(nan, 1), (1.0, 2)])[0])
";
    let dir = folder("floats_ordered_as_decided")?;
    let program = dir.join("floats.fen");
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("floats"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ours = apart_from(&dir, outcome(&Command::new(&executable).output()?));
    let pinned_outcome = pinned_outcome("floats_ordered_as_decided")?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(ours, pinned_outcome);
    assert_eq!(
        ours.0,
        "True True True False True
False False True
False False True False False
True True False True
True False False False
True False True True
True False False True True
False True False True True False True False
True False
True False
True True
True True
True 1.0 True 0.0
[1.0, 2.0] (1.0, 2)
"
    );
    Ok(())
}

/// Floats inside an enum's case and a struct's fields compare field by field as Fennec compares
/// floats, with no value read whole: NaN equals NaN, `-0.0` equals `0.0`, another case is unequal,
/// and a block field goes by what it holds. Keys found equal hash alike, so a dict keeps one.
#[test]
fn floats_in_cases_and_fields_compare_and_hash_as_floats_do() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "float_fields_equal",
        include_str!("../fixtures/float_fields_equal.fen"),
        "True True False False True\nTrue True False False\nTrue False False\n3 nan again zero again\n1 2 False\n",
    )
}

/// Floats have one equality and hash everywhere: `0.0` is `-0.0`, and NaN is the same as any other
/// NaN, whatever its sign. So this is held to what that decision says, as pinned.
#[test]
fn floats_are_equal_as_decided() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"struct Pair:
    x: float
    y: float

enum Light:
    Red
    Green(seconds: float)

struct Tagged:
    x: float
    name: str

def same(a: float, b: float) -> bool:
    return a == b

def different(a: float, b: float) -> bool:
    return a != b

def main(stdout: Stdout):
    zero = 0.0
    minus = -zero
    nan = 1e300 * 1e300 - 1e300 * 1e300
    other = -nan
    one = 1.0
    stdout.print(same(zero, b=minus), same(nan, b=nan), same(nan, b=other), same(nan, b=one), same(one, b=one))
    stdout.print(different(zero, b=minus), different(nan, b=other), different(nan, b=one), different(one, b=2.0))
    stdout.print(zero == -0.0, nan == 1.0, 1.0 == nan, nan != 1.0, 1.0 != nan, -0.0 == zero)
    stdout.print(Pair(x=zero, y=nan) == Pair(x=minus, y=other), Pair(x=1.0, y=nan) == Pair(x=1.0, y=2.0))
    stdout.print(Pair(x=zero, y=nan) != Pair(x=minus, y=other))
    stdout.print((zero, nan) == (minus, other), (nan, 1.0) == (1.0, 1.0))
    stdout.print(zero in [minus], other in [nan], 1.0 in [nan])
    stdout.print(Light.Green(zero) == .Green(minus), Light.Green(nan) == .Green(other))
    stdout.print(Tagged(x=zero, name="a") == Tagged(x=minus, name="a"), Tagged(x=nan, name="a") == Tagged(x=other, name="a"))
    stdout.print(Tagged(x=1.0, name="a") == Tagged(x=2.0, name="a"), Tagged(x=1.0, name="a") == Tagged(x=1.0, name="b"))
"#;
    let dir = folder("floats_as_decided")?;
    let program = dir.join("floats.fen");
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("floats"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ours = apart_from(&dir, outcome(&Command::new(&executable).output_within()?));
    let pinned_outcome = pinned_outcome("floats_as_decided")?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(ours, pinned_outcome);
    assert_eq!(
        ours.0,
        "True True True False True
False False True True
True False False True True True
True False
False
True False
True True False
True True
True True
False False
"
    );
    Ok(())
}

/// A float sum over a generator, whose start the checker writes in by name, as an int's isn't.
#[test]
fn float_sums_over_generators_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "float_sums",
        r"struct U:
    h: float

def main(stdout: Stdout):
    us = [U(1.5), U(2.0), U(-0.25)]
    stdout.print(sum(u.h for u in us), sum(u.h for u in us if u.h > 0.0))
    stdout.print(sum((u.h for u in us), start=1.0), sum(1 if u.h > 0.0 else 0 for u in us))
",
    )
}

/// A number written out where an optional or a result of a sized one goes is held as that size:
/// `z: f32? = 0.5` checked, and then its build said the IR wasn't sound.
#[test]
fn a_number_written_out_goes_in_a_sized_optional() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "sized_optionals",
        r#"struct Spec:
    speed: f32? = None
    level: u8? = None

def give(n: int) -> f32?:
    if n == 3: return 0.5
    return None

def take(x: u8?) -> str:
    return str(x)

error Oops:
    Bad(why: str)

def half(n: int) -> f32 fails Oops:
    if n == 0: fail .Bad("zero")
    return 0.5

def maybe(n: int) -> u8? fails Oops:
    if n == 0: fail .Bad("zero")
    if n == 1: return None
    return 5

def main(stdout: Stdout) fails Oops:
    z: f32? = 0.5
    mut y: u8? = 3
    stdout.print(z, y, give(3), take(7), Spec(speed=1.5, level=7))
    y = 4
    levels: list[u8?] = [1, None]
    speeds: list[(int, f32?)] = [(1, 0.1), (2, None)]
    stdout.print(y, levels, speeds)
    n = 3
    side: f32? = 0.5 if n == 3 else None
    stdout.print(half(1)?, maybe(2)?, maybe(1)?, side)
"#,
        "0.5 3 0.5 7 Spec(speed=1.5, level=7)\n4 [1, None] [(1, 0.1), (2, None)]\n0.5 5 None 0.5\n",
    )
}

/// `in` on a list of `f32` or `u64` with a value that isn't a literal: neither built.
#[test]
fn a_sized_number_is_looked_for_in_a_list() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "a_sized_number_is_looked_for_in_a_list",
        r"def main(stdout: Stdout):
    mut items: list[f32] = [0.5]
    items.append(1.5)
    x: f32 = 1.5
    y: u64 = 1
    mut more: list[u64] = [2]
    more.append(1)
    stdout.print(x in items, y in more, x not in items)
    if y in more:
        stdout.print(more.index(y))
    words: set[u64] = {1, 2}
    stdout.print(y in words, {y: 1}, y in {y: 1})
",
        r"True True False
1
True {1: 1} True
",
    )
}

/// A remainder takes its divisor's sign and a floor division rounds down, whatever the signs, whether
/// the divisor is known where it's written, known once a call to it is copied in, or never known.
#[test]
fn a_remainder_takes_its_divisors_sign_however_the_divisor_is_known() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "remainder_signs",
        r"def wrapped(at: int, size: int) -> int:
    return at % size

def shared(at: int, size: int) -> int:
    return at // size

def main(stdout: Stdout):
    for size in [16, -16, 7, -7, 1]:
        stdout.print([wrapped(at, size) for at in [-33, -16, -1, 0, 1, 16, 33]])
        stdout.print([shared(at, size) for at in [-33, -16, -1, 0, 1, 16, 33]])
    stdout.print([wrapped(at, 16) for at in [-33, -16, -1, 0, 1, 16, 33]])
    stdout.print([wrapped(at, -16) for at in [-33, -16, -1, 0, 1, 16, 33]])
    stdout.print([shared(at, 16) for at in [-33, -16, -1, 0, 1, 16, 33]])
    stdout.print([shared(at, -16) for at in [-33, -16, -1, 0, 1, 16, 33]])
",
        "[15, 0, 15, 0, 1, 0, 1]\n[-3, -1, -1, 0, 0, 1, 2]\n[-1, 0, -1, 0, -15, 0, -15]\n[2, 1, 0, 0, -1, -1, -3]\n[2, 5, 6, 0, 1, 2, 5]\n[-5, -3, -1, 0, 0, 2, 4]\n[-5, -2, -1, 0, -6, -5, -2]\n[4, 2, 0, 0, -1, -3, -5]\n[0, 0, 0, 0, 0, 0, 0]\n[-33, -16, -1, 0, 1, 16, 33]\n[15, 0, 15, 0, 1, 0, 1]\n[-1, 0, -1, 0, -15, 0, -15]\n[-3, -1, -1, 0, 0, 1, 2]\n[2, 1, 0, 0, -1, -1, -3]\n",
    )
}
