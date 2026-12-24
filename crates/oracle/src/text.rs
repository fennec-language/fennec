//! How numbers and strings are written as text, as the compiled program writes them: floats as
//! Python writes them, strings in quotes inside a collection, and f-string format specs.
//! Rests on: unpromised text-written-as-python.

use std::fmt::Write as _;

/// A float as Fennec prints it: the fewest digits that read back as the same float, always with a
/// point or an exponent, and with an exponent below 1e-4 and from 1e16 up, written as Python does,
/// as in `1e-05` and `1.5e+17`.
pub(crate) fn float(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".to_owned() } else { "-inf".to_owned() };
    }
    if x != 0.0 && !(1e-4..1e16).contains(&x.abs()) {
        return with_python_exponent(&format!("{x:e}"));
    }
    if x.fract() == 0.0 { format!("{x}.0") } else { format!("{x}") }
}

/// An `f32` as Fennec prints it: as a float prints, with the shortest digits that read back as
/// the same `f32`, as `docs/language.md` says.
pub(crate) fn float32(x: f32) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".to_owned() } else { "-inf".to_owned() };
    }
    if x != 0.0 && !(1e-4..1e16).contains(&x.abs()) {
        return with_python_exponent(&format!("{x:e}"));
    }
    if x.fract() == 0.0 { format!("{x}.0") } else { format!("{x}") }
}

/// Rust's `1.5e17` written as Python writes it, `1.5e+17`, with at least two digits after the sign.
fn with_python_exponent(text: &str) -> String {
    match text.split_once('e') {
        Some((mantissa, exponent)) => {
            let (sign, digits) = exponent.strip_prefix('-').map_or(("+", exponent), |digits| ("-", digits));
            format!("{mantissa}e{sign}{digits:0>2}")
        }
        None => text.to_owned(),
    }
}

/// A string as it shows inside a collection: in double quotes, as a program would write it. A
/// character that can't be seen is written as its code, and one that joins onto the letter before
/// it, as an accent of its own does, only where the string starts.
pub(crate) fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for (at, c) in text.chars().enumerate() {
        let named = [('"', '"'), ('\\', '\\'), ('\n', 'n'), ('\t', 't'), ('\r', 'r'), ('\0', '0')];
        if let Some((_, letter)) = named.iter().find(|(named, _)| *named == c) {
            out.extend(['\\', *letter]);
            continue;
        }
        // Rust quotes a lone character with its joining marks left alone after another one.
        let after = format!("-{c}");
        let seen =
            if at == 0 { format!("{c:?}").chars().count() == 3 } else { after.escape_debug().count() == 2 };
        if seen || c == '\'' {
            out.push(c);
            continue;
        }
        let code = u32::from(c);
        let (letter, digits) = match code {
            0..0x100 => ('x', 2),
            0x100..0x1_0000 => ('u', 4),
            _ => ('U', 8),
        };
        let _ = write!(out, "\\{letter}{code:0digits$x}");
    }
    out.push('"');
    out
}

/// What a number looks like under an f-string's format spec, or `None` for a spec the oracle
/// doesn't model. A spec is an optional `,` for thousands, an optional `.N` for places, and an
/// optional `f` or `d`.
pub(crate) enum Number {
    Int(i64),
    Float(f64),
    /// An `f32`: with places, the float it is, and without, the shortest text that reads back as
    /// it, as it prints.
    F32(f32),
}

pub(crate) fn with_spec(number: &Number, spec: &str) -> Option<String> {
    let (comma, rest) = spec.strip_prefix(',').map_or((false, spec), |rest| (true, rest));
    let (places, kind) = match rest.strip_prefix('.') {
        Some(rest) => {
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            let places = digits.parse::<usize>().ok()?;
            (Some(places), rest.get(digits.len()..).unwrap_or(""))
        }
        None => (None, rest),
    };
    let text = match (number, kind, places) {
        (Number::Int(n), "" | "d", None) => n.to_string(),
        (Number::Int(n), "" | "f", Some(places)) => format!("{:.places$}", int_as_float(*n)),
        // A NaN or an infinity prints as it does without a spec, so a NaN is `nan`, not Rust's `NaN`.
        (Number::Float(x), "" | "f", Some(_)) if !x.is_finite() => float(*x),
        (Number::Float(x), "" | "f", Some(places)) => format!("{x:.places$}"),
        (Number::Float(x), "" | "f", None) => float(*x),
        (Number::F32(x), "" | "f", None) => float32(*x),
        (Number::F32(x), "" | "f", Some(_)) => return with_spec(&Number::Float(f64::from(*x)), spec),
        _ => return None,
    };
    Some(if comma { thousands(&text) } else { text })
}

/// A format's width: what fills it, the side as it's written, and how many characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Widened {
    fill: char,
    side: char,
    count: usize,
}

/// The width a format starts with, and the format after it: `*^9` and `.2f` for `*^9.2f`. A `0`
/// before the width is a side of its own, `=` as Python names it, which fills after the sign.
pub(crate) fn split_width(spec: &str) -> (Option<Widened>, &str) {
    let is_side = |at: usize| matches!(spec.chars().nth(at), Some('<' | '>' | '^'));
    let written = if is_side(1) { 2 } else { usize::from(is_side(0)) };
    let after: usize = spec.chars().take(written).map(char::len_utf8).sum();
    let rest = spec.get(after..).unwrap_or_default();
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let Ok(count) = digits.parse::<usize>() else { return (None, spec) };
    let mut said = spec.chars();
    let (fill, side) = match written {
        2 => (said.next().unwrap_or(' '), said.next().unwrap_or('<')),
        1 => (' ', said.next().unwrap_or('<')),
        _ if digits.starts_with('0') => ('0', '='),
        _ => (' ', ' '),
    };
    (Some(Widened { fill, side, count }), rest.get(digits.len()..).unwrap_or_default())
}

/// `text` made at least as wide as `width` says.
pub(crate) fn widened(text: String, width: Option<Widened>, is_number: bool) -> String {
    let Some(Widened { fill, side, count }) = width else { return text };
    let mut chars: Vec<char> = text.chars().collect();
    let sign = usize::from(text.starts_with('-'));
    let mut to_front = false;
    while chars.len() < count {
        match side {
            '<' => chars.push(fill),
            '>' => chars.insert(0, fill),
            '=' => chars.insert(sign, fill),
            // The first of each two goes after, so an odd one is after too.
            '^' => {
                chars.insert(if to_front { 0 } else { chars.len() }, fill);
                to_front = !to_front;
            }
            _ if is_number => chars.insert(0, fill),
            _ => chars.push(fill),
        }
    }
    chars.into_iter().collect()
}

/// An int as the nearest float, as `float(n)` gives it.
#[expect(clippy::cast_precision_loss, reason = "an int becomes the nearest float, as the language says")]
pub(crate) fn int_as_float(n: i64) -> f64 {
    n as f64
}

/// A number's whole part with a comma between each group of three digits.
fn thousands(number: &str) -> String {
    let (sign, digits) = number.strip_prefix('-').map_or(("", number), |rest| ("-", rest));
    let (whole, fraction) =
        digits.split_once('.').map_or((digits, None), |(whole, fraction)| (whole, Some(fraction)));
    let mut grouped = String::new();
    let count = whole.chars().count();
    for (at, c) in whole.chars().enumerate() {
        if at > 0 && (count - at) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    match fraction {
        Some(fraction) => format!("{sign}{grouped}.{fraction}"),
        None => format!("{sign}{grouped}"),
    }
}

#[cfg(test)]
mod tests {
    use super::{Number, float, float32, with_spec};

    /// The range `f32(x)` says it holds when it stops is the least and largest `f32`, as they print.
    #[test]
    fn an_f32_that_doesnt_fit_says_the_range_an_f32_prints_as() {
        let said =
            format!("it doesn't fit in f32, which holds {} to {}: ", float32(f32::MIN), float32(f32::MAX));
        assert_eq!(fennec_check::F32_DOESNT_FIT, said);
    }

    /// What `stdout.print` writes for each of these floats, built natively.
    #[test]
    fn floats_print_as_fennec_prints_them() {
        let cases = [
            (1.0 / 3.0, "0.3333333333333333"),
            (100.0, "100.0"),
            (1e16, "1e+16"),
            (1e15, "1000000000000000.0"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (-1.5e-10, "-1.5e-10"),
            (0.1 + 0.2, "0.30000000000000004"),
            (5e-324, "5e-324"),
            (f64::MAX, "1.7976931348623157e+308"),
            (-0.0, "-0.0"),
            (f64::INFINITY, "inf"),
            (f64::NEG_INFINITY, "-inf"),
            (f64::NAN, "nan"),
        ];
        for (x, written) in cases {
            assert_eq!(float(x), written, "{x:e}");
        }
    }

    #[test]
    fn specs_write_what_the_formatting_example_shows() {
        assert_eq!(with_spec(&Number::Int(1_234_567), ",").as_deref(), Some("1,234,567"));
        assert_eq!(with_spec(&Number::Int(-1_234_567), ",").as_deref(), Some("-1,234,567"));
        assert_eq!(with_spec(&Number::Float(1234.5), ",.2f").as_deref(), Some("1,234.50"));
        assert_eq!(with_spec(&Number::Float(-0.5), ",").as_deref(), Some("-0.5"));
        assert_eq!(with_spec(&Number::Int(7), ".2f").as_deref(), Some("7.00"));
        assert_eq!(with_spec(&Number::Float(2.5), "f").as_deref(), Some("2.5"));
        assert_eq!(with_spec(&Number::Float(87.456), ".1f").as_deref(), Some("87.5"));
        assert_eq!(with_spec(&Number::Int(7), "x"), None);
    }
}
