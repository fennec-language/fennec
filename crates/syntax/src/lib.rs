//! Fennec's front end: source text to a syntax tree, with diagnostics that point back at the source.

mod ast;
pub mod codec;
mod diagnostic;
mod doc_examples;
#[doc(hidden)]
pub mod dump;
pub mod fixed_sum;
pub mod format;
pub mod fuse;
pub mod joining;
mod lexer;
mod modules;
mod more_mistakes;
mod parser;
pub mod read;
pub mod rename;
pub mod reused;
pub mod sight;
mod sources;
mod span;
mod std_names;
mod stdlib;
mod token;
mod trivia;
pub mod visit;

pub use ast::{
    Annotation, Arg, BinOp, Blob, Case, CompKind, Expr, ExprKind, Extension, FStrPart, Field, FnDef, Generic,
    HOLDABLE, Holds, Import, Interface, Item, MatchArm, Module, OPTIONAL, Param, Pattern, REF, Stmt,
    StmtKind, TestDef, TypeDef, TypeExpr, UnaryOp, WithName,
};
pub use diagnostic::{
    Also, Diagnostic, Edit, HELP_MARK, Hint, KIT_MARK, Kind, apply_fixes, as_shown, without_kits,
};
pub use doc_examples::doc_examples;
pub use modules::{
    Imported, SHARED_DECLARATION, SHARED_WITHIN, dotted, exported as std_exports, importable_type,
    let_programs_import_std_private_names, member as std_member, module_as_value, package_member,
    python_module, short_index, short_module, short_text, std_import, std_module, std_private_type,
    written_type,
};
pub use more_mistakes::all_mistakes;
pub use parser::{
    NESTING_LIMIT, nests_too_deep, parse, parse_at, parse_prelude, parse_prelude_at, parse_written,
};
pub use sources::{Sources, Trace};
pub use span::{Copied, SourceCopy, Span};
pub use stdlib::{
    EngineDeclaration, KeptPrelude, core_to_run, engine_declarations, given, keep_prelude_in,
    module_providing, module_to_run, prelude, prelude_file_at, prelude_files, prelude_modules,
    prelude_to_run,
};
pub use trivia::{IntoBraces, Lexed, SourceToken, TokenKind, lex_into_braces, lex_source};
