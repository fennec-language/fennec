//! Which tokens on a line get a space between them, and what each bracket is for.
//! This is the only place that reads meaning into tokens, and it reads only as much as
//! spacing and line breaking need.

use fennec_syntax::TokenKind;

/// A token on a line: its kind and its source text.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tok<'a> {
    pub(crate) kind: TokenKind,
    pub(crate) text: &'a str,
}

/// What a pair of brackets holds. It decides colons, `=` and trailing commas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bracket {
    /// Call arguments, or a pattern's fields: `f(a, b)`.
    Call,
    /// A function's parameters, or an enum case's fields: `Circle(radius: float = 1.0)`.
    Params,
    /// Grouping or a tuple: `(a + b)`, `(a, b)`.
    Paren,
    /// `(a, b) => body`.
    LambdaParams,
    /// Indexing, a slice, or a type's arguments: `xs[i]`, `xs[1:]`, `list[int]`.
    Index,
    /// Generic parameters after a function or type name: `def f[T: Shape]`.
    Generics,
    /// A list, dict or set, or a comprehension.
    Literal,
}

/// The kind of block a line sits in, for soft keywords.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BlockKind {
    TopLevel,
    /// The body of a struct, enum, error or interface.
    TypeBody,
    /// The `case` arms of a `match`.
    MatchBody,
    Other,
}

/// How a token behaves for spacing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    /// Something a value ends with: a name, a literal, a closing bracket, a postfix `?`.
    Operand,
    Keyword,
    Open,
    Close,
    Comma,
    Colon,
    SliceColon,
    Attr,
    VariantDot,
    UnaryMinus,
    KwargEq,
    Postfix,
    Operator,
}

/// The spacing and bracket kinds of one logical line.
pub(crate) struct Spacing {
    /// Whether each token has a space before it.
    pub(crate) space: Vec<bool>,
    /// What each opening bracket is for.
    pub(crate) brackets: Vec<Option<Bracket>>,
    /// How loosely each binary operator binds, for breaking long expressions before the
    /// loosest: 1 for `or`, up to 6 for `**`, and 0 for anything else.
    pub(crate) precedence: Vec<u8>,
    /// Where a field's `where` is, which starts its constraint, if the line has one.
    pub(crate) constraint: Option<usize>,
}

pub(crate) fn analyze(toks: &[Tok<'_>], block: BlockKind) -> Spacing {
    let mut analyzer = Analyzer {
        toks,
        stack: Vec::new(),
        roles: Vec::with_capacity(toks.len()),
        spacing: Spacing {
            space: Vec::with_capacity(toks.len()),
            brackets: vec![None; toks.len()],
            precedence: Vec::with_capacity(toks.len()),
            constraint: None,
        },
        declares_type: declares_type(toks),
        in_def_name: false,
        block,
    };
    for at in 0..toks.len() {
        analyzer.step(at, block);
    }
    analyzer.spacing
}

/// Whether a line declares a type, like `struct Box[T]:`, where `[` opens generic parameters.
fn declares_type(toks: &[Tok<'_>]) -> bool {
    let mut words = toks.iter().skip_while(|tok| tok.text == "export");
    matches!(
        (words.next(), words.next()),
        (Some(first), Some(second))
            if matches!(first.text, "struct" | "enum" | "error" | "interface" | "extend") && second.kind == TokenKind::Name
    )
}

struct Analyzer<'t, 'a> {
    toks: &'t [Tok<'a>],
    stack: Vec<Bracket>,
    roles: Vec<Role>,
    spacing: Spacing,
    declares_type: bool,
    /// Between `def` and the `(` of its parameters, where `def []=(` is written without spaces.
    in_def_name: bool,
    block: BlockKind,
}

impl<'a> Analyzer<'_, 'a> {
    fn tok(&self, at: usize) -> Option<Tok<'a>> {
        self.toks.get(at).copied()
    }

    fn step(&mut self, at: usize, block: BlockKind) {
        let Some(tok) = self.tok(at) else { return };
        let prev = at.checked_sub(1).and_then(|before| self.roles.get(before)).copied();
        let in_def_name = self.in_def_name && self.stack.is_empty();
        let role = self.role(at, tok, prev, block);
        let glued = in_def_name && prev != Some(Role::Keyword);
        let space = !glued && prev.is_some_and(|prev| space_between(prev, role));
        if in_def_name && tok.text == "(" {
            self.in_def_name = false;
        }
        if tok.kind == TokenKind::Keyword && tok.text == "def" && self.stack.is_empty() {
            self.in_def_name = true;
        }
        self.spacing.space.push(space);
        self.spacing.precedence.push(self.precedence(at, tok, role, prev));
        if role == Role::Keyword && tok.kind == TokenKind::Name && tok.text == "where" {
            self.spacing.constraint = Some(at);
        }
        self.roles.push(role);
    }

    /// How loosely the token at `at` binds as a binary operator, or 0. `not in` and `is not`
    /// count once, at their first word.
    fn precedence(&self, at: usize, tok: Tok<'_>, role: Role, prev: Option<Role>) -> u8 {
        let binary = prev.is_some_and(ends_operand);
        let next = self.tok(at + 1).map_or("", |next| next.text);
        match (role, tok.text) {
            (Role::Keyword, "or") => 1,
            (Role::Keyword, "and") => 2,
            (Role::Keyword, "in" | "is") if binary => 3,
            (Role::Keyword, "not") if binary && next == "in" => 3,
            (Role::Operator, "==" | "!=" | "<" | "<=" | ">" | ">=") => 3,
            (Role::Operator, "|") => 4,
            (Role::Operator, "^") => 5,
            (Role::Operator, "&") => 6,
            (Role::Operator, "<<" | ">>") => 7,
            (Role::Operator, "+" | "-") => 8,
            (Role::Operator, "*" | "/" | "//" | "%") => 9,
            (Role::Operator, "**") => 10,
            _ => 0,
        }
    }

    fn role(&mut self, at: usize, tok: Tok<'_>, prev: Option<Role>, block: BlockKind) -> Role {
        let after_operand = prev.is_some_and(ends_operand);
        match tok.kind {
            TokenKind::Keyword if matches!(tok.text, "True" | "False" | "None") => Role::Operand,
            // A keyword naming a method, as in `def in(self, item)`, is its name.
            TokenKind::Keyword
                if self.in_def_name
                    && at
                        .checked_sub(1)
                        .and_then(|before| self.tok(before))
                        .is_some_and(|before| before.text == "def") =>
            {
                Role::Operand
            }
            // A keyword after a `.` is a name there, as in `u8.from(x)`.
            TokenKind::Keyword
                if at
                    .checked_sub(1)
                    .and_then(|before| self.tok(before))
                    .is_some_and(|before| before.text == ".") =>
            {
                Role::Operand
            }
            TokenKind::Keyword => Role::Keyword,
            TokenKind::Name if self.soft_keyword(at, tok.text, after_operand, block) => Role::Keyword,
            TokenKind::Punct => self.punct_role(at, tok.text, prev),
            // Names, numbers and strings; layout tokens never reach a line.
            _ => Role::Operand,
        }
    }

    /// Whether a name is acting as a soft keyword: `case` in a match, `where` after a
    /// field's type, `match` starting a match, `lend` starting a line, or `fails` after a value.
    fn soft_keyword(&self, at: usize, word: &str, after_operand: bool, block: BlockKind) -> bool {
        match word {
            "case" => at == 0 && block == BlockKind::MatchBody,
            // After a value, `fails` says what an assert's call fails with, or a function's type
            // what it fails with, so a variant after it, `fails .Missing(...)`, is no field of it.
            "fails" => after_operand,
            "where" => after_operand && self.stack.is_empty() && block == BlockKind::TypeBody,
            // As the parser has it: a match starts only where a whole expression does, so after an
            // operator, as in `a == match[i]`, it's a name.
            "match" => {
                let next = self.tok(at + 1).map_or("", |next| next.text);
                let before = at.checked_sub(1).and_then(|before| self.tok(before));
                let after_operator = before.is_some_and(|before| match before.kind {
                    TokenKind::Punct => OPERATORS.contains(&before.text),
                    TokenKind::Keyword => matches!(before.text, "and" | "or" | "not" | "in" | "is"),
                    _ => false,
                });
                !after_operand && !after_operator && !matches!(next, "" | "=" | "(" | "." | "," | ")" | ":")
            }
            "lock" => holder_brackets(self.toks).is_some_and(|(open, _)| open == at + 1),
            "lend" => at == 0 && is_lend(self.toks),
            _ => false,
        }
    }

    fn punct_role(&mut self, at: usize, text: &str, prev: Option<Role>) -> Role {
        let after_operand = prev.is_some_and(ends_operand);
        match text {
            "(" | "[" | "{" => {
                let bracket = self.bracket(at, text, after_operand);
                self.stack.push(bracket);
                if let Some(slot) = self.spacing.brackets.get_mut(at) {
                    *slot = Some(bracket);
                }
                Role::Open
            }
            ")" | "]" | "}" => {
                self.stack.pop();
                Role::Close
            }
            "," => Role::Comma,
            ":" if self.stack.last() == Some(&Bracket::Index) => Role::SliceColon,
            ":" => Role::Colon,
            "." if after_operand => Role::Attr,
            "." => Role::VariantDot,
            "?" => Role::Postfix,
            // `*` with nothing before it is a pattern's, as in `case [first, *rest]:`.
            "-" | "~" | "*" if !after_operand => Role::UnaryMinus,
            // An annotation's name follows its `@` straight away, like `@skip`.
            "@" => Role::UnaryMinus,
            "=" if self.is_kwarg(at) => Role::KwargEq,
            _ => Role::Operator,
        }
    }

    fn bracket(&self, at: usize, text: &str, after_operand: bool) -> Bracket {
        let top = self.stack.is_empty();
        match text {
            "(" if top && self.in_def_name => Bracket::Params,
            "(" if top && at == 1 && self.block == BlockKind::TypeBody => Bracket::Params,
            "(" if after_operand => Bracket::Call,
            "(" if self.closes_before_arrow(at) => Bracket::LambdaParams,
            "(" => Bracket::Paren,
            "[" if top && (self.in_def_name || self.declares_type) => Bracket::Generics,
            "[" if after_operand => Bracket::Index,
            _ => Bracket::Literal,
        }
    }

    /// Whether the `(` at `at` holds an arrow function's parameters: `=>` straight after the `)`
    /// that closes it. Not after the first `)`: in `(() => 1,)`, that closes the arrow function's
    /// own `()`, and the outer `(` is a tuple's.
    fn closes_before_arrow(&self, at: usize) -> bool {
        let mut depth = 0_usize;
        let close = self.toks.iter().skip(at).position(|tok| {
            if tok.kind != TokenKind::Punct {
                return false;
            }
            match tok.text {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                _ => return false,
            }
            depth == 0
        });
        close.is_some_and(|length| self.tok(at + length + 1).is_some_and(|next| next.text == "=>"))
    }

    /// Whether `=` at `at` names a call argument, as in `Vec3(x=1.0)`.
    fn is_kwarg(&self, at: usize) -> bool {
        let in_call = self.stack.last() == Some(&Bracket::Call);
        let name_before = at.checked_sub(1).and_then(|before| self.tok(before));
        let opener = at.checked_sub(2).and_then(|before| self.tok(before));
        in_call
            && name_before.is_some_and(|tok| tok.kind == TokenKind::Name)
            && opener.is_some_and(|tok| matches!(tok.text, "(" | ","))
    }
}

fn space_between(prev: Role, next: Role) -> bool {
    if matches!(next, Role::Comma | Role::Colon | Role::SliceColon | Role::Close | Role::Postfix | Role::Attr)
    {
        return false;
    }
    if matches!(prev, Role::Open | Role::Attr | Role::VariantDot | Role::UnaryMinus | Role::SliceColon) {
        return false;
    }
    if prev == Role::KwargEq || next == Role::KwargEq {
        return false;
    }
    !(next == Role::Open && ends_operand(prev))
}

/// Whether a token can end a value, so that `(` after it is a call and `-` is subtraction.
/// The operators an operand follows, binary or unary, after which `match` is a name.
const OPERATORS: [&str; 19] =
    ["==", "!=", "<", "<=", ">", ">=", "|", "^", "&", "<<", ">>", "+", "-", "*", "/", "//", "%", "**", "~"];

fn ends_operand(role: Role) -> bool {
    matches!(role, Role::Operand | Role::Close | Role::Postfix)
}

/// How many brackets are open at each token, its own included.
pub(crate) fn depths(toks: &[Tok<'_>]) -> Vec<usize> {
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

/// Where a line's `with` is, or its `lock`, which can be what a name is given, as in
/// `seen = lock tally as current:`. Whether a `lock` is a name instead is for what follows it to say.
pub(crate) fn holder(toks: &[Tok<'_>]) -> Option<usize> {
    let first = toks.first()?;
    let is_lock = |tok: &Tok<'_>| tok.kind == TokenKind::Name && tok.text == "lock";
    if is_lock(first) || first.kind == TokenKind::Keyword && first.text == "with" {
        return Some(0);
    }
    let given = toks.iter().position(|tok| tok.kind == TokenKind::Punct && tok.text == "=")? + 1;
    toks.get(given).is_some_and(is_lock).then_some(given)
}

/// Whether a line is a `lend`, rather than about something named that: a value starts after it.
pub(crate) fn is_lend(toks: &[Tok<'_>]) -> bool {
    let word = toks.first().is_some_and(|tok| tok.kind == TokenKind::Name && tok.text == "lend");
    word && toks.get(1).is_some_and(|next| match next.kind {
        TokenKind::Punct => matches!(next.text, "(" | "[" | "{" | "." | "-"),
        TokenKind::Keyword => matches!(next.text, "True" | "False" | "None" | "not"),
        _ => true,
    })
}

/// Where the values start that a line's `return` gives, or that several names are given, one each, as
/// in `front, back = back, front`: right after the `return` or the `=`.
pub(crate) fn several_values(toks: &[Tok<'_>]) -> Option<usize> {
    let levels = depths(toks);
    let is_punct = |at: usize, text: &str| {
        toks.get(at).is_some_and(|tok| tok.kind == TokenKind::Punct && tok.text == text)
    };
    let at_top = || levels.iter().enumerate().filter(|(_, depth)| **depth == 0).map(|(at, _)| at);
    let returns = at_top().find(|&at| {
        toks.get(at).is_some_and(|tok| tok.kind == TokenKind::Keyword && tok.text == "return")
            && (at == 0 || is_punct(at - 1, ":"))
    });
    let given = || {
        let at = at_top().find(|&at| is_punct(at, "="))?;
        let several =
            names_brackets(toks).is_some() || at_top().any(|comma| comma < at && is_punct(comma, ","));
        several.then_some(at)
    };
    Some(returns.or_else(given)? + 1)
}

/// Where the brackets open and close that hold the names in `(front, back) = ends`.
pub(crate) fn names_brackets(toks: &[Tok<'_>]) -> Option<(usize, usize)> {
    let is_punct = |at: usize, text: &str| {
        toks.get(at).is_some_and(|tok| tok.kind == TokenKind::Punct && tok.text == text)
    };
    let close = depths(toks).iter().position(|depth| *depth == 0)?;
    let several = (1..close).any(|at| is_punct(at, ",") && at + 1 < close);
    (is_punct(0, "(") && is_punct(close + 1, "=") && several).then_some((0, close))
}

/// Where the brackets open and close that hold all the values of a `return`, or that several names
/// are given, which it reads as well without: none of them is a choice, a fallback, a function or a
/// comprehension, whose end the brackets help show.
pub(crate) fn values_brackets(toks: &[Tok<'_>]) -> Option<(usize, usize)> {
    let open = several_values(toks)?;
    let levels = depths(toks);
    let close = levels.iter().skip(open).position(|depth| *depth == 0)? + open;
    let first = toks.get(open)?;
    if first.kind != TokenKind::Punct || first.text != "(" || close + 1 != toks.len() {
        return None;
    }
    let inside = || {
        (open + 1..close).filter(|&at| levels.get(at) == Some(&1)).filter_map(|at| Some((at, toks.get(at)?)))
    };
    let several = inside().any(|(at, tok)| tok.kind == TokenKind::Punct && tok.text == "," && at + 1 < close);
    let unclear = inside().any(|(_, tok)| match tok.kind {
        TokenKind::Keyword => matches!(tok.text, "if" | "else" | "for" | "match"),
        TokenKind::Punct => tok.text == "=>",
        _ => false,
    });
    (several && !unclear).then_some((open, close))
}

/// Where the brackets open and close that hold all of a `with`'s or a `lock`'s values, as in
/// `with (a as x, b as y):`. None for one value in brackets, or a tuple of one.
pub(crate) fn holder_brackets(toks: &[Tok<'_>]) -> Option<(usize, usize)> {
    let is_punct = |at: usize, text: &str| {
        toks.get(at).is_some_and(|tok| tok.kind == TokenKind::Punct && tok.text == text)
    };
    let word = holder(toks)?;
    let open = word + 1;
    if !is_punct(open, "(") {
        return None;
    }
    let is_lock = toks.get(word).is_some_and(|tok| tok.text == "lock");
    let levels = depths(toks);
    let close = levels.iter().skip(open).position(|depth| *depth == 0)? + open;
    let several = (open + 1..close).filter(|&at| levels.get(at) == Some(&1)).any(|at| {
        toks.get(at).is_some_and(|tok| tok.kind == TokenKind::Keyword && tok.text == "as")
            || is_lock && toks.get(at).is_some_and(|tok| tok.text == "ref")
            || is_punct(at, ",") && (is_lock || at + 1 < close)
    });
    (several && is_punct(close + 1, ":")).then_some((open, close))
}
