//! Numbers in an f-string's format, as `{price:.2f}` and `{count:,}`, and any text filled out to a
//! width, as `{name:<12}`: made in a header's words with nothing made on the way, where it fits.

use fennec_syntax::format::{Side, Width};

use super::{
    INLINE_BYTES, Text, block_of, chars_of, header_of, inline, inline_length, inline_words, tag_with,
};
use crate::embed::heap::{retain, text_address};
use crate::embed::with;

/// The side of its width a text goes on, as `fennec_text_padded` takes it. `ZEROS` fills after the
/// sign.
pub const LEFT: i64 = 0;
pub const RIGHT: i64 = 1;
pub const MIDDLE: i64 = 2;
pub const ZEROS: i64 = 3;

/// An inline text written from its last byte to its first.
#[derive(Default)]
struct Backwards {
    words: [u64; 3],
    length: usize,
}

impl Backwards {
    #[inline]
    fn put(&mut self, byte: u8) {
        let [first, second, third] = self.words;
        self.words = [first << 8 | u64::from(byte), second << 8 | first >> 56, third << 8 | second >> 56];
        self.length += 1;
    }

    /// The header, when all that was put in fits in one.
    fn header(self) -> Option<Text> {
        (self.length <= INLINE_BYTES).then(|| Text { words: tag_with(self.words, self.length) })
    }
}

/// The text of `scaled` with its last `places` digits after a point, and commas between thousands
/// where they're asked for. `None` when it doesn't fit in a header.
fn with_point(scaled: u64, places: usize, (negative, commas): (bool, bool)) -> Option<Text> {
    let mut text = Backwards::default();
    let (mut rest, mut count) = (scaled, 0);
    // At least one digit before the point, and `places` after it.
    while rest > 0 || count <= places {
        if count == places && places > 0 {
            text.put(b'.');
        }
        if commas && count > places && (count - places).is_multiple_of(3) {
            text.put(b',');
        }
        text.put(b'0' + u8::try_from(rest % 10).unwrap_or(0));
        rest /= 10;
        count += 1;
    }
    if negative {
        text.put(b'-');
    }
    text.header()
}

/// `x` without its sign, times ten to `places`, to the nearest whole number, and of two as near the
/// even one: what its digits to `places` are. It's worked out exactly, as `x` is a whole number of
/// some power of two. `None` when it doesn't fit, or `x` isn't a number.
fn scaled(x: f64, places: usize) -> Option<u64> {
    const FRACTION_BITS: u32 = 52;
    // Ten to the 19 is the most a `u64` holds.
    let power = u32::try_from(places).ok().and_then(|places| 10_u64.checked_pow(places))?;
    let bits = x.to_bits();
    let (exponent, fraction) = ((bits >> FRACTION_BITS) & 0x7ff, bits & ((1 << FRACTION_BITS) - 1));
    // The smallest have no first bit left out, and the same exponent as the ones above them.
    let whole = if exponent == 0 { fraction } else { fraction | 1 << FRACTION_BITS };
    let multiple = u128::from(whole) * u128::from(power);
    // `x` is `whole` halved this many times.
    let halvings = 1075 - i64::try_from(exponent.max(1)).ok()?;
    if x.is_finite() && halvings <= 0 {
        // Doubled at most 63 times, it's under 2^53 times 2^63 times ten to the 19.
        let doublings = u32::try_from(-halvings).ok().filter(|doublings| *doublings < 11)?;
        return u64::try_from(multiple << doublings).ok();
    }
    if !x.is_finite() {
        return None;
    }
    let Some(halvings) = u32::try_from(halvings).ok().filter(|halvings| *halvings < 128) else {
        // Under 2^53 times 2^64, halved so often, it's less than a half.
        return Some(0);
    };
    let (near, left) = (multiple >> halvings, multiple & ((1 << halvings) - 1));
    let half = 1 << (halvings - 1);
    let up = left > half || (left == half && near % 2 == 1);
    u64::try_from(near + u128::from(up)).ok()
}

/// `fennec_fixed_header(x, places, commas)`: a float to `places` decimal places, as `{x:.2f}` and
/// `{x:,.2f}` show it, as a header.
pub extern "C" fn fixed_header(x: f64, places: i64, commas: i8) -> Text {
    let commas = commas != 0;
    let quick = usize::try_from(places).ok().and_then(|places| {
        scaled(x, places).and_then(|scaled| with_point(scaled, places, (x.is_sign_negative(), commas)))
    });
    quick.unwrap_or_else(|| long_fixed(x, places, commas))
}

/// [`fixed_header`] for what takes more than a header, or isn't a number.
#[cold]
fn long_fixed(x: f64, places: i64, commas: bool) -> Text {
    let spec = format!("{}.{places}f", if commas { "," } else { "" });
    let shown = crate::format::with_spec(&crate::value::Value::Float(x), &spec);
    header_of(&shown.unwrap_or_default())
}

/// `fennec_grouped_header(n)`: an int with commas between its thousands, as `{n:,}` shows it, as a
/// header.
pub extern "C" fn grouped_header(n: i64) -> Text {
    with_point(n.unsigned_abs(), 0, (n < 0, true)).unwrap_or_else(|| {
        header_of(&crate::format::with_spec(&crate::value::Value::Int(n), ",").unwrap_or_default())
    })
}

/// `fennec_grouped_float_header(x)`: a float as it prints, with commas between its thousands, as
/// `{x:,}` shows it, as a header.
pub extern "C" fn grouped_float_header(x: f64) -> Text {
    header_of(&crate::format::with_spec(&crate::value::Value::Float(x), ",").unwrap_or_default())
}

/// `fennec_text_padded(text, at_least, fill, side)`: a text given as its header filled out to
/// `at_least` characters with the character `fill` has the code of, as a header with an owner of
/// its own.
pub extern "C" fn padded(t0: u64, t1: u64, t2: u64, at_least: i64, fill: i64, side: i64) -> Text {
    let words = [t0, t1, t2];
    if let Some(short) = inline_words(&words)
        && let Some(padded) = padded_inline(short, inline_length(&words), (at_least, fill, side))
    {
        return padded;
    }
    with(|state| {
        let at_least = usize::try_from(at_least).unwrap_or(0);
        let chars = usize::try_from(chars_of(state, &words)).unwrap_or(0);
        if chars >= at_least {
            if let Some(address) = block_of(&words) {
                retain(state, address);
            }
            return Text { words };
        }
        let fill = u32::try_from(fill).ok().and_then(char::from_u32).unwrap_or(' ');
        let side_of = match side {
            LEFT => Side::Left,
            MIDDLE => Side::Middle,
            _ => Side::Right,
        };
        let width = Width { fill, side: Some(side_of), zeros: side == ZEROS, at_least };
        let filled = width.filled(&super::text_of(state, &words), false);
        if filled.len() <= INLINE_BYTES {
            return Text { words: inline(filled.as_bytes()) };
        }
        let address = text_address(state, &filled).cast_unsigned();
        Text { words: [address, u64::try_from(filled.len()).unwrap_or(0), 0] }
    })
}

/// [`padded`] for a text of `length` bytes held in `words`, filled by an ASCII character to a text
/// that fits in a header too: its words moved up, with the fill in what's under and over them.
fn padded_inline(words: [u64; 3], length: usize, (at_least, fill, side): (i64, i64, i64)) -> Option<Text> {
    let fill = u8::try_from(fill).ok().filter(u8::is_ascii)?;
    let carry_on: u32 = words.iter().map(|word| super::super::strings::carried_on(*word).count_ones()).sum();
    let chars = length - usize::try_from(carry_on).ok()?;
    let missing = usize::try_from(at_least).ok()?.saturating_sub(chars);
    let whole = length + missing;
    if whole > INLINE_BYTES {
        return None;
    }
    let before = match side {
        LEFT => 0,
        MIDDLE => missing / 2,
        _ => missing,
    };
    let (under, all, text) = (up_to(before), up_to(whole), moved_up(up_to(length), before));
    let moved = moved_up(words, before);
    let mut made = [0, 1, 2].map(|at| {
        let filled = at_word(&all, at) & (at_word(&under, at) | !at_word(&text, at));
        u64::from_ne_bytes([fill; 8]) & filled | at_word(&moved, at)
    });
    // Zeros go after the sign, which the first of them changes places with.
    if side == ZEROS && missing > 0 && words.first().is_some_and(|word| word.to_le_bytes().starts_with(b"-"))
    {
        let swapped = u64::from(b'-' ^ b'0');
        if let Some(first) = made.first_mut() {
            *first ^= swapped;
        }
        if let Some(word) = made.get_mut(before / 8) {
            *word ^= swapped << (before % 8 * 8);
        }
    }
    Some(Text { words: tag_with(made, whole) })
}

fn at_word(words: &[u64; 3], at: usize) -> u64 {
    words.get(at).copied().unwrap_or(0)
}

/// Words whose first `bytes` bytes are all ones.
fn up_to(bytes: usize) -> [u64; 3] {
    [0, 8, 16].map(|start| match bytes.saturating_sub(start) {
        0 => 0,
        more @ 1..8 => (1 << (more * 8)) - 1,
        _ => u64::MAX,
    })
}

/// Words with their bytes `bytes` places on, zeros before them, and those past the end gone.
fn moved_up(words: [u64; 3], bytes: usize) -> [u64; 3] {
    let shift = bytes % 8 * 8;
    [0, 1, 2].map(|at: usize| {
        let from = |back: usize| at.checked_sub(bytes / 8 + back).map_or(0, |at| at_word(&words, at));
        from(0) << shift | from(1) >> 1 >> (63 - shift)
    })
}

#[cfg(test)]
mod tests {
    use fennec_syntax::format::width;

    use super::super::super::{Tables, finish, start, with};
    use super::super::{header_of, inline_bytes, text_of};
    use super::{LEFT, MIDDLE, RIGHT, ZEROS, fixed_header, grouped_header, padded};
    use crate::stdlib::random::splitmix;
    use crate::value::Value;

    fn text(header: super::Text) -> String {
        with(|state| Some(text_of(state, &header.words))).unwrap()
    }

    /// Each float to each number of places, with commas and without, is what Rust's own exact
    /// formatting gives: floats of every size, ties, and what doesn't fit in a header.
    #[test]
    fn a_float_to_some_places_is_its_exact_value_rounded() {
        start(Tables::default(), crate::Inputs::default());
        let mut floats = vec![
            0.0,
            -0.0,
            0.5,
            1.5,
            2.5,
            -2.5,
            0.125,
            0.375,
            0.25,
            999.995,
            0.05,
            1e15,
            1e16,
            1e19,
            1.8e19,
            1e22,
            4_503_599_627_370_496.5,
            9_007_199_254_740_993.0,
            f64::MAX,
            f64::MIN_POSITIVE,
            5e-324,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            1234.5678,
            999_999.999,
            -1_234_567.891,
        ];
        for at in 0..3000 {
            let random = |n: i64| splitmix(7, at * 3 + n);
            floats.push(f64::from_bits(random(0)));
            floats.push(f64::from(u32::try_from(random(1) >> 32).unwrap()) / 1000.0);
            // A tie at some place.
            floats.push(f64::from(u32::try_from(random(2) >> 44).unwrap()) / 1024.0);
        }
        for x in floats {
            for places in (0..=9).chain([17, 19, 20, 40]) {
                for commas in [false, true] {
                    let spec = format!("{}.{places}f", if commas { "," } else { "" });
                    let wanted = crate::format::with_spec(&Value::Float(x), &spec).unwrap();
                    let shown = text(fixed_header(x, places, i8::from(commas)));
                    assert_eq!(shown, wanted, "{x:?} as {spec}");
                }
            }
        }
        for n in [0, 7, -7, 999, 1000, -1000, 1_234_567, i64::MAX, i64::MIN] {
            assert_eq!(text(grouped_header(n)), crate::format::with_spec(&Value::Int(n), ",").unwrap());
        }
        finish();
    }

    /// Texts of each length filled out to each width, on each side, by one byte and by more, are
    /// what [`fennec_syntax::format::Width::filled`] gives, in a header where they fit.
    #[test]
    fn a_text_is_filled_out_on_its_side_whatever_its_length() {
        let tables =
            Tables { shapes: vec![std::rc::Rc::new(crate::packed::Element::Str)], ..Tables::default() };
        start(tables, crate::Inputs::default());
        let texts = ["", "7", "-7", "-", "é", "seven..", "eight...", "nine line", "日本語", "-1234567.25"];
        let texts = texts.map(str::to_owned).into_iter().chain((14..30).map(|n| "x".repeat(n)));
        for shown in texts {
            for at_least in 0..32 {
                for (spec, side) in [("<", LEFT), (">", RIGHT), ("^", MIDDLE), ("0", ZEROS)] {
                    for fill in [' ', '*', 'é', '🦊'] {
                        let spec = if side == ZEROS {
                            format!("0{at_least}")
                        } else {
                            format!("{fill}{spec}{at_least}")
                        };
                        let fill = if side == ZEROS { '0' } else { fill };
                        let wanted = width(&spec).unwrap().0.filled(&shown, true);
                        let [a, b, c] = header_of(&shown).words;
                        let made = padded(a, b, c, at_least, i64::from(u32::from(fill)), side);
                        assert_eq!(
                            inline_bytes(&made.words).is_some(),
                            wanted.len() <= 23,
                            "{shown:?} {spec}"
                        );
                        assert_eq!(text(made), wanted, "{shown:?} as {spec}");
                    }
                }
            }
        }
        finish();
    }
}
