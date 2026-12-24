//! The clocks' readings, and bytes as hex text and back.

use crate::format;
use crate::value::Value;

/// When the monotonic clock started: the first time any program read it.
fn clock_start() -> std::time::Instant {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    *START.get_or_init(std::time::Instant::now)
}

/// What a test's fake `Clock` says the time is before it sleeps: 2000-01-01T00:00:00Z, as
/// nanoseconds since 1970 began in UTC. It moves on as the test sleeps.
pub(crate) const FAKE_TIME: i64 = 946_684_800_000_000_000;

/// The wall clock's reading, in nanoseconds since 1970 began in UTC, negative before then.
pub(crate) fn wall_nanos() -> i64 {
    let now = std::time::SystemTime::now();
    match now.duration_since(std::time::UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_nanos()).unwrap_or(i64::MAX),
        Err(before) => i64::try_from(before.duration().as_nanos()).map_or(i64::MIN, |nanos| -nanos),
    }
}

/// The monotonic clock's reading, in nanoseconds since it started.
pub(crate) fn monotonic_nanos() -> i64 {
    i64::try_from(clock_start().elapsed().as_nanos()).unwrap_or(i64::MAX)
}

/// Each byte as two lowercase hex digits, with `sep` between bytes.
pub(crate) fn hex(data: &[u8], sep: &str) -> String {
    let mut out = String::with_capacity(data.len() * (2 + sep.len()));
    for (at, byte) in data.iter().enumerate() {
        if at > 0 {
            out.push_str(sep);
        }
        out.push(hex_digit(byte >> 4));
        out.push(hex_digit(byte & 15));
    }
    out
}

/// The hex digit of a number under 16. `{:02x}` takes 40 times the instructions.
fn hex_digit(of: u8) -> char {
    char::from(if of < 10 { b'0' + of } else { b'a' - 10 + of })
}

/// What's wrong with text that `from_hex` stopped reading at `at`.
pub(crate) fn hex_problem(text: &str, at: usize) -> String {
    match text.chars().nth(at) {
        Some(c) => format!(
            "`fromhex` needs two hex digits for each byte, but found {} at {at}",
            format::repr(&Value::str(c.encode_utf8(&mut [0; 4])))
        ),
        None => {
            "`fromhex` needs two hex digits for each byte, but the text ends halfway through one".to_owned()
        }
    }
}

/// The bytes that pairs of hex digits spell, with ASCII whitespace allowed between pairs. A
/// failure gives the position, in characters, of what doesn't fit.
pub(crate) fn from_hex(text: &str) -> Result<Vec<u8>, usize> {
    let mut bytes = Vec::new();
    let mut chars = text.chars().enumerate();
    while let Some((at, c)) = chars.next() {
        if c.is_ascii_whitespace() {
            continue;
        }
        let high = c.to_digit(16).ok_or(at)?;
        let Some((next, low)) = chars.next() else { return Err(at + 1) };
        let low = low.to_digit(16).ok_or(next)?;
        bytes.push(u8::try_from(high * 16 + low).map_err(|_| at)?);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::{from_hex, hex};

    #[test]
    fn every_byte_is_two_hex_digits_that_read_back() {
        for byte in 0..=255 {
            assert_eq!(hex(&[byte], ":"), format!("{byte:02x}"));
        }
        assert_eq!(hex(&[0x0f, 0xa9, 0xff], ":"), "0f:a9:ff");
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(from_hex(&hex(&all, "")), Ok(all));
    }
}
