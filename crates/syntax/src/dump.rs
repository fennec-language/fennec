//! Plain-text dumps of the token stream and the syntax tree. The self-hosted front end in
//! `selfhost/` prints the same text, so the two can be compared line by line.

use std::fmt::Write as _;

mod tree;

use crate::diagnostic::Diagnostic;
use crate::lexer::lex;
use crate::parser::parse;
use crate::token::{FPart, Tok};

/// Every token in `source`, one per line, or the error that stopped the lexer.
pub fn tokens(source: &str) -> String {
    match lex(source, 0) {
        Ok(tokens) => {
            let mut text = String::new();
            for token in tokens {
                let _ = writeln!(text, "{}..{} {}", token.span.start, token.span.end, tok(&token.tok));
            }
            text
        }
        Err(diagnostic) => error(&diagnostic),
    }
}

/// The syntax tree of `source`, one node per line, or the error that stopped the parser.
pub fn tree(source: &str) -> String {
    match parse(source) {
        Ok(module) => {
            let mut tree = tree::Tree::default();
            tree.module(&module);
            tree.text
        }
        Err(diagnostic) => error(&diagnostic),
    }
}

/// A diagnostic as the dumps show it: its span and message, then its help on a second line.
pub fn error(diagnostic: &Diagnostic) -> String {
    let mut text =
        format!("error {}..{} {}\n", diagnostic.span.start, diagnostic.span.end, diagnostic.message);
    if let Some(help) = &diagnostic.help {
        let _ = writeln!(text, "help {help}");
    }
    text
}

fn tok(tok: &Tok) -> String {
    match tok {
        Tok::Name(name) => format!("name {name}"),
        Tok::Int(value) => format!("int {value}"),
        Tok::Float(value) => format!("float {}", float(*value)),
        Tok::Duration(nanos) => format!("duration {nanos}"),
        Tok::Str(text) => format!("str {}", quoted(text)),
        Tok::FStr(parts) => {
            let parts: Vec<String> = parts.iter().map(fpart).collect();
            format!("fstr {}", parts.join(" | "))
        }
        Tok::TStr(parts) => {
            let parts: Vec<String> = parts.iter().map(fpart).collect();
            format!("tstr {}", parts.join(" | "))
        }
        Tok::Kw(kw) => format!("keyword {}", kw.text()),
        Tok::P(punct) => format!("punct {}", punct.text()),
        Tok::Newline => "newline".to_owned(),
        Tok::Indent => "indent".to_owned(),
        Tok::Dedent => "dedent".to_owned(),
        Tok::Eof => "eof".to_owned(),
    }
}

fn fpart(part: &FPart) -> String {
    match part {
        FPart::Text(text) => format!("text {}", quoted(text)),
        FPart::Expr { source, offset, spec: None } => format!("expr {offset} {}", quoted(source)),
        FPart::Expr { source, offset, spec: Some(spec) } => {
            format!("expr {offset} {} spec {}", quoted(source), quoted(spec))
        }
    }
}

/// A string in double quotes, with backslashes, quotes and line breaks escaped.
pub(crate) fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\0' => out.push_str("\\0"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A text the way it shows inside a list or another value: in quotes, as it could be written in a
/// program, and read back as the same text. Letters of any language are shown as they are, the
/// marks that join onto one among them, and what can't be seen is written as its code.
pub struct Quoted<'t>(pub &'t str);

impl std::fmt::Display for Quoted<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_char('"')?;
        // What's shown as it is goes out a run at a time.
        let mut shown = 0;
        for (at, c) in self.0.char_indices() {
            let escape = match c {
                '"' => Some("\\\""),
                '\\' => Some("\\\\"),
                '\n' => Some("\\n"),
                '\t' => Some("\\t"),
                '\r' => Some("\\r"),
                '\0' => Some("\\0"),
                ' '..='~' => continue,
                _ if can_be_seen(c, at == 0) => continue,
                _ => None,
            };
            f.write_str(self.0.get(shown..at).unwrap_or_default())?;
            shown = at + c.len_utf8();
            match (escape, u32::from(c)) {
                (Some(escape), _) => f.write_str(escape)?,
                (None, code @ ..=0xff) => write!(f, "\\x{code:02x}")?,
                (None, code @ ..=0xffff) => write!(f, "\\u{code:04x}")?,
                (None, code) => write!(f, "\\U{code:08x}")?,
            }
        }
        f.write_str(self.0.get(shown..).unwrap_or_default())?;
        f.write_char('"')
    }
}

/// Whether a character shows as itself in a text. A mark that joins onto the letter before it does
/// except where the text starts, where it would join onto the quote.
fn can_be_seen(c: char, first: bool) -> bool {
    // `escape_debug` of a character writes such a mark as its code, and of a text only at its start.
    let itself = |mut written: std::str::EscapeDebug<'_>, at: usize| written.nth(at) == Some(c);
    c.escape_debug().len() == 1 || (!first && itself(format!("a{c}").escape_debug(), 1))
}

/// A float the way Fennec prints one, as `fennec_rt::format::float` does: with a decimal
/// point when it's whole, and with an exponent when it's very large or very small.
#[expect(clippy::float_cmp, reason = "checking for a whole number is an exact comparison")]
pub fn float(x: f64) -> String {
    if x.is_nan() {
        "nan".to_owned()
    } else if x.is_infinite() {
        if x.is_sign_positive() { "inf".to_owned() } else { "-inf".to_owned() }
    } else if x != 0.0 && !(1e-4..1e16).contains(&x.abs()) {
        let text = format!("{x:e}");
        match text.split_once('e') {
            Some((mantissa, exponent)) => {
                let (sign, digits) =
                    exponent.strip_prefix('-').map_or(("+", exponent), |digits| ("-", digits));
                format!("{mantissa}e{sign}{digits:0>2}")
            }
            None => text,
        }
    } else if x == x.trunc() {
        format!("{x:.1}")
    } else {
        format!("{x}")
    }
}

#[cfg(test)]
mod tests {
    use super::Quoted;

    /// A text shown in a list is what a program would write for it, in any language.
    #[test]
    fn a_quoted_text_reads_back_as_itself() {
        let shown = [
            ("fox's \"den\"", r#""fox's \"den\"""#),
            ("a\\b\n\t\r\0", r#""a\\b\n\t\r\0""#),
            ("\u{1b}[2J\u{7f}\u{85}", r#""\x1b[2J\x7f\x85""#),
            ("हिन्दी e\u{301} นี่", "\"हिन्दी e\u{301} นี่\""),
            ("\u{301}x", r#""\u0301x""#),
            ("a\u{200b}b\u{202e}", r#""a\u200bb\u202e""#),
            ("🦊\u{e0001}", r#""🦊\U000e0001""#),
            ("", r#""""#),
        ];
        for (text, written) in shown {
            assert_eq!(Quoted(text).to_string(), written);
            let read = crate::parse(&format!("x = {written}\n")).unwrap();
            let again = crate::parse(&format!("x = {}\n", Quoted(text))).unwrap();
            assert_eq!(format!("{read:?}"), format!("{again:?}"));
            assert!(format!("{read:?}").contains(&format!("{text:?}")), "{read:?}");
        }
    }
}
