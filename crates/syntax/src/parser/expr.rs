//! Expressions, from lowest precedence to highest: arrow functions and `match`; conditional
//! expressions and `else` defaults; `or`; `and`; `not`; comparisons; `|`; `^`; `&`; `<< >>`;
//! `+ -`; `* / // %`; unary `-` and `~`; `**`; then calls, attributes, indexing, `?` and `?.`.

use super::Parser;
use crate::ast::{
    Arg, BinOp, CompKind, Expr, ExprKind, FStrPart, MatchArm, Pattern, Stmt, StmtKind, UnaryOp,
};
use crate::diagnostic::Diagnostic;
use crate::span::Span;
use crate::token::{FPart, Kw, Punct, Tok};

/// What an expression made at its top, outside any parentheses.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Formed {
    /// `a if condition else b`.
    Conditional,
    /// `value else default`.
    Fallback,
    Plain,
}

/// A one-line `if` and a fallback `else` in one expression, without parentheses saying which
/// holds which: `int.parse(text) else 80 if given else 8080` reads two ways. The fix writes the
/// parentheses around `inner`, the way it's read.
fn mixed_else(inner: &Expr) -> Diagnostic {
    let at_end = Span { start: inner.span.end, end: inner.span.end };
    let at_start = Span { start: inner.span.start, end: inner.span.start };
    Diagnostic::new(
        "a one-line `if` and a fallback `else` need parentheses to share an expression",
        inner.span,
    )
    .with_help("put this part in parentheses, or give the `if` or the fallback a line of its own")
    .with_fix(at_start, "(")
    .with_fix(at_end, ")")
}

impl Parser {
    pub(super) fn expr(&mut self) -> Result<Expr, Diagnostic> {
        self.nested(Self::expr_made).map(|(made, _)| made)
    }

    /// An expression, and whether this call made a one-line `if` or a fallback `else` of its own,
    /// rather than reading one inside parentheses.
    fn expr_made(&mut self) -> Result<(Expr, Formed), Diagnostic> {
        let at_top = std::mem::take(&mut self.value_at_top);
        if self.at_match() {
            return Ok((self.match_expr()?, Formed::Plain));
        }
        if let Some(lambda) = self.lambda()? {
            return Ok((lambda, Formed::Plain));
        }
        let value = self.or_expr()?;
        if self.eat_kw(Kw::If) {
            let cond = self.or_expr()?;
            // Which items a comprehension takes, before its `for`.
            if self.at_kw(Kw::For) {
                return Err(Diagnostic::new("a comprehension's `if` goes after its `for`", self.span())
                    .with_help("write `[x for x in items if x > 1]`"));
            }
            if !self.eat_kw(Kw::Else) {
                if self.line_word() == "for" && self.at_p(Punct::Colon) {
                    return Err(Diagnostic::new("a loop's line has no `if`", self.span())
                        .with_help("write it on a line of its own under the `for`, as `if x > 1:`"));
                }
                return Err(Diagnostic::new("a conditional expression needs `else`", self.span())
                    .with_help("write `a if condition else b`"));
            }
            let (otherwise, made) = self.nested(Self::expr_made)?;
            if made == Formed::Fallback {
                return Err(mixed_else(&otherwise));
            }
            let span = self.whole(&value).to(self.whole(&otherwise));
            let kind = ExprKind::Cond {
                then: Box::new(value),
                cond: Box::new(cond),
                otherwise: Box::new(otherwise),
            };
            return Ok((Expr { kind, span }, Formed::Conditional));
        }
        if self.eat_kw(Kw::Else) {
            let word = self.prev_span();
            let default = match self.peek() {
                Tok::Kw(Kw::Continue | Kw::Break | Kw::Return | Kw::Fail) => self.leaving()?,
                Tok::P(Punct::Colon) => self.leaving_block(None)?,
                // `else as why:`, the form before 2026-11-11, is refused with the fix.
                Tok::Kw(Kw::As) => {
                    let both = word.to(self.span());
                    return Err(Diagnostic::new(
                        "a failure is handled with `except why:`: `else` is for a value that's missing",
                        both,
                    )
                    .with_help("write `except` for `else as`")
                    .with_fix(both, "except"));
                }
                _ => {
                    let (default, made) = self.expr_made()?;
                    if made == Formed::Conditional {
                        return Err(mixed_else(&default));
                    }
                    default
                }
            };
            let span = self.whole(&value).to(self.whole(&default));
            let kind = ExprKind::Else { value: Box::new(value), default: Box::new(default), except: false };
            return Ok((Expr { kind, span }, Formed::Fallback));
        }
        if self.at(&Tok::Kw(Kw::Except)) {
            if !at_top {
                return Err(Diagnostic::new(
                    "`except` goes after a whole right side, a bare call or `return`",
                    self.span(),
                )
                .with_help(
                    "give the call a line of its own, as `got = f() except why:`, and use `got` here",
                ));
            }
            let handler = self.except_handler()?;
            let span = self.whole(&value).to(handler.span);
            let kind = ExprKind::Else { value: Box::new(value), default: Box::new(handler), except: true };
            return Ok((Expr { kind, span }, Formed::Fallback));
        }
        Ok((value, Formed::Plain))
    }

    /// What follows `except`, written in as the same one-case `match` an `else` block is: any
    /// failure, `except why:` with a block of statements or of `case` arms, which becomes a
    /// `match why:` in the block, or one case, as `except InvalidValue(): 8080`, whose pattern is
    /// the case's.
    fn except_handler(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.advance().span;
        // Python's `except InvalidValue as problem:`.
        if let (Tok::Name(case), Tok::Kw(Kw::As), Tok::Name(name)) =
            (self.peek().clone(), self.peek_at(1), self.peek_at(2))
        {
            let span = self.span().to(self.tokens.get(self.pos + 2).map_or(start, |token| token.span));
            return Err(Diagnostic::new("Fennec doesn't name a failure with `as`", span).with_help(format!(
                "write `except {name}:` to name any failure, or `except {case}(): ...` to handle only `{case}`"
            )));
        }
        if let (Tok::Name(name), Tok::P(Punct::Colon)) = (self.peek().clone(), self.peek_at(1))
            && name.starts_with(char::is_uppercase)
        {
            let help = format!(
                "write `except {name}():` to handle only `{name}`, or a lowercase name to handle any failure"
            );
            return Err(Diagnostic::new(
                format!("`{name}` after `except` would name any failure"),
                self.span(),
            )
            .with_help(help));
        }
        if let (Tok::Name(name), Tok::P(Punct::Colon)) = (self.peek().clone(), self.peek_at(1))
            && name != "_"
        {
            let at = self.advance().span;
            return self.named_handler(start, (name, at));
        }
        // `except:`, or what to do with no failure named, as `except return` and `except 0`.
        if !matches!(self.peek(), Tok::Name(_) | Tok::P(Punct::Dot | Punct::LParen)) {
            return Err(Diagnostic::new("`except` names the failure it handles", self.span())
                .with_help("write `except why:` and use `why` in the block, or name one case, as `except InvalidValue(): 8080`"));
        }
        let pattern = self.pattern()?;
        if !self.at_p(Punct::Colon) {
            // `except ValueError as why:`, as Python names one.
            let named = matches!(self.peek(), Tok::Kw(Kw::As));
            return Err(Diagnostic::new("`except` and its case need a `:`", self.span()).with_help(if named {
                "write `except why:`: `why` is the failure, whichever it is, and a `case` for each under it tells them apart"
            } else {
                "write the case, a `:` and what it gives, as `except InvalidValue(): 8080`"
            }));
        }
        let arm_start = self.advance().span;
        let body = self.block()?;
        // The case's statement on the line has ended the line, and an indented block has ended
        // with its dedent: either way the statement it's in has no line ending of its own left.
        self.block_ended = true;
        let span = arm_start.to(self.prev_span());
        // The failure has a name nobody can write, as the one case's `match` is over it.
        let failure = format!("except{}failure", crate::visit::HIDDEN);
        let arm = MatchArm { pattern, guard: None, body, span };
        Ok(self.handler_over(start, (failure, start), vec![arm]))
    }

    /// `except why:` and its block, of statements, or of `case` arms, which are a `match why:`
    /// in the block.
    fn named_handler(&mut self, start: Span, (failure, at): (String, Span)) -> Result<Expr, Diagnostic> {
        let arms_follow = matches!(self.peek_at(1), Tok::Newline)
            && matches!(self.peek_at(2), Tok::Indent)
            && matches!(self.peek_at(3), Tok::Name(word) if word == "case");
        if !arms_follow {
            let mut handler = self.leaving_block(Some(failure))?;
            handler.span = start.to(handler.span);
            return Ok(handler);
        }
        self.advance();
        self.expect_block_start()?;
        let arms = self.arms()?;
        Ok(self.handler_over(start, (failure, at), arms))
    }

    /// A handler whose block is a `match` over the failure, named `failure`, with these arms.
    /// The `match` over the failure covers only its arms, a span of its own: analyses tell
    /// expressions apart by span, and one that shared the handler's would hide both, as a way out
    /// of an arm did from a `with` source's cleanup.
    fn handler_over(&self, start: Span, (failure, at): (String, Span), arms: Vec<MatchArm>) -> Expr {
        let span = start.to(self.prev_span());
        let first = arms.first().map_or(span, |arm| arm.span);
        let over = first.to(arms.last().map_or(span, |arm| arm.span));
        let subject = Box::new(Expr { kind: ExprKind::Name(failure.clone()), span: at });
        let matched = Expr { kind: ExprKind::Match { subject, arms }, span: over };
        let mut handler =
            leaving_match(start, vec![Stmt { kind: StmtKind::Expr(matched), span: over }], span);
        if let ExprKind::Match { arms, .. } = &mut handler.kind
            && let Some(arm) = arms.first_mut()
        {
            arm.pattern = Pattern::Bind(failure);
        }
        handler
    }

    /// `continue`, `break`, `return` or `fail` after `else`, as a `match` with one case that leaves, which
    /// lowering and every analysis already follow out of the expression.
    fn leaving(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.span();
        let word = self.peek().clone();
        self.advance();
        let kind = match word {
            Tok::Kw(Kw::Continue) => StmtKind::Continue,
            Tok::Kw(Kw::Break) => StmtKind::Break,
            Tok::Kw(Kw::Fail) => StmtKind::Fail(self.expr()?),
            _ if matches!(self.peek(), Tok::Newline | Tok::Eof | Tok::Dedent) => StmtKind::Return(None),
            _ => StmtKind::Return(Some(self.expr()?)),
        };
        let span = start.to(self.prev_span());
        Ok(leaving_match(start, vec![Stmt { kind, span }], span))
    }

    /// An `else:` block, which leaves or gives the value, as in `text = fs.read(path) else:` with
    /// `stdout.print(...)` and `return` under it, or `""` as its last line. It's the same `match`
    /// as `else return`, with more statements in its case, and the checker sees that it leaves or
    /// gives a value of the right type. `else as failure:`, its form for a failure before
    /// 2026-11-11, is read too, for the checker to refuse with `except failure:` as the fix.
    fn leaving_block(&mut self, failure: Option<String>) -> Result<Expr, Diagnostic> {
        let start = self.advance().span;
        let body = self.block()?;
        // A statement on the line has ended the line, and an indented block has ended with its
        // dedent, as in `except_handler`.
        self.block_ended = true;
        let span = start.to(self.prev_span());
        let mut block = leaving_match(start, body, span);
        if let (ExprKind::Match { arms, .. }, Some(failure)) = (&mut block.kind, failure)
            && let Some(arm) = arms.first_mut()
        {
            arm.pattern = Pattern::Bind(failure);
        }
        Ok(block)
    }

    /// `x => body` or `(a, b) => body`.
    fn lambda(&mut self) -> Result<Option<Expr>, Diagnostic> {
        let start = self.span();
        let params = match (self.peek().clone(), self.peek_at(1)) {
            (Tok::Name(name), Tok::P(Punct::FatArrow)) => {
                self.pos += 2;
                vec![name]
            }
            (Tok::P(Punct::LParen), _) => match self.paren_params() {
                Some((params, used)) => {
                    self.pos += used;
                    params
                }
                None => return Ok(None),
            },
            _ => return Ok(None),
        };
        let body = self.expr()?;
        if let Tok::P(punct) = self.peek()
            && changes_a_name(*punct)
        {
            return Err(self.arrow_changes_a_name(&body, *punct));
        }
        let span = start.to(self.whole(&body));
        Ok(Some(Expr { kind: ExprKind::Lambda { params, body: Box::new(body) }, span }))
    }

    /// `() => count += 1`: an arrow's body is one value, so a `=` or `+=` after it isn't part of
    /// it. Said as what it is, where it was "expected `)`, found `+=`".
    fn arrow_changes_a_name(&self, body: &Expr, punct: Punct) -> Diagnostic {
        let changed = crate::dotted(body).map_or_else(|| "a name".to_owned(), |name| format!("`{name}`"));
        Diagnostic::new(
            format!("an arrow's body is one value, so it can't change {changed} with `{}`", punct.text()),
            self.span(),
        )
        .with_help(
            "an arrow reads the names around it but doesn't change them: change it outside the arrow, or write a `def` for a body of statements",
        )
    }

    /// Looks ahead for `(a, b) =>`, returning the names and how many tokens they take. A
    /// trailing comma is fine, as it is in `def` parameters.
    fn paren_params(&self) -> Option<(Vec<String>, usize)> {
        let mut params = Vec::new();
        let mut at = 1;
        loop {
            match self.peek_at(at) {
                Tok::Name(name) => params.push(name.clone()),
                Tok::P(Punct::RParen) => break,
                _ => return None,
            }
            at += 1;
            match self.peek_at(at) {
                Tok::P(Punct::Comma) => at += 1,
                Tok::P(Punct::RParen) => break,
                _ => return None,
            }
        }
        (self.peek_at(at + 1) == &Tok::P(Punct::FatArrow)).then_some((params, at + 2))
    }

    fn binary(&self, op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
        let span = self.whole(&lhs).to(self.whole(&rhs));
        Expr { kind: ExprKind::Binary { op, lhs: Box::new(lhs), rhs: Box::new(rhs) }, span }
    }

    pub(super) fn or_expr(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.and_expr()?;
        let mut links = 0;
        while self.eat_kw(Kw::Or) {
            self.deeper()?;
            links += 1;
            let rhs = self.and_expr()?;
            lhs = self.binary(BinOp::Or, lhs, rhs);
        }
        self.depth -= links;
        Ok(lhs)
    }

    fn and_expr(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.not_expr()?;
        let mut links = 0;
        while self.eat_kw(Kw::And) {
            self.deeper()?;
            links += 1;
            let rhs = self.not_expr()?;
            lhs = self.binary(BinOp::And, lhs, rhs);
        }
        self.depth -= links;
        Ok(lhs)
    }

    fn not_expr(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.span();
        if self.eat_kw(Kw::Not) {
            let expr = self.nested(Self::not_expr)?;
            let span = start.to(self.whole(&expr));
            return Ok(Expr { kind: ExprKind::Unary { op: UnaryOp::Not, expr: Box::new(expr) }, span });
        }
        self.comparison()
    }

    /// Comparisons chain as in Python: `a < b <= c` means `a < b and b <= c`.
    fn comparison(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.bit_or()?;
        let mut chain: Option<Expr> = None;
        let mut links = 0;
        while let Some(op) = self.comparison_op() {
            self.deeper()?;
            links += 1;
            let rhs = self.bit_or()?;
            let pair = self.binary(op, lhs, rhs.clone());
            chain = Some(match chain {
                Some(previous) => self.binary(BinOp::And, previous, pair),
                None => pair,
            });
            lhs = rhs;
        }
        self.depth -= links;
        Ok(chain.unwrap_or(lhs))
    }

    fn comparison_op(&mut self) -> Option<BinOp> {
        let (op, used) = match (self.peek(), self.peek_at(1)) {
            (Tok::P(Punct::EqEq), _) => (BinOp::Eq, 1),
            (Tok::P(Punct::NotEq), _) => (BinOp::NotEq, 1),
            (Tok::P(Punct::Lt), _) => (BinOp::Lt, 1),
            (Tok::P(Punct::LtEq), _) => (BinOp::LtEq, 1),
            (Tok::P(Punct::Gt), _) => (BinOp::Gt, 1),
            (Tok::P(Punct::GtEq), _) => (BinOp::GtEq, 1),
            (Tok::Kw(Kw::In), _) => (BinOp::In, 1),
            (Tok::Kw(Kw::Not), Tok::Kw(Kw::In)) => (BinOp::NotIn, 2),
            (Tok::Kw(Kw::Is), Tok::Kw(Kw::Not)) => (BinOp::IsNot, 2),
            (Tok::Kw(Kw::Is), _) => (BinOp::Is, 1),
            _ => return None,
        };
        self.pos += used;
        Some(op)
    }

    fn bit_or(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.bit_xor()?;
        let mut links = 0;
        while self.eat_p(Punct::Pipe) {
            self.deeper()?;
            links += 1;
            let rhs = self.bit_xor()?;
            lhs = self.binary(BinOp::BitOr, lhs, rhs);
        }
        self.depth -= links;
        Ok(lhs)
    }

    fn bit_xor(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.bit_and()?;
        let mut links = 0;
        while self.eat_p(Punct::Caret) {
            self.deeper()?;
            links += 1;
            let rhs = self.bit_and()?;
            lhs = self.binary(BinOp::BitXor, lhs, rhs);
        }
        self.depth -= links;
        Ok(lhs)
    }

    fn bit_and(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.shift()?;
        let mut links = 0;
        while self.eat_p(Punct::Amp) {
            self.deeper()?;
            links += 1;
            let rhs = self.shift()?;
            lhs = self.binary(BinOp::BitAnd, lhs, rhs);
        }
        self.depth -= links;
        Ok(lhs)
    }

    fn shift(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.sum()?;
        let mut links = 0;
        loop {
            let op = match self.peek() {
                Tok::P(Punct::ShiftLeft) => BinOp::ShiftLeft,
                Tok::P(Punct::ShiftRight) => BinOp::ShiftRight,
                _ => {
                    self.depth -= links;
                    return Ok(lhs);
                }
            };
            self.advance();
            self.deeper()?;
            links += 1;
            let rhs = self.sum()?;
            lhs = self.binary(op, lhs, rhs);
        }
    }

    fn sum(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.term()?;
        let mut links = 0;
        loop {
            let op = match self.peek() {
                Tok::P(Punct::Plus) => BinOp::Add,
                Tok::P(Punct::Minus) => BinOp::Sub,
                _ => {
                    self.depth -= links;
                    return Ok(lhs);
                }
            };
            self.advance();
            self.deeper()?;
            links += 1;
            let rhs = self.term()?;
            lhs = self.binary(op, lhs, rhs);
        }
    }

    fn term(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.unary()?;
        let mut links = 0;
        loop {
            let op = match self.peek() {
                Tok::P(Punct::Star) => BinOp::Mul,
                Tok::P(Punct::Slash) => BinOp::Div,
                Tok::P(Punct::SlashSlash) => BinOp::FloorDiv,
                Tok::P(Punct::Percent) => BinOp::Mod,
                _ => {
                    self.depth -= links;
                    return Ok(lhs);
                }
            };
            self.advance();
            self.deeper()?;
            links += 1;
            let rhs = self.unary()?;
            lhs = self.binary(op, lhs, rhs);
        }
    }

    fn unary(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.span();
        if self.eat_p(Punct::Minus) {
            let expr = self.nested(Self::unary)?;
            let span = start.to(self.whole(&expr));
            return Ok(Expr { kind: ExprKind::Unary { op: UnaryOp::Neg, expr: Box::new(expr) }, span });
        }
        if self.eat_p(Punct::Tilde) {
            let expr = self.nested(Self::unary)?;
            let span = start.to(self.whole(&expr));
            return Ok(Expr { kind: ExprKind::Unary { op: UnaryOp::BitNot, expr: Box::new(expr) }, span });
        }
        let base = self.postfix()?;
        if self.eat_p(Punct::StarStar) {
            let exponent = self.nested(Self::unary)?;
            return Ok(self.binary(BinOp::Pow, base, exponent));
        }
        Ok(base)
    }

    fn postfix(&mut self) -> Result<Expr, Diagnostic> {
        let mut expr = self.atom()?;
        let mut links = 0;
        loop {
            if matches!(self.peek(), Tok::P(Punct::LParen | Punct::Dot | Punct::LBracket | Punct::Question)) {
                self.deeper()?;
                links += 1;
            }
            expr = if self.eat_p(Punct::LParen) {
                let args = self.call_args()?;
                let span = self.whole(&expr).to(self.expect_p(Punct::RParen)?);
                Expr { kind: ExprKind::Call { callee: Box::new(expr), args }, span }
            } else if self.eat_p(Punct::Dot) {
                // `pair.1`, as some languages read a tuple's item: Fennec reads it with brackets.
                if let Tok::Int(at) = self.peek().clone() {
                    return Err(tuple_item_by_dot(&expr, at, self.prev_span().to(self.span())));
                }
                let name = self.field_name("a name after `.`")?;
                let span = self.whole(&expr).to(self.prev_span());
                Expr { kind: ExprKind::Attr { object: Box::new(expr), name, optional: false }, span }
            } else if self.eat_p(Punct::LBracket) {
                self.index(expr)?
            } else if self.eat_p(Punct::Question) {
                let context =
                    if self.eat_kw(Kw::From) { Some(Box::new(self.nested(Self::postfix)?)) } else { None };
                let span = self.whole(&expr).to(self.prev_span());
                Expr { kind: ExprKind::Try { value: Box::new(expr), context }, span }
            } else {
                self.depth -= links;
                return Ok(expr);
            };
        }
    }

    /// `object[index]` or a slice `object[start:end]`, after the `[`. `object[a, b]` indexes
    /// with the tuple `(a, b)`, which is also how types with several parts are written, as in
    /// `json.loads[dict[str, int]]`.
    fn index(&mut self, object: Expr) -> Result<Expr, Diagnostic> {
        let mut start = if self.at_p(Punct::Colon) { None } else { Some(Box::new(self.index_item()?)) };
        if let Some(first) = start.take_if(|_| self.at_p(Punct::Comma)) {
            let mut items = vec![*first];
            while self.eat_p(Punct::Comma) && !self.at_p(Punct::RBracket) {
                items.push(self.index_item()?);
            }
            let span = items.iter().fold(self.prev_span(), |span, item| span.to(self.whole(item)));
            start = Some(Box::new(Expr { kind: ExprKind::Tuple(items), span }));
        }
        let slice_end = if self.eat_p(Punct::Colon) {
            let ends = self.at_p(Punct::RBracket) || self.at_p(Punct::Colon);
            Some(if ends { None } else { Some(Box::new(self.expr()?)) })
        } else {
            None
        };
        if slice_end.is_some() && self.at_p(Punct::Colon) {
            let message = "a slice is `items[start:end]`, with no step";
            return Err(Diagnostic::new(message, self.span()).with_help(
                "`list(reversed(items))` has them backwards, and `[items[at] for at in range(0, len(items), 2)]` every other one",
            ));
        }
        let span = self.whole(&object).to(self.expect_p(Punct::RBracket)?);
        let object = Box::new(object);
        let kind = match (slice_end, start) {
            (Some(end), start) => ExprKind::Slice { object, start, end },
            (None, Some(index)) => ExprKind::Index { object, index },
            (None, None) => return Err(self.unexpected("an index")),
        };
        Ok(Expr { kind, span })
    }

    /// What's between an index's brackets, or one of several there. A type's argument may be
    /// `shared Room`, as in `list[shared Room]()`, as it may where a type is written on a name
    /// (fennec#2887): it's read as `shared[Room]`, which `Expr::as_type` reads as the shared
    /// type. A `?` after it makes the shared value optional, as on a name: `shared Room?` is
    /// `(shared Room)?`. Nothing else can follow the name `shared` there.
    fn index_item(&mut self) -> Result<Expr, Diagnostic> {
        // `list[() -> int]()`: a function type, read as one written on a name is, and spelled
        // back as code (`TypeExpr::as_bracketed`).
        if self.at_function_type() {
            let ty = self.type_expr()?;
            return ty.as_bracketed(ty.span).ok_or_else(|| {
                Diagnostic::new("this type can't be written in brackets in code", ty.span)
                    .with_help("give it a name with a type, as `runs: list[() -> int] = []`")
            });
        }
        let shared = matches!(self.peek(), Tok::Name(word) if word == "shared")
            && matches!(self.peek_at(1), Tok::Name(_) | Tok::P(Punct::LParen));
        if !shared {
            return self.expr();
        }
        let word = self.advance().span;
        let held = self.expr()?;
        let (held, optional) = match held.kind {
            ExprKind::Try { value, context: None } => (*value, true),
            kind => (Expr { kind, span: held.span }, false),
        };
        let span = word.to(self.prev_span());
        let name = Box::new(Expr { kind: ExprKind::Name("shared".to_owned()), span: word });
        let made = Expr { kind: ExprKind::Index { object: name, index: Box::new(held) }, span };
        Ok(if optional {
            Expr { kind: ExprKind::Try { value: Box::new(made), context: None }, span }
        } else {
            made
        })
    }

    /// Whether a `(` here opens a function type's parameters, or a tuple with a function type in it:
    /// its `)` is followed by `->`, or one is inside it, and no expression has one.
    fn at_function_type(&self) -> bool {
        if self.peek() != &Tok::P(Punct::LParen) {
            return false;
        }
        let mut depth = 0_usize;
        let mut at = 0;
        loop {
            match self.peek_at(at) {
                Tok::P(Punct::LParen | Punct::LBracket) => depth += 1,
                Tok::P(Punct::RParen | Punct::RBracket) => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return self.peek_at(at + 1) == &Tok::P(Punct::Arrow);
                    }
                }
                Tok::P(Punct::Arrow) => return true,
                Tok::Newline | Tok::Indent | Tok::Dedent | Tok::Eof => return false,
                _ => {}
            }
            at += 1;
        }
    }

    /// Arguments up to (not including) `)`. A single argument followed by `for` is a generator
    /// expression, as in `sum(x * x for x in xs)`.
    pub(crate) fn call_args(&mut self) -> Result<Vec<Arg>, Diagnostic> {
        let mut args = Vec::new();
        while !self.at_p(Punct::RParen) {
            let is_mut = self.eat_ref("an argument");
            let name = match (self.peek().clone(), self.peek_at(1)) {
                (Tok::Name(name), Tok::P(Punct::Assign)) if !is_mut => {
                    self.pos += 2;
                    Some(name)
                }
                // A field named by a keyword, like `User(type="admin")`.
                (Tok::Kw(kw), Tok::P(Punct::Assign)) if !is_mut && !matches!(kw, Kw::Reserved(_)) => {
                    self.pos += 2;
                    Some(kw.text().to_owned())
                }
                _ => None,
            };
            let mut value = self.expr()?;
            if args.is_empty() && name.is_none() && !is_mut && self.at_kw(Kw::For) {
                value = self.comprehension(CompKind::Generator, value, None)?;
            }
            args.push(Arg { name, is_mut, value });
            if !self.eat_p(Punct::Comma) {
                break;
            }
        }
        Ok(args)
    }

    /// The `for names in iter if cond` part of a comprehension, after its element.
    fn comprehension(&mut self, kind: CompKind, elem: Expr, value: Option<Expr>) -> Result<Expr, Diagnostic> {
        self.advance();
        let names = self.loop_names()?;
        let iter = self.or_expr()?;
        let cond = if self.eat_kw(Kw::If) { Some(Box::new(self.or_expr()?)) } else { None };
        if self.at_kw(Kw::For) {
            return Err(Diagnostic::new("a comprehension has one `for`", self.span())
                .with_help("build it with one loop inside another, adding each item to a list"));
        }
        let span = self.whole(&elem).to(self.prev_span());
        let kind = ExprKind::Comprehension {
            kind,
            elem: Box::new(elem),
            value: value.map(Box::new),
            names,
            iter: Box::new(iter),
            cond,
        };
        Ok(Expr { kind, span })
    }

    fn atom(&mut self) -> Result<Expr, Diagnostic> {
        let at = self.pos;
        let token = self.advance();
        let span = token.span;
        let kind = match token.tok {
            Tok::Int(value) => ExprKind::Int(value),
            Tok::Float(value) => ExprKind::Float(value),
            Tok::Duration(nanos) => ExprKind::Duration(nanos),
            Tok::Str(text) => ExprKind::Str(text),
            Tok::FStr(parts) => ExprKind::FStr(fstring_parts(parts, self.depth)?),
            Tok::TStr(parts) => return super::template::template(parts, span, self.depth),
            Tok::Kw(Kw::True) => ExprKind::Bool(true),
            Tok::Kw(Kw::False) => ExprKind::Bool(false),
            Tok::Kw(Kw::None) => ExprKind::None,
            Tok::Name(name)
                if name == "lambda" && matches!(self.peek(), Tok::Name(_) | Tok::P(Punct::Colon)) =>
            {
                return Err(self.python_lambda(span));
            }
            Tok::P(Punct::Star | Punct::StarStar)
                if matches!(
                    self.peek(),
                    Tok::Name(_) | Tok::P(Punct::LBracket | Punct::LBrace | Punct::LParen)
                ) =>
            {
                let whole = span.to(self.span());
                // `zip(*rows)`, Python's way to turn rows into columns.
                let zipped = self.pos.checked_sub(3).and_then(|at| self.tokens.get(at));
                return Err(match (&token.tok, zipped.map(|token| &token.tok)) {
                    (Tok::P(Punct::Star), Some(Tok::Name(name))) if name == "zip" => {
                        python_unpacking(&token.tok, whole).with_help(COLUMNS)
                    }
                    _ => python_unpacking(&token.tok, whole),
                });
            }
            Tok::Name(name) => ExprKind::Name(name),
            Tok::P(Punct::Dot) => ExprKind::Variant(self.name("an enum case after `.`")?),
            Tok::P(Punct::LParen) => return self.parenthesized(span),
            Tok::P(Punct::LBracket) => return self.list(span),
            Tok::P(Punct::LBrace) => return self.braces(span),
            Tok::Kw(Kw::Reserved(word)) => {
                self.pos -= 1;
                return Err(self.reserved(word));
            }
            // A chain of calls going on to the next line outside brackets, as `text` with
            // `.strip()` under it.
            Tok::Indent if matches!(self.peek(), Tok::P(Punct::Dot)) => {
                let call =
                    self.tokens.get(self.pos + 1).map_or(self.span(), |name| self.span().to(name.span));
                return Err(Diagnostic::new(
                    "a chain of calls goes on to the next line only inside brackets",
                    call,
                )
                .with_help("open a `(` before the chain's first value and close it after its last call, as `short = (text` with `.upper())` on the last line"));
            }
            _ => {
                self.pos = at;
                return Err(self.unexpected("a value"));
            }
        };
        Ok(Expr { kind, span: span.to(self.prev_span()) })
    }

    /// Python's `lambda x: ...`, after `lambda`, which is at `start`: what the arrow function
    /// with its parameters is.
    fn python_lambda(&self, start: Span) -> Diagnostic {
        let mut params = Vec::new();
        let mut end = start;
        let mut at = self.pos;
        while let Some(token) = self.tokens.get(at) {
            match &token.tok {
                Tok::Name(name) => params.push(name.clone()),
                Tok::P(Punct::Comma) => {}
                _ => break,
            }
            end = token.span;
            at += 1;
        }
        let arrow = match params.as_slice() {
            [one] => format!("{one} => ..."),
            many => format!("({}) => ...", many.join(", ")),
        };
        Diagnostic::new("Fennec doesn't have `lambda`", start.to(end))
            .with_help(format!("write an arrow function: `{arrow}`"))
    }

    /// `(expr)`, or a tuple: `()`, `(a,)`, `(a, b)`.
    fn parenthesized(&mut self, start: Span) -> Result<Expr, Diagnostic> {
        let mut items = Vec::new();
        let mut trailing_comma = false;
        while !self.at_p(Punct::RParen) {
            let item = self.expr()?;
            // `(x for x in xs)`: a generator, to keep and use later.
            if items.is_empty() && self.at_kw(Kw::For) {
                let made = self.comprehension(CompKind::Generator, item, None)?;
                let span = start.to(self.expect_p(Punct::RParen)?);
                return Ok(Expr { span, ..made });
            }
            // `(inbox: Inbox[Job]) => ...`, a parameter written as a `def`'s is.
            if self.at_p(Punct::Colon) && matches!(item.kind, ExprKind::Name(_)) {
                let message = "an arrow function's parameters are written with no types";
                return Err(Diagnostic::new(message, self.span()).with_help(
                    "they take them from where it goes, as in `sorted(names, key=(name) => len(name))`; a nested `def` says its own",
                ));
            }
            items.push(item);
            trailing_comma = self.eat_p(Punct::Comma);
            if !trailing_comma {
                break;
            }
        }
        let span = start.to(self.expect_p(Punct::RParen)?);
        if items.len() == 1 && !trailing_comma {
            let item = items.into_iter().next().unwrap_or_else(|| unreachable_tuple(span));
            self.bracketed.insert(item.span, span);
            return Ok(item);
        }
        Ok(Expr { kind: ExprKind::Tuple(items), span })
    }

    fn list(&mut self, start: Span) -> Result<Expr, Diagnostic> {
        let mut items = Vec::new();
        while !self.at_p(Punct::RBracket) {
            let item = self.expr()?;
            if items.is_empty() && self.at_kw(Kw::For) {
                let comprehension = self.comprehension(CompKind::List, item, None)?;
                let span = start.to(self.expect_p(Punct::RBracket)?);
                return Ok(Expr { span, ..comprehension });
            }
            items.push(item);
            if !self.eat_p(Punct::Comma) {
                break;
            }
        }
        let span = start.to(self.expect_p(Punct::RBracket)?);
        Ok(Expr { kind: ExprKind::List(items), span })
    }

    /// `{}` (an empty dict), `{k: v, ...}`, `{a, b}`, or a dict or set comprehension.
    fn braces(&mut self, start: Span) -> Result<Expr, Diagnostic> {
        if self.at_p(Punct::RBrace) {
            let span = start.to(self.advance().span);
            return Ok(Expr { kind: ExprKind::Dict(Vec::new()), span });
        }
        let first = self.expr()?;
        let is_dict = self.eat_p(Punct::Colon);
        let first_value = if is_dict { Some(self.expr()?) } else { None };
        if self.at_kw(Kw::For) {
            let kind = if is_dict { CompKind::Dict } else { CompKind::Set };
            let comprehension = self.comprehension(kind, first, first_value)?;
            let span = start.to(self.expect_p(Punct::RBrace)?);
            return Ok(Expr { span, ..comprehension });
        }
        let kind = if let Some(value) = first_value {
            let mut pairs = vec![(first, value)];
            while self.eat_p(Punct::Comma) && !self.at_p(Punct::RBrace) {
                let key = self.expr()?;
                self.expect_p(Punct::Colon)?;
                pairs.push((key, self.expr()?));
            }
            ExprKind::Dict(pairs)
        } else {
            let mut items = vec![first];
            while self.eat_p(Punct::Comma) && !self.at_p(Punct::RBrace) {
                items.push(self.expr()?);
            }
            ExprKind::Set(items)
        };
        let span = start.to(self.expect_p(Punct::RBrace)?);
        Ok(Expr { kind, span })
    }
}

fn unreachable_tuple(span: Span) -> Expr {
    Expr { kind: ExprKind::Tuple(Vec::new()), span }
}

fn fstring_parts(parts: Vec<FPart>, depth: usize) -> Result<Vec<FStrPart>, Diagnostic> {
    parts
        .into_iter()
        .map(|part| match part {
            FPart::Text(text) => Ok(FStrPart::Text(text)),
            FPart::Expr { source, offset, spec } => {
                Ok(FStrPart::Expr { expr: interpolated(&source, offset, "f-string", depth)?, spec })
            }
        })
        .collect()
}

/// The expression written in an f-string's or template's `{}`, from the source the lexer kept,
/// read as nested `depth` deep, as the string holding it is.
pub(super) fn interpolated(source: &str, offset: u32, what: &str, depth: usize) -> Result<Expr, Diagnostic> {
    if source.trim().is_empty() {
        return Err(Diagnostic::new(
            format!("this {what} has an empty `{{}}`"),
            Span { start: offset, end: offset + 1 },
        )
        .with_help("put an expression inside, or write `{{` for a literal brace"));
    }
    let mut parser = Parser::new(super::interpolated_tokens(source, offset)?);
    parser.depth = depth;
    let expr = parser.expr()?;
    parser.eat(&Tok::Newline);
    if !parser.at(&Tok::Eof) {
        return Err(parser.unexpected("`}`"));
    }
    if let Some(old_mut) = parser.old_mut_error() {
        return Err(old_mut);
    }
    Ok(expr)
}

/// What a default that leaves parses to: a `match` with one case, holding the statements that
/// leave, which lowering and every analysis already follow out of the expression.
pub(super) fn leaving_match(start: Span, body: Vec<Stmt>, span: Span) -> Expr {
    let arm = MatchArm { pattern: Pattern::Wildcard, guard: None, body, span };
    // Expressions are told apart by span, and nothing's written here, so it's empty.
    let subject =
        Box::new(Expr { kind: ExprKind::Bool(false), span: Span { start: start.start, end: start.start } });
    Expr { kind: ExprKind::Match { subject, arms: vec![arm] }, span }
}

const COLUMNS: &str =
    "to turn rows into columns, write `[[row[at] for row in rows] for at in range(len(rows[0]))]`";

/// Python's `*items` or `**options` before a value, at `span`: Fennec unpacks neither.
fn python_unpacking(star: &Tok, span: Span) -> Diagnostic {
    if matches!(star, Tok::P(Punct::StarStar)) {
        return Diagnostic::new("Fennec doesn't unpack with `**`", span)
            .with_help("name each argument, as `configure(width=3)`; to join dicts, write `mut both = left`, then `both.update(right)`");
    }
    Diagnostic::new("Fennec doesn't unpack with `*`", span).with_help(
        "take the parts by place, as `first = items[0]` and `rest = items[1:]`, join lists with `+`, or pass the list itself",
    )
}

/// `pair.1`: a tuple's item is read with brackets, so the help and the change say `pair[1]`.
/// `written` is the `.1`.
fn tuple_item_by_dot(object: &Expr, at: i64, written: Span) -> Diagnostic {
    let read = crate::modules::short_text(object)
        .map_or_else(|| format!("[{at}]"), |object| format!("{object}[{at}]"));
    Diagnostic::new(format!("a tuple's items are read with brackets, not `.{at}`"), written)
        .with_help(format!("write `{read}`, or unpack it into a name for each item"))
        .with_hint(format!("write `[{at}]`"), written, format!("[{at}]"))
}

/// Whether `punct` gives a name a value, as `=` and `+=` do.
fn changes_a_name(punct: Punct) -> bool {
    matches!(
        punct,
        Punct::Assign
            | Punct::PlusEq
            | Punct::MinusEq
            | Punct::StarEq
            | Punct::SlashEq
            | Punct::AmpEq
            | Punct::PipeEq
            | Punct::CaretEq
            | Punct::ShiftLeftEq
            | Punct::ShiftRightEq
            | Punct::SlashSlashEq
            | Punct::PercentEq
            | Punct::StarStarEq
    )
}
