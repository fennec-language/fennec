//! Tokens with their comments, for tools that rewrite source text, like the formatter.
//! The parser never sees comments; this is the one place they're kept.

use crate::diagnostic::Diagnostic;
use crate::lexer::{lex, lex_with_comments};
use crate::parser::interpolated_tokens;
use crate::span::Span;
use crate::token::{FPart, Tok, Token};

/// A file's tokens and the spans of its comments, both in source order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lexed {
    pub tokens: Vec<SourceToken>,
    /// Each comment runs from its `#` to the end of its line.
    pub comments: Vec<Span>,
}

/// A token's kind and where it is. Its text is the source in its span.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceToken {
    pub kind: TokenKind,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Name,
    Keyword,
    Punct,
    Number,
    Str,
    FStr,
    Newline,
    Indent,
    Dedent,
    Eof,
}

/// Lexes a whole file, keeping its comments.
pub fn lex_source(source: &str) -> Result<Lexed, Diagnostic> {
    let (tokens, comments) = lex_with_comments(source, 0)?;
    let tokens =
        tokens.into_iter().map(|token| SourceToken { kind: kind(&token.tok), span: token.span }).collect();
    Ok(Lexed { tokens, comments })
}

/// A file's tokens with the code in the braces of its f-strings and templates among them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IntoBraces {
    /// In source order. The code in braces is in its f-string's place. Where a line of the file
    /// ends and a block opens and closes is told by the file's own tokens alone.
    pub tokens: Vec<SourceToken>,
    /// The texts around the braces, and how a value is to be written as in `{x:.2}`, each with where its f-string is.
    pub texts: Vec<(Span, String)>,
}

/// Lexes a whole file, reading the code in the braces of its f-strings too. `None` for a file that
/// doesn't lex.
pub fn lex_into_braces(source: &str) -> Option<IntoBraces> {
    let mut found = IntoBraces::default();
    into_braces(lex(source, 0).ok()?, false, &mut found)?;
    Some(found)
}

fn into_braces(tokens: Vec<Token>, inside: bool, found: &mut IntoBraces) -> Option<()> {
    for token in tokens {
        let (Tok::FStr(parts) | Tok::TStr(parts)) = token.tok else {
            let kind = kind(&token.tok);
            let of_lines = [TokenKind::Newline, TokenKind::Indent, TokenKind::Dedent, TokenKind::Eof];
            if !inside || !of_lines.contains(&kind) {
                found.tokens.push(SourceToken { kind, span: token.span });
            }
            continue;
        };
        for part in parts {
            match part {
                FPart::Text(text) => found.texts.push((token.span, text)),
                FPart::Expr { source, offset, spec } => {
                    found.texts.extend(spec.map(|spec| (token.span, spec)));
                    into_braces(interpolated_tokens(&source, offset).ok()?, true, found)?;
                }
            }
        }
    }
    Some(())
}

fn kind(tok: &Tok) -> TokenKind {
    match tok {
        Tok::Name(_) => TokenKind::Name,
        Tok::Int(_) | Tok::Float(_) | Tok::Duration(_) => TokenKind::Number,
        Tok::Str(_) => TokenKind::Str,
        Tok::FStr(_) | Tok::TStr(_) => TokenKind::FStr,
        Tok::Kw(_) => TokenKind::Keyword,
        Tok::P(_) => TokenKind::Punct,
        Tok::Newline => TokenKind::Newline,
        Tok::Indent => TokenKind::Indent,
        Tok::Dedent => TokenKind::Dedent,
        Tok::Eof => TokenKind::Eof,
    }
}
