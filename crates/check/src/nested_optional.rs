//! An optional of an optional, `T??`, written by hand: a compile error that shows an enum. It
//! holds two kinds of nothing, `None` and an optional holding `None`, told apart only by how many
//! `?` a reader counts. One that forms through generics, like `pop()` on a `list[int?]` or a
//! channel's `receive()` of an `int?`, stays: nothing writes it, and it's what keeps "nothing
//! there" apart from "a `None` there". An alias the program declares to an optional, written with
//! a `?` after it, is one written by hand too.

use std::collections::BTreeSet;

use fennec_syntax::{Diagnostic, ExprKind, FnDef, Item, Module, OPTIONAL, Span, Stmt, StmtKind, TypeExpr};

/// Each `T??` the program writes, wherever a type is written: a parameter's, a return's, a
/// field's, a case's, an alias's, a constant's and a local's, in nested functions too.
pub(crate) fn refused(module: &Module) -> Vec<Diagnostic> {
    let aliases = optional_aliases(&module.items);
    let mut found = BTreeSet::new();
    let mut each = |ty: &TypeExpr| written(ty, &aliases, &mut found);
    for item in &module.items {
        match item {
            Item::Function(def) => function(def, &mut each),
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => {
                let fields = def.fields.iter().chain(def.cases.iter().flat_map(|case| &case.fields));
                fields.filter_map(|field| field.ty.as_ref()).for_each(&mut each);
                def.methods.iter().for_each(|method| function(method, &mut each));
            }
            Item::Interface(interface) => interface.methods.iter().for_each(|def| function(def, &mut each)),
            Item::Extend(extension) => extension.methods.iter().for_each(|def| function(def, &mut each)),
            Item::TypeAlias { ty, .. } | Item::Const { ty: Some(ty), .. } => each(ty),
            Item::Test(test) => {
                test.capabilities
                    .iter()
                    .chain(&test.inputs)
                    .filter_map(|param| param.ty.as_ref())
                    .for_each(&mut each);
                stmts(&test.body, &mut each);
            }
            Item::Const { ty: None, .. } | Item::Import(_) | Item::Stmt(_) => {}
        }
    }
    found
        .into_iter()
        .map(|((start, end), shown)| (Span { start, end }, shown))
        .filter(|(span, _)| !span.in_prelude())
        .map(|(span, shown)| refusal(span, &shown))
        .collect()
}

/// The aliases among `items` that stand for an optional, through other aliases too: `Seen` after
/// `type Seen = int?`.
fn optional_aliases(items: &[Item]) -> BTreeSet<String> {
    let declared: Vec<(&str, &TypeExpr)> = items
        .iter()
        .filter_map(|item| match item {
            Item::TypeAlias { name, ty, .. } => Some((name.as_str(), ty)),
            _ => None,
        })
        .collect();
    let mut optional: BTreeSet<String> = BTreeSet::new();
    loop {
        let more: Vec<&str> = declared
            .iter()
            .filter(|(name, ty)| !optional.contains(*name) && is_optional(ty, &optional))
            .map(|(name, _)| *name)
            .collect();
        if more.is_empty() {
            return optional;
        }
        optional.extend(more.into_iter().map(str::to_owned));
    }
}

/// Each type a function writes: its parameters', its return's, what it fails with, and each its
/// body's locals and nested functions write.
fn function(def: &FnDef, each: &mut impl FnMut(&TypeExpr)) {
    def.params.iter().filter_map(|param| param.ty.as_ref()).for_each(&mut *each);
    def.ret.iter().chain(def.fails.iter()).for_each(&mut *each);
    stmts(&def.body, each);
}

/// Each type some statements write, in nested blocks, `match` cases and nested functions too.
fn stmts(body: &[Stmt], each: &mut impl FnMut(&TypeExpr)) {
    for stmt in body {
        match &stmt.kind {
            StmtKind::Assign { ty: Some(ty), .. } => each(ty),
            StmtKind::If { branches, otherwise } => {
                for (_, body) in branches {
                    stmts(body, each);
                }
                stmts(otherwise.as_deref().unwrap_or_default(), each);
            }
            StmtKind::With { body, .. }
            | StmtKind::While { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::Lend { otherwise: body, .. } => stmts(body, each),
            StmtKind::OnFailure { cleanup, body, .. } => {
                stmts(cleanup, each);
                stmts(body, each);
            }
            StmtKind::Def(def) => function(def, each),
            _ => {}
        }
    }
    let mut arms = Vec::new();
    fennec_syntax::read::in_stmts(body, &mut |value| {
        if let ExprKind::Match { arms: found, .. } = &value.kind {
            arms.extend(found.iter().map(|arm| &arm.body));
        }
    });
    for arm in arms {
        stmts(arm, each);
    }
}

/// Whether a written type is an optional: `int?`, `int??`, or an alias of one.
fn is_optional(ty: &TypeExpr, aliases: &BTreeSet<String>) -> bool {
    ty.optional || ty.name == OPTIONAL || (ty.args.is_empty() && aliases.contains(&ty.name))
}

/// Where `ty`, and each type written inside it, is an optional of an optional, with how it's
/// written: `int??`, or `Seen?` for an alias of an optional. `int???` is found once.
fn written(ty: &TypeExpr, aliases: &BTreeSet<String>, found: &mut BTreeSet<((u32, u32), String)>) {
    let optional_alias = ty.optional && ty.args.is_empty() && aliases.contains(&ty.name);
    let mut held = ty;
    if ty.name == OPTIONAL || optional_alias {
        found.insert(((ty.span.start, ty.span.end), shown(ty)));
        while held.name == OPTIONAL {
            let Some(inner) = held.args.first() else { return };
            held = inner;
        }
    }
    for arg in &held.args {
        written(arg, aliases, found);
    }
}

/// A written type as it's written, near enough to name it: `int??`, `list[int??]`, `Seen?`.
fn shown(ty: &TypeExpr) -> String {
    if ty.name == OPTIONAL {
        return ty.args.first().map_or_else(|| "?".to_owned(), |inner| format!("{}?", shown(inner)));
    }
    let args: Vec<String> = ty.args.iter().map(shown).collect();
    let base = if args.is_empty() { ty.name.clone() } else { format!("{}[{}]", ty.name, args.join(", ")) };
    if ty.optional { format!("{base}?") } else { base }
}

fn refusal(at: Span, shown: &str) -> Diagnostic {
    Diagnostic::new(
        format!(
            "`{shown}` is an optional of an optional, which can't be written: its two kinds of nothing would be told apart only by how many `?` there are"
        ),
        at,
    )
    .with_help(
        "write an enum that names each kind of nothing, like `enum Reading:` with the cases `Unread`, \
         `Blank` and `Read(value: int)`, in place of an `int??` whose outer `None` is unread and inner \
         `None` blank",
    )
}
