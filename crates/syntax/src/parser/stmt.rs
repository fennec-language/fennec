//! Statements and blocks.

use super::Parser;
use crate::ast::{BinOp, Expr, ExprKind, MatchArm, REF, Stmt, StmtKind, TypeExpr, WithName};
use crate::diagnostic::Diagnostic;
use crate::span::Span;
use crate::token::{Kw, Punct, Tok};

impl Parser {
    /// The body after a `:`: an indented block, or one simple statement on the same line.
    pub(super) fn block(&mut self) -> Result<Vec<Stmt>, Diagnostic> {
        self.nested(Self::block_here)
    }

    /// A block, one level deeper than what holds it.
    fn block_here(&mut self) -> Result<Vec<Stmt>, Diagnostic> {
        if !self.at(&Tok::Newline) {
            return Ok(vec![self.simple_stmt()?]);
        }
        self.expect_block_start()?;
        let mut stmts = Vec::new();
        while !self.eat(&Tok::Dedent) && !self.at(&Tok::Eof) {
            stmts.push(self.stmt()?);
        }
        // Grown by pushing, a block holds room for 4 statements, of 280 bytes each, when it's most
        // often one: the tree is kept, by `check` and the language server, so it's made to fit.
        stmts.shrink_to_fit();
        Ok(stmts)
    }

    pub(super) fn stmt(&mut self) -> Result<Stmt, Diagnostic> {
        match self.peek() {
            _ if self.names_a_keyword() => Err(self.keyword("a name")),
            Tok::Kw(Kw::If) => self.if_stmt(),
            Tok::Kw(Kw::While) => self.while_stmt(),
            Tok::Kw(Kw::For) => self.for_stmt(),
            Tok::Kw(Kw::With) => self.with_stmt(false),
            // `lend value`, or `lend value except:` with a block, in a `with` source.
            Tok::Name(word) if word == "lend" && starts_value(self.peek_at(1)) => self.lend_stmt(),
            // `lock ref scores:`, or `lock rooms[at] as ref room:`.
            Tok::Name(_) if self.at_lock() => self.with_stmt(true),
            Tok::Kw(Kw::Except) => {
                Err(Diagnostic::new("`except` goes after the call it handles", self.span()).with_help(
                    "write it on the call's line, as `x = f() except why:`, with the block under it, or a `case` arm under it for each failure",
                ))
            }
            Tok::Kw(Kw::Def) => {
                let function = self.def()?;
                let span = function.span;
                Ok(Stmt { kind: StmtKind::Def(Box::new(function)), span })
            }
            _ => self.simple_stmt(),
        }
    }

    /// Whether a keyword is here where a name goes, as in `from = 3`.
    fn names_a_keyword(&self) -> bool {
        matches!(self.peek(), Tok::Kw(_)) && matches!(self.peek_at(1), Tok::P(Punct::Assign))
    }

    fn simple_stmt(&mut self) -> Result<Stmt, Diagnostic> {
        let start = self.span();
        let kind = match self.peek().clone() {
            Tok::Kw(Kw::Return) => {
                self.advance();
                let at_end = matches!(self.peek(), Tok::Newline | Tok::Eof | Tok::Dedent);
                self.value_at_top = !at_end;
                StmtKind::Return(if at_end { None } else { Some(self.values()?) })
            }
            Tok::Kw(Kw::Fail) => self.keyword_with_expr(StmtKind::Fail)?,
            Tok::Kw(Kw::Yield) => self.keyword_with_expr(StmtKind::Yield)?,
            Tok::Kw(Kw::Assert) => self.assert_stmt()?,
            Tok::Kw(Kw::Break) => self.keyword_stmt(StmtKind::Break),
            Tok::Kw(Kw::Continue) => self.keyword_stmt(StmtKind::Continue),
            Tok::Kw(Kw::Pass) => self.keyword_stmt(StmtKind::Pass),
            Tok::Kw(Kw::Mut) => self.mut_declaration()?,
            // `shared scores = Scores()`: a plain value made `shared`, written out.
            Tok::Name(word)
                if word == "shared"
                    && matches!(self.peek_at(1), Tok::Name(_))
                    && matches!(self.peek_at(2), Tok::P(Punct::Assign)) =>
            {
                self.shared_declaration()?
            }
            // `shared names: list[str] = []`.
            Tok::Name(word)
                if word == "shared"
                    && matches!(self.peek_at(1), Tok::Name(_))
                    && matches!(self.peek_at(2), Tok::P(Punct::Colon)) =>
            {
                self.advance();
                return Err(Diagnostic::new("a `shared` name takes its type from its value", self.span())
                    .with_help("write the type in the value, as `shared names = list[str]()`"));
            }
            Tok::Kw(Kw::Ref) => self.ref_declaration()?,
            Tok::Name(word) if word == "try" && self.is_python_only(&word) => {
                let refused = python_only(&word, None, start);
                return Err(match self.try_rewritten() {
                    Some((written, span)) => refused
                        .with_help(format!("a failure is handled at the call. Here: `{written}`"))
                        .with_hint(format!("write `{written}`"), start.to(span), written),
                    None => refused,
                });
            }
            Tok::Name(word) if word == "raise" && self.is_python_only(&word) => {
                return Err(python_only(&word, self.raised().as_deref(), start));
            }
            Tok::Name(word) if word == "del" && self.is_python_only(&word) => {
                let refused = python_only(&word, None, start);
                return Err(match self.deleted() {
                    Some((held, at)) => refused.with_help(format!(
                        "take an item out of a list, or a key out of a dict, with `_ = {held}.pop({at})`"
                    )),
                    None => refused,
                });
            }
            Tok::Name(word) if self.is_python_only(&word) => {
                let refused = python_only(&word, self.name_after().as_deref(), start);
                return Err(match self.class_of_a_kind().filter(|_| word == "class") {
                    Some(help) => refused.with_help(help),
                    None => refused,
                });
            }
            _ => self.expr_or_assign()?,
        };
        let span = start.to(self.prev_span());
        self.end_line()?;
        Ok(Stmt { kind, span })
    }

    /// `raise x`, `try:` and `except x:` at the start of a statement, and `global x`,
    /// `nonlocal x`, `del x`, `class X` and `async def`: Python habits Fennec catches with a
    /// pointer to what to write instead.
    fn is_python_only(&self, word: &str) -> bool {
        match word {
            "raise" | "try" | "except" | "finally" => !matches!(
                self.peek_at(1),
                Tok::P(Punct::Assign | Punct::Dot | Punct::LParen | Punct::LBracket)
            ),
            "global" | "nonlocal" | "del" | "class" => matches!(self.peek_at(1), Tok::Name(_)),
            "async" => matches!(self.peek_at(1), Tok::Kw(Kw::Def | Kw::For | Kw::With)),
            _ => false,
        }
    }

    /// `try:` holding one assignment, and `except Error:` one to the same name, as Python writes
    /// `count = int.parse(text)` with a fallback: what Fennec writes, as `count = int.parse(text)
    /// except InvalidValue(): 0`, and where the two end. `None` for anything else, which is told in
    /// words. It's read only to say so: the program is refused either way.
    fn try_rewritten(&mut self) -> Option<(String, Span)> {
        self.advance();
        if !self.eat_p(Punct::Colon) {
            return None;
        }
        let tried = self.block().ok()?;
        if !self.eat(&Tok::Kw(Kw::Except)) {
            return None;
        }
        let Tok::Name(error) = self.peek().clone() else { return None };
        self.advance();
        if !self.eat_p(Punct::Colon) {
            return None;
        }
        let handled = self.block().ok()?;
        let ([tried], [handled]) = (tried.as_slice(), handled.as_slice()) else { return None };
        let (
            StmtKind::Assign { target, op: None, value, ty: None, .. },
            StmtKind::Assign { target: again, op: None, value: instead, ty: None, .. },
        ) = (&tried.kind, &handled.kind)
        else {
            return None;
        };
        let name = crate::modules::short_text(target)?;
        if crate::modules::short_text(again)? != name {
            return None;
        }
        let (value, instead) = (crate::modules::short_text(value)?, crate::modules::short_text(instead)?);
        Some((format!("{name} = {value} except {error}(): {instead}"), handled.span))
    }

    /// What `raise` raises, as `ValueError("no")`: its name, and its text when it's given one.
    fn raised(&self) -> Option<String> {
        let Tok::Name(name) = self.peek_at(1) else { return None };
        match (self.peek_at(2), self.peek_at(3), self.peek_at(4)) {
            (Tok::P(Punct::LParen), Tok::Str(text), Tok::P(Punct::RParen))
                if !text.contains(['"', '\\', '\n', '{', '}']) =>
            {
                Some(format!("{name}(\"{text}\")"))
            }
            _ => Some(name.clone()),
        }
    }

    /// What `del grid[row][at]` takes out of, and where, as they're written: names, fields and
    /// indexes, where each index is a name, a number or a string with nothing to escape.
    fn deleted(&self) -> Option<(String, String)> {
        let Tok::Name(name) = self.peek_at(1) else { return None };
        let (mut held, mut last, mut next) = (name.clone(), None, 2);
        loop {
            match (self.peek_at(next), self.peek_at(next + 1), self.peek_at(next + 2)) {
                (Tok::P(Punct::Dot), Tok::Name(field), _) => {
                    held = format!("{}.{field}", place_before(held, last.take()));
                    next += 2;
                }
                (Tok::P(Punct::LBracket), at, Tok::P(Punct::RBracket)) => {
                    let at = match at {
                        Tok::Name(name) => name.clone(),
                        Tok::Int(number) => number.to_string(),
                        Tok::Str(text) if !text.contains(['"', '\\', '\n', '{', '}']) => {
                            format!("\"{text}\"")
                        }
                        _ => return None,
                    };
                    held = place_before(held, last.replace(at));
                    next += 3;
                }
                (Tok::P(Punct::Dot | Punct::LBracket | Punct::LParen), ..) => return None,
                _ => return Some((held, last?)),
            }
        }
    }

    /// What to write for `class Color(Enum):` or `class Lost(Exception):`, which are more than a
    /// `struct`.
    fn class_of_a_kind(&self) -> Option<String> {
        let (Some(name), Tok::P(Punct::LParen), Tok::Name(kind)) =
            (self.name_after(), self.peek_at(2), self.peek_at(3))
        else {
            return None;
        };
        if matches!(kind.as_str(), "Enum" | "IntEnum" | "StrEnum") {
            return Some(format!("write `enum {name}:`, with each case's name on a line under it"));
        }
        (kind.ends_with("Exception") || kind.ends_with("Error")).then(|| {
            format!(
                "write `error {name}:`, with its fields under it, as `why: str`: `fail {name}(why=\"...\")` returns one"
            )
        })
    }

    /// The name after a Python-only word, as `Point` in `class Point:`.
    fn name_after(&self) -> Option<String> {
        match self.peek_at(1) {
            Tok::Name(name) => Some(name.clone()),
            _ => None,
        }
    }

    fn keyword_stmt(&mut self, kind: StmtKind) -> StmtKind {
        self.advance();
        kind
    }

    /// `assert condition`, or `assert load(text) fails Oops(line=3)`, which checks a call fails
    /// with what a `case` pattern matches. That's written in as a `match` with one case and nothing
    /// in it, which nothing else parses to.
    fn assert_stmt(&mut self) -> Result<StmtKind, Diagnostic> {
        self.advance();
        let value = self.expr()?;
        // Python's `assert condition, "message"`.
        if self.at_p(Punct::Comma) {
            let comma = self.span();
            let refused = Diagnostic::new("an `assert` takes no message after a `,`", comma).with_help(
                "take out the `,` and the message: a failed `assert` shows its line and the values in it, and a `#` comment above it can say why",
            );
            self.advance();
            // The change takes out the `,` and the message, when the message reads as one.
            return Err(match self.expr() {
                Ok(message) => {
                    refused.with_hint("take out the `,` and the message", comma.to(message.span), "")
                }
                Err(_) => refused,
            });
        }
        if !self.at_fails() {
            return Ok(StmtKind::Assert(value));
        }
        self.advance();
        let at = self.span();
        let pattern = self.pattern()?;
        let arm = MatchArm { pattern, guard: None, body: Vec::new(), span: at.to(self.prev_span()) };
        let span = self.whole(&value).to(self.prev_span());
        Ok(StmtKind::Assert(Expr {
            kind: ExprKind::Match { subject: Box::new(value), arms: vec![arm] },
            span,
        }))
    }

    fn keyword_with_expr(&mut self, kind: fn(Expr) -> StmtKind) -> Result<StmtKind, Diagnostic> {
        self.advance();
        Ok(kind(self.expr()?))
    }

    fn mut_declaration(&mut self) -> Result<StmtKind, Diagnostic> {
        self.advance();
        if self.names_a_keyword() {
            return Err(self.keyword("a name"));
        }
        let target = self.expr()?;
        if !matches!(target.kind, ExprKind::Name(_)) {
            return Err(Diagnostic::new("`mut` declares a new name, like `mut count = 0`", target.span));
        }
        if self.at_p(Punct::Comma) {
            let problem = Diagnostic::new("`mut` declares one name at a time", self.span());
            return Err(problem.with_help(if self.takes_apart() {
                "take the value apart first, as `low, high = limits()`, then give the one that changes a name, as `mut count = low`"
            } else {
                "give each its own line, as `mut low = 0`, then `mut high = 10`"
            }));
        }
        let ty = if self.eat_p(Punct::Colon) { Some(self.type_expr()?) } else { None };
        self.expect_p(Punct::Assign)?;
        let value = self.assigned()?;
        self.one_value(&value)?;
        Ok(StmtKind::Assign { target, op: None, value, declare_mut: true, ty })
    }

    /// Whether the rest of `mut low, high = limits()`, from its comma, gives the names one value to
    /// take apart, not a value each.
    fn takes_apart(&mut self) -> bool {
        while self.eat_p(Punct::Comma) {
            if self.expr().is_err() {
                return false;
            }
        }
        self.eat_p(Punct::Assign) && self.expr().is_ok() && !self.at_p(Punct::Comma)
    }

    /// An expression on its own, or an assignment. `a, b = pair` unpacks a tuple, into names, fields
    /// and items alike: `items[0], items[1] = items[1], items[0]`.
    fn expr_or_assign(&mut self) -> Result<StmtKind, Diagnostic> {
        self.value_at_top = true;
        let mut target = self.expr()?;
        if matches!(target.kind, ExprKind::Name(_)) && self.eat_p(Punct::Colon) {
            let ty = Some(self.type_expr()?);
            self.expect_p(Punct::Assign)?;
            let value = self.assigned()?;
            self.one_value(&value)?;
            return Ok(StmtKind::Assign { target, op: None, value, declare_mut: false, ty });
        }
        if self.at_p(Punct::Comma) {
            let mut items = vec![target];
            while self.eat_p(Punct::Comma) {
                items.push(self.expr()?);
            }
            let span = items.iter().fold(self.prev_span(), |span, item| span.to(self.whole(item)));
            target = Expr { kind: ExprKind::Tuple(items), span };
        }
        let op = match self.peek() {
            Tok::P(Punct::Assign) => None,
            Tok::P(Punct::PlusEq) => Some(BinOp::Add),
            Tok::P(Punct::MinusEq) => Some(BinOp::Sub),
            Tok::P(Punct::StarEq) => Some(BinOp::Mul),
            Tok::P(Punct::SlashEq) => Some(BinOp::Div),
            Tok::P(Punct::SlashSlashEq) => Some(BinOp::FloorDiv),
            Tok::P(Punct::PercentEq) => Some(BinOp::Mod),
            Tok::P(Punct::StarStarEq) => Some(BinOp::Pow),
            Tok::P(Punct::AmpEq) => Some(BinOp::BitAnd),
            Tok::P(Punct::PipeEq) => Some(BinOp::BitOr),
            Tok::P(Punct::CaretEq) => Some(BinOp::BitXor),
            Tok::P(Punct::ShiftLeftEq) => Some(BinOp::ShiftLeft),
            Tok::P(Punct::ShiftRightEq) => Some(BinOp::ShiftRight),
            _ => return Ok(StmtKind::Expr(target)),
        };
        self.advance();
        // One of several that can't be is pointed at itself.
        let refused = match &target.kind {
            ExprKind::Tuple(items) if op.is_none() && !items.is_empty() => {
                items.iter().find(|item| !assignable(item))
            }
            _ => Some(&target).filter(|target| !assignable(target)),
        };
        if let Some(refused) = refused {
            let problem = Diagnostic::new("this can't be assigned to", refused.span);
            return Err(match cannot_hold(refused, op.is_some()) {
                Some(help) => problem.with_help(help),
                None => problem,
            });
        }
        let value = match (&op, &target.kind) {
            (None, ExprKind::Tuple(_)) if !self.at_lock() && !self.at(&Tok::Kw(Kw::If)) => {
                self.value_at_top = true;
                self.values()?
            }
            (None, _) => self.assigned()?,
            _ => self.expr()?,
        };
        if !matches!(target.kind, ExprKind::Tuple(_)) {
            self.one_value(&value)?;
        }
        // Python's `a = b = 0`, which gives two names one value.
        if op.is_none()
            && self.at_p(Punct::Assign)
            && let (ExprKind::Name(first), ExprKind::Name(second)) = (&target.kind, &value.kind)
        {
            return Err(Diagnostic::new("Fennec gives one name its value at a time", self.span())
                .with_help(format!("give each its own line: `{first} = ...`, then `{second} = ...`")));
        }
        Ok(StmtKind::Assign { target, op, value, declare_mut: false, ty: None })
    }

    /// The value of a `return`, or of what gives several names or places one each: `return low, high` and
    /// `front, back = back, front` make a tuple, as brackets do.
    fn values(&mut self) -> Result<Expr, Diagnostic> {
        let first = self.expr()?;
        if !self.at_p(Punct::Comma) {
            return Ok(first);
        }
        let mut items = vec![first];
        while self.at_p(Punct::Comma) {
            if let Some(unclear) = self.unclear_comma(items.last()) {
                return Err(unclear);
            }
            let comma = self.advance().span;
            if matches!(self.peek(), Tok::Newline | Tok::Eof | Tok::Dedent) {
                return Err(Diagnostic::new("a value goes after this `,`", comma).with_hint(
                    "take out the `,`",
                    comma,
                    "",
                ));
            }
            items.push(self.expr()?);
        }
        let span = items.iter().fold(self.prev_span(), |span, item| span.to(self.whole(item)));
        Ok(Expr { kind: ExprKind::Tuple(items), span })
    }

    /// Refuses a `,` after the value one name is given: `point = 3, 4` is easy to write by
    /// mistake, so a tuple kept under one name has its brackets.
    fn one_value(&self, value: &Expr) -> Result<(), Diagnostic> {
        if !self.at_p(Punct::Comma) {
            return Ok(());
        }
        Err(self.unclear_comma(Some(value)).unwrap_or_else(|| {
            Diagnostic::new("several values for one name go in brackets", self.span())
                .with_help("write them as `point = (3, 4)`")
        }))
    }

    /// Why the `,` after `value` can't go on: in `low, high = f() else return 0, 1`, what's after it
    /// reads as what `return` gives or as `high`. Brackets around either say which.
    fn unclear_comma(&self, value: Option<&Expr>) -> Option<Diagnostic> {
        let ExprKind::Else { default, except: false, .. } = &value?.kind else { return None };
        let ExprKind::Match { arms, .. } = &default.kind else { return None };
        let gives = arms.iter().flat_map(|arm| &arm.body).any(|stmt| {
            matches!(&stmt.kind, StmtKind::Return(Some(_)) | StmtKind::Fail(_)) && stmt.span == default.span
        });
        (gives && default.span.end == self.prev_span().end).then(|| {
            Diagnostic::new("this `,` reads two ways", self.span())
                .with_help("put brackets around the values that go together, as in `else return (low, high)`")
        })
    }

    /// What `name = ...` is given: a value, or a `lock` block whose last line is the value, as in
    /// `total = lock scores as current:`. A block is written in as the one case of a `match` over
    /// nothing, as an `else:` block is. An `if` over several lines gives no value.
    fn assigned(&mut self) -> Result<Expr, Diagnostic> {
        if self.at_lock() {
            let start = self.span();
            let locked = self.with_stmt(true)?;
            self.block_ended = true;
            let span = start.to(self.prev_span());
            return Ok(super::expr::leaving_match(start, vec![locked], span));
        }
        if self.at(&Tok::Kw(Kw::If)) {
            return Err(Diagnostic::new("`if` doesn't give a value over several lines", self.span()).with_help(
                "write it on one line, `x = a if condition else b`, or use `x = match`, whose cases each give a value",
            ));
        }
        self.value_at_top = true;
        self.expr()
    }

    fn if_stmt(&mut self) -> Result<Stmt, Diagnostic> {
        let start = self.advance().span;
        let mut branches = vec![self.condition_and_block()?];
        let mut otherwise = None;
        loop {
            if self.eat_kw(Kw::Elif) {
                branches.push(self.condition_and_block()?);
            } else if self.eat_kw(Kw::Else) {
                // Python's `elif`, written as C's `else if`.
                if self.at(&Tok::Kw(Kw::If)) {
                    let written = self.prev_span().to(self.span());
                    return Err(Diagnostic::new("Fennec writes `else if` as `elif`", written)
                        .with_help("write `elif`, then the condition")
                        .with_hint("write `elif`", written, "elif"));
                }
                self.expect_p(Punct::Colon)?;
                otherwise = Some(self.block()?);
                break;
            } else {
                break;
            }
        }
        branches.shrink_to_fit();
        Ok(Stmt { kind: StmtKind::If { branches, otherwise }, span: start.to(self.prev_span()) })
    }

    fn condition_and_block(&mut self) -> Result<(Expr, Vec<Stmt>), Diagnostic> {
        let cond = self.expr()?;
        if self.at_fails() {
            return Err(Diagnostic::new("`fails` checks a failure only in `assert`", self.span()).with_help(
                "to act on a failure, handle it with `except why:`, and tell failures apart with `case` arms under it",
            ));
        }
        self.expect_p(Punct::Colon)?;
        Ok((cond, self.block()?))
    }

    fn while_stmt(&mut self) -> Result<Stmt, Diagnostic> {
        let start = self.advance().span;
        let (cond, body) = self.condition_and_block()?;
        Ok(Stmt { kind: StmtKind::While { cond, body }, span: start.to(self.prev_span()) })
    }

    /// `for x in xs:`, `for ref x in xs:`, `for at, x in enumerate(xs):`, or with `ref` before
    /// the second name, `for at, ref x in enumerate(xs):`, which changes each item where it is.
    fn for_stmt(&mut self) -> Result<Stmt, Diagnostic> {
        let start = self.advance().span;
        let ref_first = self.eat_ref("a loop's name");
        let mut names = vec![self.name("a loop variable")?];
        let mut ref_second = false;
        while self.eat_p(Punct::Comma) {
            if ref_first {
                return Err(Diagnostic::new("`ref` goes before the name whose item changes", start)
                    .with_help(
                        "write it before the second name, like `for at, ref item in enumerate(items):`",
                    ));
            }
            if names.len() == 1 && self.eat_ref("a loop's name") {
                ref_second = true;
            }
            names.push(self.name("a loop variable")?);
        }
        if !self.eat_kw(Kw::In) {
            return Err(self.unexpected("`in`"));
        }
        let is_mut = ref_first || ref_second;
        let (iter, body) = self.condition_and_block()?;
        Ok(Stmt { kind: StmtKind::For { names, is_mut, iter, body }, span: start.to(self.prev_span()) })
    }

    /// `name` or `a, b`, then `in`.
    pub(super) fn loop_names(&mut self) -> Result<Vec<String>, Diagnostic> {
        let mut names = vec![self.name("a loop variable")?];
        while self.eat_p(Punct::Comma) {
            names.push(self.name("a loop variable")?);
        }
        if !self.eat_kw(Kw::In) {
            return Err(self.unexpected("`in`"));
        }
        Ok(names)
    }

    /// `with game as ref current:`, or several at once: `with a as ref x, b as ref y:`, or
    /// `with a, b as x, y:`, or one source's tuple split: `with conn.split() as reader, writer:`.
    /// `with a as x:`, or, for `lock`, `lock a as ref x:`, which takes `shared` values, or
    /// `lock ref a:`, where what it holds keeps the name it has. Brackets
    /// around all of it change nothing, and let it take several lines.
    fn with_stmt(&mut self, lock: bool) -> Result<Stmt, Diagnostic> {
        let start = self.advance().span;
        let bracketed = self.brackets_name_values(0, lock);
        if bracketed {
            self.advance();
        }
        let (items, names) =
            if lock && self.at_names_alone() { self.names_alone()? } else { self.with_items(bracketed)? };
        if bracketed {
            self.expect_p(Punct::RParen)?;
        }
        let held = items.len();
        let value = if let [one] = items.as_slice() {
            one.clone()
        } else {
            let first = items.first().map_or(start, |item| self.whole(item));
            let span = items.iter().fold(first, |span, item| span.to(self.whole(item)));
            Expr { kind: ExprKind::Tuple(items), span }
        };
        // One value with several names splits what a source lends: `with conn.split() as r, w:`.
        if !names.is_empty() && names.len() != held && (held != 1 || lock) {
            let span = names.iter().fold(value.span, |span, name| span.to(name.span));
            let (keyword, example) = if lock {
                ("lock", "lock a, b as ref x, ref y:")
            } else {
                ("with", "with a as ref x, b as ref y:")
            };
            return Err(Diagnostic::new(
                format!("this `{keyword}` holds {held} values but names {}", names.len()),
                span,
            )
            .with_help(format!("give each value its own name: `{example}`")));
        }
        if lock && names.is_empty() {
            return Err(Diagnostic::new("a `lock` names what it holds, for the block", value.span)
                .with_help("write `lock rooms[name] as room:` to read it, or `lock rooms[name] as ref room:` to change it"));
        }
        self.expect_p(Punct::Colon)?;
        let body = self.block()?;
        Ok(Stmt { kind: StmtKind::With { value, names, body, lock }, span: start.to(self.prev_span()) })
    }

    /// Whether a `lock` holds only values with names already, as in `lock scores, ref rooms:`, each
    /// keeping its own in the block.
    fn at_names_alone(&self) -> bool {
        let mut at = 0;
        loop {
            at += usize::from(matches!(self.peek_at(at), Tok::Kw(Kw::Ref | Kw::Mut)));
            if !matches!(self.peek_at(at), Tok::Name(_)) {
                return false;
            }
            match self.peek_at(at + 1) {
                Tok::P(Punct::Comma) if *self.peek_at(at + 2) == Tok::P(Punct::RParen) => return true,
                Tok::P(Punct::Comma) => at += 2,
                next => return matches!(next, Tok::P(Punct::Colon | Punct::RParen)),
            }
        }
    }

    /// `scores, ref rooms`, what `at_names_alone` saw.
    fn names_alone(&mut self) -> Result<(Vec<Expr>, Vec<WithName>), Diagnostic> {
        let (mut items, mut names) = (Vec::new(), Vec::new());
        loop {
            let at = self.span();
            let is_mut = self.eat_ref("a `lock` name");
            let word = self.span();
            let name = self.name("the name of a `shared` value")?;
            items.push(Expr { kind: ExprKind::Name(name.clone()), span: word });
            names.push(WithName { name, is_mut, span: at.to(word) });
            if !self.eat_p(Punct::Comma) || self.at_p(Punct::RParen) {
                return Ok((items, names));
            }
        }
    }

    /// What a `with` or a `lock` holds and what it names them, in brackets of its own or not, where a
    /// comma may end them.
    fn with_items(&mut self, bracketed: bool) -> Result<(Vec<Expr>, Vec<WithName>), Diagnostic> {
        if self.at_kw(Kw::Ref) {
            return Err(Diagnostic::new("`ref` goes before the name after `as`", self.span()).with_help(
                "write `rooms[name] as ref room`. A `lock` of plain names needs no `as`: `lock ref scores:`",
            ));
        }
        let mut items = vec![self.expr()?];
        while self.eat_p(Punct::Comma) {
            items.push(self.expr()?);
        }
        let mut names = Vec::new();
        if !self.eat_kw(Kw::As) {
            return Ok((items, names));
        }
        loop {
            let at = self.span();
            let is_mut = self.eat_ref("a `with` name");
            let name = self.name("a name after `as`")?;
            names.push(WithName { name, is_mut, span: at.to(self.prev_span()) });
            if !self.eat_p(Punct::Comma) || bracketed && self.at_p(Punct::RParen) {
                return Ok((items, names));
            }
            // `with a as ref x, b as ref y:`: the next value comes with its own name.
            if names.len() == items.len() && !self.at_with_name() {
                items.push(self.expr()?);
                if !self.eat_kw(Kw::As) {
                    return Err(self.unexpected("`as` and a name for it"));
                }
            }
        }
    }

    /// Whether a `lock` block starts here, rather than something named `lock`: a name follows it, or
    /// `ref`, or brackets that hold several values or name them.
    fn at_lock(&self) -> bool {
        matches!(self.peek(), Tok::Name(word) if word == "lock")
            && (matches!(self.peek_at(1), Tok::Name(_) | Tok::Kw(Kw::Ref | Kw::Mut))
                || self.brackets_name_values(1, true))
    }

    /// Whether the token `ahead` opens brackets around a `with`'s values and their names, as in
    /// `with (a as x, b as y):`: an `as` is right inside them, and the `:` right after them.
    /// A `lock`'s need no `as`: `lock (scores, ref rooms):`.
    fn brackets_name_values(&self, ahead: usize, lock: bool) -> bool {
        if *self.peek_at(ahead) != Tok::P(Punct::LParen) {
            return false;
        }
        let mut depth = 0_usize;
        let mut names = false;
        for at in ahead.. {
            match self.peek_at(at) {
                Tok::P(Punct::LParen | Punct::LBracket | Punct::LBrace) => depth += 1,
                Tok::P(Punct::RParen | Punct::RBracket | Punct::RBrace) => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return names && *self.peek_at(at + 1) == Tok::P(Punct::Colon);
                    }
                }
                Tok::Kw(Kw::As) if depth == 1 => names = true,
                Tok::P(Punct::Comma) | Tok::Kw(Kw::Ref | Kw::Mut) if lock && depth == 1 => names = true,
                Tok::Newline | Tok::Eof => return false,
                _ => {}
            }
        }
        false
    }

    /// `lend value`, or `lend value except:` and the block that runs when the caller's fails.
    /// `lend value else:`, its form before 2026-11-11, is refused with the fix.
    fn lend_stmt(&mut self) -> Result<Stmt, Diagnostic> {
        let start = self.advance().span;
        let value = self.or_expr()?;
        if self.at_kw(Kw::Else) {
            let word = self.span();
            return Err(Diagnostic::new("a `with` source's cleanup is written `lend x except:`", word)
                .with_help("write `except` for `else`")
                .with_fix(word, "except"));
        }
        let (otherwise, except) = if self.eat_kw(Kw::Except) {
            self.expect_p(Punct::Colon)?;
            (self.block()?, true)
        } else {
            self.end_line()?;
            (Vec::new(), true)
        };
        Ok(Stmt { kind: StmtKind::Lend { value, otherwise, except }, span: start.to(self.prev_span()) })
    }

    /// `shared name = value`, written in as `name: shared = value`: a type of `shared` with
    /// nothing in its brackets, which takes the value's type.
    fn shared_declaration(&mut self) -> Result<StmtKind, Diagnostic> {
        let word = self.advance().span;
        let at = self.span();
        let name = self.name("a name after `shared`")?;
        let target = Expr { kind: ExprKind::Name(name), span: at };
        self.expect_p(Punct::Assign)?;
        self.value_at_top = true;
        let value = self.expr()?;
        let ty = TypeExpr { name: "shared".to_owned(), args: Vec::new(), optional: false, span: word };
        Ok(StmtKind::Assign { target, op: None, value, declare_mut: false, ty: Some(ty) })
    }

    /// `ref unit = units[at]`, written in as `unit: ref = units[at]`: a type of `ref` with
    /// nothing in its brackets, which names the place for the rest of the block.
    fn ref_declaration(&mut self) -> Result<StmtKind, Diagnostic> {
        let word = self.advance().span;
        let at = self.span();
        let Tok::Name(name) = self.peek().clone() else {
            return Err(Diagnostic::new(
                "`ref` declares a name for a place, like `ref unit = units[at]`",
                at,
            ));
        };
        self.advance();
        let target = Expr { kind: ExprKind::Name(name), span: at };
        if !matches!(self.peek(), Tok::P(Punct::Assign)) {
            return Err(Diagnostic::new(
                "`ref` declares a name for a place, like `ref unit = units[at]`",
                word.to(at),
            ));
        }
        self.advance();
        let value = self.expr()?;
        let ty = TypeExpr { name: REF.to_owned(), args: Vec::new(), optional: false, span: word };
        Ok(StmtKind::Assign { target, op: None, value, declare_mut: false, ty: Some(ty) })
    }

    /// Whether a name after `as` comes next, as in `with a, b as x, y:`, rather than another
    /// value: `ref` or `mut`, or a name and then `,`, `:` or `)`.
    fn at_with_name(&self) -> bool {
        matches!(self.peek(), Tok::Kw(Kw::Ref | Kw::Mut))
            || matches!(self.peek(), Tok::Name(_))
                && matches!(self.peek_at(1), Tok::P(Punct::Comma | Punct::Colon | Punct::RParen))
    }
}

/// `held`, or its item at `last`, where a step after it says it isn't the last.
fn place_before(held: String, last: Option<String>) -> String {
    match last {
        Some(at) => format!("{held}[{at}]"),
        None => held,
    }
}

/// What `raise` is in Fennec, said with what was raised: an error declared with `error`, which
/// `fail` returns. `raised` is its name, as `ValueError`, or `ValueError("no")` with its text.
fn raise_help(raised: Option<&str>) -> String {
    let Some(raised) = raised else {
        return "Fennec has no exceptions: declare an error with `error`, and `fail` returns one".to_owned();
    };
    match raised.split_once('(') {
        Some((name, text)) => format!(
            "Fennec has no exceptions: `fail {name}(why={text}` returns an error, where `{name}` is declared as `error {name}:` with a field `why: str`"
        ),
        None => format!(
            "Fennec has no exceptions: `fail {raised}()` returns an error, where `{raised}` is declared as `error {raised}:`"
        ),
    }
}

fn python_only(word: &str, name: Option<&str>, span: Span) -> Diagnostic {
    let raised = name;
    let name = name.unwrap_or("Point");
    let help = match word {
        "raise" => raise_help(raised),
        "try" | "finally" => {
            "a failure is handled at the call: pass it up with `?`, or put `except` after the call, as `x = f() except why:` with a block that uses `why`".to_owned()
        }
        "global" => format!(
            "a name at the top of a file is a constant: pass what changes in as a `ref` parameter, as `def bump(ref {name}: int)`, called as `bump(ref {name})`"
        ),
        "nonlocal" => format!(
            "a function inside another can't change the names around it: give back the new value, and change `{name}` outside it"
        ),
        "del" => "take an item out of a list, or a key out of a dict, with `_ = items.pop(at)`".to_owned(),
        "class" => format!(
            "write `struct {name}:`, with its fields under it: it makes its own constructor from them, as `{name}(x=1)`"
        ),
        "async" => "write a plain `def`: a call waits where it's written, and `launch` runs work beside it".to_owned(),
        _ => "Fennec has no exceptions: pass a failure up with `?`, or handle it with `except` after the call".to_owned(),
    };
    Diagnostic::new(format!("Fennec doesn't have `{word}`"), span).with_help(help)
}

/// Whether a target is a place a value can be given to: a name, a field or an item.
fn assignable(target: &Expr) -> bool {
    matches!(target.kind, ExprKind::Name(_) | ExprKind::Index { .. } | ExprKind::Attr { optional: false, .. })
}

/// Whether a value can start with this token, so `lend` before it starts a `lend`.
fn starts_value(tok: &Tok) -> bool {
    matches!(
        tok,
        Tok::Name(_)
            | Tok::Int(_)
            | Tok::Float(_)
            | Tok::Duration(_)
            | Tok::Str(_)
            | Tok::FStr(_)
            | Tok::TStr(_)
            | Tok::Kw(Kw::True | Kw::False | Kw::None | Kw::Not)
            | Tok::P(Punct::LParen | Punct::LBracket | Punct::LBrace | Punct::Dot | Punct::Minus)
    )
}

/// What to write where `target`, which holds nothing, was given a value, `changed` as by `+=`.
fn cannot_hold(target: &Expr, changed: bool) -> Option<&'static str> {
    Some(match &target.kind {
        ExprKind::Slice { .. } => {
            "a slice is a copy: join a new list, as `items = items[:2] + new + items[4:]`"
        }
        ExprKind::Tuple(_) if changed => "change each on a line of its own",
        ExprKind::Tuple(_) => {
            "give a pair inside a pair one name, then take it apart: `place, count = item`, then `x, y = place`"
        }
        ExprKind::List(_) => {
            "write the names without the `[` and `]`, as `x, y = pair`; a list's items are read by place, as `items[0]`"
        }
        ExprKind::Call { .. } => {
            "a call gives back a value, not a place that holds one: give a name, a field or an item its value"
        }
        _ => return None,
    })
}
