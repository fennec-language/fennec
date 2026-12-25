//! A `Secret` from `std.crypto` is never shown: printing one, putting it in an f-string, or
//! making text of it with `str()` is a compile error, and so is showing anything that holds
//! one. Its text comes out only through `expose_secret()`, so every read of a secret can be found
//! by that name. Saving one is refused as for any type that can't be saved, since it has no
//! `serialize`. Printed some other way, as through a generic function's `T`, it shows only
//! `Secret(hidden)`.

use fennec_syntax::{Arg, Diagnostic, Expr, ExprKind, FStrPart, Span};

use crate::function::FnCx;
use crate::types::Type;
use crate::values::Handle;

/// The type that holds secrets.
const SECRET: &str = "Secret";

impl FnCx<'_> {
    /// Reports a value about to be shown as text, by `how`, when it's a `Secret` or holds one.
    /// A value shown as text: printed, in an f-string or by `str`. It can't be a secret, and
    /// inside a lock body it can't hold a `shared` value.
    pub(crate) fn shown(&mut self, ty: &Type, how: &str, at: Span) {
        if self.checker.settled(ty) == Type::Unit {
            let message = format!("{how} would show nothing: what it calls gives back nothing");
            let help = "call it on a line of its own, and show something that has a value";
            self.error(Diagnostic::new(message, at).with_help(help));
            return;
        }
        // What lowering writes in shows only a failure passing up, for a note on it, which shows a
        // secret as `Secret(hidden)` and may hold what has no text, as the one ending `main` does.
        if !self.checker.once_again() {
            self.not_a_secret(ty, how, at);
            self.no_handle_shown(ty, how, at);
        }
        if !self.shown_in_lock(ty, how, at) {
            self.note_run_inside(ty, "str", at);
        }
    }

    /// A handle has no text (`values.rs`), and nor has what holds one, so neither is shown, but a
    /// `shared` value: shown outside its lock, it shows what it holds as it is now, the one
    /// exception. A type with its own `def str` decides, as one with its own `def ==` does.
    pub(crate) fn no_handle_shown(&mut self, ty: &Type, how: &str, at: Span) {
        // A function is said in its own words, with what to show of it.
        if self.no_function_shown(ty, how, at) {
            return;
        }
        let ty = self.checker.settled(ty);
        // A type with its own `def str` writes its own text, so its code decides what's shown.
        if ty.method_owner().is_some_and(|name| self.checker.program.method(name, "str").is_some()) {
            return;
        }
        let Some(kind) = self.checker.handle_where(&ty, &|kind| kind != Handle::Shared) else { return };
        let (message, help) = if self.checker.handle_of(&ty.without_none()).is_some() {
            (
                format!("{how} would show {}, which has no text", kind.said()),
                "show what it gives or holds instead",
            )
        } else {
            (
                format!("{how} would show `{ty}`, which holds {}, which has no text", kind.said()),
                "show its plain fields instead, one at a time",
            )
        };
        self.error(Diagnostic::new(message, at).with_help(help));
    }

    /// A function has no text, as the `Format` bound says, so one isn't shown: alone, as an
    /// optional, or as what a union might hold. Whether it said so.
    pub(crate) fn no_function_shown(&mut self, ty: &Type, how: &str, at: Span) -> bool {
        let ty = self.checker.settled(ty);
        let function = |ty: &Type| matches!(ty, Type::Function(_) | Type::Arrow(..));
        let (message, help) = match &ty {
            Type::Optional(inner) if function(&self.checker.settled(inner)) => (
                format!("{how} would show a function, which has no text"),
                "check it isn't None, call it, and show what it gives",
            ),
            Type::Union(members) if members.iter().any(function) => (
                format!("{how} would show a function when `{ty}` holds one, and a function has no text"),
                "check what it holds with `is` first, and show it only when it isn't the function",
            ),
            ty if function(ty) => {
                (format!("{how} would show a function, which has no text"), "call it, and show what it gives")
            }
            _ => return false,
        };
        self.error(Diagnostic::new(message, at).with_help(help));
        true
    }

    pub(crate) fn not_a_secret(&mut self, ty: &Type, how: &str, at: Span) {
        let ty = self.checker.settled(ty);
        let Some(place) = self.secret_in(&ty, "", &mut Vec::new()) else { return };
        let message = if place.is_empty() {
            format!("{how} would show a secret: a `Secret` never shows its text")
        } else {
            format!("{how} would show a secret: `{place}` in it is a `Secret`, which never shows its text")
        };
        let help = "to show it on purpose, write `.expose_secret()` where you mean to reveal it";
        self.error(Diagnostic::new(message, at).with_help(help));
    }

    /// What `Stdout.print` and `Stdout.write` are given is shown, so none of it can be a secret.
    pub(crate) fn no_secret_printed(&mut self, ty: &Type, method: &str, given: &[(Type, Span)]) {
        if *ty == Type::named("Stdout") && matches!(method, "print" | "write") {
            for (given, at) in given {
                self.shown(given, "printing this", *at);
            }
        } else if *ty == Type::named("Stderr") && matches!(method, "print" | "write") {
            for (given, at) in given {
                if !self.shown_in_lock(given, "printing this", *at) {
                    self.note_run_inside(given, "str", *at);
                }
            }
        }
    }

    /// `==` on a `Secret` compares in constant time, which works for text and bytes: a secret of
    /// anything else is refused there rather than compared some way that could leak timing. Whether
    /// it can be compared, which anything but a secret can as far as this goes.
    pub(crate) fn secrets_compared(&mut self, left: &Type, at: Span) -> bool {
        let ty = self.checker.settled(left);
        if ty.type_name() != Some(SECRET) {
            return true;
        }
        let Some(inside) = ty.type_args().into_iter().next() else { return true };
        let held = self.checker.settled(&inside);
        if matches!(held, Type::Str | Type::Bytes | Type::Unknown | Type::Var(_) | Type::Param(_)) {
            return true;
        }
        let message = format!(
            "`==` compares secrets in constant time, which it can do for text or bytes, not {}",
            crate::types::a(&held)
        );
        let fix = "hold it as text or bytes, or compare what `expose_secret()` gives";
        self.error(Diagnostic::new(message, at).with_help(fix));
        false
    }

    /// Where a `Secret` is in a value of this type, as a path from it, or "" when it's one itself.
    /// `seen` holds the types looked inside, each once: one held by two fields has nothing new the
    /// second time, and looking again doubled the work at every level.
    fn secret_in(&mut self, ty: &Type, path: &str, seen: &mut Vec<String>) -> Option<String> {
        if let Some(name) = ty.type_name() {
            if name == SECRET {
                return Some(path.to_owned());
            }
            if !seen.iter().any(|before| before == name) {
                seen.push(name.to_owned());
                if let Some(found) = self.secret_in_fields(name, path, seen) {
                    return Some(found);
                }
            }
        }
        self.checker.held_in(ty).into_iter().find_map(|inner| self.secret_in(inner, path, seen))
    }

    /// Where a `Secret` is among the fields of the struct or enum `name`.
    fn secret_in_fields(&mut self, name: &str, path: &str, seen: &mut Vec<String>) -> Option<String> {
        let def = self.checker.program.type_info(name)?.def.clone();
        let fields = def.fields.iter().map(|field| (None, field));
        let in_cases = def
            .cases
            .iter()
            .flat_map(|case| case.fields.iter().map(|field| (Some(case.name.as_str()), field)));
        for (case, field) in fields.chain(in_cases) {
            let ty = self.checker.field_type(name, case, &field.name);
            let place = if path.is_empty() { field.name.clone() } else { format!("{path}.{}", field.name) };
            if let Some(found) = self.secret_in(&ty, &place, seen) {
                return Some(found);
            }
        }
        None
    }
}

/// The `std.postgres` functions that take a database URL, with where the URL goes when it's
/// given by position.
const URL_TAKERS: [(&str, usize); 2] = [("postgres.connect", 2), ("postgres.settings", 0)];

impl FnCx<'_> {
    /// `connect(...)` after `from std.postgres import connect`, checked as `postgres.connect` is
    /// where it's found through the module.
    pub(crate) fn no_password_in_imported_url(&mut self, callee: &Expr, args: &[Arg]) {
        if let ExprKind::Name(name) = &callee.kind
            && self.lookup(name).is_none()
            && let Some(function) =
                self.checker.program.imported_by(callee.span, |imports| imports.functions.get(name)).cloned()
        {
            self.no_password_in_written_url(&function, args);
        }
    }

    /// A database URL written in the source with a password in it is refused: the password would
    /// be in a plain `str`, and in the source too. A URL with a password has to be a `Secret`,
    /// read from where it's kept, and `postgres.connect` refuses a plain one with a password
    /// when it runs as well.
    pub(crate) fn no_password_in_written_url(&mut self, function: &str, args: &[Arg]) {
        let Some((_, at)) = URL_TAKERS.iter().find(|(name, _)| *name == function) else { return };
        let given = args
            .iter()
            .find(|arg| arg.name.as_deref() == Some("url"))
            .or_else(|| args.iter().filter(|arg| arg.name.is_none()).nth(*at));
        let Some(given) = given else { return };
        let written = match &given.value.kind {
            ExprKind::Str(text) => text.clone(),
            ExprKind::FStr(parts) => parts
                .iter()
                .map_while(|part| match part {
                    FStrPart::Text(text) => Some(text.as_str()),
                    FStrPart::Expr { .. } => None,
                })
                .collect(),
            _ => return,
        };
        if has_password(&written) {
            let help = "read the URL into a `Secret` from where it's kept, as `env.secret(\"DATABASE_URL\")?` does, or leave the password out of the URL and pass it as `password=`, a `Secret`";
            self.error(
                Diagnostic::new("this database URL has its password written in the source", given.value.span)
                    .with_help(help),
            );
        }
    }
}

/// Whether a URL's text has a password: a `:` in what comes before the `@` that ends who's
/// connecting, as in `postgres://user:password@host`.
pub(crate) fn has_password(url: &str) -> bool {
    let after = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = after.split(['/', '?', '#']).next().unwrap_or_default();
    authority.rsplit_once('@').is_some_and(|(who, _)| who.contains(':'))
}
