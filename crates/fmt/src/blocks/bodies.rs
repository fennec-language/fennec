//! One-line bodies. Two sit on one line when they fit, whichever way they were written: a guard
//! clause, an `if` with no `elif` or `else` whose body is one `return`, `fail`, `break` or
//! `continue`, as `if hp <= 0: return`, and a `match`'s `case` whose body is one short statement,
//! as `case .Red: "stop"`. Every other body goes on its own lines.

use super::Driver;
use crate::comments::is_layout;
use crate::spacing::{BlockKind, Tok};
use fennec_syntax::TokenKind;

const JUMPS: [&str; 4] = ["return", "fail", "break", "continue"];

/// Where the `:` is in a block statement written with its body on the same line, like
/// `case .Point: 0.0`. None for a body that opens a block of its own, which stays put.
pub(super) fn inline_body(toks: &[Tok<'_>], kind: BlockKind) -> Option<usize> {
    let mut words = toks.iter().skip_while(|tok| tok.text == "export");
    let first = words.next()?;
    let is_bench = first.text == "bench" && toks.get(1).is_some_and(|tok| tok.text.starts_with('"'));
    // In a type's body, a word with `:` straight after it is a field, as in `for: Target`.
    let field = kind == BlockKind::TypeBody && words.clone().next().is_some_and(|tok| tok.text == ":");
    let opens_block =
        matches!(first.text, "def" | "if" | "elif" | "else" | "while" | "for" | "with" | "test") && !field
            || is_bench
            || first.text == "case" && kind == BlockKind::MatchBody;
    if !opens_block || toks.last().is_some_and(|tok| tok.text == ":") {
        return None;
    }
    // A test's header can have `:` in it, `test "t" for n: int:`, so its body starts after the
    // last one. No other header has one outside brackets, and no one-line body does.
    let mut colons = top_level_colons(toks);
    if first.text == "test" { colons.last() } else { colons.next() }
}

/// Where the `:` is that ends a one-line `except`'s patterns, when a value follows it on the
/// line, as in `x = f() except .A() | .B(): []`. A line too long breaks there, the value going
/// under it as a body does: no other break reads well on a line with `except` on it, and both
/// are one tree.
pub(super) fn except_value(toks: &[Tok<'_>]) -> Option<usize> {
    let levels = depths(toks);
    let except = toks
        .iter()
        .zip(&levels)
        .position(|(tok, depth)| *depth == 0 && tok.kind == TokenKind::Keyword && tok.text == "except")?;
    let colon = top_level_colons(toks).find(|&at| at > except)?;
    (colon + 1 < toks.len()).then_some(colon)
}

/// How many brackets are open at each token, its own included.
fn depths(toks: &[Tok<'_>]) -> Vec<usize> {
    let mut depth = 0_usize;
    toks.iter()
        .map(|tok| {
            match tok.text {
                "(" | "[" | "{" if tok.kind == TokenKind::Punct => depth += 1,
                ")" | "]" | "}" if tok.kind == TokenKind::Punct => depth = depth.saturating_sub(1),
                _ => {}
            }
            depth
        })
        .collect()
}

fn top_level_colons<'t>(toks: &'t [Tok<'_>]) -> impl DoubleEndedIterator<Item = usize> + 't {
    toks.iter()
        .zip(depths(toks))
        .enumerate()
        .filter(|(_, (tok, depth))| *depth == 0 && tok.kind == TokenKind::Punct && tok.text == ":")
        .map(|(at, _)| at)
}

/// Whether a header and the one statement after its `:` go on one line when they fit, in a block of
/// `kind`: a guard clause, ignoring `else`, or a `match`'s `case`.
pub(super) fn sits_on_one_line(header: &[Tok<'_>], body: &[Tok<'_>], kind: BlockKind) -> bool {
    guards(header, body) || kind == BlockKind::MatchBody && short_case(header, body)
}

/// Whether a `match`'s `case` and the one statement in it read as one line. A statement with a `:`
/// of its own, as a guard clause or a one-line `except` has, stays under its `case`: two on one
/// line don't show which body is whose.
fn short_case(header: &[Tok<'_>], body: &[Tok<'_>]) -> bool {
    header.first().is_some_and(|tok| tok.text == "case") && top_level_colons(body).next().is_none()
}

/// Whether `if` and the statement after its `:` make a guard clause, ignoring `else`.
fn guards(header: &[Tok<'_>], body: &[Tok<'_>]) -> bool {
    header.first().is_some_and(|tok| tok.kind == TokenKind::Keyword && tok.text == "if")
        && body.first().is_some_and(|tok| tok.kind == TokenKind::Keyword && JUMPS.contains(&tok.text))
}

impl Driver<'_, '_> {
    /// Whether the `if` statement whose last line ends just before `next` goes on with an
    /// `elif` or `else`.
    pub(super) fn has_else(&self, next: usize) -> bool {
        self.all
            .get(next)
            .is_some_and(|tok| tok.kind == TokenKind::Keyword && matches!(tok.text, "elif" | "else"))
    }

    /// A guard clause or a short `case` written as a block, a header with one statement indented
    /// under it, that could be joined onto one line. Returns where its body's tokens start and end.
    pub(super) fn short_block(&self, start: usize, end: usize, kind: BlockKind) -> Option<(usize, usize)> {
        let header_ends_block =
            end.checked_sub(1).and_then(|last| self.all.get(last)).is_some_and(|tok| tok.text == ":");
        let indented = self.all.get(end + 1).is_some_and(|tok| tok.kind == TokenKind::Indent);
        if !header_ends_block || !indented || self.comments.trailing(end - 1).is_some() {
            return None;
        }
        let body_start = end + 2;
        let body_end = (body_start..self.all.len())
            .find(|&at| self.all.get(at).is_some_and(|tok| tok.kind == TokenKind::Newline))?;
        let header = self.all.get(start..end)?;
        let body = self.all.get(body_start..body_end)?;
        let one_statement = self.all.get(body_end + 1).is_some_and(|tok| tok.kind == TokenKind::Dedent);
        let joinable = sits_on_one_line(header, body, kind)
            && one_statement
            && body.last().is_none_or(|tok| tok.text != ":")
            && self.comments.leading(body_start).is_empty()
            && !(kind == BlockKind::MatchBody && self.comment_ends_body(start, body_end))
            && !self.has_else(body_end + 2);
        joinable.then_some((body_start, body_end))
    }

    /// Whether a comment on its own line closes the body whose last statement ends at `body_end`:
    /// one indented deeper than the header at `start`. Joining the body would leave it outside.
    fn comment_ends_body(&self, start: usize, body_end: usize) -> bool {
        let column = |offset: u32| self.comments.column(offset);
        let header = self.tokens.get(start).map_or(0, |token| column(token.span.start));
        (body_end..self.tokens.len())
            .find(|&at| self.tokens.get(at).is_some_and(|token| !is_layout(token.kind)))
            .and_then(|next| self.comments.starts.get(next))
            .is_some_and(|starts| starts.iter().any(|&start| column(start) > header))
    }
}
