//! Fennec's front end: source text to a syntax tree, with diagnostics that point back at the source.

mod ast;
pub mod codec;
mod diagnostic;
mod doc_examples;
#[doc(hidden)]
pub mod dump;
pub mod fixed_sum;
pub mod fuse;
mod lexer;
mod modules;
mod parser;
pub mod read;
pub mod rename;
pub mod sight;
mod sources;
mod span;
mod stdlib;
mod token;
mod trivia;
pub mod visit;

pub use ast::{
    Annotation, Arg, BinOp, Blob, Case, CompKind, Expr, ExprKind, Extension, FStrPart, Field, FnDef, Generic,
    HOLDABLE, Holds, Import, Interface, Item, MatchArm, Module, Param, Pattern, REF, Stmt, StmtKind, TestDef,
    TypeDef, TypeExpr, UnaryOp, WithName,
};
pub use diagnostic::{Also, Diagnostic, Edit, HELP_MARK, Hint, KIT_MARK, apply_fixes, without_kits};
pub use doc_examples::doc_examples;
pub use modules::{
    Imported, dotted, exported as std_exports, importable_type, let_programs_import_std_private_names,
    member as std_member, module_as_value, package_member, python_module, shared_declaration, short_module,
    std_import, std_module, written_type,
};
pub use parser::{parse, parse_at, parse_prelude, parse_written};
pub use sources::{Sources, Trace};
pub use span::{Copied, Span};
pub use stdlib::{
    EngineDeclaration, KeptPrelude, core_to_run, engine_declarations, given, keep_prelude_in,
    module_providing, module_to_run, prelude, prelude_file_at, prelude_files, prelude_modules,
    prelude_to_run,
};
pub use trivia::{Lexed, SourceToken, TokenKind, lex_source};

/// Scratch profiling only: the instructions this process has retired so far.
#[allow(unsafe_code, missing_docs)]
pub fn instructions_now() -> u64 {
    unsafe extern "C" {
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u64) -> i32;
        fn getpid() -> i32;
    }
    let mut buffer = [0u64; 64];
    let ok = unsafe { proc_pid_rusage(getpid(), 4, buffer.as_mut_ptr()) };
    if ok == 0 { buffer[2 + 29] } else { 0 }
}

/// Scratch profiling only: a phase's start.
#[allow(missing_docs)]
pub fn phase_start() -> (u64, std::time::Instant) {
    (instructions_now(), std::time::Instant::now())
}

/// Scratch profiling only: says how many instructions and how long a phase took.
#[allow(missing_docs, clippy::print_stderr)]
pub fn phase_done(name: &str, started: (u64, std::time::Instant)) {
    let spent = instructions_now().saturating_sub(started.0);
    eprintln!("PHASE {name} {:.2} G {} ms", spent as f64 / 1e9, started.1.elapsed().as_millis());
}
