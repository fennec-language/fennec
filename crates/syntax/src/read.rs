//! Walking every expression of a module to read it. `visit` has the walk that changes them; this
//! one is the same walk, for what only looks, so nothing has to copy a module first. A test holds
//! that both reach the same expressions in the same order.

use crate::ast::{Expr, ExprKind, FStrPart, FnDef, Item, Module, Pattern, Stmt, StmtKind, TypeDef};

/// Calls `look` on every expression in `module`, outer ones before the ones inside them.
pub fn exprs<'a>(module: &'a Module, look: &mut dyn FnMut(&'a Expr)) {
    for item in &module.items {
        match item {
            Item::Function(def) => function(def, look),
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => type_def(def, look),
            Item::Interface(interface) => functions(&interface.methods, look),
            Item::Extend(extension) => functions(&extension.methods, look),
            Item::Test(test) => stmts(&test.body, look),
            Item::Const { value, .. } => expr(value, look),
            Item::Stmt(stmt) => self::stmt(stmt, look),
            Item::Import(_) | Item::TypeAlias { .. } => {}
        }
    }
}

/// Calls `look` on every function and method in `module`, as `visit::functions_mut` reaches them.
pub fn each_function<'a>(module: &'a Module, look: &mut dyn FnMut(&'a FnDef)) {
    for item in &module.items {
        match item {
            Item::Function(def) => look(def),
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => def.methods.iter().for_each(&mut *look),
            Item::Extend(extension) => extension.methods.iter().for_each(&mut *look),
            _ => {}
        }
    }
}

/// The statements of each outermost `match` case in the values a module writes outside its functions
/// and tests, as `visit::blocks_mut` reaches them: a constant's, a field's default and a `where`
/// rule. What a function's body is held to, these are too.
pub fn value_blocks(module: &Module) -> Vec<&[Stmt]> {
    let mut found = Vec::new();
    for item in &module.items {
        match item {
            Item::Const { value, .. } => found.extend(all_cases(value)),
            Item::Struct(def) | Item::Enum(def) | Item::Error(def) => {
                let fields = def.fields.iter().chain(def.cases.iter().flat_map(|case| &case.fields));
                for value in fields.flat_map(|field| field.default.iter().chain(&field.rule)) {
                    found.extend(all_cases(value));
                }
            }
            _ => {}
        }
    }
    found
}

/// Calls `look` on every expression in a function's body.
pub fn in_function<'a>(def: &'a FnDef, look: &mut dyn FnMut(&'a Expr)) {
    function(def, look);
}

/// Calls `look` on an expression and every expression inside it.
pub fn in_expr<'a>(value: &'a Expr, look: &mut dyn FnMut(&'a Expr)) {
    expr(value, look);
}

/// Calls `look` on every expression in some statements.
pub fn in_stmts<'a>(body: &'a [Stmt], look: &mut dyn FnMut(&'a Expr)) {
    stmts(body, look);
}

/// The expressions directly inside an expression, a `match` case's `if` among them, but not an arrow
/// function's body, or a case's, which is statements (`cases`).
pub fn children(expr: &Expr) -> Vec<&Expr> {
    match &expr.kind {
        ExprKind::FStr(parts) => parts
            .iter()
            .filter_map(|part| match part {
                FStrPart::Expr { expr, .. } => Some(expr),
                FStrPart::Text(_) => None,
            })
            .collect(),
        ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Set(items) => items.iter().collect(),
        ExprKind::Dict(pairs) => pairs.iter().flat_map(|(key, value)| [key, value]).collect(),
        ExprKind::Comprehension { elem, value, iter, cond, .. } => {
            [Some(elem.as_ref()), value.as_deref(), Some(iter.as_ref()), cond.as_deref()]
                .into_iter()
                .flatten()
                .collect()
        }
        ExprKind::Unary { expr: inner, .. } | ExprKind::Attr { object: inner, .. } => vec![inner],
        ExprKind::Binary { lhs: a, rhs: b, .. }
        | ExprKind::Else { value: a, default: b, .. }
        | ExprKind::Index { object: a, index: b } => vec![a, b],
        ExprKind::Cond { then, cond, otherwise } => vec![then, cond, otherwise],
        ExprKind::Try { value, context } => {
            [Some(value.as_ref()), context.as_deref()].into_iter().flatten().collect()
        }
        ExprKind::Call { callee, args } => {
            std::iter::once(callee.as_ref()).chain(args.iter().map(|arg| &arg.value)).collect()
        }
        ExprKind::Slice { object, start, end } => {
            [Some(object.as_ref()), start.as_deref(), end.as_deref()].into_iter().flatten().collect()
        }
        ExprKind::Match { subject, arms } => std::iter::once(subject.as_ref())
            .chain(arms.iter().filter_map(|arm| arm.guard.as_ref()))
            .collect(),
        ExprKind::Int(_)
        | ExprKind::Bytes(_)
        | ExprKind::Folder(_)
        | ExprKind::Duration(_)
        | ExprKind::Float(_)
        | ExprKind::Str(_)
        | ExprKind::Bool(_)
        | ExprKind::None
        | ExprKind::Name(_)
        | ExprKind::Variant(_)
        | ExprKind::Lambda { .. } => Vec::new(),
    }
}

/// Whether two places are written the same, by names, fields, sums and what's written out alone, so
/// they're one place and working either out changes nothing.
pub fn same_place(one: &Expr, other: &Expr) -> bool {
    match (&one.kind, &other.kind) {
        (ExprKind::Name(one), ExprKind::Name(other)) | (ExprKind::Str(one), ExprKind::Str(other)) => {
            one == other
        }
        (ExprKind::Int(one), ExprKind::Int(other)) => one == other,
        (
            ExprKind::Attr { object, name, optional: false },
            ExprKind::Attr { object: from, name: other, optional: false },
        ) => name == other && same_place(object, from),
        (ExprKind::Index { object, index }, ExprKind::Index { object: from, index: other }) => {
            same_place(index, other) && same_place(object, from)
        }
        (ExprKind::Unary { op, expr }, ExprKind::Unary { op: also, expr: other }) => {
            op == also && same_place(expr, other)
        }
        (ExprKind::Binary { op, lhs, rhs }, ExprKind::Binary { op: also, lhs: left, rhs: right }) => {
            op == also && same_place(lhs, left) && same_place(rhs, right)
        }
        _ => false,
    }
}

/// The expressions written directly in a statement.
pub fn stmt_exprs(stmt: &Stmt) -> Vec<&Expr> {
    match &stmt.kind {
        StmtKind::Expr(value)
        | StmtKind::Fail(value)
        | StmtKind::Yield(value)
        | StmtKind::Assert(value)
        | StmtKind::Lend { value, .. }
        | StmtKind::Return(Some(value)) => vec![value],
        StmtKind::Assign { target, value, .. } => vec![target, value],
        StmtKind::If { branches, .. } => branches.iter().map(|(cond, _)| cond).collect(),
        StmtKind::While { cond: value, .. }
        | StmtKind::For { iter: value, .. }
        | StmtKind::With { value, .. } => {
            vec![value]
        }
        StmtKind::OnFailure { .. }
        | StmtKind::Return(None)
        | StmtKind::Def(_)
        | StmtKind::Break
        | StmtKind::Continue
        | StmtKind::Pass => Vec::new(),
    }
}

/// The statements of each case of every `match` in an expression, an `else`'s or an `except`'s block
/// among them, but not of one inside another's case, which is reached through that case, nor one in
/// an arrow function, which runs when it's called.
pub fn cases(value: &Expr) -> Vec<&[Stmt]> {
    let mut found = Vec::new();
    if let ExprKind::Match { arms, .. } = &value.kind {
        found.extend(arms.iter().map(|arm| arm.body.as_slice()));
    }
    for inner in children(value) {
        found.extend(cases(inner));
    }
    found
}

/// As `cases`, with those in an arrow function too: for a walk over every statement, which goes on
/// into each case for the ones inside it. One that took every `match` and went on into its cases
/// would reach a deep one twice as often for each level.
pub fn all_cases(value: &Expr) -> Vec<&[Stmt]> {
    let mut found = match &value.kind {
        ExprKind::Match { arms, .. } => arms.iter().map(|arm| arm.body.as_slice()).collect(),
        ExprKind::Lambda { body, .. } => all_cases(body),
        _ => Vec::new(),
    };
    for inner in children(value) {
        found.extend(all_cases(inner));
    }
    found
}

/// The blocks of statements under a statement, as an `if`'s branches are: every one there is, for a walk
/// over a body's statements to go on into. A function written there isn't one: its body is its own.
/// Those in the statement's own line are `line_cases`'.
///
/// Every kind of statement is named, so a new one can't be left out by a walk that uses this.
pub fn blocks_under(stmt: &Stmt) -> Vec<&[Stmt]> {
    match &stmt.kind {
        StmtKind::If { branches, otherwise } => {
            branches.iter().map(|(_, body)| body.as_slice()).chain(otherwise.as_deref()).collect()
        }
        StmtKind::While { body, .. }
        | StmtKind::For { body, .. }
        | StmtKind::With { body, .. }
        | StmtKind::Lend { otherwise: body, .. } => vec![body],
        StmtKind::OnFailure { cleanup, body, .. } => vec![cleanup, body],
        StmtKind::Expr(_)
        | StmtKind::Assign { .. }
        | StmtKind::Return(_)
        | StmtKind::Fail(_)
        | StmtKind::Yield(_)
        | StmtKind::Assert(_)
        | StmtKind::Def(_)
        | StmtKind::Break
        | StmtKind::Continue
        | StmtKind::Pass => Vec::new(),
    }
}

/// The blocks written in a statement's own line, as `why`'s in `line = read() except why:`, rather
/// than under it, as an `if`'s are: what a walk over a body's statements has to look in as well.
pub fn line_cases(stmt: &Stmt) -> Vec<&[Stmt]> {
    stmt_exprs(stmt).into_iter().flat_map(cases).collect()
}

fn type_def<'a>(def: &'a TypeDef, change: &mut dyn FnMut(&'a Expr)) {
    let fields = def.fields.iter().chain(def.cases.iter().flat_map(|case| case.fields.iter()));
    for field in fields {
        for value in field.default.iter().chain(field.rule.iter()) {
            expr(value, change);
        }
    }
    functions(&def.methods, change);
}

fn functions<'a>(defs: &'a [FnDef], change: &mut dyn FnMut(&'a Expr)) {
    for def in defs {
        function(def, change);
    }
}

fn function<'a>(def: &'a FnDef, change: &mut dyn FnMut(&'a Expr)) {
    stmts(&def.body, change);
}

fn stmts<'a>(body: &'a [Stmt], change: &mut dyn FnMut(&'a Expr)) {
    for stmt in body {
        self::stmt(stmt, change);
    }
}

fn stmt<'a>(stmt: &'a Stmt, change: &mut dyn FnMut(&'a Expr)) {
    match &stmt.kind {
        StmtKind::Expr(value)
        | StmtKind::Fail(value)
        | StmtKind::Yield(value)
        | StmtKind::Assert(value)
        | StmtKind::Return(Some(value)) => expr(value, change),
        StmtKind::Lend { value, otherwise, .. } => {
            expr(value, change);
            stmts(otherwise, change);
        }
        StmtKind::Assign { target, value, .. } => {
            expr(target, change);
            expr(value, change);
        }
        StmtKind::If { branches, otherwise } => {
            for (cond, body) in branches {
                expr(cond, change);
                stmts(body, change);
            }
            stmts(otherwise.as_deref().unwrap_or_default(), change);
        }
        StmtKind::While { cond: value, body }
        | StmtKind::For { iter: value, body, .. }
        | StmtKind::With { value, body, .. } => {
            expr(value, change);
            stmts(body, change);
        }
        StmtKind::OnFailure { cleanup, body, .. } => {
            stmts(cleanup, change);
            stmts(body, change);
        }
        StmtKind::Def(def) => function(def, change),
        StmtKind::Return(None) | StmtKind::Break | StmtKind::Continue | StmtKind::Pass => {}
    }
}

fn expr<'a>(value: &'a Expr, change: &mut dyn FnMut(&'a Expr)) {
    change(value);
    match &value.kind {
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Duration(_)
        | ExprKind::Bytes(_)
        | ExprKind::Folder(_)
        | ExprKind::Str(_)
        | ExprKind::Bool(_)
        | ExprKind::None
        | ExprKind::Name(_)
        | ExprKind::Variant(_) => {}
        ExprKind::FStr(parts) => {
            for part in parts {
                if let FStrPart::Expr { expr: inner, .. } = part {
                    expr(inner, change);
                }
            }
        }
        ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Set(items) => {
            for item in items {
                expr(item, change);
            }
        }
        ExprKind::Dict(pairs) => {
            for (key, item) in pairs {
                expr(key, change);
                expr(item, change);
            }
        }
        ExprKind::Comprehension { elem, value: item, iter, cond, .. } => {
            for inner in [elem, iter].into_iter().chain(item).chain(cond) {
                expr(inner, change);
            }
        }
        ExprKind::Unary { expr: inner, .. }
        | ExprKind::Attr { object: inner, .. }
        | ExprKind::Lambda { body: inner, .. } => expr(inner, change),
        ExprKind::Binary { lhs: first, rhs: second, .. }
        | ExprKind::Else { value: first, default: second, .. }
        | ExprKind::Index { object: first, index: second } => {
            expr(first, change);
            expr(second, change);
        }
        ExprKind::Cond { then, cond, otherwise } => {
            for inner in [then, cond, otherwise] {
                expr(inner, change);
            }
        }
        ExprKind::Try { value: inner, context } => {
            expr(inner, change);
            if let Some(context) = context {
                expr(context, change);
            }
        }
        ExprKind::Call { callee, args } => {
            expr(callee, change);
            for arg in args {
                expr(&arg.value, change);
            }
        }
        ExprKind::Slice { object, start, end } => {
            expr(object, change);
            for inner in start.iter().chain(end.iter()) {
                expr(inner, change);
            }
        }
        ExprKind::Match { subject, arms } => {
            expr(subject, change);
            for arm in arms {
                pattern(&arm.pattern, change);
                if let Some(guard) = &arm.guard {
                    expr(guard, change);
                }
                stmts(&arm.body, change);
            }
        }
    }
}

fn pattern<'a>(pattern: &'a Pattern, change: &mut dyn FnMut(&'a Expr)) {
    match pattern {
        Pattern::Literal(value) => expr(value, change),
        Pattern::Variant { args, .. }
        | Pattern::Tuple(args)
        | Pattern::List { items: args, .. }
        | Pattern::Or(args) => {
            for arg in args {
                self::pattern(arg, change);
            }
        }
        Pattern::Wildcard | Pattern::Bind(_) | Pattern::RefBind(_) | Pattern::MutBind(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use crate::Span;

    /// Every expression of the standard library, and of code with one of everything the walks
    /// have to get into, is reached by both, in the same order.
    #[test]
    fn reading_reaches_what_changing_reaches() {
        let source = "struct S:\n    a: int = 1 + 2\n    def m(self) -> int:\n        return self.a\n\n\
            enum E:\n    A(x: int = 3)\n\n\
            interface I:\n    def go(self) -> int\n\n\
            extend S:\n    def n(self) -> int:\n        return 5\n\n\
            LIMIT: int = 6\n\n\
            test \"t\":\n    assert 7 == 7\n\n\
            def f(xs: list[int]) -> int fails E:\n    \
            def inner() -> int:\n        return 8\n    \
            y = [x for x in xs if x > 0]\n    \
            z = {1: 2}\n    \
            g = a => a + 1\n    \
            w = f\"{y} {z}\"\n    \
            if xs[0] > 1:\n        return len(xs[1:2])\n    elif not xs:\n        pass\n    else:\n        pass\n    \
            while xs:\n        break\n    \
            for x in xs:\n        continue\n    \
            with open(1) as h:\n        lend h except:\n            pass\n    \
            v = 1 if xs else 2\n    \
            t = (1, 2)\n    \
            u = g(3)? \n    \
            match u:\n        case 1 | 2 if u > 0:\n            fail .A(x=1)\n        case _:\n            yield 2\n    \
            q = xs.get(0) else 1\n    return q\n";
        let module = crate::parse(source).unwrap();
        let modules = crate::prelude_modules().unwrap().iter().chain([&module]);
        let mut reached = 0;
        for module in modules {
            let mut read: Vec<Span> = Vec::new();
            super::exprs(module, &mut |expr| read.push(expr.span));
            let mut changed: Vec<Span> = Vec::new();
            crate::visit::exprs_mut(&mut module.clone(), &mut |expr| changed.push(expr.span));
            assert_eq!(read, changed);
            reached += read.len();
            let mut read: Vec<Span> = Vec::new();
            super::each_function(module, &mut |def| read.push(def.span));
            let mut changed: Vec<Span> = Vec::new();
            crate::visit::functions_mut(&mut module.clone(), &mut |def| changed.push(def.span));
            assert_eq!(read, changed);
        }
        assert!(reached > 1000, "{reached}");
    }

    /// The blocks in a statement's own line are the `match` cases of what it's written with, at any
    /// depth but not twice, an `else`'s and an `except`'s among them. An arrow function's are its
    /// own, and those under the statement aren't in its line.
    #[test]
    fn a_line_has_the_blocks_written_in_it() {
        let found = |line: &str| {
            let source = format!("def f():\n    {line}\n");
            let module = crate::parse(&source).unwrap();
            let mut module = module;
            let Some(crate::Item::Function(def)) = module.items.first_mut() else { panic!("{source}") };
            let stmt = def.body.first_mut().unwrap();
            let read: Vec<usize> = super::line_cases(stmt).iter().map(|block| block.len()).collect();
            let mut changed = Vec::new();
            crate::visit::line_cases(stmt, &mut |block| changed.push(block.len()));
            changed.sort_unstable();
            let mut sorted = read.clone();
            sorted.sort_unstable();
            assert_eq!(sorted, changed, "both walks find the same: {line}");
            read.len()
        };
        assert_eq!(found("x = a() else break"), found("return a() else break"));
        assert!(found("x = a() else break") > 0);
        assert!(found("x = a() except why:\n        b(why)\n        return") > 0);
        assert!(found("print((a() else break) + 1)") > 0);
        assert!(found("while (a() else break) > 1:\n        pass") > 0);
        assert!(found("for x in range(a() else break):\n        pass") > 0);
        assert!(found("if (a() else break) > 1:\n        pass") > 0);
        assert_eq!(
            found("match a:\n        case 1:\n            x = b() else break\n        case _: pass"),
            2
        );
        assert_eq!(found("x = a() else 1"), 0);
        assert_eq!(found("if a:\n        x = b() else break"), 0);
        assert_eq!(found("for x in a:\n        break"), 0);
    }
}
