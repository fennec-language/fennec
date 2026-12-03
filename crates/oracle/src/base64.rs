//! Bytes as base64 text, with the standard alphabet and `=` filling out the last four characters,
//! as `std.base64`'s `encode` and `decode` write and read it and JSON saves bytes.

/// The digit for six bits, 0 to 63.
fn digit(n: u32) -> char {
    let byte = match n {
        0..=25 => n + 65,
        26..=51 => n + 71,
        52..=61 => n - 4,
        62 => 43,
        _ => 47,
    };
    char::from(u8::try_from(byte).unwrap_or(b'/'))
}

/// The six bits a digit stands for, or `None` for a byte that isn't one.
fn bits_of(byte: u8) -> Option<u32> {
    let byte = u32::from(byte);
    match byte {
        65..=90 => Some(byte - 65),
        97..=122 => Some(byte - 71),
        48..=57 => Some(byte + 4),
        43 => Some(62),
        47 => Some(63),
        _ => None,
    }
}

/// `data` written in base64.
pub(crate) fn encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for group in data.chunks(3) {
        let byte = |at: usize| group.get(at).copied().map_or(0, u32::from);
        let n = (byte(0) << 16) | (byte(1) << 8) | byte(2);
        out.push(digit(n >> 18));
        out.push(digit((n >> 12) & 63));
        out.push(if group.len() > 1 { digit((n >> 6) & 63) } else { '=' });
        out.push(if group.len() > 2 { digit(n & 63) } else { '=' });
    }
    out
}

/// The bytes base64 `text` stands for, or `None` for text that isn't base64 as `std.base64`
/// reads it: a length that isn't a multiple of 4 with its `=`, a digit too many, a byte that
/// isn't a digit, or a last digit with bits that stand for nothing, so each value has one text.
pub(crate) fn decode(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    let size = bytes.len();
    let mut end = size;
    while end > 0 && size - end < 2 && bytes.get(end - 1) == Some(&b'=') {
        end -= 1;
    }
    if !size.is_multiple_of(4) || end % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(end / 4 * 3);
    for group in bytes.get(..end)?.chunks(4) {
        let mut n: u32 = 0;
        for byte in group {
            n = n * 64 + bits_of(*byte)?;
        }
        let count = group.len();
        // A short last group stands for fewer bytes: 2 digits for 1, 3 for 2.
        n <<= 6 * (4 - u32::try_from(count).ok()?);
        if (count == 2 && n & 0xffff != 0) || (count == 3 && n & 0xff != 0) {
            return None;
        }
        out.push(u8::try_from(n >> 16).ok()?);
        if count > 2 {
            out.push(u8::try_from((n >> 8) & 255).ok()?);
        }
        if count > 3 {
            out.push(u8::try_from(n & 255).ok()?);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::{decode, encode};

    /// Each as `std.base64`'s own examples and RFC 4648's have it, both ways.
    #[test]
    fn bytes_go_to_base64_and_back_as_std_writes_them() {
        for (data, text) in [
            (&b""[..], ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (b"foob", "Zm9vYg=="),
            (b"fooba", "Zm9vYmE="),
            (b"foobar", "Zm9vYmFy"),
            (&[0xfb, 0xff][..], "+/8="),
        ] {
            assert_eq!(encode(data), text);
            assert_eq!(decode(text).as_deref(), Some(data));
        }
    }

    /// What `std.base64.decode` refuses.
    #[test]
    fn text_std_refuses_isnt_read() {
        for text in ["Zg", "Zg=", "Zm9vY", "Zm9vYg=a", "Zh==", "Zm9=", "Z===", "Zm 9v", "-_8="] {
            assert_eq!(decode(text), None, "{text}");
        }
    }
}
