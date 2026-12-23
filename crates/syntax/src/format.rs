//! The width in an f-string's format, as in `{name:<12}`, `{price:>8.2f}` or `{day:02}`: how many
//! characters the text takes at least, which side it's on, and what fills the rest. What the
//! engines share, so they pad alike.

/// The widest a format can say, which is far past any line: more is a mistake.
pub const MOST_WIDE: usize = 9_999;

/// Which side of its width a value goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Middle,
}

/// The width a format starts with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Width {
    /// The character that fills it, a space unless one's written before the side.
    pub fill: char,
    /// The side written, `<`, `>` or `^`. With none, a number goes on the right, so its digits line
    /// up, and anything else on the left.
    pub side: Option<Side>,
    /// `{day:02}`: zeros fill it, after a number's sign.
    pub zeros: bool,
    /// How many characters it is at least.
    pub at_least: usize,
}

/// The width `spec` starts with, and the rest of the format after it. None when it says no width,
/// or a side and no width.
pub fn width(spec: &str) -> Option<(Width, &str)> {
    let mut chars = spec.chars();
    let (first, second) = (chars.next()?, chars.next());
    let (fill, side, rest) = match (second.and_then(side_of), side_of(first)) {
        (Some(side), _) => (first, Some(side), chars.as_str()),
        (None, Some(side)) => (' ', Some(side), spec.get(first.len_utf8()..)?),
        (None, None) => (' ', None, spec),
    };
    let zeros = rest.starts_with('0');
    let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    let (number, after) = rest.split_at(digits);
    let at_least = number.parse().ok()?;
    Some((Width { fill, side, zeros, at_least }, after))
}

fn side_of(c: char) -> Option<Side> {
    match c {
        '<' => Some(Side::Left),
        '>' => Some(Side::Right),
        '^' => Some(Side::Middle),
        _ => None,
    }
}

impl Width {
    /// `text` filled out to the width. `number` is whether it's a number's. In the middle, an odd
    /// character more goes after it, as Python puts it.
    pub fn filled(&self, text: &str, number: bool) -> String {
        let missing = self.at_least.saturating_sub(text.chars().count());
        if missing == 0 {
            return text.to_owned();
        }
        if self.zeros {
            let (sign, digits) = text.strip_prefix('-').map_or(("", text), |digits| ("-", digits));
            return format!("{sign}{}{digits}", "0".repeat(missing));
        }
        let before = match self.side {
            Some(Side::Left) => 0,
            Some(Side::Right) => missing,
            Some(Side::Middle) => missing / 2,
            None => missing * usize::from(number),
        };
        let mut filled = String::with_capacity(text.len() + missing * self.fill.len_utf8());
        filled.extend(std::iter::repeat_n(self.fill, before));
        filled.push_str(text);
        filled.extend(std::iter::repeat_n(self.fill, missing - before));
        filled
    }
}

#[cfg(test)]
mod tests {
    use super::width;

    fn padded(spec: &str, text: &str, number: bool) -> (String, String) {
        let (width, rest) = width(spec).unwrap();
        (width.filled(text, number), rest.to_owned())
    }

    /// Each as Python's `format(value, spec)` gives it.
    #[test]
    fn a_width_fills_the_side_it_says() {
        for (spec, text, number, filled, rest) in [
            ("<5", "ab", false, "ab   ", ""),
            (">5", "ab", false, "   ab", ""),
            ("^5", "ab", false, " ab  ", ""),
            ("*^7", "ab", false, "**ab***", ""),
            ("5", "ab", false, "ab   ", ""),
            ("5", "42", true, "   42", ""),
            ("8.2f", "3.14", true, "    3.14", ".2f"),
            ("🦊<4", "é", false, "é🦊🦊🦊", ""),
            ("05", "-42", true, "-0042", ""),
            ("0>5", "-42", true, "00-42", ""),
            ("<<4", "ab", false, "ab<<", ""),
            ("2", "word", false, "word", ""),
            ("10,", "1,234", true, "     1,234", ","),
        ] {
            assert_eq!(padded(spec, text, number), (filled.to_owned(), rest.to_owned()), "{spec}");
        }
        for spec in ["", ",", ".2f", "<", "x<", "d", "99999999999999999999999"] {
            assert_eq!(width(spec), None, "{spec}");
        }
    }
}
