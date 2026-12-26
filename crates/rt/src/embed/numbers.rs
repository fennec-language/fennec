//! `int(text)` and `float(text)` for native code. Text that isn't a number comes from outside the
//! program, so it fails with an `InvalidValue` rather than stopping it, which native code makes
//! from the message here.

use super::heap::{block_text, text_address};
use super::{State, with};

fn text_of(state: &State, text: i64) -> String {
    state.heap.block(text.cast_unsigned()).map(block_text).unwrap_or_default()
}

/// The most bytes a number's text is read from where it is, whitespace around it and all.
const SHORT: usize = 40;

/// Reads `text` as a number with `parse`, the whitespace around it ignored as `str::trim` ignores
/// it. Short ASCII text, as a number's is, is read from its block's words into bytes on the stack,
/// with no `String` made: for ASCII, `trim`'s whitespace is tab to carriage return and space.
/// Anything else goes through `trim` itself.
fn parsed<T: std::str::FromStr>(state: &State, text: i64) -> Option<T> {
    let (words, length) = words_of(state, text)?;
    parsed_words(words, length)
}

/// The words a string's bytes are in, and how many bytes there are.
fn words_of(state: &State, text: i64) -> Option<(&[u64], usize)> {
    let block = state.heap.block(text.cast_unsigned())?;
    let length = block.get(2).and_then(|length| usize::try_from(*length).ok()).unwrap_or(0);
    Some((block.get(super::heap::TEXT_HEADER_WORDS..).unwrap_or_default(), length))
}

/// [`parsed`] for a text given as the words its bytes are in, packed eight to a word, and how
/// many bytes there are: a block's, or an inline header's own.
fn parsed_words<T: std::str::FromStr>(words: &[u64], length: usize) -> Option<T> {
    if length <= SHORT {
        let mut bytes = [0_u8; SHORT + 8];
        for (to, word) in bytes.as_chunks_mut::<8>().0.iter_mut().zip(words.iter().take(length.div_ceil(8))) {
            *to = word.to_le_bytes();
        }
        let bytes = bytes.get(..length).unwrap_or_default();
        if bytes.is_ascii() {
            let space = |byte: &u8| matches!(byte, b'\t'..=b'\r' | b' ');
            let start = bytes.iter().position(|byte| !space(byte)).unwrap_or(bytes.len());
            let end = bytes.iter().rposition(|byte| !space(byte)).map_or(start, |at| at + 1);
            let number = std::str::from_utf8(bytes.get(start..end).unwrap_or_default()).ok()?;
            return number.parse().ok();
        }
    }
    let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).take(length).collect();
    String::from_utf8(bytes).ok()?.trim().parse().ok()
}

/// The powers of ten a float holds exactly.
const POWERS: [f64; 23] = [
    1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16, 1e17, 1e18,
    1e19, 1e20, 1e21, 1e22,
];

/// The float a plain decimal says, as `-12.75`: digits with at most one point among them, and no
/// whitespace, exponent or `+`. Its digits as an int and the power of ten under them are both exact
/// in a float when there are few enough, so dividing one by the other rounds once, to the float
/// nearest the text, which is the one `str::parse` gives. Anything else is `None`, and read by that.
fn plain_decimal(words: &[u64], length: usize) -> Option<f64> {
    if length > 24 {
        return None;
    }
    let bytes = words.iter().flat_map(|word| word.to_le_bytes()).take(length);
    let (mut digits, mut count, mut after_point, mut point, mut negative) =
        (0_u64, 0_usize, 0_usize, false, false);
    for (at, byte) in bytes.enumerate() {
        match byte {
            b'0'..=b'9' => {
                digits = digits * 10 + u64::from(byte - b'0');
                count += 1;
                after_point += usize::from(point);
            }
            b'.' if !point => point = true,
            b'-' if at == 0 => negative = true,
            _ => return None,
        }
        // Eighteen digits fit in a word, and one more wouldn't be exact anyway.
        if count > 18 {
            return None;
        }
    }
    if count == 0 || digits > 1 << f64::MANTISSA_DIGITS {
        return None;
    }
    #[expect(clippy::cast_precision_loss, reason = "a float holds every int up to 2 to the 53 exactly")]
    let size = digits as f64 / POWERS.get(after_point)?;
    Some(if negative { -size } else { size })
}

/// A float from the words its text is in, and how many bytes there are.
fn float_from(words: &[u64], length: usize) -> Option<f64> {
    plain_decimal(words, length).or_else(|| parsed_words(words, length))
}

/// `int(text)`, with the whitespace around the number ignored: whether it was one, with the
/// number written to `bits`. A value of two words isn't given back whole, since platforms differ
/// on how one comes back.
pub extern "C" fn parse_int(text: i64, bits: &mut i64) -> i64 {
    with(|state| match parsed::<i64>(state, text) {
        Some(number) => {
            *bits = number;
            1
        }
        None => 0,
    })
}

/// `float(text)`, as [`parse_int`] reads an int, with the float's bits written to `bits`.
pub extern "C" fn parse_float(text: i64, bits: &mut i64) -> i64 {
    with(|state| match words_of(state, text).and_then(|(words, length)| float_from(words, length)) {
        Some(number) => {
            *bits = number.to_bits().cast_signed();
            1
        }
        None => 0,
    })
}

/// `f32(text)`, as [`parse_float`] reads a float: the `f32` nearest the text, read straight to it
/// rather than through an `f64`, which could round twice, with the bits of the `f64` that's exactly
/// it written to `bits`, as native code holds an `f32`.
pub extern "C" fn parse_f32(text: i64, bits: &mut i64) -> i64 {
    with(|state| match parsed::<f32>(state, text) {
        Some(number) => {
            *bits = f64::from(number).to_bits().cast_signed();
            1
        }
        None => 0,
    })
}

/// `f32(text)` for a text given as its header, as [`parse_float_header`] reads a float.
pub extern "C" fn parse_f32_header(t0: u64, t1: u64, t2: u64, bits: &mut i64) -> i64 {
    with(|state| {
        let header = [t0, t1, t2];
        let (words, length) = super::text::bytes_of(state, &header);
        match parsed_words::<f32>(words, length) {
            Some(number) => {
                *bits = f64::from(number).to_bits().cast_signed();
                1
            }
            None => 0,
        }
    })
}

/// `fennec_parse_float_header(text, bits)`: `float(text)` for a text given as its header, inline
/// or holding a block, so a short one is read where it is and none is made a block first. Whether
/// it was a float, with its bits written to `bits`, as [`parse_float`] says.
pub extern "C" fn parse_float_header(t0: u64, t1: u64, t2: u64, bits: &mut i64) -> i64 {
    with(|state| {
        let header = [t0, t1, t2];
        let (words, length) = super::text::bytes_of(state, &header);
        match float_from(words, length) {
            Some(number) => {
                *bits = number.to_bits().cast_signed();
                1
            }
            None => 0,
        }
    })
}

/// A new string saying text isn't a number: an int if `int` isn't 0, or else a float. The text
/// comes from outside, so past 40 characters only its first 20 are quoted, then how long it was.
pub extern "C" fn not_a_number(text: i64, int: i64) -> i64 {
    super::made_with("fennec_not_a_number", |state| {
        let what = if int == 0 { "a float" } else { "an int" };
        let message = format!("{} isn't {what}", quoted_input(&text_of(state, text)));
        text_address(state, &message)
    })
}

/// Text from outside as a message quotes it: whole, or past 40 characters, its first 20 and `…`,
/// then how long it was, as `"12345678901234567890…" (5,000 characters)`.
fn quoted_input(text: &str) -> String {
    let length = text.chars().count();
    if length <= 40 {
        return format!("{text:?}");
    }
    let start: String = text.chars().take(20).collect();
    format!("\"{}…\" ({} characters)", start.escape_debug(), with_commas(length))
}

/// `n` with a comma between each group of three digits, as `5,000`.
pub(crate) fn with_commas(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{float_from, parsed_words, plain_decimal};

    /// Text as a header's words hold it: its bytes, eight to a word.
    fn words(text: &str) -> (Vec<u64>, usize) {
        let mut bytes = text.as_bytes().to_vec();
        bytes.resize(bytes.len().div_ceil(8) * 8, 0);
        let words =
            bytes.chunks(8).map(|chunk| u64::from_le_bytes(chunk.try_into().unwrap_or([0; 8]))).collect();
        (words, text.len())
    }

    fn f32_of(text: &str) -> Option<f32> {
        let (words, length) = words(text);
        parsed_words::<f32>(&words, length)
    }

    /// `f32(text)` reads text straight to the nearest `f32`: just past halfway from one to the next
    /// `f32` rounds up, where reading it to an `f64` first would land on halfway, then round down to
    /// one. Around it, space is let be, `nan` and `inf` read as `float` reads them, and text that
    /// isn't a number reads as nothing.
    #[test]
    fn an_f32_is_read_straight_to_the_nearest() {
        let just_past_half = "1.00000005960464477539062500001";
        assert_eq!(f32_of(just_past_half), Some(1.000_000_1));
        let through_f64: f64 = just_past_half.parse().unwrap_or(0.0);
        #[expect(clippy::cast_possible_truncation, reason = "the f64 rounded to an f32, as said")]
        let twice = through_f64 as f32;
        assert_eq!(twice, 1.0);
        assert_eq!(f32_of(" 0.1 "), Some(0.1));
        assert_eq!(f32_of("inf"), Some(f32::INFINITY));
        assert!(f32_of("nan").is_some_and(f32::is_nan));
        assert_eq!(f32_of("1e39"), Some(f32::INFINITY));
        assert_eq!(f32_of("fox"), None);
        assert_eq!(f32_of(""), None);
    }

    /// A plain decimal is read as `str::parse` reads it, to the last bit, by digits alone while there
    /// are few enough, and as anything else is when there aren't: random ones of up to 21 digits, with
    /// the point anywhere, and each kind of text that isn't one.
    #[test]
    fn a_plain_decimal_is_the_float_parse_gives() {
        let mut state = 7_u64;
        let mut next = |below: u64| {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) % below
        };
        let mut texts: Vec<String> = [
            "",
            "-",
            ".",
            "-.",
            "5.",
            ".5",
            "-0",
            "-0.0",
            "1.2.3",
            "+4",
            "1e5",
            " 1.5",
            "1-2",
            "--1",
            "nan",
            "9007199254740992",
            "9007199254740993",
            "9007199254740992.5",
            "0.000000000000000001",
            "1,5",
            "é",
        ]
        .map(str::to_owned)
        .into();
        for _ in 0..20_000 {
            let digits: String =
                (0..=next(21)).map(|_| char::from(b'0' + u8::try_from(next(10)).unwrap_or(0))).collect();
            let at = usize::try_from(next(22)).unwrap_or(0).min(digits.len());
            let (whole, part) = digits.split_at(at);
            let sign = if next(2) == 0 { "" } else { "-" };
            texts.push(format!("{sign}{whole}{}{part}", if next(5) == 0 { "" } else { "." }));
        }
        let mut quick = 0;
        for text in &texts {
            let (words, length) = words(text);
            let wanted = text.trim().parse::<f64>().ok().map(f64::to_bits);
            assert_eq!(float_from(&words, length).map(f64::to_bits), wanted, "{text:?}");
            if let Some(read) = plain_decimal(&words, length) {
                assert_eq!(Some(read.to_bits()), wanted, "{text:?} by its digits");
                quick += 1;
            }
        }
        assert!(quick > texts.len() / 2, "only {quick} of {} were read by their digits", texts.len());
    }
}
