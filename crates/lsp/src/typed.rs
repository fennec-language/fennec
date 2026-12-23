//! The checker's types as the program writes them. A type of the program's own named like one of the
//! standard library's is checked under a name of its own, `Tree'`, so the typed tree has it and what's
//! in its methods under that, which nothing the server looks up or shows is.

use fennec_check::{Body, Checked, Type};
use fennec_syntax::Span;
use fennec_syntax::rename::{RENAMED, shown_type_name};

/// The types in the program's code with key `function`, as `Tree.grow` or `fields of Tree`.
fn body<'c>(checked: &'c Checked, function: &str) -> Option<&'c Body> {
    let (owner, rest) = function.split_at(function.find('.').unwrap_or(function.len()));
    let own = checked.types.body(&format!("{owner}{RENAMED}{rest}"));
    own.or_else(|| checked.types.body(function))
}

/// The type of the expression at `span` in the code with key `function`.
pub(crate) fn expr(checked: &Checked, function: &str, span: Span) -> Option<Type> {
    body(checked, function)?.expr(span).map(as_written)
}

/// The type of the name `declared` declares in the code with key `function`.
pub(crate) fn name(checked: &Checked, function: &str, declared: Span, name: &str) -> Option<Type> {
    body(checked, function)?.name(declared, name).map(as_written)
}

/// A type with each of the program's own under the name it's written with.
pub(crate) fn as_written(ty: &Type) -> Type {
    ty.replaced(&mut |part| match part {
        Type::Named(name) if name.ends_with(RENAMED) => Some(Type::Named(shown_type_name(name).to_owned())),
        Type::Generic(name, args) if name.ends_with(RENAMED) => {
            Some(Type::Generic(shown_type_name(name).to_owned(), args.iter().map(as_written).collect()))
        }
        Type::Errors(names) => {
            Some(Type::Errors(names.iter().map(|name| shown_type_name(name).to_owned()).collect()))
        }
        _ => None,
    })
}
