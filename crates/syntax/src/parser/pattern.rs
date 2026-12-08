//! `match` expressions and their `case` patterns.

use super::Parser;
use crate::ast::{Expr, ExprKind, MatchArm, Pattern};
use crate::diagnostic::Diagnostic;
use crate::token::{Kw, Punct, Tok};

impl Parser {
    /// Whether `match` here starts a match rather than naming something called `match`.
    pub(super) fn at_match(&self) -> bool {
        self.at_soft("match")
            && !matches!(
                self.peek_at(1),
                Tok::P(
                    Punct::Assign | Punct::LParen | Punct::Dot | Punct::Comma | Punct::RParen | Punct::Colon
                ) | Tok::Newline
                    | Tok::Eof
            )
    }

    pub(super) fn match_expr(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.advance().span;
        let subject = self.or_expr()?;
        self.expect_p(Punct::Colon)?;
        self.expect_block_start()?;
        let arms = self.arms(false)?;
        let span = start.to(self.prev_span());
        Ok(Expr { kind: ExprKind::Match { subject: Box::new(subject), arms }, span })
    }

    /// The `case` arms of an indented block, up to its end: a `match`'s, or those right under
    /// `except why:`.
    /// A `match`'s `case` arms, or an `except why:`'s when `under_except`, whose cases aren't in
    /// brackets.
    pub(super) fn arms(&mut self, under_except: bool) -> Result<Vec<MatchArm>, Diagnostic> {
        let mut arms = Vec::new();
        while !self.eat(&Tok::Dedent) && !self.at(&Tok::Eof) {
            if !self.at_soft("case") {
                return Err(self.unexpected("`case`"));
            }
            let arm_start = self.advance().span;
            let pattern = if under_except { self.failure_cases("case")? } else { self.pattern()? };
            let guard = if self.eat_kw(Kw::If) { Some(self.expr()?) } else { None };
            self.expect_p(Punct::Colon)?;
            let body = self.block()?;
            arms.push(MatchArm { pattern, guard, body, span: arm_start.to(self.prev_span()) });
        }
        self.block_ended = true;
        Ok(arms)
    }

    /// The cases a failure is matched against, after `except` or `case` under `except why:`
    /// (`written`). A failure is never a tuple, so cases in brackets, as `except (Closed() |
    /// TimedOut()): 0` or Python's `except (Closed(), TimedOut()): 0`, are refused, with the fix
    /// that takes the brackets off and joins the cases with `|`.
    pub(super) fn failure_cases(&mut self, written: &str) -> Result<Pattern, Diagnostic> {
        let first = self.pos;
        let open = self.at_p(Punct::LParen).then(|| self.span());
        let pattern = self.pattern()?;
        let (Some(open), Pattern::Tuple(items)) = (open, &pattern) else { return Ok(pattern) };
        let close = self.prev_span();
        // The commas between the cases, not those inside one.
        let mut depth = 0_usize;
        let mut commas = Vec::new();
        for token in self.tokens.get(first..self.pos).unwrap_or_default() {
            match token.tok {
                Tok::P(Punct::LParen) => depth += 1,
                Tok::P(Punct::RParen) => depth = depth.saturating_sub(1),
                Tok::P(Punct::Comma) if depth == 1 => commas.push(token.span),
                _ => {}
            }
        }
        let joined = if items.len() > 1 { "Fennec joins cases with `|`, so take" } else { "take" };
        let example = if written == "case" {
            "`case Closed() | TimedOut():`"
        } else {
            "`except Closed() | TimedOut(): 0`"
        };
        let mut refused = Diagnostic::new("the cases after `except` aren't in brackets", open.to(close))
            .with_help(format!("{joined} the brackets off, as {example}: `fennec fix` makes this change"))
            .with_fix(open, "")
            .with_fix(close, "");
        for comma in commas {
            refused = refused.with_fix(comma, " |");
        }
        Err(refused)
    }

    /// A pattern, or several separated by `|`, any of which matches.
    pub(super) fn pattern(&mut self) -> Result<Pattern, Diagnostic> {
        self.nested(Self::pattern_here)
    }

    /// A pattern, one level deeper than what holds it.
    fn pattern_here(&mut self) -> Result<Pattern, Diagnostic> {
        let first = self.one_pattern()?;
        if !self.at_p(Punct::Pipe) {
            return Ok(first);
        }
        let mut alternatives = vec![first];
        while self.eat_p(Punct::Pipe) {
            alternatives.push(self.one_pattern()?);
        }
        Ok(Pattern::Or(alternatives))
    }

    fn one_pattern(&mut self) -> Result<Pattern, Diagnostic> {
        let token = self.advance();
        let literal = |kind| Ok(Pattern::Literal(Expr { kind, span: token.span }));
        match token.tok {
            Tok::Name(name) if name == "_" => Ok(Pattern::Wildcard),
            Tok::P(Punct::Dot) => {
                let name = self.name("an enum case")?;
                let (args, fields) = self.pattern_args()?;
                Ok(Pattern::Variant { name, dotted: true, args, fields })
            }
            // `physics.Hit(amount)`: a case from a module imported whole.
            Tok::Name(mut name) if self.at_p(Punct::Dot) => {
                while self.eat_p(Punct::Dot) {
                    name = format!("{name}.{}", self.name("a name")?);
                }
                let (args, fields) = self.pattern_args()?;
                Ok(Pattern::Variant { name, dotted: false, args, fields })
            }
            Tok::Name(name) if name.starts_with(|c: char| c.is_ascii_uppercase()) => {
                let (args, fields) = self.pattern_args()?;
                Ok(Pattern::Variant { name, dotted: false, args, fields })
            }
            Tok::Name(name) => Ok(Pattern::Bind(name)),
            // `case .Button(ref clicks):` changes the field where it is.
            Tok::Kw(Kw::Ref) => Ok(Pattern::RefBind(self.name("a name after `ref`")?)),
            Tok::Int(n) => literal(ExprKind::Int(n)),
            Tok::Float(x) => literal(ExprKind::Float(x)),
            Tok::Str(text) => literal(ExprKind::Str(text)),
            Tok::Kw(Kw::True) => literal(ExprKind::Bool(true)),
            Tok::Kw(Kw::False) => literal(ExprKind::Bool(false)),
            Tok::Kw(Kw::None) => literal(ExprKind::None),
            Tok::P(Punct::Minus) => match self.advance().tok {
                Tok::Int(n) => literal(ExprKind::Int(-n)),
                Tok::Float(x) => literal(ExprKind::Float(-x)),
                _ => Err(Diagnostic::new("expected a number after `-`", token.span)),
            },
            Tok::P(Punct::LParen) => {
                let mut items = Vec::new();
                while !self.at_p(Punct::RParen) {
                    items.push(self.pattern()?);
                    if !self.eat_p(Punct::Comma) {
                        break;
                    }
                }
                self.expect_p(Punct::RParen)?;
                Ok(Pattern::Tuple(items))
            }
            _ => {
                self.pos -= 1;
                Err(self.unexpected("a pattern"))
            }
        }
    }

    /// What a case's parentheses hold: patterns by position, as in `Point(a, b)`, or each
    /// after the name of the field it matches, as in `Point(x=a, y=_)`, but not both.
    fn pattern_args(&mut self) -> Result<(Vec<Pattern>, Vec<String>), Diagnostic> {
        let mut args = Vec::new();
        let mut fields = Vec::new();
        if self.eat_p(Punct::LParen) {
            while !self.at_p(Punct::RParen) {
                let start = self.span();
                let named =
                    matches!(self.peek(), Tok::Name(_)) && matches!(self.peek_at(1), Tok::P(Punct::Assign));
                if !args.is_empty() && named == fields.is_empty() {
                    let message = "a pattern names every field it matches, or none of them";
                    return Err(Diagnostic::new(message, start));
                }
                if named {
                    let field = self.name("a field")?;
                    self.advance();
                    if fields.contains(&field) {
                        return Err(Diagnostic::new(format!("this pattern names `{field}` twice"), start));
                    }
                    fields.push(field);
                }
                args.push(self.pattern()?);
                if !self.eat_p(Punct::Comma) {
                    break;
                }
            }
            self.expect_p(Punct::RParen)?;
        }
        Ok((args, fields))
    }
}
