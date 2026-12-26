//! The syntax tree the parser produces.

use crate::span::Span;

/// A parsed `.fen` file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Module {
    pub items: Vec<Item>,
    /// Standard library functions as this program runs them, by the key the checker gives each,
    /// like `concurrent.told` or `Pool.borrowed`: rewritten as a program's own code is, as by a
    /// `with` source or `launch` written in where it's used. They stand in for the library's.
    pub std_rewritten: Vec<(String, FnDef)>,
    /// What `kit.lock` says each kit the program depends on holds, which checking it holds the
    /// program to.
    pub holds: Holds,
    /// Each file the program is made of, its own and its kits', by the span its text covers, in
    /// order. What a file imports is its own. None for a module parsed from one text.
    pub files: Vec<Span>,
    /// Where each copy of the program's text written in more than once was moved to, as a source's
    /// body is at each `with`, in order of where it was moved. Whatever says where something in a
    /// copy is says where its text is (`Span::copied_from`).
    pub copied: Vec<crate::Copied>,
    /// Where each copy of the standard library's text a `with` writes in went, with the call it's
    /// written in for, in order of where it went (`Span::called_at`).
    pub std_calls: Vec<crate::SourceCopy>,
    /// Where each copy of the text of a `with` source the program writes went, with the call it's
    /// written in for, in order of where it went. A failure leaving a copy passes up through its
    /// call, as it would out of the source's own function.
    pub own_calls: Vec<crate::SourceCopy>,
}

/// The capabilities a dependency can be handed, by their type in code: the program's ways to reach
/// outside it, and `File`, `Server`, `Connection`, `UdpSocket` and `Database`, which reach a file,
/// the network or storage through what they have open. A `Secret` isn't one: it carries no
/// authority.
pub const HOLDABLE: [&str; 16] = [
    "Stdout",
    "Stderr",
    "Stdin",
    "Args",
    "Env",
    "Fs",
    "File",
    "Net",
    "Server",
    "Connection",
    "UdpSocket",
    "Database",
    "Clock",
    "Entropy",
    "Process",
    "Signals",
];

/// What each kit a program depends on is accepted as holding: the `holds` lines of `kit.lock`,
/// which only `fennec update` writes. The compiler works out what each kit is handed, and a check
/// stops where a kit would hold more than these say.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Holds {
    /// Each kit, by the name it's imported as, with the capabilities it's accepted as holding. A kit
    /// not here holds nothing, so a module made without `kit.lock` holds every kit to nothing.
    pub accepted: Vec<(String, Vec<String>)>,
    /// Set when what each kit holds is only worked out, not held to anything: how `fennec update`
    /// checks a program to find what to write.
    pub only_worked_out: bool,
    /// The kits whose `holds` line in `kit.lock` was accepted for another source than the one they
    /// come from now, so they hold nothing until it's accepted again.
    pub moved: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Function(FnDef),
    Struct(TypeDef),
    Enum(TypeDef),
    Error(TypeDef),
    Interface(Interface),
    /// `extend Parser:`: methods for a type declared elsewhere in the kit.
    Extend(Extension),
    TypeAlias {
        name: String,
        ty: TypeExpr,
        span: Span,
    },
    /// `NAME = value` at the top level of a file: a name that never changes, with its value
    /// computed before the program runs. `NAME: type = value` writes its type.
    Const {
        name: String,
        ty: Option<TypeExpr>,
        value: Expr,
        span: Span,
    },
    Import(Import),
    Test(TestDef),
    /// A statement at the top level, while parsing: only a constant is allowed to stay.
    Stmt(Stmt),
}

#[derive(Clone, Debug, PartialEq)]
pub struct FnDef {
    pub name: String,
    /// Type parameters, like `T` in `def first[T](items: list[T]) -> T`.
    pub generics: Vec<Generic>,
    pub params: Vec<Param>,
    pub ret: Option<TypeExpr>,
    /// Where `->` is, when the return type is written, so a fix can remove it. With a `fails` and
    /// no return type, the empty place before `fails`, where a fix can put one.
    pub arrow: Option<Span>,
    /// The error it says it can fail with: `LoadError` in `-> float fails LoadError`.
    pub fails: Option<TypeExpr>,
    /// Empty only for a `def` written without one, which std's `@intrinsic` functions are.
    pub body: Vec<Stmt>,
    /// What's written above it, like `@intrinsic`.
    pub annotations: Vec<Annotation>,
    pub span: Span,
}

impl FnDef {
    /// Whether this is a method that takes `self`, rather than a named constructor.
    pub fn takes_self(&self) -> bool {
        self.params.first().is_some_and(|param| param.is_self)
    }
}

/// A type parameter, with the interfaces its types have to fit: `T`, `T: Shape` or
/// `T: Ordered & Hashable`.
#[derive(Clone, Debug, PartialEq)]
pub struct Generic {
    pub name: String,
    pub bounds: Vec<TypeExpr>,
    pub span: Span,
}

impl Generic {
    /// Whether the checker made this for a parameter typed by an interface, rather than the
    /// program writing it.
    pub fn is_hidden(&self) -> bool {
        self.name.contains(crate::visit::HIDDEN) && !self.name.ends_with(crate::rename::PARAM_APART)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub name: String,
    /// Missing only for `self`.
    pub ty: Option<TypeExpr>,
    pub is_mut: bool,
    pub is_self: bool,
    /// The plain value it has when a call leaves it out, which is passed by name if at all.
    pub default: Option<Expr>,
    pub span: Span,
}

/// A written type, like `int`, `list[str]`, `(int, int)` or `Enemy?`. A function type,
/// `(int, str) -> bool`, is named `->`, with its parameters' types and then its return type.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeExpr {
    pub name: String,
    pub args: Vec<TypeExpr>,
    pub optional: bool,
    pub span: Span,
}

/// A struct, an error, or an enum. Enums have cases; structs and errors have fields.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeDef {
    pub name: String,
    /// Type parameters, like `T` in `struct Deque[T]:`.
    pub generics: Vec<Generic>,
    pub fields: Vec<Field>,
    pub cases: Vec<Case>,
    pub methods: Vec<FnDef>,
    /// Whether it's a `shared` type: a counted handle to one cell, whose methods lock it.
    pub shared: bool,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: String,
    pub ty: Option<TypeExpr>,
    pub default: Option<Expr>,
    /// The `where` rule a value of this field must follow.
    pub rule: Option<Expr>,
    /// What's written above it, like `@skip`: data for code that reads the type, never a
    /// change to the field.
    pub annotations: Vec<Annotation>,
    pub span: Span,
}

impl Field {
    /// Whether the field is left out when a value is saved, and given its default when one is
    /// loaded: one with `@skip`, and a `_` one, private to its type's file, which what the
    /// language writes for a type reads and sets no more than code in another file may. Saving
    /// it would show it, and loading it would let any text set it.
    pub fn is_skipped(&self) -> bool {
        self.name.starts_with('_') || self.annotations.iter().any(|annotation| annotation.name == "skip")
    }

    /// Whether `@handle` marks the field as holding what the runtime keeps for this run, as a
    /// file's or a channel's, which nothing saves or loads.
    pub fn is_handle(&self) -> bool {
        self.annotations.iter().any(|annotation| annotation.name == "handle")
    }

    /// The name `@serialize(name=...)` gives the field when a value is saved, if it has one.
    pub fn saved_name(&self) -> Option<&str> {
        let args = self.annotations.iter().filter(|annotation| annotation.name == "serialize");
        args.flat_map(|annotation| &annotation.args).find(|arg| arg.name.as_deref() == Some("name")).and_then(
            |arg| match &arg.value.kind {
                ExprKind::Str(text) => Some(text.as_str()),
                _ => None,
            },
        )
    }
}

/// `@name` or `@name(args)` above a field: data the field carries, read at compile time.
/// A name after a `with`'s `as`.
#[derive(Clone, Debug, PartialEq)]
pub struct WithName {
    pub name: String,
    pub is_mut: bool,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Annotation {
    pub name: String,
    pub args: Vec<Arg>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Case {
    pub name: String,
    pub fields: Vec<Field>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Interface {
    pub name: String,
    pub methods: Vec<FnDef>,
    pub span: Span,
}

/// Methods added to a type outside its declaration. `span` covers `extend Name[T]`.
#[derive(Clone, Debug, PartialEq)]
pub struct Extension {
    pub name: String,
    /// A generic type's parameters, like `T` in `extend list[T: Eq]:`. A bound makes the
    /// methods conditional: they exist only where the type's arguments fit it.
    pub generics: Vec<Generic>,
    pub methods: Vec<FnDef>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Import {
    pub module: Vec<String>,
    pub names: Vec<String>,
    /// The name each of `names` is bound under, when `as` renames it: `loads` in
    /// `from std.json import loads as json_loads` has `json_loads`. One per name.
    pub aliases: Vec<Option<String>>,
    /// The name a whole module is bound under, from `import game.physics as physics`.
    pub alias: Option<String>,
    pub span: Span,
}

impl Import {
    /// Each imported name, with the name it's bound under.
    pub fn bound(&self) -> impl Iterator<Item = (&str, &str)> {
        self.names.iter().enumerate().map(|(at, name)| {
            let alias = self.aliases.get(at).and_then(Option::as_deref);
            (name.as_str(), alias.unwrap_or(name))
        })
    }
}

/// `test "name":`, a test that names its capabilities `test "name"(fs: Fs):`, or a property
/// test `test "name" for items: list[int]:`.
#[derive(Clone, Debug, PartialEq)]
pub struct TestDef {
    pub name: String,
    pub capabilities: Vec<Param>,
    pub inputs: Vec<Param>,
    pub body: Vec<Stmt>,
    /// Whether it's a `bench` block, which is checked like a test and runs only for
    /// `fennec bench`.
    pub bench: bool,
    pub span: Span,
    /// What it fails with, worked out from its body. Only the compiler writes it: lowering does for
    /// a test that holds a source's failure, so the source's cleanup runs once, after what's inside
    /// the block is left, as in a function (#2040). A parse never gives one.
    pub fails: Option<TypeExpr>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StmtKind {
    Expr(Expr),
    /// `name = value`, `mut name = value`, `a, b = pair`, `target op= value`, and
    /// `name: type = value`, which declares a name with its type written.
    Assign {
        target: Expr,
        op: Option<BinOp>,
        value: Expr,
        declare_mut: bool,
        ty: Option<TypeExpr>,
    },
    If {
        branches: Vec<(Expr, Vec<Stmt>)>,
        otherwise: Option<Vec<Stmt>>,
    },
    While {
        cond: Expr,
        body: Vec<Stmt>,
    },
    For {
        names: Vec<String>,
        is_mut: bool,
        iter: Expr,
        body: Vec<Stmt>,
    },
    Return(Option<Expr>),
    Fail(Expr),
    Yield(Expr),
    Assert(Expr),
    /// `with value as name:`, or `with a, b as mut x, mut y:`, whose `value` is the tuple of
    /// what it holds and which names each one.
    /// `with value as name:`, or, with `lock`, `lock value as ref name:`, which reaches a
    /// `shared` value: `name` is what it holds, for the block.
    With {
        value: Expr,
        names: Vec<WithName>,
        body: Vec<Stmt>,
        lock: bool,
    },
    Def(Box<FnDef>),
    /// Written in for a `with` block whose source has an `else:`. A `?` or `fail` in `body` runs
    /// that cleanup where it's written, but a failure can also leave from inside what the block
    /// calls: from a generator it reads, or a `parallel` loop's round. Those run `cleanup`
    /// first, with the failure in `name`, and `cleanup` ends by failing with it.
    OnFailure {
        name: String,
        cleanup: Vec<Stmt>,
        body: Vec<Stmt>,
    },
    /// `lend value`, in a function that gives back `with T`: the caller's `with` block runs
    /// here, with `value` lent to it. `otherwise` is the `except:` block, which runs when the
    /// caller's block fails, empty when there's none. `except` says it was written so, rather
    /// than with the `else:` of before 2026-11-11, which is refused.
    Lend {
        value: Expr,
        otherwise: Vec<Stmt>,
        except: bool,
    },
    Break,
    Continue,
    Pass,
}

/// The type `ref name = place` is written in with: `name: ref = place`.
pub const REF: &str = "ref";

/// The type an optional of an optional is written as, around the optional it holds: `int??` is
/// this around `int?`.
pub const OPTIONAL: &str = "?";

impl StmtKind {
    /// `ref name = place`: the name, and the place it stands for.
    pub fn local_ref(&self) -> Option<(&str, &Expr)> {
        let Self::Assign { target, op: None, value, ty: Some(written), .. } = self else { return None };
        let ExprKind::Name(name) = &target.kind else { return None };
        (written.name == REF && written.args.is_empty()).then_some((name.as_str(), value))
    }
}

/// A file's bytes, shared since a file can be big and a syntax tree is copied. Written for
/// debugging, it's a hash and not every byte: hashing a tree that way still sees any change.
#[derive(Clone, PartialEq, Eq)]
pub struct Blob(pub std::sync::Arc<[u8]>);

impl Blob {
    pub fn hash(&self) -> fennec_blake3::Hash {
        fennec_blake3::hash(&self.0)
    }
}

impl From<Vec<u8>> for Blob {
    fn from(data: Vec<u8>) -> Self {
        Blob(data.into())
    }
}

impl std::fmt::Debug for Blob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Blob({}, {})", self.0.len(), self.hash())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ExprKind {
    Int(i64),
    Float(f64),
    /// A duration literal, like `30s`, in nanoseconds: a `Duration` from `std.time`.
    Duration(i64),
    /// A file's bytes, read when the program was loaded: what `embed_file("path")` becomes.
    Bytes(Blob),
    /// What `embed_folder("path")` becomes: each file under the folder, by its path from it
    /// written with `/`, in sorted order, with its bytes.
    Folder(Vec<(String, Blob)>),
    Str(String),
    FStr(Vec<FStrPart>),
    Bool(bool),
    None,
    Name(String),
    /// `.Circle`: an enum case of whatever enum has a case with this name.
    Variant(String),
    List(Vec<Expr>),
    Tuple(Vec<Expr>),
    Dict(Vec<(Expr, Expr)>),
    Set(Vec<Expr>),
    /// `[elem for a, b in iter if cond]`, generator expressions, and set and dict comprehensions.
    Comprehension {
        kind: CompKind,
        elem: Box<Expr>,
        value: Option<Box<Expr>>,
        names: Vec<String>,
        iter: Box<Expr>,
        cond: Option<Box<Expr>>,
    },
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    Binary {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    /// `then if cond else otherwise`.
    Cond {
        then: Box<Expr>,
        cond: Box<Expr>,
        otherwise: Box<Expr>,
    },
    /// `value else default`: the value, or the default if it's None or an error. A default that
    /// leaves, like `else continue`, is a `match` with one case: see [`Expr::leaves`].
    /// `value except why:` is the same, handling only a failure: `except` says which was written.
    Else {
        value: Box<Expr>,
        default: Box<Expr>,
        except: bool,
    },
    /// `value?`, passing an error or None up; `value? from Context(...)` wraps the error.
    Try {
        value: Box<Expr>,
        context: Option<Box<Expr>>,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<Arg>,
    },
    Attr {
        object: Box<Expr>,
        name: String,
        optional: bool,
    },
    Index {
        object: Box<Expr>,
        index: Box<Expr>,
    },
    Slice {
        object: Box<Expr>,
        start: Option<Box<Expr>>,
        end: Option<Box<Expr>>,
    },
    /// `x => body` or `(a, b) => body`.
    Lambda {
        params: Vec<String>,
        body: Box<Expr>,
    },
    Match {
        subject: Box<Expr>,
        arms: Vec<MatchArm>,
    },
}

impl TypeExpr {
    /// The type as an expression spells it, where code names a type in brackets, as in
    /// `Sender[Order](_channel=c)`: the other way from [`Expr::as_type`], built straight from it,
    /// with every part at `span`. `None` for a type an expression can't spell, like a function
    /// type.
    #[must_use]
    pub fn as_expr(&self, span: Span) -> Option<Expr> {
        self.spelled(span, false)
    }

    /// A type written in code's brackets, as `() -> int` in `list[() -> int]()`, spelled as
    /// [`TypeExpr::as_expr`] spells one, a function type too: `->[int]`, its return type last,
    /// which [`Expr::as_type`] reads back.
    #[must_use]
    pub fn as_bracketed(&self, span: Span) -> Option<Expr> {
        self.spelled(span, true)
    }

    fn spelled(&self, span: Span, functions: bool) -> Option<Expr> {
        let at = |kind: ExprKind| Expr { kind, span };
        if self.optional {
            let inner = TypeExpr { optional: false, ..self.clone() };
            return Some(at(ExprKind::Try {
                value: Box::new(inner.spelled(span, functions)?),
                context: None,
            }));
        }
        let all = |items: &[TypeExpr]| {
            items.iter().map(|item| item.spelled(span, functions)).collect::<Option<Vec<_>>>()
        };
        Some(match self.name.as_str() {
            "shared" | "with" => return None,
            "->" | "fails" if !functions => return None,
            OPTIONAL => {
                let inner = self.args.first()?.spelled(span, functions)?;
                at(ExprKind::Try { value: Box::new(inner), context: None })
            }
            "|" => {
                let mut members = all(&self.args)?.into_iter();
                let first = members.next()?;
                members.fold(first, |lhs, rhs| {
                    at(ExprKind::Binary { op: BinOp::BitOr, lhs: Box::new(lhs), rhs: Box::new(rhs) })
                })
            }
            // A tuple type in brackets starts after the bracket's own start, so it's read as one
            // type, not as the brackets' several.
            "tuple" => {
                let later = Span { start: span.start + 1, end: span.end };
                let items = self
                    .args
                    .iter()
                    .map(|item| item.spelled(later, functions))
                    .collect::<Option<Vec<_>>>()?;
                Expr { kind: ExprKind::Tuple(items), span }
            }
            "None" if self.args.is_empty() => at(ExprKind::None),
            name if self.args.is_empty() => match name.parse::<i64>() {
                Ok(size) => at(ExprKind::Int(size)),
                Err(_) => at(ExprKind::Name(name.to_owned())),
            },
            name => {
                let object = Box::new(at(ExprKind::Name(name.to_owned())));
                let index = match all(&self.args)?.as_slice() {
                    [one] => one.clone(),
                    several => Expr { kind: ExprKind::Tuple(several.to_vec()), span },
                };
                at(ExprKind::Index { object, index: Box::new(index) })
            }
        })
    }
}

impl Expr {
    /// The middle of a chain of comparisons, `f()` in `0 < f() < 5`, when working it out runs code or
    /// may give something else a second time. A chain is read as `0 < f() and f() < 5`, whose two
    /// middles are the one written, at one place: it's worked out once, by the left side, and the right
    /// side compares what that gave.
    #[must_use]
    pub fn chained_middle(&self) -> Option<&Expr> {
        let ExprKind::Binary { op: BinOp::And, lhs, rhs } = &self.kind else { return None };
        // In `a < b < c < d` the left side is a chain too, and ends with the pair that shares `c`.
        let before = match &lhs.kind {
            ExprKind::Binary { op: BinOp::And, rhs: last, .. } => last,
            _ => lhs,
        };
        let ExprKind::Binary { rhs: middle, .. } = &before.kind else { return None };
        let ExprKind::Binary { lhs: again, .. } = &rhs.kind else { return None };
        (middle.span == again.span && !middle.is_steady() && middle == again).then_some(middle)
    }

    /// Whether working this out twice gives the same and runs nothing: names, fields, literals and
    /// sums of them.
    #[must_use]
    pub fn is_steady(&self) -> bool {
        match &self.kind {
            ExprKind::Name(_)
            | ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Duration(_)
            | ExprKind::Str(_)
            | ExprKind::Bool(_)
            | ExprKind::None
            | ExprKind::Variant(_) => true,
            ExprKind::Attr { object, .. } => object.is_steady(),
            ExprKind::Index { object, index } => object.is_steady() && index.is_steady(),
            ExprKind::Binary { lhs, rhs, .. } => lhs.is_steady() && rhs.is_steady(),
            ExprKind::Unary { expr, .. } => expr.is_steady(),
            _ => false,
        }
    }

    /// What `fail` raises with this, each judged on its own: itself, or each side of a condition,
    /// `New() if first else why`.
    #[must_use]
    pub fn raised_sides(&self) -> Vec<&Expr> {
        match &self.kind {
            ExprKind::Cond { then, otherwise, .. } => {
                let mut sides = then.raised_sides();
                sides.extend(otherwise.raised_sides());
                sides
            }
            _ => vec![self],
        }
    }

    /// Whether a failure `fail` raises with this was made already: read from a name holding one,
    /// or from a field or an item of one, or made from one by `with_note`, as `why.with_note(...)`
    /// is. Anything else is made here, as a call to a type, a case or any function or method is,
    /// and `New(...).with_note(...)`: a new failure, which carries the words of the one it's raised
    /// for inside `except` as a note. The compiler, the checker and the reference evaluator all ask
    /// this, of how it's written alone, so they agree.
    #[must_use]
    pub fn made_already(&self) -> bool {
        // A name written as a type's, as `Closed` is, is a type or a case, not a name holding one.
        let a_type = |name: &str| {
            name.chars().next().is_some_and(char::is_uppercase) && name.chars().any(char::is_lowercase)
        };
        match &self.kind {
            ExprKind::Name(name) => !a_type(name),
            ExprKind::Attr { object, .. } | ExprKind::Index { object, .. } => object.made_already(),
            ExprKind::Call { callee, .. } => matches!(&callee.kind,
                ExprKind::Attr { object, name, .. } if name == "with_note" && object.made_already()),
            _ => false,
        }
    }

    /// The name a failure made already is read from, as `why` is for `why.with_note(...)`.
    #[must_use]
    pub fn made_from(&self) -> Option<&str> {
        if !self.made_already() {
            return None;
        }
        match &self.kind {
            ExprKind::Name(name) => Some(name),
            ExprKind::Attr { object, .. } | ExprKind::Index { object, .. } => object.made_from(),
            ExprKind::Call { callee, .. } => match &callee.kind {
                ExprKind::Attr { object, .. } => object.made_from(),
                _ => None,
            },
            _ => None,
        }
    }

    /// The type an expression spells, as in `json.loads[list[int]]`: a name, a name with
    /// types in brackets, a tuple of types, or any of those with `?`. `None` for anything
    /// else.
    /// A type in brackets with others, or a number there: an array's size, `16` in
    /// `array[float, 16]`.
    fn as_type_or_size(&self) -> Option<TypeExpr> {
        match self.kind {
            ExprKind::Int(size) => {
                Some(TypeExpr { name: size.to_string(), args: Vec::new(), optional: false, span: self.span })
            }
            _ => self.as_type(),
        }
    }

    pub fn as_type(&self) -> Option<TypeExpr> {
        let plain = |name: &str, args: Vec<TypeExpr>| TypeExpr {
            name: name.to_owned(),
            args,
            optional: false,
            span: self.span,
        };
        match &self.kind {
            ExprKind::Name(name) => Some(plain(name, Vec::new())),
            ExprKind::None => Some(plain("None", Vec::new())),
            ExprKind::Index { object, index } => {
                let ExprKind::Name(name) = &object.kind else { return None };
                // `dict[str, int]` has two types; `list[(int, int)]` has one, a tuple, whose
                // span starts at its `(` rather than at its first item.
                let args = match &index.kind {
                    ExprKind::Tuple(items)
                        if items.first().is_some_and(|first| first.span.start == index.span.start) =>
                    {
                        items.iter().map(Expr::as_type_or_size).collect::<Option<Vec<_>>>()?
                    }
                    _ => vec![index.as_type()?],
                };
                Some(plain(name, args))
            }
            ExprKind::Tuple(items) => {
                Some(plain("tuple", items.iter().map(Expr::as_type).collect::<Option<_>>()?))
            }
            ExprKind::Try { value, context: None } => {
                let held = value.as_type()?;
                if held.optional || held.name == OPTIONAL {
                    // `int??`: an optional of the optional, kept apart from it.
                    let span = held.span;
                    return Some(TypeExpr {
                        name: OPTIONAL.to_owned(),
                        args: vec![held],
                        optional: false,
                        span,
                    });
                }
                Some(TypeExpr { optional: true, ..held })
            }
            // `launch_end[Closed | TimedOut]`: one written type named `|`, as in a signature.
            ExprKind::Binary { op: BinOp::BitOr, lhs, rhs } => {
                let mut members = match lhs.as_type()? {
                    left if left.name == "|" => left.args,
                    left => vec![left],
                };
                members.push(rhs.as_type()?);
                Some(plain("|", members))
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompKind {
    List,
    /// A generator expression passed straight to a call, like `sum(x for x in xs)`.
    Generator,
    Set,
    Dict,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MatchArm {
    pub pattern: Pattern,
    /// `if condition` after the pattern: the arm is taken only when it's true.
    pub guard: Option<Expr>,
    pub body: Vec<Stmt>,
    pub span: Span,
}

impl MatchArm {
    /// What an error about the case itself points at: the `case` up to its `:`, and not the body
    /// that may follow it on the line. The one case of an `except` starts at its `:`, with nothing
    /// before its body to point at, so there it's all of it.
    #[must_use]
    pub fn header(&self) -> Span {
        let body = self.body.first().map_or(self.span.end, |stmt| stmt.span.start);
        let end = body.saturating_sub(1);
        if end > self.span.start.saturating_add(1) { Span { end, ..self.span } } else { self.span }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Pattern {
    Wildcard,
    Bind(String),
    /// `ref clicks` in `case .Button(ref clicks):`: a name for the field itself, so the case's
    /// body changes it in what the `match` is over. Once checked, it's written in as a plain name
    /// whose value is put back where the case ends.
    RefBind(String),
    /// A `ref` part once the checker has written its case in: a name the case binds, which its
    /// body may change, and whose value is put back where the case ends. Only the checker makes
    /// one; nothing parses it.
    MutBind(String),
    Literal(Expr),
    /// `.Circle(radius)` (`dotted`), or `NotFound(path)`, `Ok(value)`, `Err(error)`. Written by
    /// name, as `IoError(reason=r)`, `fields` names each of `args`. The checker then puts them
    /// in the fields' order, with `_` for any it skips, so what runs a program can take `args`
    /// by position.
    Variant {
        name: String,
        dotted: bool,
        args: Vec<Pattern>,
        fields: Vec<String>,
    },
    Tuple(Vec<Pattern>),
    /// `["go", way]`: a list's items, each by its own pattern. `rest` is the place among them of the
    /// one written with a `*`, a name or `_`, which takes the items the others leave: `more` in
    /// `[first, *more]`, a list of its own. Without one, the list holds as many as there are patterns.
    List {
        items: Vec<Pattern>,
        rest: Option<usize>,
    },
    /// `.Int(_) | .Float(_)`: any of the alternatives, each binding the same names.
    Or(Vec<Pattern>),
}

impl Pattern {
    /// Whether the pattern has a `ref` in it anywhere.
    #[must_use]
    pub fn holds_ref(&self) -> bool {
        match self {
            Pattern::RefBind(_) => true,
            Pattern::Variant { args: patterns, .. }
            | Pattern::Tuple(patterns)
            | Pattern::List { items: patterns, .. }
            | Pattern::Or(patterns) => patterns.iter().any(Pattern::holds_ref),
            Pattern::Wildcard | Pattern::Bind(_) | Pattern::MutBind(_) | Pattern::Literal(_) => false,
        }
    }

    /// Adds the names it binds with `ref`, each standing for part of what's matched.
    pub fn ref_names(&self, found: &mut std::collections::HashSet<String>) {
        match self {
            Pattern::RefBind(name) => {
                found.insert(name.clone());
            }
            Pattern::Variant { args: patterns, .. }
            | Pattern::Tuple(patterns)
            | Pattern::List { items: patterns, .. }
            | Pattern::Or(patterns) => {
                for pattern in patterns {
                    pattern.ref_names(found);
                }
            }
            Pattern::Wildcard | Pattern::Bind(_) | Pattern::MutBind(_) | Pattern::Literal(_) => {}
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum FStrPart {
    Text(String),
    Expr { expr: Expr, spec: Option<String> },
}

/// A call argument: `value`, `name=value` or `mut name`.
#[derive(Clone, Debug, PartialEq)]
pub struct Arg {
    pub name: Option<String>,
    pub is_mut: bool,
    pub value: Expr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UnaryOp {
    Neg,
    Not,
    /// `~x`: every bit of an int flipped.
    BitNot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    FloorDiv,
    Mod,
    Pow,
    Eq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    And,
    Or,
    In,
    NotIn,
    Is,
    IsNot,
    BitAnd,
    BitOr,
    BitXor,
    /// `a << n`: bits shifted past the top are lost, and it can't overflow.
    ShiftLeft,
    /// `a >> n`: the sign is kept, so it rounds down.
    ShiftRight,
}

impl Expr {
    /// The expression as it's written, for a message saying what a `where` rule asks, as
    /// `port >= 1`. `None` for a form it doesn't write out, which a message leaves unsaid.
    #[must_use]
    pub fn shown(&self) -> Option<String> {
        let operand = |expr: &Expr| -> Option<String> {
            let text = expr.shown()?;
            Some(if matches!(expr.kind, ExprKind::Binary { .. } | ExprKind::Cond { .. }) {
                format!("({text})")
            } else {
                text
            })
        };
        Some(match &self.kind {
            ExprKind::Int(value) => value.to_string(),
            ExprKind::Float(value) => format!("{value:?}"),
            ExprKind::Str(text) => format!("{text:?}"),
            ExprKind::Bool(true) => "True".to_owned(),
            ExprKind::Bool(false) => "False".to_owned(),
            ExprKind::None => "None".to_owned(),
            ExprKind::Name(name) => name.clone(),
            ExprKind::Variant(name) => format!(".{name}"),
            ExprKind::List(items) => {
                format!("[{}]", items.iter().map(Expr::shown).collect::<Option<Vec<_>>>()?.join(", "))
            }
            ExprKind::Unary { op, expr } => {
                let inner = operand(expr)?;
                match op {
                    UnaryOp::Neg => format!("-{inner}"),
                    UnaryOp::Not => format!("not {inner}"),
                    UnaryOp::BitNot => format!("~{inner}"),
                }
            }
            ExprKind::Binary { op, lhs, rhs } => {
                // A side binding tighter than the operator, or as tight on the left, reads without
                // parentheses: `len(name) > 0 and len(name) <= 20`, `a - b - c`.
                let side = |expr: &Expr, left: bool| match &expr.kind {
                    ExprKind::Binary { op: inner, .. }
                        if inner.binding() > op.binding() || (left && inner.binding() == op.binding()) =>
                    {
                        expr.shown()
                    }
                    _ => operand(expr),
                };
                format!("{} {} {}", side(lhs, true)?, op.symbol(), side(rhs, false)?)
            }
            ExprKind::Attr { object, name, optional } => {
                format!("{}{}{name}", operand(object)?, if *optional { "?." } else { "." })
            }
            ExprKind::Index { object, index } => format!("{}[{}]", operand(object)?, index.shown()?),
            ExprKind::Call { callee, args } => {
                let mut shown = Vec::new();
                for arg in args {
                    let value = arg.value.shown()?;
                    shown.push(match &arg.name {
                        Some(name) => format!("{name}={value}"),
                        None if arg.is_mut => format!("ref {value}"),
                        None => value,
                    });
                }
                format!("{}({})", operand(callee)?, shown.join(", "))
            }
            _ => return None,
        })
    }

    /// Whether this is what `else continue`, `else return`, `else fail` or an `else:` block parse
    /// to: it never gives a value, because it always leaves.
    pub fn leaves(&self) -> bool {
        let ExprKind::Match { subject, arms } = &self.kind else { return false };
        let [MatchArm { pattern: Pattern::Wildcard | Pattern::Bind(_), guard: None, body, .. }] =
            arms.as_slice()
        else {
            return false;
        };
        let Some(Stmt { kind, .. }) = body.last() else { return false };
        matches!(subject.kind, ExprKind::Bool(false))
            && matches!(kind, StmtKind::Continue | StmtKind::Break | StmtKind::Return(_) | StmtKind::Fail(_))
    }

    /// The block an `else:` or `except name:` holds, with the name it gives the failure, when this
    /// is what one parsed to: one case, over a value nothing wrote. The block leaves, or its last
    /// line is the value. `else continue`, `else return` and `else fail` are blocks of one line.
    pub fn else_block(&self) -> Option<(Option<&str>, &[Stmt])> {
        let ExprKind::Match { subject, arms } = &self.kind else { return None };
        if !matches!(subject.kind, ExprKind::Bool(false)) || subject.span.start != subject.span.end {
            return None;
        }
        match arms.as_slice() {
            [MatchArm { pattern: Pattern::Bind(name), guard: None, body, .. }] => Some((Some(name), body)),
            [MatchArm { pattern: Pattern::Wildcard, guard: None, body, .. }] => Some((None, body)),
            _ => None,
        }
    }

    /// The two sides of `assert low < 2 and high < 10`, each asserted on its own, so a failure says
    /// which one didn't hold and what it compared. `1 < count < 5` is two as well, unless what's in
    /// its middle has to be worked out just once.
    #[must_use]
    pub fn both_asserted(&self) -> Option<(&Expr, &Expr)> {
        let ExprKind::Binary { op: BinOp::And, lhs, rhs } = &self.kind else { return None };
        self.chained_middle().is_none().then_some((lhs, rhs))
    }

    /// What `assert value fails Pattern` checks, when this is what one parsed to: a `match` with one
    /// case and nothing in it.
    pub fn asserted_failure(&self) -> Option<(&Expr, &Pattern)> {
        let ExprKind::Match { subject, arms } = &self.kind else { return None };
        match arms.as_slice() {
            [MatchArm { pattern, guard: None, body, .. }] if body.is_empty() => Some((subject, pattern)),
            _ => None,
        }
    }

    /// The name `except name:` gives the failure and the block it holds, when this is what one
    /// parsed to.
    pub fn failure_named(&self) -> Option<(&str, &[Stmt])> {
        match self.else_block()? {
            (Some(name), body) => Some((name, body)),
            (None, _) => None,
        }
    }

    /// Whether this is a plain value written out: a number, string, bool or `None`.
    pub fn is_plain_value(&self) -> bool {
        match &self.kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Duration(_)
            | ExprKind::Bytes(_)
            | ExprKind::Folder(_)
            | ExprKind::Str(_)
            | ExprKind::Bool(_)
            | ExprKind::None => true,
            ExprKind::Unary { op: UnaryOp::Neg, expr } => {
                matches!(expr.kind, ExprKind::Int(_) | ExprKind::Float(_))
            }
            // An enum case, like `Mode.fast`, or an empty collection.
            ExprKind::Attr { object, optional: false, .. } => matches!(object.kind, ExprKind::Name(_)),
            // A type made with its type arguments, like `Packed[int]()` or `Grid[Tile](width=8)`.
            ExprKind::Call { callee, args } => {
                matches!(&callee.kind, ExprKind::Index { object, .. } if matches!(object.kind, ExprKind::Name(_)))
                    && args.iter().all(|arg| !arg.is_mut && arg.value.is_plain_value())
            }
            ExprKind::List(items) => items.is_empty(),
            ExprKind::Dict(pairs) => pairs.is_empty(),
            _ => false,
        }
    }
}

impl BinOp {
    /// How tightly the operator binds, as the parser reads it: `or` loosest, `**` tightest.
    #[must_use]
    pub fn binding(self) -> u8 {
        match self {
            BinOp::Or => 1,
            BinOp::And => 2,
            BinOp::Eq
            | BinOp::NotEq
            | BinOp::Lt
            | BinOp::LtEq
            | BinOp::Gt
            | BinOp::GtEq
            | BinOp::In
            | BinOp::NotIn
            | BinOp::Is
            | BinOp::IsNot => 4,
            BinOp::BitOr => 5,
            BinOp::BitXor => 6,
            BinOp::BitAnd => 7,
            BinOp::ShiftLeft | BinOp::ShiftRight => 8,
            BinOp::Add | BinOp::Sub => 9,
            BinOp::Mul | BinOp::Div | BinOp::FloorDiv | BinOp::Mod => 10,
            BinOp::Pow => 12,
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::FloorDiv => "//",
            BinOp::Mod => "%",
            BinOp::Pow => "**",
            BinOp::Eq => "==",
            BinOp::NotEq => "!=",
            BinOp::Lt => "<",
            BinOp::LtEq => "<=",
            BinOp::Gt => ">",
            BinOp::GtEq => ">=",
            BinOp::And => "and",
            BinOp::Or => "or",
            BinOp::In => "in",
            BinOp::NotIn => "not in",
            BinOp::Is => "is",
            BinOp::IsNot => "is not",
            BinOp::BitAnd => "&",
            BinOp::BitOr => "|",
            BinOp::BitXor => "^",
            BinOp::ShiftLeft => "<<",
            BinOp::ShiftRight => ">>",
        }
    }

    /// The name of the method that defines this operator on your own types, like `def +`.
    pub fn method_name(self) -> Option<&'static str> {
        match self {
            BinOp::Add
            | BinOp::Sub
            | BinOp::Mul
            | BinOp::Div
            | BinOp::FloorDiv
            | BinOp::Mod
            | BinOp::Pow
            | BinOp::BitAnd
            | BinOp::BitOr
            | BinOp::BitXor
            | BinOp::ShiftLeft
            | BinOp::ShiftRight
            | BinOp::Lt
            | BinOp::Eq => Some(self.symbol()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Expr, Span, StmtKind, TypeExpr};
    use crate::Item;

    /// The value of `x = {text}`, an expression naming a type as code in brackets does.
    fn value(text: &str) -> Expr {
        let module = crate::parse(&format!("x = {text}\n")).unwrap();
        match module.items.into_iter().next() {
            Some(Item::Const { value, .. }) => value,
            Some(Item::Stmt(stmt)) => match stmt.kind {
                StmtKind::Assign { value, .. } => value,
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
    }

    /// A written type with its spans left out, to compare two that came from different places.
    fn shape(ty: &TypeExpr) -> String {
        let args: Vec<String> = ty.args.iter().map(shape).collect();
        format!("{}[{}]{}", ty.name, args.join(","), if ty.optional { "?" } else { "" })
    }

    /// A type as an expression reads back as the same type, every kind code names in brackets.
    #[test]
    fn a_type_as_an_expression_reads_back_as_itself() {
        for text in [
            "Order",
            "list[int]",
            "dict[str, list[(int, Order?)]]",
            "array[float, 16]",
            "Lost | Late",
            "Order?",
            "Order??",
            "list[int???]",
            "list[(int,)]",
            "Sender[dict[str, set[Delivery]]]",
            "None",
        ] {
            let written = value(text).as_type().unwrap();
            let back = written.as_expr(Span { start: 0, end: 0 }).unwrap().as_type().unwrap();
            assert_eq!(shape(&back), shape(&written), "{text}");
        }
    }

    /// A type in brackets in code takes `shared`, as one written on a name does: `list[shared Room]()`
    /// and `channel[shared Room](size=4)` name the type `rooms: list[shared Room]` does (fennec#2887).
    #[test]
    fn a_type_in_brackets_takes_shared_as_a_written_one_does() {
        for text in
            ["list[shared Room]", "dict[str, shared Room]", "list[shared Room?]", "list[shared list[int]]"]
        {
            let module = crate::parse(&format!("def f(x: {text}):\n    pass\n")).unwrap();
            let Some(Item::Function(def)) = module.items.first() else { panic!("{module:?}") };
            let on_a_name = def.params.first().and_then(|param| param.ty.as_ref()).map(shape);
            let in_code = value(&format!("{text}()"));
            let super::ExprKind::Call { callee, .. } = &in_code.kind else { panic!("{in_code:?}") };
            assert_eq!(callee.as_type().as_ref().map(shape), on_a_name, "{text}");
        }
    }

    /// A `where` rule is written back as it reads, for a failure saying what the rule asks
    /// (fennec#2917), and a form it doesn't write out gives nothing.
    #[test]
    fn a_rule_is_written_back_as_it_reads() {
        for text in [
            "port >= 1",
            "len(name) > 0 and len(name) <= 20",
            "not (low > high)",
            "-5 < level",
            "kind in [.Small, .Large]",
            "name.startswith(\"a\") or ratio == 0.5",
        ] {
            assert_eq!(value(text).shown().as_deref(), Some(text), "{text}");
        }
        assert_eq!(value("x if y else z").shown(), None);
    }

    /// A function type in a constructor's brackets reads as the same type written on a name
    /// (fennec#2971).
    #[test]
    fn a_type_in_brackets_takes_a_function_type_as_a_written_one_does() {
        for text in [
            "list[() -> int]",
            "dict[str, (int, str) -> bool]",
            "list[(str) -> int fails ParseError]",
            "list[(list[int]) -> (int) -> str?]",
            "list[((int, int)) -> int]",
        ] {
            let module = crate::parse(&format!("def f(x: {text}):\n    pass\n")).unwrap();
            let Some(Item::Function(def)) = module.items.first() else { panic!("{module:?}") };
            let on_a_name = def.params.first().and_then(|param| param.ty.as_ref()).map(shape);
            let in_code = value(&format!("{text}()"));
            let super::ExprKind::Call { callee, .. } = &in_code.kind else { panic!("{in_code:?}") };
            assert_eq!(callee.as_type().as_ref().map(shape), on_a_name, "{text}");
        }
        // A tuple in brackets is still a value.
        let tuple = value("pairs[(1, 2)]");
        let super::ExprKind::Index { index, .. } = &tuple.kind else { panic!("{tuple:?}") };
        assert!(matches!(index.kind, super::ExprKind::Tuple(_)), "{index:?}");
    }

    /// An optional of an optional is written as two `?`, each after the first an optional of what's
    /// before it, and written back as it was.
    #[test]
    fn an_optional_of_an_optional_is_read_and_written_back() {
        let module = crate::parse("def f(x: int??, y: (A | B)??) -> list[str???]:\n    pass\n").unwrap();
        let Some(Item::Function(def)) = module.items.first() else { panic!("{module:?}") };
        let written: Vec<String> =
            def.params.iter().filter_map(|param| param.ty.as_ref()).map(crate::written_type).collect();
        assert_eq!(written, ["int??", "(A | B)??"]);
        let returns = def.ret.as_ref().map(crate::written_type);
        assert_eq!(returns.as_deref(), Some("list[str???]"));
        let first = def.params.first().and_then(|param| param.ty.as_ref()).map(shape);
        assert_eq!(first.as_deref(), Some("?[int[]?]"));
    }
}
