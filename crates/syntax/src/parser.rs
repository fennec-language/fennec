//! Tokens to a syntax tree, by recursive descent: declarations here, statements in `stmt`,
//! expressions in `expr`, and `match` patterns in `pattern`.

mod expr;
mod habits;
mod pattern;
mod stmt;
mod template;

use std::collections::HashMap;

use crate::ast::{
    Case, ExprKind, Extension, Field, FnDef, Generic, Import, Interface, Item, Module, OPTIONAL, Param, Stmt,
    StmtKind, TestDef, TypeDef, TypeExpr,
};
use crate::diagnostic::Diagnostic;
use crate::lexer::lex;
use crate::span::Span;
use crate::token::{FPart, Kw, Punct, RESERVED, Tok, Token};

/// What to write for `shared` before a parameter's or a field's name, as `shared scores: Scores`.
fn shared_in_type(name: &str) -> String {
    format!("`shared` goes with the type: write `{name}: shared` and then the type")
}

/// Whether a word is a type's name, as `int` or `Circle`.
fn names_a_type(word: &str) -> bool {
    matches!(word, "int" | "float" | "str" | "bool" | "bytes")
        || word.starts_with(|first: char| first.is_ascii_uppercase())
}

/// What to write for a field or a parameter with two words and no `:`, as other languages' `int count`,
/// `count int` and `mut count: int`.
fn two_word_field(first: &str, second: &str) -> String {
    match (names_a_type(first), names_a_type(second)) {
        (true, false) => format!("write its name first, as `{second}: {first}`"),
        (false, true) => format!("write `{first}: {second}`"),
        _ => format!("take out `{first}`: a field is its name and its type, as `{second}: int`"),
    }
}

/// Says what's wrong with a line in a type's body that names a field and gives it no type and no
/// default: `next` and `after` are what follows the name.
fn field_alone(name: &str, next: &Tok, after: &Tok, at: Span) -> Diagnostic {
    if let Some((message, help)) = not_a_field(name, next, after) {
        return Diagnostic::new(message, at).with_help(help);
    }
    let help = match next {
        Tok::Name(meant) if name == "shared" => shared_in_type(meant),
        Tok::Name(meant) => two_word_field(name, meant),
        Tok::P(Punct::Question) => {
            format!("a field that may have no value says so in its type, as `{name}: int?`")
        }
        // `Circle(float)`, as other languages write a case that holds a value: the name is a type's.
        _ if names_a_type(name) => format!("each field has a name: write `value: {name}`"),
        _ => format!("write `{name}: int`, or a default like `{name} = 0`"),
    };
    Diagnostic::new(format!("field `{name}` needs a type or a default"), at).with_help(help)
}

/// What to say of a line in a type's body that was never meant as a field: a method written as
/// another language does, or a line that belongs somewhere else.
fn not_a_field(name: &str, next: &Tok, after: &Tok) -> Option<(String, String)> {
    let starts_with_def = || "a method starts with `def`".to_owned();
    let (message, help) = match (name, next, after) {
        ("static" | "class", Tok::Kw(Kw::Def), _) => (
            format!("a method has no `{name}` of its own"),
            format!("take out `{name}`: a method without `self` is called on the type, as `Shape.square(3)`"),
        ),
        (_, Tok::Kw(Kw::Def), _) => {
            (format!("a method has no `{name}` of its own"), format!("take out `{name}`"))
        }
        ("func" | "fn" | "function" | "fun", Tok::Name(method), _) => {
            (starts_with_def(), format!("write `def {method}` in place of `{name} {method}`"))
        }
        ("self", Tok::P(Punct::Dot), Tok::Name(field)) => (
            "a type's field is written without `self`".to_owned(),
            format!("write `{field}: int`, or a default like `{field} = 0`"),
        ),
        ("struct" | "enum" | "interface" | "error" | "import" | "from", Tok::Name(_), _) => {
            (format!("`{name}` doesn't go inside a type"), "move it out, to the top of the file".to_owned())
        }
        ("for" | "if" | "while" | "with" | "match" | "return" | "fail", _, _)
            if !matches!(next, Tok::Newline) =>
        {
            (
                format!("`{name}` doesn't go in a type's body"),
                "a type holds only its fields and its methods: put what's to be done in a method".to_owned(),
            )
        }
        // `where low < high` on a line of its own, as a rule about the whole type would be.
        ("where", Tok::Name(field), _) => (
            "a `where` rule goes on its field's own line".to_owned(),
            format!(
                "write it after the field's type, as `{field}: int where {field} > 0`. It looks only at that field, so check several in a function that builds the value"
            ),
        ),
        (_, Tok::P(Punct::LParen), after) if !names_a_type(name) && names_self(after) => {
            (starts_with_def(), format!("write `def {name}(`"))
        }
        _ => return None,
    };
    Some((message, help))
}

/// Says what's wrong with a line in an interface's body that isn't a method, from its first tokens.
fn not_an_interface_method(first: &Tok, next: &Tok, after: &Tok, at: Span) -> Diagnostic {
    let word = match first {
        Tok::Name(name) => Some(name.as_str()),
        Tok::Kw(kw) => Some(kw.text()),
        _ => None,
    };
    if let Some(word) = word {
        if let Some((message, help)) = not_a_field(word, next, after) {
            return Diagnostic::new(message, at).with_help(help);
        }
        if matches!(next, Tok::P(Punct::Colon | Punct::Assign)) {
            return Diagnostic::new("an interface has no fields", at)
                .with_help(format!("ask for a method that gives it, as `def {word}(self) -> int`"));
        }
    }
    Diagnostic::new("an interface holds only methods", at)
        .with_help("each is a line with no body, as `def area(self) -> float`")
}

/// Whether what follows a `(` starts a method's parameters.
fn names_self(tok: &Tok) -> bool {
    matches!(tok, Tok::Name(name) if name == "self" || name == "ref")
}

/// Parses a whole `.fen` file, where only declarations may sit at the top level.
pub fn parse(source: &str) -> Result<Module, Diagnostic> {
    parse_at(source, 0)
}

/// Parses text the compiler writes in, whose names may hold two underscores in a row, as no
/// program's can.
pub fn parse_written(source: &str) -> Result<Module, Diagnostic> {
    Parser::new(lex(source, 0)?).module()
}

/// Refuses a name with two underscores in a row in what a program writes: only names the compiler
/// writes in have them, as `conn__lend1` or `SAVED__NAMES_0_`, so one written by hand would meet
/// one of them, its own or another kit's. Gives back the tokens.
fn written_by_hand(tokens: Vec<Token>) -> Result<Vec<Token>, Diagnostic> {
    no_double_underscores(&tokens)?;
    Ok(tokens)
}

/// Python's `*name` or `**name` parameter, at `span`: a list, or a parameter with a default for
/// each option.
fn python_star_param(star: Punct, name: &str, span: Span) -> Diagnostic {
    if star == Punct::StarStar {
        return Diagnostic::new(format!("Fennec doesn't have `**{name}`"), span).with_help(
            "give each option a parameter with a default, as `width = 80`: a call names the ones it sets, as `configure(width=3)`",
        );
    }
    Diagnostic::new(format!("Fennec doesn't have `*{name}`"), span)
        .with_help(format!("take a list, as `{name}: list[int]`, and pass one, as `[1, 2, 3]`"))
}

/// What to write instead of a Python decorator that Fennec has no annotation for, or `None` for
/// any other name.
fn python_decorator(name: &str) -> Option<&'static str> {
    Some(match name {
        "dataclass" => {
            "a `struct` is one already, and makes its own constructor from its fields: take out `@dataclass`"
        }
        "staticmethod" | "classmethod" => {
            "a `def` in a type with no `self` is called on the type, as `Point.origin()`: take out the decorator"
        }
        "property" => {
            "a field is read as `point.x`, and a method that works something out is called as `point.area()`: take out `@property`"
        }
        "abstractmethod" => {
            "an `interface` lists what a type must have, as `def area(self) -> float` under `interface Shape:`"
        }
        _ => return None,
    })
}

/// Whether a type may define this operator, as `def +`: `!=` and the other comparisons come from
/// `==` and `<`.
fn is_defined_operator(punct: Punct) -> bool {
    matches!(
        punct,
        Punct::Plus
            | Punct::Minus
            | Punct::Star
            | Punct::Slash
            | Punct::SlashSlash
            | Punct::Percent
            | Punct::StarStar
            | Punct::Amp
            | Punct::Pipe
            | Punct::Caret
            | Punct::ShiftLeft
            | Punct::ShiftRight
            | Punct::EqEq
            | Punct::Lt
    )
}

/// Whether `name` is one of Python's special names, as `__init__` or `__name__`: two underscores,
/// a word, and two more.
fn is_python_dunder(name: &str) -> bool {
    name.strip_prefix("__").and_then(|rest| rest.strip_suffix("__")).is_some_and(|word| {
        !word.is_empty() && word.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    })
}

/// What a Python special name is written as in Fennec. There's no fix: `_init_`, the name with
/// one underscore, would be wrong.
///
/// `of_a_value` is whether it's read from one, as in `type(unit).__name__`.
fn python_dunder(name: &str, of_a_value: bool, span: Span) -> Diagnostic {
    let word = name.trim_matches('_');
    // The operator each stands for, and what it gives back.
    let operator = match word {
        "add" => Some(("+", "T")),
        "sub" => Some(("-", "T")),
        "mul" => Some(("*", "T")),
        "truediv" => Some(("/", "T")),
        "floordiv" => Some(("//", "T")),
        "mod" => Some(("%", "T")),
        "pow" => Some(("**", "T")),
        "and" => Some(("&", "T")),
        "or" => Some(("|", "T")),
        "xor" => Some(("^", "T")),
        "lshift" => Some(("<<", "T")),
        "rshift" => Some((">>", "T")),
        "eq" => Some(("==", "bool")),
        "lt" => Some(("<", "bool")),
        _ => None,
    };
    let help = match (word, operator) {
        ("init", _) => "a `struct` makes its own constructor from its fields: take out `__init__`, give a field a default where it's declared, as `count = 0`, and do more work in a `def` with no `self` that gives one back, as `Store.open(path)`".to_owned(),
        ("str" | "repr", _) => "write `def str(self, ref out: StrWriter)`, which `str(x)`, f-strings and `print` call, and add its text with `out.write(...)`".to_owned(),
        ("len", _) => "write `def len(self) -> int`, which `len(x)` calls".to_owned(),
        ("contains", _) => "write `def in(self, item: T) -> bool`, which `item in x` calls".to_owned(),
        ("getitem", _) => "write `def [](self, at: int) -> T`, which `x[at]` calls".to_owned(),
        ("iter" | "next", _) => "write `def iter(self) -> Iterator[T]` that gives each item with `yield`, which `for item in x` calls".to_owned(),
        ("setitem", _) => "write `def []=(ref self, at: int, value: T)`, which `x[at] = value` calls".to_owned(),
        ("post_init" | "new", _) => "a `struct` is made from its fields alone: check them or work one out in a `def` with no `self` that gives one back, as `Store.open(path)`".to_owned(),
        ("ne", _) => "`!=` comes from `def ==(self, other: T) -> bool`: write that one alone".to_owned(),
        ("gt" | "le" | "ge", _) => "`<=`, `>` and `>=` come from `def <(self, other: T) -> bool`: write that one alone".to_owned(),
        ("iadd" | "isub" | "imul", _) => "`x += y` comes from `def +(self, other: T) -> T`, which gives back a new value, and the others do as it does".to_owned(),
        ("hash", _) => "a `dict` and a `set` find a value by its fields: take out `__hash__`".to_owned(),
        ("bool", _) => "an `if` takes a bool alone: ask with a method that has a name, as `if cart.is_empty():`".to_owned(),
        ("neg", _) => "write a method with a name, as `def negated(self) -> T`".to_owned(),
        ("call", _) => "a value can't be called: give the method a name, as `rule.check(x)`".to_owned(),
        ("name" | "class", _) if of_a_value => {
            "a value doesn't tell its type's name: write a `match` with a `case` for each type, or give each a method that says it".to_owned()
        }
        ("name" | "main", _) => "Fennec runs `main` by itself: take out the `if __name__ == \"__main__\":` and the call under it".to_owned(),
        ("del" | "enter" | "exit", _) => "nothing runs when a value goes away: open what needs cleaning up with `with`, from a `def` that gives `-> with T` and `lend`s it".to_owned(),
        (_, Some((operator, gives))) => {
            format!("write `def {operator}(self, other: T) -> {gives}`, which `{operator}` calls")
        }
        _ => "Python's special names are written as what they stand for in Fennec, as `def str(self, ref out: StrWriter)` or `def +(self, other: T) -> T`".to_owned(),
    };
    Diagnostic::new(format!("Fennec doesn't have `{name}`"), span).with_help(help)
}

/// The first name among `tokens` with two underscores in a row, refused, with what's inside an
/// f-string's braces looked through too.
fn no_double_underscores(tokens: &[Token]) -> Result<(), Diagnostic> {
    let mut before = None;
    for token in tokens {
        let of_a_value = before == Some(&Tok::P(Punct::Dot));
        before = Some(&token.tok);
        match &token.tok {
            Tok::Name(name) if is_python_dunder(name) => {
                return Err(python_dunder(name, of_a_value, token.span));
            }
            Tok::Name(name) if name.contains("__") => {
                let mut one = name.clone();
                while one.contains("__") {
                    one = one.replace("__", "_");
                }
                let message = format!(
                    "`{name}` has two underscores in a row, which only names the compiler writes in have"
                );
                let help = format!("write it with one, as `{one}`");
                return Err(Diagnostic::new(message, token.span).with_help(help).with_fix(token.span, one));
            }
            Tok::FStr(parts) | Tok::TStr(parts) => {
                for part in parts {
                    // Code that doesn't lex is the parser's to report, where it reads it.
                    if let FPart::Expr { source, offset, .. } = part
                        && let Ok(code) = interpolated_tokens(source, *offset)
                    {
                        no_double_underscores(&code)?;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// The tokens of the code inside an f-string's or a template's braces, lexed on its own. A leading
/// space would read as indentation, so it's left out, and the offset moved past it.
pub(crate) fn interpolated_tokens(source: &str, offset: u32) -> Result<Vec<Token>, Diagnostic> {
    let trimmed = source.trim_start();
    let skipped = source.len() - trimmed.len();
    lex(trimmed, Span::new(skipped, skipped).shifted(offset).start)
}

/// Parses a standard library source. Its spans start at `Span::PRELUDE`, so a mistake found
/// in it is never shown against the program's own lines.
pub fn parse_prelude(source: &str) -> Result<Module, Diagnostic> {
    parse_prelude_at(source, Span::PRELUDE)
}

/// Parses a standard library source with its spans starting at `base`, past `Span::PRELUDE`:
/// each file has its own, so a span names the file it's in.
pub fn parse_prelude_at(source: &str, base: u32) -> Result<Module, Diagnostic> {
    let mut module = Parser::new(lex(source, base)?).module()?;
    // The library's own code is never checked as a program's is, which writes `len(x)` and
    // `abs(x)` in as the methods they call, so that's done here: it has no `len` of its own.
    crate::visit::exprs_mut(&mut module, &mut |expr| {
        if let ExprKind::Call { callee, args } = &expr.kind
            && matches!(&callee.kind, ExprKind::Name(name) if matches!(name.as_str(), "len" | "abs"))
            && matches!(args.as_slice(), [arg] if arg.name.is_none() && !arg.is_mut)
        {
            crate::visit::method_of_call(expr);
        }
    });
    Ok(module)
}

/// Parses one file of a program with several, its spans starting at byte `base` so they
/// don't overlap another file's. `Sources` turns them back into a file and line.
pub fn parse_at(source: &str, base: u32) -> Result<Module, Diagnostic> {
    let parsed = Parser::new(written_by_hand(lex(source, base)?)?).module();
    parsed.map_err(|problem| never_closed(source, base, problem))
}

/// Says that a bracket isn't closed where that's why parsing `source` stopped at `problem`: the
/// lines after it are read as a part of what it holds, so one that's no further in than the line
/// it's on is told of what's wrong with it there.
fn never_closed(source: &str, base: u32, problem: Diagnostic) -> Diagnostic {
    let Ok(tokens) = lex(source, base) else { return problem };
    let mut open = Vec::new();
    for token in &tokens {
        match &token.tok {
            Tok::P(Punct::LParen) => open.push(('(', ')', token.span)),
            Tok::P(Punct::LBracket) => open.push(('[', ']', token.span)),
            Tok::P(Punct::LBrace) => open.push(('{', '}', token.span)),
            Tok::P(Punct::RParen | Punct::RBracket | Punct::RBrace) => {
                open.pop();
            }
            _ => {}
        }
    }
    let Some((opens, closes, at)) = open.into_iter().rfind(|(_, _, at)| at.start < problem.span.start) else {
        return problem;
    };
    let line = |at: u32| {
        let before = usize::try_from(at - base).ok().and_then(|at| source.get(..at)).unwrap_or(source);
        let start = before.rfind('\n').map_or(0, |end| end + 1);
        let written = source.get(start..).unwrap_or_default();
        (start, written.len() - written.trim_start_matches(' ').len())
    };
    let ((bracket_line, bracket_in), (line, further_in)) = (line(at.start), line(problem.span.start));
    if line == bracket_line || further_in > bracket_in {
        return problem;
    }
    Diagnostic::new(format!("this `{opens}` is never closed"), at)
        .with_help(format!("write its `{closes}`: the lines after it are read as a part of what's in it"))
}

/// Parses statements standing alone, like the code in a doc example. They're indented as they
/// are in `source`, and their spans start at byte `base`.
pub(crate) fn parse_statements_at(source: &str, base: u32) -> Result<Vec<Stmt>, Diagnostic> {
    let mut parser = Parser::new(written_by_hand(lex(source, base)?)?);
    parser.eat(&Tok::Newline);
    parser.eat(&Tok::Indent);
    let mut stmts = Vec::new();
    while !parser.eat(&Tok::Dedent) && !parser.at(&Tok::Eof) {
        stmts.push(parser.stmt()?);
    }
    parser.old_spelling_error().map_or(Ok(stmts), Err)
}

pub(crate) struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    eof: Token,
    /// Set when an expression ended with an indented block (a `match`), so the statement
    /// holding it has no line ending of its own to consume.
    block_ended: bool,
    /// Each `mut` written where the language now says `ref`, and what it was on. Parsing goes on
    /// past them, so the one error they give can fix every one in the file.
    old_mut: Vec<(Span, &'static str)>,
    /// Each `pub` written, the old spelling, with what goes there instead: `export` on a top-level
    /// name, and nothing on a method, which comes with its type. Like `old_mut`, they give one
    /// error that fixes them all.
    old_pub: Vec<(Span, Span, &'static str)>,
    /// Set just before the value a statement is written with: the whole right side of an
    /// assignment, a bare call or what `return` gives. Only there may `except` follow it, so the
    /// next expression takes it and what it holds sees it unset.
    value_at_top: bool,
    /// How deep the tree being read is here: each bracket, block, type argument, pattern and
    /// prefix operator around this point, and each link of a chain like `a + b + c` or
    /// `x.f().g()`. Past `NESTING_LIMIT`, reading stops with an error, as everything that walks the
    /// tree after, here and in the checker, the formatter and the compiler, would run out of stack.
    depth: usize,
    /// Each expression written in brackets of its own, by its span, with the span its brackets
    /// cover. The tree holds the expression alone, and what's built around it starts and ends at
    /// its brackets: `(a + b).size` is all of that, not `a + b).size`.
    bracketed: HashMap<Span, Span>,
}

/// How deep a program may nest, counted as `Parser::depth` counts it. Real code nests a few dozen
/// deep. A thousand is far past that, and reads in well under the stack every reader has.
pub const NESTING_LIMIT: usize = 1_000;

/// What a program that nests past `NESTING_LIMIT` is told.
fn too_deep() -> String {
    format!("this nests more than {NESTING_LIMIT} deep")
}

/// Whether reading stopped at `problem` because the program nests past `NESTING_LIMIT`.
#[must_use]
pub fn nests_too_deep(problem: &Diagnostic) -> bool {
    problem.message == too_deep()
}

impl Parser {
    fn new(tokens: Vec<Token>) -> Self {
        let end = tokens.last().map_or_else(Span::default, |token| token.span);
        Parser {
            tokens,
            pos: 0,
            eof: Token { tok: Tok::Eof, span: end },
            block_ended: false,
            old_mut: Vec::new(),
            old_pub: Vec::new(),
            value_at_top: false,
            depth: 0,
            bracketed: HashMap::new(),
        }
    }

    /// Where an expression is written, the brackets around it included.
    fn whole(&self, expr: &crate::ast::Expr) -> Span {
        self.bracketed.get(&expr.span).copied().unwrap_or(expr.span)
    }

    /// One level deeper, or an error past `NESTING_LIMIT`. Whoever goes deeper comes back up with
    /// `self.depth -= 1`; `nested` does both.
    fn deeper(&mut self) -> Result<(), Diagnostic> {
        if self.depth >= NESTING_LIMIT {
            return Err(Diagnostic::new(too_deep(), self.span())
                .with_help("put a part of it in a variable or a function of its own, and use that"));
        }
        self.depth += 1;
        Ok(())
    }

    /// Reads with `parse` one level deeper.
    fn nested<T>(&mut self, parse: impl FnOnce(&mut Self) -> Result<T, Diagnostic>) -> Result<T, Diagnostic> {
        self.deeper()?;
        let read = parse(self);
        self.depth -= 1;
        read
    }

    fn current(&self) -> &Token {
        self.tokens.get(self.pos).unwrap_or(&self.eof)
    }

    fn peek(&self) -> &Tok {
        &self.current().tok
    }

    fn peek_at(&self, ahead: usize) -> &Tok {
        self.tokens.get(self.pos + ahead).map_or(&self.eof.tok, |token| &token.tok)
    }

    fn span(&self) -> Span {
        self.current().span
    }

    fn prev_span(&self) -> Span {
        self.pos
            .checked_sub(1)
            .and_then(|at| self.tokens.get(at))
            .map_or_else(|| self.span(), |token| token.span)
    }

    fn advance(&mut self) -> Token {
        let token = self.current().clone();
        self.pos = (self.pos + 1).min(self.tokens.len());
        token
    }

    fn at(&self, tok: &Tok) -> bool {
        self.peek() == tok
    }

    fn at_p(&self, punct: Punct) -> bool {
        self.at(&Tok::P(punct))
    }

    fn at_kw(&self, kw: Kw) -> bool {
        self.at(&Tok::Kw(kw))
    }

    /// Whether the next token is the soft keyword `word`.
    fn at_soft(&self, word: &str) -> bool {
        matches!(self.peek(), Tok::Name(name) if name == word)
    }

    fn eat(&mut self, tok: &Tok) -> bool {
        let found = self.at(tok);
        if found {
            self.pos += 1;
        }
        found
    }

    fn eat_p(&mut self, punct: Punct) -> bool {
        self.eat(&Tok::P(punct))
    }

    /// Skips `pub`, the old spelling of `export`, before a declaration or field, giving back the
    /// span from it to what follows. On a top-level name it's `export`, and anywhere else it goes.
    fn eat_pub(&mut self, top_level: bool) -> Option<Span> {
        if self.at_soft("pub") && matches!(self.peek_at(1), Tok::Name(_) | Tok::Kw(_)) {
            let word = self.advance().span;
            let span = Span { start: word.start, end: self.span().start };
            self.old_pub.push((word, span, if top_level { "export " } else { "" }));
            return Some(span);
        }
        None
    }

    /// Skips `export` on a method, which comes with its type, for the error that removes it.
    fn eat_export(&mut self) -> Option<Span> {
        if !self.at_kw(Kw::Export) {
            return None;
        }
        let word = self.advance().span;
        let span = Span { start: word.start, end: self.span().start };
        self.old_pub.push((word, span, ""));
        Some(span)
    }

    /// The error for each `pub`, at the first one, with the fixes for all of them.
    fn old_pub_error(&self) -> Option<Diagnostic> {
        let &(at, _, _) = self.old_pub.first()?;
        let others = self.old_pub.len() - 1;
        let more = match others {
            0 => String::new(),
            1 => " and in 1 other place".to_owned(),
            _ => format!(" and in {others} other places"),
        };
        let message = if self.old_pub.iter().any(|(_, _, text)| !text.is_empty()) {
            "`pub` is written `export` now"
        } else {
            "a field or method has no `export` of its own"
        };
        let mut diagnostic = Diagnostic::new(message, at).with_help(format!(
            "`export` marks a top-level name other kits can use, and a type's fields and methods come with it. `fennec fix` mends it here{more}"
        ));
        for &(_, span, text) in &self.old_pub {
            diagnostic = diagnostic.with_fix(span, text);
        }
        Some(diagnostic)
    }

    /// The one error for an old spelling, `mut` for `ref` first, then `pub`.
    fn old_spelling_error(&self) -> Option<Diagnostic> {
        self.old_mut_error().or_else(|| self.old_pub_error())
    }

    fn eat_kw(&mut self, kw: Kw) -> bool {
        self.eat(&Tok::Kw(kw))
    }

    /// `ref` on `what`: a loop, a parameter, an argument or a `with` name. `mut` there was the old
    /// spelling. It's kept as `ref` so parsing can go on, and the file fails with one error at
    /// the end, which `fennec fix` mends everywhere it was written.
    fn eat_ref(&mut self, what: &'static str) -> bool {
        if self.at_kw(Kw::Mut) {
            let span = self.advance().span;
            self.old_mut.push((span, what));
            return true;
        }
        self.eat_kw(Kw::Ref)
    }

    /// The error for each `mut` that should be `ref`, at the first one, with the fixes for all of
    /// them. It comes before any later mistake, since it's earlier in the file.
    fn old_mut_error(&self) -> Option<Diagnostic> {
        let &(span, what) = self.old_mut.first()?;
        let others = self.old_mut.len() - 1;
        let more = match others {
            0 => String::new(),
            1 => " and in 1 other place".to_owned(),
            _ => format!(" and in {others} other places"),
        };
        let mut diagnostic = Diagnostic::new(format!("{what} is written `ref`, not `mut`"), span)
            .with_help(format!("`mut` is only for a new local name. `fennec fix` writes `ref` here{more}"));
        for &(span, _) in &self.old_mut {
            diagnostic = diagnostic.with_fix(span, "ref");
        }
        Some(diagnostic)
    }

    fn expect_p(&mut self, punct: Punct) -> Result<Span, Diagnostic> {
        if self.at_p(punct) {
            Ok(self.advance().span)
        } else {
            Err(self.unexpected(&format!("`{}`", punct.text())))
        }
    }

    fn unexpected(&self, expected: &str) -> Diagnostic {
        if let Some(habit) = self.habit(expected) {
            return habit;
        }
        Diagnostic::new(format!("expected {expected}, found {}", describe(self.peek())), self.span())
    }

    fn name(&mut self, what: &str) -> Result<String, Diagnostic> {
        match self.peek().clone() {
            Tok::Name(name) => {
                self.advance();
                Ok(name)
            }
            Tok::Kw(_) => Err(self.keyword(what)),
            _ => Err(self.unexpected(what)),
        }
    }

    /// A keyword where a name goes.
    fn keyword(&self, what: &str) -> Diagnostic {
        if let Tok::Kw(Kw::Reserved(word)) = self.peek() {
            return self.reserved(word);
        }
        if let Some(habit) = self.habit(what) {
            return habit;
        }
        self.unexpected(what)
            .with_help(format!("{} is a keyword, so it can't be a name", describe(self.peek())))
    }

    fn reserved(&self, word: &str) -> Diagnostic {
        // Named from the list, so the message keeps to it, and this file names no unsafe of its own.
        let [first, second] = RESERVED;
        Diagnostic::new(
            format!("`{word}` is reserved: Fennec code has no `{first}` or `{second}`"),
            self.span(),
        )
        .with_help("Fennec reaches C only through std and first-party kits")
    }

    /// The start of an indented block: a line break, then a deeper indent.
    fn expect_block_start(&mut self) -> Result<(), Diagnostic> {
        if self.eat(&Tok::Newline) && self.eat(&Tok::Indent) {
            Ok(())
        } else {
            Err(self.habit("an indented block").unwrap_or_else(|| {
                Diagnostic::new("expected an indented block", self.span())
                    .with_help("indent the body 4 spaces more than the line ending in `:`, or write `pass` there if it does nothing")
            }))
        }
    }

    fn end_line(&mut self) -> Result<(), Diagnostic> {
        if std::mem::take(&mut self.block_ended)
            || self.eat(&Tok::Newline)
            || matches!(self.peek(), Tok::Eof | Tok::Dedent)
        {
            Ok(())
        } else {
            Err(self.unexpected("the end of the line"))
        }
    }

    fn module(&mut self) -> Result<Module, Diagnostic> {
        let module = self.items();
        match self.old_spelling_error() {
            Some(old) => Err(old),
            None => module,
        }
    }

    fn items(&mut self) -> Result<Module, Diagnostic> {
        let mut items = Vec::new();
        loop {
            while self.eat(&Tok::Newline) {}
            if self.at(&Tok::Eof) {
                break;
            }
            let item = self.item()?;
            let item = match item {
                Item::Stmt(stmt) => constant(stmt)?,
                item => item,
            };
            items.push(item);
        }
        Ok(Module {
            items,
            std_rewritten: Vec::new(),
            holds: crate::Holds::default(),
            files: Vec::new(),
            copied: Vec::new(),
            std_calls: Vec::new(),
            own_calls: Vec::new(),
        })
    }

    fn item(&mut self) -> Result<Item, Diagnostic> {
        let annotations = self.annotations()?;
        if let Some(first) = annotations.first() {
            self.eat_pub(true);
            self.eat_kw(Kw::Export);
            if !self.at_kw(Kw::Def) {
                return Err(Diagnostic::new("an annotation goes above a field or a `def`", first.span)
                    .with_help(
                        "take it off: a type has nothing above it, and `json.dumps(unit)` saves one as it is",
                    ));
            }
            return Ok(Item::Function(FnDef { annotations, ..self.def()? }));
        }
        // Inside a kit everything is visible: `export` matters only between kits.
        self.eat_pub(true);
        self.eat_kw(Kw::Export);
        match self.peek().clone() {
            Tok::Kw(Kw::Def) => Ok(Item::Function(self.def()?)),
            Tok::Kw(Kw::From | Kw::Import) => Ok(Item::Import(self.import()?)),
            Tok::Name(word) if self.is_declaration(&word) => self.declaration(&word),
            _ => Ok(Item::Stmt(self.stmt()?)),
        }
    }

    fn is_declaration(&self, word: &str) -> bool {
        match word {
            "struct" | "shared" | "enum" | "error" | "interface" | "extend" => {
                matches!(self.peek_at(1), Tok::Name(_))
            }
            "type" => matches!(
                (self.peek_at(1), self.peek_at(2)),
                (Tok::Name(_), Tok::P(Punct::Assign | Punct::LBracket))
            ),
            "test" | "bench" => matches!(self.peek_at(1), Tok::Str(_)),
            _ => false,
        }
    }

    fn declaration(&mut self, word: &str) -> Result<Item, Diagnostic> {
        let start = self.advance().span;
        match word {
            "struct" => Ok(Item::Struct(self.type_def(start, false)?)),
            "shared" => Ok(Item::Struct(TypeDef { shared: true, ..self.type_def(start, false)? })),
            "error" => Ok(Item::Error(self.error_def(start)?)),
            "enum" => Ok(Item::Enum(self.type_def(start, true)?)),
            "interface" => self.interface(start),
            "extend" => self.extension(start),
            "type" => {
                let name = self.name("a type name")?;
                if self.at_p(Punct::LBracket) {
                    return Err(Diagnostic::new(
                        "a type's other name can't have type parameters",
                        self.span(),
                    )
                    .with_help(
                        "write the type out where it's used, or make it a struct, as `struct Box[T]:`",
                    ));
                }
                self.expect_p(Punct::Assign)?;
                let ty = self.type_expr()?;
                let span = start.to(self.prev_span());
                self.end_line()?;
                Ok(Item::TypeAlias { name, ty, span })
            }
            "bench" => self.test(start, true),
            _ => self.test(start, false),
        }
    }

    /// An error: fields, like a struct's, or cases, like an enum's, each failing its own way:
    /// `NotFound(path: str)`. A line that's a name and then `(` or nothing is a case.
    fn error_def(&mut self, start: Span) -> Result<TypeDef, Diagnostic> {
        let def = self.type_body(start, false, true)?;
        if let (Some(field), false) = (def.fields.first(), def.cases.is_empty()) {
            return Err(Diagnostic::new(format!("`{}` has both fields and cases", def.name), field.span)
                .with_help(
                    "an error has fields, like `path: str`, or cases, like `NotFound(path: str)`, not both",
                ));
        }
        Ok(def)
    }

    fn type_def(&mut self, start: Span, is_enum: bool) -> Result<TypeDef, Diagnostic> {
        self.type_body(start, is_enum, false)
    }

    /// A struct's, enum's or error's name and body. An error's body may have cases.
    fn type_body(&mut self, start: Span, is_enum: bool, is_error: bool) -> Result<TypeDef, Diagnostic> {
        let name = self.name("a type name")?;
        if is_error && self.at_p(Punct::LBracket) {
            return Err(Diagnostic::new("an error has no type parameters", self.span())
                .with_help("write the types its fields hold, or hold what it says as text, as `why: str`"));
        }
        let generics = self.generic_params()?;
        let span = start.to(self.prev_span());
        if self.at_p(Punct::LParen)
            && matches!((self.peek_at(1), self.peek_at(2)), (Tok::Name(_), Tok::P(Punct::Colon)))
        {
            return Err(Diagnostic::new("a type's fields go under its name", self.span()).with_help(
                "end the line with `:`, and write each field on one of its own, as `width: int`",
            ));
        }
        // Python's `class Circle(Shape):`.
        if self.at_p(Punct::LParen) {
            return Err(Diagnostic::new("a type isn't made from another", self.span()).with_help(
                "take the brackets off: a type fits an interface by having its methods, and holds another type in a field",
            ));
        }
        if self.at(&Tok::Newline) || self.at(&Tok::Eof) {
            let kind = if is_enum {
                "enum"
            } else if is_error {
                "error"
            } else {
                "struct"
            };
            return Err(self.unexpected("`:`").with_help(format!(
                "write `{kind} {name}:`, with what it holds on the lines under it, or `pass` where that's nothing"
            )));
        }
        self.expect_p(Punct::Colon)?;
        self.expect_block_start()?;
        let mut def = TypeDef {
            name,
            generics,
            fields: Vec::new(),
            cases: Vec::new(),
            methods: Vec::new(),
            shared: false,
            span,
        };
        while !self.eat(&Tok::Dedent) && !self.at(&Tok::Eof) {
            // Enum cases, fields and methods come with their type and have no `export` of their own.
            if !is_enum || matches!(self.peek_at(1), Tok::Kw(Kw::Def)) {
                let _ = self.eat_pub(false).or_else(|| self.eat_export());
            }
            let annotations = if is_enum { Vec::new() } else { self.annotations()? };
            if !annotations.is_empty() {
                let _ = self.eat_pub(false).or_else(|| self.eat_export());
            }
            if self.at_kw(Kw::Def) {
                def.methods.push(FnDef { annotations, ..self.def()? });
            } else if annotations.is_empty() && self.eat_kw(Kw::Pass) {
                self.end_line()?;
            } else if is_enum
                || (is_error
                    && matches!(self.peek(), Tok::Name(_))
                    && matches!(
                        self.peek_at(1),
                        Tok::P(Punct::LParen) | Tok::Newline | Tok::Dedent | Tok::Eof
                    ))
            {
                def.cases.push(self.case()?);
            } else {
                let field = self.field(true)?;
                default_comes_last(&def.fields, &field)?;
                def.fields.push(Field { annotations, ..field });
                self.end_part("field")?;
            }
        }
        Ok(def)
    }

    /// The annotations above a field or a `def`, each on its own line: `@skip`,
    /// `@serialize(name="uid")`, `@intrinsic`.
    fn annotations(&mut self) -> Result<Vec<crate::ast::Annotation>, Diagnostic> {
        let mut found = Vec::new();
        while self.at_p(Punct::At) {
            let start = self.advance().span;
            let name = self.name("an annotation's name")?;
            if let Some(help) = python_decorator(&name) {
                let message = format!("Fennec doesn't have `@{name}`");
                return Err(Diagnostic::new(message, start.to(self.prev_span())).with_help(help));
            }
            let args = if self.eat_p(Punct::LParen) {
                let args = self.call_args()?;
                self.expect_p(Punct::RParen)?;
                args
            } else {
                Vec::new()
            };
            let span = start.to(self.prev_span());
            self.end_line()?;
            found.push(crate::ast::Annotation { name, args, span });
        }
        Ok(found)
    }

    /// A field's name, which may be any word, keywords included: `type: str`. Where a field is
    /// named, after `.` or before `=` in a call, nothing else could be meant.
    pub(crate) fn field_name(&mut self, what: &str) -> Result<String, Diagnostic> {
        match self.peek().clone() {
            Tok::Kw(kw) if !matches!(kw, Kw::Reserved(_)) => {
                self.advance();
                Ok(kw.text().to_owned())
            }
            _ => self.name(what),
        }
    }

    /// The end of a field's or a case's line, which other languages end with a `,`.
    fn end_part(&mut self, what: &str) -> Result<(), Diagnostic> {
        let help = match self.peek() {
            Tok::P(Punct::Comma | Punct::Pipe) => {
                format!("each {what} goes on a line of its own, with nothing after it")
            }
            Tok::P(Punct::Colon) if what == "case" => {
                "what a case holds goes in brackets, as `Circle(radius: float)`".to_owned()
            }
            Tok::P(Punct::Assign) if what == "case" => {
                "a case has no number of its own: take it off, and write a method that gives one where it's needed"
                    .to_owned()
            }
            _ => return self.end_line(),
        };
        let message = format!("expected the end of the line, found {}", describe(self.peek()));
        Err(Diagnostic::new(message, self.span()).with_help(help))
    }

    /// `name: type`, `name = default`, or both, with a `where` rule when `rules` allows.
    fn field(&mut self, rules: bool) -> Result<Field, Diagnostic> {
        let start = self.span();
        if matches!(self.peek(), Tok::Str(_)) {
            return Err(Diagnostic::new("a string on its own line does nothing", start).with_help(
                "a doc comment is `##` above what it's about, as `## Where it is.` above a field",
            ));
        }
        let name = self.field_name("a field name")?;
        let ty = if self.eat_p(Punct::Colon) { Some(self.type_expr()?) } else { None };
        let default = if self.eat_p(Punct::Assign) { Some(self.expr()?) } else { None };
        let rule = if rules && self.at_soft("where") {
            self.advance();
            Some(self.expr()?)
        } else {
            None
        };
        if ty.is_none() && default.is_none() {
            return Err(field_alone(&name, self.peek(), self.peek_at(1), start));
        }
        Ok(Field { name, ty, default, rule, annotations: Vec::new(), span: start.to(self.prev_span()) })
    }

    fn case(&mut self) -> Result<Case, Diagnostic> {
        let start = self.span();
        let name = self.name("an enum case")?;
        let mut fields = Vec::new();
        if self.eat_p(Punct::LParen) {
            while !self.at_p(Punct::RParen) {
                let field = self.field(false)?;
                default_comes_last(&fields, &field)?;
                fields.push(field);
                if !self.eat_p(Punct::Comma) {
                    break;
                }
            }
            self.expect_p(Punct::RParen)?;
        }
        let span = start.to(self.prev_span());
        self.end_part("case")?;
        Ok(Case { name, fields, span })
    }

    fn interface(&mut self, start: Span) -> Result<Item, Diagnostic> {
        let name = self.name("an interface name")?;
        if self.at_p(Punct::LBracket) {
            let message = "an interface has no type parameters of its own";
            return Err(Diagnostic::new(message, self.span()).with_help(
                "give them to the function or the type that takes it, as `def run[T, S: Store](store: S, item: T)`",
            ));
        }
        self.expect_p(Punct::Colon)?;
        self.expect_block_start()?;
        let mut methods = Vec::new();
        while !self.eat(&Tok::Dedent) && !self.at(&Tok::Eof) {
            if !self.eat_kw(Kw::Pass) {
                if !self.at_kw(Kw::Def) {
                    return Err(not_an_interface_method(
                        self.peek(),
                        self.peek_at(1),
                        self.peek_at(2),
                        self.span(),
                    ));
                }
                methods.push(self.signature()?);
                if self.at_p(Punct::Colon) {
                    return Err(Diagnostic::new("an interface's method has no body", self.span())
                        .with_help("end the line here: each type that fits the interface writes its own"));
                }
            }
            self.end_line()?;
        }
        Ok(Item::Interface(Interface { name, methods, span: start.to(self.prev_span()) }))
    }

    /// `extend Name:` and its methods, each with its annotations, as a type's own are. A field is an
    /// error: an extension adds methods only.
    fn extension(&mut self, start: Span) -> Result<Item, Diagnostic> {
        let name = self.name("a type name")?;
        let generics = self.generic_params()?;
        let span = start.to(self.prev_span());
        self.expect_p(Punct::Colon)?;
        self.expect_block_start()?;
        let mut methods = Vec::new();
        while !self.eat(&Tok::Dedent) && !self.at(&Tok::Eof) {
            let _ = self.eat_pub(false).or_else(|| self.eat_export());
            let annotations = self.annotations()?;
            if self.at_kw(Kw::Def) {
                methods.push(FnDef { annotations, ..self.def()? });
            } else if annotations.is_empty() && self.eat_kw(Kw::Pass) {
                self.end_line()?;
            } else {
                return Err(Diagnostic::new("an extension adds methods only", self.span())
                    .with_help(format!("declare fields where `{name}` is declared")));
            }
        }
        Ok(Item::Extend(Extension { name, generics, methods, span }))
    }

    fn test(&mut self, start: Span, bench: bool) -> Result<Item, Diagnostic> {
        let Tok::Str(name) = self.advance().tok else { return Err(self.unexpected("a test name")) };
        let mut capabilities = Vec::new();
        if !bench && self.eat_p(Punct::LParen) {
            while !self.at_p(Punct::RParen) {
                capabilities.push(self.param()?);
                if !self.eat_p(Punct::Comma) {
                    break;
                }
            }
            self.expect_p(Punct::RParen)?;
        }
        let mut inputs = Vec::new();
        if !bench && self.eat_kw(Kw::For) {
            loop {
                inputs.push(self.param()?);
                if !self.eat_p(Punct::Comma) {
                    break;
                }
            }
        }
        let span = start.to(self.prev_span());
        self.expect_p(Punct::Colon)?;
        let body = self.block()?;
        Ok(Item::Test(TestDef { name, capabilities, inputs, body, bench, span, fails: None }))
    }

    fn import(&mut self) -> Result<Import, Diagnostic> {
        let start = self.span();
        let from = self.eat_kw(Kw::From);
        if !from {
            self.advance();
        }
        let mut module = vec![self.name("a module name")?];
        while self.eat_p(Punct::Dot) {
            module.push(self.name("a module name")?);
        }
        let mut names = Vec::new();
        let mut aliases = Vec::new();
        let mut alias = None;
        if from {
            if !self.eat_kw(Kw::Import) {
                return Err(self.unexpected("`import`"));
            }
            loop {
                names.push(self.name("a name to import")?);
                aliases.push(self.alias()?);
                if !self.eat_p(Punct::Comma) {
                    break;
                }
            }
        } else {
            alias = self.alias()?;
        }
        let span = start.to(self.prev_span());
        self.end_line()?;
        Ok(Import { module, names, aliases, alias, span })
    }

    /// `as name` after something imported, if it's there.
    fn alias(&mut self) -> Result<Option<String>, Diagnostic> {
        if self.eat_kw(Kw::As) { Ok(Some(self.name("a name to import it as")?)) } else { Ok(None) }
    }

    /// `[T, U: Shape]` after a function or type name. Generic parameters are checked by the
    /// type checker.
    fn generic_params(&mut self) -> Result<Vec<Generic>, Diagnostic> {
        let mut generics = Vec::new();
        if !self.eat_p(Punct::LBracket) {
            return Ok(generics);
        }
        loop {
            let start = self.span();
            let name = self.name("a type parameter")?;
            let mut bounds = Vec::new();
            if self.eat_p(Punct::Colon) {
                bounds.push(self.type_expr()?);
                while self.eat_p(Punct::Amp) {
                    bounds.push(self.type_expr()?);
                }
                if self.at_p(Punct::Plus) || self.at_kw(Kw::And) {
                    return Err(Diagnostic::new("`&` joins what a type parameter has to be", self.span())
                        .with_help(format!("write `&` here, as `{name}: Ordered & Hashable`")));
                }
            }
            generics.push(Generic { name, bounds, span: start.to(self.prev_span()) });
            if !self.eat_p(Punct::Comma) {
                break;
            }
        }
        self.expect_p(Punct::RBracket)?;
        Ok(generics)
    }

    /// `def name(params) -> ret:` and its body, or the signature alone, which only std's
    /// `@intrinsic` functions may be.
    pub(crate) fn def(&mut self) -> Result<FnDef, Diagnostic> {
        let mut function = self.signature()?;
        let bodiless = match self.peek() {
            Tok::Newline => self.peek_at(1) != &Tok::Indent,
            Tok::Eof | Tok::Dedent => true,
            _ => false,
        };
        if bodiless {
            self.end_line()?;
            return Ok(function);
        }
        self.expect_p(Punct::Colon)?;
        function.body = self.block()?;
        Ok(function)
    }

    /// `def name(params) -> ret`, without a body. Operators and indexing are defined as
    /// `def +`, `def []` and `def []=`.
    fn signature(&mut self) -> Result<FnDef, Diagnostic> {
        let start = self.advance().span;
        let name = match self.peek().clone() {
            Tok::Name(name) => {
                self.advance();
                name
            }
            Tok::P(punct) if is_defined_operator(punct) => {
                self.advance();
                punct.text().to_owned()
            }
            // `def in(self, item)`, which `item in value` calls.
            Tok::Kw(Kw::In) => {
                self.advance();
                "in".to_owned()
            }
            // `def from(x: int) -> u8`, which `u8.from(x)` calls: a name after `.` can be a keyword.
            Tok::Kw(Kw::From) => {
                self.advance();
                "from".to_owned()
            }
            Tok::P(Punct::LBracket) if self.peek_at(1) == &Tok::P(Punct::RBracket) => {
                self.pos += 2;
                if self.eat_p(Punct::Assign) { "[]=".to_owned() } else { "[]".to_owned() }
            }
            _ => return Err(self.unexpected("a function name")),
        };
        let generics = self.generic_params()?;
        self.expect_p(Punct::LParen)?;
        let mut params = Vec::new();
        while !self.at_p(Punct::RParen) {
            let param = self.param()?;
            if param.default.is_none() && params.iter().any(|earlier: &Param| earlier.default.is_some()) {
                return Err(no_default_after_defaults(&param.name, param.span));
            }
            params.push(param);
            if !self.eat_p(Punct::Comma) {
                break;
            }
        }
        self.expect_p(Punct::RParen)?;
        // `def [](mut self, i)` is the `mut` form, which a type can have beside `def [](self, i)`.
        let name = if name == "[]" && params.first().is_some_and(|first| first.is_self && first.is_mut) {
            "[]mut".to_owned()
        } else {
            name
        };
        let arrow = self.eat_p(Punct::Arrow).then(|| self.prev_span());
        let ret = if arrow.is_none() {
            None
        } else if self.at_kw(Kw::With) {
            // `-> with Transaction`: a source, which lends one to its caller's `with` block.
            let start = self.advance().span;
            let lent = self.type_expr()?;
            let span = start.to(self.prev_span());
            Some(TypeExpr { name: "with".to_owned(), args: vec![lent], optional: false, span })
        } else {
            Some(self.type_expr()?)
        };
        // `fails` is a word only here, after the parameters and any return type.
        let before = self.prev_span().end;
        let fails = if self.at_fails() { Some(self.fails_type()?) } else { None };
        let arrow = arrow.or_else(|| fails.is_some().then_some(Span { start: before, end: before }));
        Ok(FnDef {
            name,
            generics,
            params,
            ret,
            arrow,
            fails,
            body: Vec::new(),
            annotations: Vec::new(),
            span: start.to(self.prev_span()),
        })
    }

    fn param(&mut self) -> Result<Param, Diagnostic> {
        let start = self.span();
        if let Tok::P(star @ (Punct::Star | Punct::StarStar)) = *self.peek()
            && let Tok::Name(name) = self.peek_at(1)
        {
            let span = start.to(self.tokens.get(self.pos + 1).map_or(start, |token| token.span));
            return Err(python_star_param(star, name, span));
        }
        let is_mut = self.eat_ref("a parameter");
        let name = self.name("a parameter name")?;
        if name == "self" {
            return Ok(Param {
                name,
                ty: None,
                is_mut,
                is_self: true,
                default: None,
                span: start.to(self.prev_span()),
            });
        }
        // `limit=8` takes its type from the literal.
        if self.eat_p(Punct::Assign) {
            let default = Some(self.param_default(&name, is_mut)?);
            return Ok(Param {
                name,
                ty: None,
                is_mut,
                is_self: false,
                default,
                span: start.to(self.prev_span()),
            });
        }
        if !self.eat_p(Punct::Colon) {
            let help = match self.peek() {
                Tok::Kw(Kw::In) if self.line_word() == "test" => format!(
                    "a test's `for` gives it values of a type, picked at random, as `for {name}: int`: for some of your own, write a `for` loop in it"
                ),
                Tok::Name(meant) if name == "shared" => shared_in_type(meant),
                Tok::Name(meant) if names_a_type(&name) != names_a_type(meant) => {
                    two_word_field(&name, meant)
                }
                _ if names_a_type(&name) => format!("each parameter has a name: write `value: {name}`"),
                _ => {
                    format!(
                        "write it with its type, like `{name}: int`, or give it a default, like `{name}=8`"
                    )
                }
            };
            return Err(
                Diagnostic::new(format!("parameter `{name}` needs a type"), self.prev_span()).with_help(help)
            );
        }
        let ty = self.type_expr()?;
        let default = if self.eat_p(Punct::Assign) { Some(self.param_default(&name, is_mut)?) } else { None };
        Ok(Param { name, ty: Some(ty), is_mut, is_self: false, default, span: start.to(self.prev_span()) })
    }

    /// A parameter's default: a plain value, known without running anything.
    fn param_default(&mut self, name: &str, is_mut: bool) -> Result<crate::ast::Expr, Diagnostic> {
        let value = self.expr()?;
        if is_mut {
            let message = format!("`ref` parameter `{name}` can't have a default");
            return Err(Diagnostic::new(message, value.span).with_help(
                "a `ref` parameter changes what the caller passes, so a call has to pass something",
            ));
        }
        if !value.is_plain_value() {
            return Err(Diagnostic::new("a parameter's default has to be a plain value", value.span)
                .with_help("write a number, string, `True`, `False` or `None`, and work anything else out in the function"));
        }
        Ok(value)
    }

    /// Whether `fails` comes next. It's a word only after a function's parameters and any
    /// return type.
    pub(super) fn at_fails(&self) -> bool {
        matches!(self.peek(), Tok::Name(word) if word == "fails")
    }

    /// `fails LoadError`, or `fails ParseError | RangeError`: the errors after `fails`. Several
    /// are one written type named `|`.
    fn fails_type(&mut self) -> Result<TypeExpr, Diagnostic> {
        self.advance();
        self.type_expr()
    }

    /// A type, or several joined by `|`: a union, like `Circle | Square`, or the errors after
    /// `fails` or in `Result[int, A | B]`. Either is one written type named `|`.
    pub(crate) fn type_expr(&mut self) -> Result<TypeExpr, Diagnostic> {
        self.nested(Self::type_here)
    }

    /// A type, one level deeper than what holds it.
    fn type_here(&mut self) -> Result<TypeExpr, Diagnostic> {
        let first = self.member_type()?;
        if !self.at_p(Punct::Pipe) {
            return Ok(first);
        }
        let start = first.span;
        let mut members = vec![first];
        while self.eat_p(Punct::Pipe) {
            members.push(self.member_type()?);
        }
        Ok(TypeExpr {
            name: "|".to_owned(),
            args: members,
            optional: false,
            span: start.to(self.prev_span()),
        })
    }

    /// One type with no `|` around it, unless it's in parentheses, as in `(Circle | Square)?`.
    fn member_type(&mut self) -> Result<TypeExpr, Diagnostic> {
        let start = self.span();
        // `shared Scores`: a value many tasks can reach, each inside a `lock`. A `?` after it
        // makes the shared value optional: `shared Scores?` is `(shared Scores)?`.
        if matches!(self.peek(), Tok::Name(word) if word == "shared")
            && matches!(self.peek_at(1), Tok::Name(_) | Tok::P(Punct::LParen))
        {
            self.advance();
            let mut held = self.nested(Self::member_type)?;
            let optional = std::mem::take(&mut held.optional);
            let span = start.to(self.prev_span());
            return Ok(TypeExpr { name: "shared".to_owned(), args: vec![held], optional, span });
        }
        let mut args = Vec::new();
        let name = if self.eat_kw(Kw::None) {
            "None".to_owned()
        } else if let Tok::Int(size) = self.peek().clone() {
            // An array's size: `16` in `array[float, 16]`.
            self.advance();
            size.to_string()
        } else if self.eat_p(Punct::LParen) {
            while !self.at_p(Punct::RParen) {
                args.push(self.type_expr()?);
                if !self.eat_p(Punct::Comma) {
                    break;
                }
            }
            self.expect_p(Punct::RParen)?;
            // `(Circle | Square)?`: a union in parentheses is the union, so it can be optional, as
            // are `(shared Scores)?` and a function type, `((int) -> str)?`.
            if let [only] = args.as_slice()
                && matches!(only.name.as_str(), "|" | "shared" | "->")
                && !self.at_p(Punct::Arrow)
            {
                let optional = self.eat_p(Punct::Question);
                let ty = TypeExpr { optional, span: start.to(self.prev_span()), ..only.clone() };
                return Ok(self.more_optional(ty, start));
            }
            // `(int, str) -> bool`: a function type, its return type last. One that can fail
            // says so, as in `(str) -> int fails ParseError`, which is written in as its own
            // `fails` type holding the return type and the errors.
            if self.eat_p(Punct::Arrow) {
                let returns = self.type_expr()?;
                let returns = if self.at_fails() {
                    let errors = self.fails_type()?;
                    let span = returns.span.to(errors.span);
                    TypeExpr { name: "fails".to_owned(), args: vec![returns, errors], optional: false, span }
                } else {
                    returns
                };
                args.push(returns);
                return Ok(TypeExpr {
                    name: "->".to_owned(),
                    args,
                    optional: false,
                    span: start.to(self.prev_span()),
                });
            }
            "tuple".to_owned()
        } else {
            // `physics.Body`, a type from a module imported whole.
            let mut name = self.name("a type")?;
            while self.eat_p(Punct::Dot) {
                name = format!("{name}.{}", self.name("a type")?);
            }
            name
        };
        if self.eat_p(Punct::LBracket) {
            loop {
                args.push(self.type_expr()?);
                if !self.eat_p(Punct::Comma) {
                    break;
                }
            }
            self.expect_p(Punct::RBracket)?;
        }
        let optional = self.eat_p(Punct::Question);
        let ty = TypeExpr { name, args, optional, span: start.to(self.prev_span()) };
        Ok(self.more_optional(ty, start))
    }

    /// `int??`: each `?` after an optional's is an optional of it, which stays apart from it, so
    /// `None` and an optional holding `None` are told apart. It's written as the `?` type around
    /// it, as `|` and `->` are.
    fn more_optional(&mut self, mut ty: TypeExpr, start: Span) -> TypeExpr {
        while (ty.optional || ty.name == OPTIONAL) && self.at_p(Punct::Question) {
            self.advance();
            let span = start.to(self.prev_span());
            ty = TypeExpr { name: OPTIONAL.to_owned(), args: vec![ty], optional: false, span };
        }
        ty
    }
}

/// A statement at the top level of a file, which has to be a constant: `NAME = value`.
fn constant(stmt: Stmt) -> Result<Item, Diagnostic> {
    let span = stmt.span;
    match stmt.kind {
        StmtKind::Assign { target, op: None, value, declare_mut: false, ty } => match target.kind {
            ExprKind::Name(name) => Ok(Item::Const { name, ty, value, span }),
            _ => Err(Diagnostic::new("a constant is one name, like `LIMIT = 10`", target.span)),
        },
        StmtKind::Assign { declare_mut: true, .. } => Err(Diagnostic::new(
            "there's no `mut` at the top level of a file, so there's no state shared between functions",
            span,
        )
        .with_help("make it a constant by leaving out `mut`, or keep the state in `main` and pass it on")),
        _ => Err(Diagnostic::new("only declarations and constants can go at the top level of a file", span)
            .with_help("put this code inside `def main(stdout: Stdout):`")),
    }
}

fn describe(tok: &Tok) -> String {
    match tok {
        Tok::Name(name) => format!("`{name}`"),
        Tok::Int(_) | Tok::Float(_) => "a number".to_owned(),
        Tok::Duration(_) => "a duration".to_owned(),
        Tok::Str(_) | Tok::FStr(_) | Tok::TStr(_) => "a string".to_owned(),
        Tok::Kw(kw) => format!("`{}`", kw.text()),
        Tok::P(punct) => format!("`{}`", punct.text()),
        Tok::Newline => "the end of the line".to_owned(),
        Tok::Indent => "an indented line".to_owned(),
        Tok::Dedent => "the end of the block".to_owned(),
        Tok::Eof => "the end of the file".to_owned(),
    }
}

/// A field with no default after one with a default. Fields, like parameters, put the ones with
/// defaults last, so a value given by position never lands in a defaulted one, and a type can
/// gain a field with a default at its end without changing what any call means.
fn default_comes_last(earlier: &[Field], field: &Field) -> Result<(), Diagnostic> {
    if field.default.is_none() && earlier.iter().any(|earlier| earlier.default.is_some()) {
        return Err(no_default_after_defaults(&field.name, field.span));
    }
    Ok(())
}

fn no_default_after_defaults(name: &str, span: Span) -> Diagnostic {
    Diagnostic::new(format!("`{name}` has no default, so it has to come before the ones that do"), span)
        .with_help("put the fields and parameters with defaults after all the ones without")
}
