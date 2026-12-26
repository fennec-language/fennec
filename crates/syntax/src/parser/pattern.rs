//! `match` expressions and their `case` patterns.

use super::Parser;
use crate::ast::{Expr, ExprKind, MatchArm, Pattern};
use crate::diagnostic::Diagnostic;
use crate::span::Span;
use crate::token::{Kw, Punct, Tok};

/// The built-in types a `case` names in other languages to test for one.
const BUILT_IN_TYPES: [&str; 18] = [
    "int", "float", "bool", "str", "bytes", "list", "dict", "set", "i8", "i16", "i32", "i64", "u8", "u16",
    "u32", "u64", "f32", "f64",
];

impl Parser {
    /// Whether `match` here starts a match rather than naming something called `match`.
    pub(super) fn at_match(&self) -> bool {
        self.at_soft("match")
            && match self.peek_at(1) {
                Tok::P(Punct::LParen) => self.cases_follow(),
                Tok::P(Punct::Assign | Punct::Dot | Punct::Comma | Punct::RParen | Punct::Colon)
                | Tok::Newline
                | Tok::Eof => false,
                _ => true,
            }
    }

    /// Whether this line opens a block of `case`s, so `match (left, right):` is a match over a tuple
    /// and `match(text)` a call.
    fn cases_follow(&self) -> bool {
        let mut ahead = 1;
        while !matches!(self.peek_at(ahead), Tok::Newline | Tok::Eof) {
            ahead += 1;
        }
        matches!(self.peek_at(ahead - 1), Tok::P(Punct::Colon))
            && matches!(self.peek_at(ahead + 1), Tok::Indent)
            && matches!(self.peek_at(ahead + 2), Tok::Name(name) if name == "case")
    }

    pub(super) fn match_expr(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.advance().span;
        let subject = self.or_expr()?;
        if self.at_kw(Kw::Else) {
            return Err(self
                .unexpected("`:`")
                .with_help("put what's matched in brackets, as `match (names.get(key) else other):`"));
        }
        self.expect_p(Punct::Colon)?;
        // Inside brackets a line's end and its indent aren't read, so `case` comes right after `:`.
        if self.at_soft("case") {
            return Err(Diagnostic::new("a `match`'s cases can't be read here", self.span()).with_help(
                "a `match` can't go inside brackets: name what it gives first, as `shown = match kind:`, each \
                 `case` on a line of its own",
            ));
        }
        self.expect_block_start()?;
        let arms = self.arms()?;
        let span = start.to(self.prev_span());
        Ok(Expr { kind: ExprKind::Match { subject: Box::new(subject), arms }, span })
    }

    /// The `case` arms of an indented block, up to its end: a `match`'s, or those right under
    /// `except why:`.
    pub(super) fn arms(&mut self) -> Result<Vec<MatchArm>, Diagnostic> {
        let mut arms = Vec::new();
        while !self.eat(&Tok::Dedent) && !self.at(&Tok::Eof) {
            if !self.at_soft("case") {
                return Err(self.unexpected("`case`"));
            }
            let arm_start = self.advance().span;
            let pattern_start = self.span();
            let pattern = self.pattern()?;
            self.type_or_name_in_case(&pattern, pattern_start)?;
            let guard = if self.eat_kw(Kw::If) { Some(self.expr()?) } else { None };
            self.expect_p(Punct::Colon)?;
            let body = self.block()?;
            arms.push(MatchArm { pattern, guard, body, span: arm_start.to(self.prev_span()) });
        }
        self.block_ended = true;
        Ok(arms)
    }

    /// Refuses a built-in type written as a `case`, as `case int:`, which would be a name for any
    /// value, and a name after a `case`'s pattern, as `case Circle as round:`.
    fn type_or_name_in_case(&self, pattern: &Pattern, start: Span) -> Result<(), Diagnostic> {
        let one = std::slice::from_ref(pattern);
        let alternatives = if let Pattern::Or(several) = pattern { several } else { one };
        for alternative in alternatives {
            if let Pattern::Bind(name) = alternative
                && BUILT_IN_TYPES.contains(&name.as_str())
            {
                let message = format!("`case {name}` doesn't test for a type");
                let help = format!("a built-in type is tested with `is`, as `if value is {name}:`");
                return Err(Diagnostic::new(message, start.to(self.prev_span())).with_help(help));
            }
        }
        if self.at_p(Punct::Comma) {
            let message = "a `case`'s items go inside brackets";
            return Err(Diagnostic::new(message, self.span()).with_help(
                "write a list's in square ones, as `case [first, second]:`, and a tuple's in round ones, as \
                 `case (first, second):`",
            ));
        }
        if self.at_kw(Kw::As) {
            return Err(Diagnostic::new("a `case` can't name the value it matches", self.span()).with_help(
                "name the value before the `match`, as `match shape:`: inside `case Circle:`, `shape` is a \
                 `Circle`",
            ));
        }
        // `case count: int:`, with a type after the name as a parameter has one.
        if let Pattern::Bind(name) = pattern
            && self.at_p(Punct::Colon)
            && let Tok::Name(ty) = self.peek_at(1)
            && matches!((self.peek_at(2), self.peek_at(3)), (Tok::P(Punct::Colon), Tok::Newline))
        {
            let help = if BUILT_IN_TYPES.contains(&ty.as_str()) {
                format!("ask with `is`, as `case {name} if {name} is {ty}:`")
            } else {
                format!("write `case {ty}:`: what's matched is a `{ty}` under it")
            };
            let span = self.tokens.get(self.pos + 1).map_or(start, |token| token.span);
            let message = "a `case` has no type after a name";
            return Err(Diagnostic::new(message, span).with_help(help));
        }
        Ok(())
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
            Tok::P(Punct::LBracket) => self.list_items(),
            Tok::P(Punct::Star) => {
                let message = "`*` in a `case` takes the rest of a list's items, so it goes inside `[...]`";
                Err(Diagnostic::new(message, token.span)
                    .with_help("write the list's items in square brackets, as `case [first, *rest]:`"))
            }
            _ => {
                self.pos -= 1;
                Err(self.unexpected("a pattern"))
            }
        }
    }

    /// What's inside `[...]` in a `case`: a pattern for each of a list's items, and at most one
    /// `*name` or `*_` for those the others leave.
    fn list_items(&mut self) -> Result<Pattern, Diagnostic> {
        let mut items = Vec::new();
        let mut rest = None;
        while !self.at_p(Punct::RBracket) {
            let star = self.span();
            if self.eat_p(Punct::Star) {
                if rest.is_some() {
                    let message = "a `case` takes the rest of a list's items once";
                    return Err(Diagnostic::new(message, star)
                        .with_help("keep one `*`, and write a name or `_` for each other item"));
                }
                rest = Some(items.len());
                items.push(match self.name("a name or `_` after `*`")? {
                    name if name == "_" => Pattern::Wildcard,
                    name => Pattern::Bind(name),
                });
            } else {
                items.push(self.pattern()?);
            }
            if !self.eat_p(Punct::Comma) {
                break;
            }
        }
        self.expect_p(Punct::RBracket)?;
        Ok(Pattern::List { items, rest })
    }

    /// What a case's parentheses hold: patterns by position, as in `Point(a, b)`, or each
    /// after the name of the field it matches, as in `Point(x=a, y=_)`, but not both.
    fn pattern_args(&mut self) -> Result<(Vec<Pattern>, Vec<String>), Diagnostic> {
        let mut args = Vec::new();
        let mut fields = Vec::new();
        if self.eat_p(Punct::LParen) {
            while !self.at_p(Punct::RParen) {
                let start = self.span();
                if self.at_p(Punct::Dot) && matches!(self.peek_at(1), Tok::P(Punct::Dot)) {
                    let message = "a pattern doesn't say it leaves fields out";
                    let help = "name the fields you want, as `case .Moved(x=x):`, or take the brackets off to match the case whatever it holds, as `case .Moved:`";
                    return Err(Diagnostic::new(message, start).with_help(help));
                }
                let named =
                    matches!(self.peek(), Tok::Name(_)) && matches!(self.peek_at(1), Tok::P(Punct::Assign));
                if !args.is_empty() && named == fields.is_empty() {
                    let message = "a pattern names every field it matches, or none of them";
                    let help = match self.peek() {
                        Tok::Name(name) if named => {
                            format!("take `{name}=` off, or name the fields before it too")
                        }
                        Tok::Name(name) if name != "_" => format!("name this one too, as `{name}={name}`"),
                        _ => "name this one too, as `size=_`".to_owned(),
                    };
                    return Err(Diagnostic::new(message, start).with_help(help));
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
