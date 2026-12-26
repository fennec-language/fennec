//! Constants: names at the top level of a file, like `KEYWORDS = {"def", "if"}`. A constant's
//! type is its written type, or else its value's, which is checked once, apart from any
//! function. Nothing can change a constant.

use fennec_syntax::{Diagnostic, Expr, Span, TypeExpr};

use crate::checker::{Checker, forget_vars};
use crate::function::FnCx;
use crate::messages::mismatch;
use crate::types::Type;

/// What to do about a constant that would be `shared`, or hold a value that is.
const NO_SHARED_HERE: &str =
    "there's no `shared` at the top of a file: make it in `main` and pass it to what uses it";

impl Checker {
    /// The type of the constant `name`, if there's one, checking its value the first time
    /// it's needed.
    pub(crate) fn constant_type(&mut self, name: &str) -> Option<Type> {
        let entry = self.program.constants.get(name)?;
        let (written, value, span, prelude) =
            (entry.ty.clone(), entry.value.clone(), entry.span, entry.prelude);
        match self.const_types.get(name) {
            Some(Some(ty)) => return Some(ty.clone()),
            Some(None) => {
                if !prelude {
                    self.diagnostics.push(
                        Diagnostic::new(format!("`{name}` depends on itself"), span).with_help(
                            "a constant's value can't use the constant, even through other constants",
                        ),
                    );
                }
                return Some(Type::Unknown);
            }
            None => {}
        }
        self.const_types.insert(name.to_owned(), None);
        // Its value is worked out once, when the program starts, apart from the function that reads
        // it first: what it calls is called by the constant, not by that function.
        self.checking.push(format!("const {name}"));
        let around = self.before_constant();
        let ty = FnCx::check_constant(self, name, written.as_ref(), &value, !prelude);
        self.constant_kept(around);
        self.checking.pop();
        if !prelude && let Some(inner) = self.shared_inside(&ty, &mut Vec::new()) {
            let message = format!("`{name}` holds `{inner}`, which is `shared`, so it can't be a constant");
            self.diagnostics.push(Diagnostic::new(message, span).with_help(NO_SHARED_HERE));
        }
        self.const_types.insert(name.to_owned(), Some(ty.clone()));
        Some(ty)
    }
}

impl FnCx<'_> {
    /// Checks a constant's value, apart from any function. Returns the constant's type.
    fn check_constant(
        checker: &mut Checker,
        name: &str,
        written: Option<&TypeExpr>,
        value: &Expr,
        report: bool,
    ) -> Type {
        let mut cx = FnCx::new(checker, &crate::holds::const_key(name), name, report);
        // `Grid = dict[str, int]`, as Python names a type.
        if written.is_none()
            && let Some(ty) = value.as_type()
            && cx.only_types(&ty)
        {
            let ty = fennec_syntax::written_type(&ty);
            let help = format!("write `type {name} = {ty}`");
            cx.error(Diagnostic::new("a type gets a name with `type`", value.span).with_help(help));
            return Type::Unknown;
        }
        // Its value takes its type from the one written, as a local name's does.
        let expected = written.and_then(|written| cx.written_type(written));
        let actual = match &expected {
            Some(expected) => cx.expr_as(value, expected),
            None if written.is_some() => cx.expr_untyped(value),
            None => cx.expr(value),
        };
        let ty = match written {
            Some(written) => {
                let declared = cx.resolve(written);
                if !cx.checker.fits(&declared, &actual) {
                    let refused = mismatch(&format!("`{name}`"), &declared, &actual, value.span);
                    let shared = crate::lock::held(&declared).is_some();
                    cx.error(if shared { refused.with_help(NO_SHARED_HERE) } else { refused });
                }
                declared
            }
            None => actual,
        };
        let ty = cx.checker.settled(&ty);
        let fails = cx.fails_outside_a_function(value, &ty);
        // Every function reads a constant, tasks at once included, and a generator is used once.
        let once = !fails && cx.holds_generator(&ty, &mut Vec::new());
        if once {
            let message =
                format!("`{name}` holds a generator, which is used once, so it can't be a constant");
            cx.error(Diagnostic::new(message, value.span).with_help(crate::launch::GENERATOR_HELP));
        }
        let ty = if fails || once { Type::Unknown } else { ty };
        cx.names.push((value.span, name.to_owned(), ty.clone()));
        cx.finish(std::slice::from_ref(&ty));
        forget_vars(&ty)
    }

    /// Whether every name in what's written is a type's, as in `dict[str, int]`, where a value goes.
    fn only_types(&self, written: &TypeExpr) -> bool {
        let program = &self.checker.program;
        let name = written.name.as_str();
        let named = match name {
            "None" | "tuple" | "|" => !written.args.is_empty(),
            _ => crate::program::is_built_in_type(name) || program.is_type_name(name),
        };
        // A size, as in `array[int, 3]`, is no type.
        let sized = |arg: &TypeExpr| name == "array" && arg.name.parse::<u64>().is_ok();
        named && written.args.iter().all(|arg| sized(arg) || self.only_types(arg))
    }

    /// Reports what `value`, of type `ty`, fails with: a constant's value, or a field's default or
    /// `where` rule, has no function around it to pass a failure up from. Returns whether it fails.
    pub(crate) fn fails_outside_a_function(&mut self, value: &Expr, ty: &Type) -> bool {
        let passed_up = !std::mem::take(&mut self.errors).is_empty();
        if passed_up {
            self.error(
                Diagnostic::new("there's no function here to pass a failure up from", value.span).with_help(
                    "give a value in its place with `except`, or work it out in a function that says `fails`",
                ),
            );
        } else if matches!(ty, Type::Result(..)) {
            self.error(crate::messages::unhandled(value, Some(ty)));
        }
        passed_up || matches!(ty, Type::Result(..))
    }

    /// Reports a `return` where there's no function to leave, as in `LIMIT = found() else return 5`
    /// or a field's default. Returns whether it is one.
    pub(crate) fn returns_from_nothing(&mut self, span: Span) -> bool {
        // A function written in a constant's value has a signature, and one to leave.
        let found =
            crate::holds::outside_a_function(&self.key) && self.checker.signature(&self.key).is_none();
        if found {
            self.error(
                Diagnostic::new("there's no function here to `return` from", span)
                    .with_help("write the value alone, without `return`"),
            );
        }
        found
    }

    /// Reports a change to a constant, if `name` is one that isn't hidden by a local name.
    /// Returns whether it is.
    pub(crate) fn changes_constant(&mut self, name: &str, span: Span) -> bool {
        if self.lookup(name).is_some() || self.named_constant(name, span).is_none() {
            return false;
        }
        let help = if self.name == "main" {
            format!("make a changeable copy with a new name, like `mut copy = {name}`")
        } else {
            format!(
                "what a program changes is kept in `main`, as `mut {name} = ...`, and handed to what changes it, as `ref {name}`"
            )
        };
        self.error(
            Diagnostic::new(format!("`{name}` is a constant, so it can't change"), span).with_help(help),
        );
        true
    }
}
