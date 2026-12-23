//! An argument without a name after one with a name, as the 5 in `Three(c=3, 5)`. It reads as if
//! it went in the field after `c`, and went in the first, so it's a compile error, found from how
//! the program is written, before anything's typed. Arguments without a name go first, as in Python.

use fennec_syntax::{Diagnostic, ExprKind, Module};

use crate::old_forms::by_hand;

/// The first argument of each call in `module` that has no name and comes after one that has.
pub(crate) fn refused(module: &Module) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    fennec_syntax::read::exprs(module, &mut |expr| {
        let ExprKind::Call { args, .. } = &expr.kind else { return };
        let Some((at, name)) =
            args.iter().enumerate().find_map(|(at, arg)| arg.name.as_ref().map(|name| (at, name)))
        else {
            return;
        };
        let unnamed = args.iter().skip(at).find(|arg| arg.name.is_none());
        if let Some(late) = unnamed.filter(|arg| by_hand(arg.value.span)) {
            let message = format!("this argument has no name, so it goes before `{name}=`");
            let help = format!("put it before `{name}=`, or give it its own name");
            found.push(Diagnostic::new(message, late.value.span).with_help(help));
        }
    });
    found
}
