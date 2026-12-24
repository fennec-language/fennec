//! The standard library's modules. Each one has its own file here, with the names it
//! provides and its code written in Fennec, and its own files in the runtime and the
//! checker for anything that isn't. Adding a module adds one line to each list.

use std::collections::{HashMap, HashSet};

use crate::ast::{ExprKind, Item};
use crate::modules::Imported;

/// One module under `std`.
pub(crate) struct Module {
    pub(crate) name: &'static str,
    /// Everything it provides: types, constants and functions.
    pub(crate) names: &'static [&'static str],
    /// Its code written in Fennec, or nothing.
    pub(crate) source: &'static str,
    /// Its types that methods give back to code that never names them, by the method, like
    /// `Instant` from `clock.now()`.
    pub(crate) gives: &'static [(&'static str, &'static str)],
}

/// Declares each module's file and lists them, one line per module.
macro_rules! modules {
    ($($module:ident,)*) => {
        $(mod $module;)*

        /// The modules under `std` so far.
        pub(crate) const MODULES: &[Module] = &[$($module::MODULE),*];
    };
}

modules! {
    base64,
    cli,
    collections,
    compress,
    concurrent,
    crypto,
    csv,
    env,
    fs,
    html,
    io,
    intrinsics,
    json,
    layout,
    log,
    math,
    net,
    pack,
    path,
    postgres,
    process,
    random,
    re,
    signals,
    sql,
    sqlite,
    string,
    time,
    toml,
    unicode,
    url,
    uuid,
}

/// What's available everywhere without an import: the errors standard operations fail
/// with, the `Template` a template string builds, and the built-in types' methods written in
/// Fennec.
/// Each built-in type's Fennec methods live in its own file, and only there.
const CORE: [(&str, &str); 14] = [
    ("errors", include_str!("stdlib/errors.fen")),
    ("embed", include_str!("stdlib/embed.fen")),
    ("template", include_str!("stdlib/template.fen")),
    // Its interfaces are the bounds the built-in types' files extend them with.
    ("serialize", include_str!("stdlib/serialize.fen")),
    ("int", include_str!("stdlib/int.fen")),
    ("float", include_str!("stdlib/float.fen")),
    ("bool", include_str!("stdlib/bool.fen")),
    ("bytes", include_str!("stdlib/bytes.fen")),
    ("optional", include_str!("stdlib/optional.fen")),
    ("str", include_str!("stdlib/str.fen")),
    ("list", include_str!("stdlib/list.fen")),
    ("dict", include_str!("stdlib/dict.fen")),
    ("set", include_str!("stdlib/set.fen")),
    ("sized", include_str!("stdlib/sized.fen")),
];

/// Whether `name` is what the core exports, like `IoError`: there in every program, and in no
/// module.
pub(crate) fn is_core(name: &str) -> bool {
    CORE.iter().flat_map(|(_, source)| source.lines()).any(|line| {
        let Some(declared) = line.strip_prefix("export ") else { return false };
        let named = declared.split_once(' ').map_or("", |(_, rest)| rest);
        named
            .strip_prefix(name)
            .is_some_and(|after| !after.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
    })
}

/// Each file of the standard library written in Fennec, by its name, like `math` for
/// `std.math`, in the order `prelude` gives them.
pub fn prelude_files() -> impl Iterator<Item = (&'static str, &'static str)> {
    let modules =
        MODULES.iter().filter(|module| !module.source.is_empty()).map(|module| (module.name, module.source));
    CORE.into_iter().chain(modules)
}

/// Where each file of the standard library starts in the spans: past `Span::PRELUDE`, one after
/// another in the order `prelude_files` gives them, with a byte between, so a span names its file.
fn prelude_bases() -> &'static [(&'static str, &'static str, u32)] {
    static BASES: std::sync::OnceLock<Vec<(&'static str, &'static str, u32)>> = std::sync::OnceLock::new();
    BASES.get_or_init(|| {
        let mut base = crate::Span::PRELUDE;
        prelude_files()
            .map(|(name, text)| {
                let at = base;
                base = base.saturating_add(u32::try_from(text.len()).unwrap_or(u32::MAX)).saturating_add(1);
                (name, text, at)
            })
            .collect()
    })
}

/// The standard library file a span is in: its name, like `math`, its text, and where its spans
/// start.
#[must_use]
pub fn prelude_file_at(span: crate::Span) -> Option<(&'static str, &'static str, u32)> {
    prelude_bases().iter().copied().find(|(_, text, base)| {
        let end = base.saturating_add(u32::try_from(text.len()).unwrap_or(u32::MAX));
        (*base..=end).contains(&span.start)
    })
}

/// The standard library written in Fennec, loaded before every program by the type checker and
/// the compiler: the core, then each module's code.
pub fn prelude() -> impl Iterator<Item = &'static str> {
    let modules = MODULES.iter().map(|module| module.source).filter(|source| !source.is_empty());
    CORE.into_iter().map(|(_, source)| source).chain(modules)
}

/// Where the prelude's parse is kept between processes, so each one needn't parse it again.
pub trait KeptPrelude: Send + Sync {
    /// The prelude as parsed before, by this same build of Fennec, if it was kept.
    fn prelude(&self) -> Option<Vec<crate::Module>>;
    /// Keeps the prelude as it was just parsed.
    fn keep_prelude(&self, modules: &[crate::Module]);
}

/// Where the prelude's parse is kept, once `keep_prelude_in` says.
static KEPT: std::sync::OnceLock<Box<dyn KeptPrelude>> = std::sync::OnceLock::new();

/// Has the prelude's parse found where `kept` keeps it, and kept there once parsed. Only the
/// first call does anything, and it has to come before the prelude's first use.
pub fn keep_prelude_in(kept: Box<dyn KeptPrelude>) {
    let _ = KEPT.set(kept);
}

/// The prelude's sources parsed, once for the whole process: the checker and the compiler
/// both read it, and a run uses them both. A parse kept by an earlier process of this build is
/// read instead, when there's one.
pub fn prelude_modules() -> Result<&'static [crate::Module], crate::Diagnostic> {
    static PARSED: std::sync::OnceLock<Result<Vec<crate::Module>, crate::Diagnostic>> =
        std::sync::OnceLock::new();
    let parsed = PARSED.get_or_init(|| {
        let kept = KEPT.get();
        if let Some(modules) = kept.and_then(|kept| kept.prelude()) {
            return Ok(modules);
        }
        let modules = parse_prelude()?;
        if let Some(kept) = kept {
            kept.keep_prelude(&modules);
        }
        Ok(modules)
    });
    match parsed {
        Ok(modules) => Ok(modules),
        Err(diagnostic) => Err(diagnostic.clone()),
    }
}

/// The standard library as it's compiled: like [`prelude_modules`], with what the checker
/// rewrites in a program's own code rewritten here too. `list[T]()`, `dict[K, V]()` and
/// `set[T]()` say what an empty collection holds, for the checker; to run, each is just an empty
/// one. Only the standard library is here, so `list`, `dict` and `set` are always the built-in
/// ones.
pub fn prelude_to_run() -> Result<&'static [crate::Module], crate::Diagnostic> {
    static RUN: std::sync::OnceLock<Result<Vec<crate::Module>, crate::Diagnostic>> =
        std::sync::OnceLock::new();
    let made = RUN.get_or_init(|| {
        let mut modules = prelude_modules()?.to_vec();
        for module in &mut modules {
            crate::visit::exprs_mut(module, &mut |expr| {
                if is_typed_empty(expr) {
                    crate::visit::empty_collection(expr);
                }
            });
        }
        Ok(modules)
    });
    match made {
        Ok(modules) => Ok(modules),
        Err(diagnostic) => Err(diagnostic.clone()),
    }
}

/// The standard library's core as the reference evaluator runs it: what's there without an import, the
/// errors and the built-in types' methods. Parsed once for the whole process.
pub fn core_to_run() -> Result<&'static [crate::Module], crate::Diagnostic> {
    static CORE_RUN: std::sync::OnceLock<Result<Vec<crate::Module>, crate::Diagnostic>> =
        std::sync::OnceLock::new();
    let made = CORE_RUN.get_or_init(|| {
        let mut core = Vec::new();
        for (name, source) in CORE {
            let mut module = parse_module(name, source)?;
            qualify_core_imports(&mut module)?;
            qualify_core_own(name, source, &mut module);
            core.push(module);
        }
        let interfaces = crate::visit::interface_names(&core);
        for module in &mut core {
            crate::visit::interface_params(module, &interfaces);
        }
        Ok(core.into_iter().map(to_run).collect())
    });
    match made {
        Ok(modules) => Ok(modules),
        Err(diagnostic) => Err(diagnostic.clone()),
    }
}

/// One module of the standard library as the reference evaluator runs it, like [`prelude_to_run`]'s, parsed
/// the first time it's asked for, so a program pays only for the modules it uses. `None` for a
/// module with no code written in Fennec, or no module of that name.
pub fn module_to_run(name: &str) -> Result<Option<&'static crate::Module>, crate::Diagnostic> {
    static RUN: std::sync::OnceLock<Vec<std::sync::OnceLock<Result<crate::Module, crate::Diagnostic>>>> =
        std::sync::OnceLock::new();
    let Some(at) = MODULES.iter().position(|module| module.name == name && !module.source.is_empty()) else {
        return Ok(None);
    };
    let all = RUN.get_or_init(|| MODULES.iter().map(|_| std::sync::OnceLock::new()).collect());
    let Some(slot) = all.get(at) else { return Ok(None) };
    match slot.get_or_init(|| parse_alone(at)) {
        Ok(module) => Ok(Some(module)),
        Err(diagnostic) => Err(diagnostic.clone()),
    }
}

/// The module at `at` in `MODULES`, parsed and its functions qualified as `parse_prelude` does
/// for all of them: which needs only its own functions' names and those of the modules it
/// imports, so only those are parsed with it.
fn parse_alone(at: usize) -> Result<crate::Module, crate::Diagnostic> {
    let Some(this) = MODULES.get(at) else {
        return Err(crate::Diagnostic::new("no such module", crate::Span::default()));
    };
    let module = parse_module(this.name, this.source)?;
    let imports = imported_modules(&module);
    let mut set = vec![(this.name, module)];
    for name in imports {
        if name != this.name
            && let Some(other) = MODULES.iter().find(|other| other.name == name && !other.source.is_empty())
        {
            set.push((other.name, parse_module(other.name, other.source)?));
        }
    }
    qualify_functions(&mut set);
    let (_, mut module) = set.swap_remove(0);
    let imported = set.iter().map(|(_, module)| module);
    let interfaces = crate::visit::interface_names(core_to_run()?.iter().chain(imported).chain([&module]));
    crate::visit::interface_params(&mut module, &interfaces);
    Ok(to_run(module))
}

/// The std modules a module imports, by name.
fn imported_modules(module: &crate::Module) -> Vec<&'static str> {
    let imports = module.items.iter().filter_map(|item| match item {
        Item::Import(import) => crate::std_import(import).ok(),
        _ => None,
    });
    imports
        .flatten()
        .map(|imported| match imported {
            Imported::Module { module, .. } | Imported::Name { module, .. } => module,
        })
        .collect()
}

/// A parsed module of the standard library as the reference evaluator runs it: its typed empty collections
/// made plain ones.
fn to_run(mut module: crate::Module) -> crate::Module {
    crate::visit::exprs_mut(&mut module, &mut |expr| {
        if is_typed_empty(expr) {
            crate::visit::empty_collection(expr);
        }
    });
    module
}

/// The std module that provides a type, constant or function by its name, like `time` for
/// `Duration`: for a tool that loads modules as they're used.
pub fn module_providing(name: &str) -> Option<&'static str> {
    MODULES.iter().find(|module| module.names.contains(&name)).map(|module| module.name)
}

/// Whether an expression makes an empty collection with its types written: `list[int]()`.
fn is_typed_empty(expr: &crate::Expr) -> bool {
    let ExprKind::Call { callee, args } = &expr.kind else { return false };
    let ExprKind::Index { object, .. } = &callee.kind else { return false };
    args.is_empty()
        && matches!(&object.kind, ExprKind::Name(name) if matches!(name.as_str(), "list" | "dict" | "set"))
}

fn parse_prelude() -> Result<Vec<crate::Module>, crate::Diagnostic> {
    let mut parsed = Vec::new();
    for (name, source) in CORE {
        let mut module = parse_module(name, source)?;
        qualify_core_imports(&mut module)?;
        qualify_core_own(name, source, &mut module);
        parsed.push(module);
    }
    let mut modules = Vec::new();
    for module in MODULES.iter().filter(|module| !module.source.is_empty()) {
        modules.push((module.name, parse_module(module.name, module.source)?));
    }
    qualify_functions(&mut modules);
    parsed.extend(modules.into_iter().map(|(_, module)| module));
    let interfaces = crate::visit::interface_names(&parsed);
    for module in &mut parsed {
        crate::rename::self_as_its_type(module);
        crate::visit::interface_params(module, &interfaces);
    }
    Ok(parsed)
}

/// Parses one file of the standard library. A mistake in one says which file and line, since it
/// can't be shown against a program's own lines.
fn parse_module(name: &str, source: &str) -> Result<crate::Module, crate::Diagnostic> {
    let base =
        prelude_bases().iter().find(|(file, ..)| *file == name).map_or(crate::Span::PRELUDE, |at| at.2);
    let mut module = crate::parser::parse_prelude_at(source, base).map_err(|problem| {
        let at = problem.span.start.saturating_sub(base) as usize;
        let line = source.get(..at).map_or(1, |before| before.matches('\n').count() + 1);
        let message = format!("the standard library's `{name}.fen`, line {line}: {}", problem.message);
        crate::Diagnostic { message, ..problem }
    })?;
    crate::rename::discards_apart(&mut module);
    if name != "intrinsics" {
        without_engine_declarations(&mut module);
    }
    Ok(module)
}

/// Whether a function or method is declared `@intrinsic`.
fn declared_intrinsic(def: &crate::FnDef) -> bool {
    def.annotations.iter().any(|annotation| annotation.name == "intrinsic")
}

/// Takes out what a file other than `std.intrinsics` declares `@intrinsic`: a built-in method or function,
/// which the checker knows from its own table. Its declaration is there for
/// its signature and its doc, which tools read from the file (`engine_declarations`), and is held
/// to the checker's table by a test. An `extend` left with no methods goes too, since it may be of
/// a type only the runtime has, like `Clock`. `std.intrinsics`' own functions stay: they're the
/// machine operations std's code calls.
fn without_engine_declarations(module: &mut crate::Module) {
    module.items.retain_mut(|item| match item {
        Item::Function(def) => !declared_intrinsic(def),
        Item::Extend(extension) => {
            extension.methods.retain(|method| !declared_intrinsic(method));
            !extension.methods.is_empty()
        }
        Item::Struct(def) | Item::Enum(def) | Item::Error(def) => {
            def.methods.retain(|method| !declared_intrinsic(method));
            true
        }
        _ => true,
    });
}

/// A built-in method or function, as std declares it with `@intrinsic` outside
/// `std.intrinsics`.
#[derive(Clone, Debug)]
pub struct EngineDeclaration {
    /// The file it's in, like `str` or `fs`.
    pub file: &'static str,
    /// The type a method is of, as its `extend` or declaration names it, and that type's
    /// parameters, like `list` and `T`. `None` for a module's function.
    pub owner: Option<(String, Vec<crate::Generic>)>,
    pub def: crate::FnDef,
}

/// Every built-in method and function std declares, read from its files, since
/// the library the compiler loads leaves them out.
pub fn engine_declarations() -> Result<Vec<EngineDeclaration>, crate::Diagnostic> {
    let mut declared = Vec::new();
    for (file, source) in prelude_files().filter(|(file, _)| *file != "intrinsics") {
        for item in crate::parser::parse_prelude(source)?.items {
            let (owner, methods) = match item {
                Item::Function(def) => (None, vec![def]),
                Item::Extend(extension) => (Some((extension.name, extension.generics)), extension.methods),
                Item::Struct(def) | Item::Enum(def) | Item::Error(def) => {
                    (Some((def.name, def.generics)), def.methods)
                }
                _ => continue,
            };
            for def in methods.into_iter().filter(declared_intrinsic) {
                declared.push(EngineDeclaration { file, owner: owner.clone(), def });
            }
        }
    }
    Ok(declared)
}

/// Gives each module's top-level functions and constants the name `module.name`, which no one can
/// write by accident, so two modules or a program can use the same name. A program reaches one by
/// importing it, and a module's own uses are written in here. A local in a module can't share a
/// name with one of the module's functions or constants.
fn qualify_functions(modules: &mut [(&'static str, crate::Module)]) {
    let mut all = HashSet::new();
    for (name, module) in modules.iter_mut() {
        for item in &mut module.items {
            if let Some(own) = top_level_name(item) {
                *own = format!("{name}.{own}");
                all.insert(own.clone());
            }
        }
    }
    for (name, module) in modules.iter_mut() {
        let prefix = format!("{name}.");
        let mut names: HashMap<String, String> = all
            .iter()
            .filter_map(|function| Some((function.strip_prefix(&prefix)?.to_owned(), function.clone())))
            .collect();
        let mut aliases = HashMap::new();
        let imports = module.items.iter().filter_map(|item| match item {
            Item::Import(import) => crate::std_import(import).ok(),
            _ => None,
        });
        for imported in imports.flatten() {
            match imported {
                Imported::Module { alias, module } => {
                    aliases.insert(alias, module);
                }
                Imported::Name { name, alias, module } => {
                    let function = format!("{module}.{name}");
                    if all.contains(&function) {
                        names.insert(alias, function);
                    }
                }
            }
        }
        name_functions(module, (&names, &aliases), &|function| all.contains(function));
    }
}

/// Writes each call in `module` to a standard library function by the name `qualify_functions`
/// gives it: a name `names` maps, or `alias.function` for a module imported as `alias`, which
/// `aliases` maps, when `is_function` says the module has it. A function's own parameter or local
/// of the same name shadows the module's function.
fn name_functions(
    module: &mut crate::Module,
    (names, aliases): (&HashMap<String, String>, &HashMap<String, &'static str>),
    is_function: &dyn Fn(&str) -> bool,
) {
    crate::visit::exprs_in_scope_mut(module, &mut |expr, bound: &HashSet<String>| {
        let function = match &expr.kind {
            ExprKind::Name(found) if bound.contains(found) => None,
            ExprKind::Name(found) => names.get(found).cloned(),
            ExprKind::Attr { object, name, optional: false } => crate::dotted(object)
                .and_then(|alias| aliases.get(&alias))
                .map(|module| format!("{module}.{name}"))
                .filter(|function| is_function(function)),
            _ => None,
        };
        if let Some(function) = function {
            expr.kind = ExprKind::Name(function);
        }
    });
}

/// The name a top-level function or constant is declared under, for qualifying it.
fn top_level_name(item: &mut Item) -> Option<&mut String> {
    match item {
        Item::Function(def) => Some(&mut def.name),
        Item::Const { name, .. } => Some(name),
        _ => None,
    }
}

/// A core file's own functions that only the standard library calls, like str.fen's `padding`,
/// given the name `core.file.function`, which no one can write, and its calls written with it:
/// a program's function of the same name is its own, and std's code still means std's. What a
/// core file exports, like `failure_of`, keeps its name, as a program calls it by that.
fn qualify_core_own(name: &str, source: &str, module: &mut crate::Module) {
    let exported = |function: &str| {
        source.contains(&format!("export def {function}("))
            || source.contains(&format!("export def {function}["))
    };
    let mut names = HashMap::new();
    for item in &mut module.items {
        if let Item::Function(def) = item
            && !exported(&def.name)
        {
            let qualified = format!("core.{name}.{}", def.name);
            names.insert(def.name.clone(), qualified.clone());
            def.name = qualified;
        }
    }
    if !names.is_empty() {
        name_functions(module, (&names, &HashMap::new()), &|_| false);
    }
}

/// A core file's imports from the standard library's modules, as str.fen's
/// `from std.intrinsics import stop`, named as `qualify_functions` names them in a module that
/// imports them: `intrinsics.stop`. The modules it imports from are parsed for their functions'
/// and constants' names.
fn qualify_core_imports(module: &mut crate::Module) -> Result<(), crate::Diagnostic> {
    let imported = imported_modules(module);
    if imported.is_empty() {
        return Ok(());
    }
    let mut functions = HashSet::new();
    for name in imported {
        let Some(from) = MODULES.iter().find(|from| from.name == name && !from.source.is_empty()) else {
            continue;
        };
        for mut item in parse_module(from.name, from.source)?.items {
            if let Some(own) = top_level_name(&mut item) {
                functions.insert(format!("{}.{own}", from.name));
            }
        }
    }
    let mut names = HashMap::new();
    let mut aliases = HashMap::new();
    let imports = module.items.iter().filter_map(|item| match item {
        Item::Import(import) => crate::std_import(import).ok(),
        _ => None,
    });
    for imported in imports.flatten() {
        match imported {
            Imported::Module { alias, module } => {
                aliases.insert(alias, module);
            }
            Imported::Name { name, alias, module } => {
                let function = format!("{module}.{name}");
                if functions.contains(&function) {
                    names.insert(alias, function);
                }
            }
        }
    }
    name_functions(module, (&names, &aliases), &|function| functions.contains(function));
    Ok(())
}

/// Standard library types a program gets values of without naming them, by the method
/// that gives one back, like `Instant` from `now`.
pub fn given() -> impl Iterator<Item = (&'static str, &'static str)> {
    MODULES.iter().flat_map(|module| module.gives.iter().copied())
}

#[cfg(test)]
mod tests {
    /// Each file of the standard library has its own range of spans, so a span names the file it's
    /// in and reads its own text.
    #[test]
    fn each_library_file_has_its_own_spans() {
        let files: Vec<(&str, &str)> = super::prelude_files().collect();
        for (module, (name, text)) in super::prelude_modules().unwrap().iter().zip(&files) {
            let Some(span) = module.items.iter().find_map(|item| match item {
                crate::Item::Function(def) => Some(def.span),
                _ => None,
            }) else {
                continue;
            };
            let (found, found_text, base) = super::prelude_file_at(span).unwrap();
            assert_eq!((found, found_text), (*name, *text));
            let start = usize::try_from(span.start - base).unwrap();
            let written = text.get(start..).unwrap_or_default();
            assert!(written.starts_with("def") || written.starts_with('@'), "{name}: {written}");
        }
    }

    /// Each type the standard library extends has its Fennec methods in one file only: a
    /// built-in type's own, like `int.fen` for `int`, or the file that declares it.
    #[test]
    fn each_type_is_extended_in_one_file() {
        let mut found: std::collections::BTreeMap<String, &str> = std::collections::BTreeMap::new();
        let mut twice = Vec::new();
        for (file, source) in super::prelude_files() {
            let module = super::parse_module(file, source).unwrap();
            for item in &module.items {
                let crate::Item::Extend(extension) = item else { continue };
                match found.get(&extension.name) {
                    Some(first) if *first != file => {
                        twice.push(format!("`{}` in {first} and {file}", extension.name));
                    }
                    _ => {
                        found.insert(extension.name.clone(), file);
                    }
                }
            }
        }
        assert_eq!(twice, Vec::<String>::new());
        for builtin in ["int", "float", "bool", "bytes", "str", "list", "dict", "set"] {
            assert_eq!(found.get(builtin).copied(), Some(builtin), "{builtin}");
        }
        assert_eq!(found.get("Optional").copied(), Some("optional"));
    }

    /// A core file's import from a module, as `from std.intrinsics import stop`, is named as that
    /// module's function is everywhere else, `intrinsics.stop`, so the compiler finds it. A local
    /// of the same name still shadows it, and the core file's own functions keep their names.
    #[test]
    fn a_core_files_import_names_the_modules_function() {
        let source = "from std.intrinsics import stop\n\n\
            def padded(fill: str) -> str:\n    if fill == \"\": stop(\"empty\")\n    return fill\n\n\
            def shadowed(stop: int) -> int:\n    return stop\n";
        let mut module = super::parse_module("str", source).unwrap();
        super::qualify_core_imports(&mut module).unwrap();
        let named = |function: &str| -> Vec<String> {
            let mut found = Vec::new();
            let mut module = module.clone();
            module.items.retain(|item| matches!(item, crate::Item::Function(def) if def.name == function));
            crate::visit::exprs_mut(&mut module, &mut |expr| {
                if let crate::ExprKind::Name(name) = &expr.kind {
                    found.push(name.clone());
                }
            });
            found
        };
        assert!(named("padded").contains(&"intrinsics.stop".to_owned()), "{:?}", named("padded"));
        assert!(!named("padded").contains(&"stop".to_owned()));
        assert_eq!(named("shadowed"), ["stop"]);
    }

    /// A module's own functions are qualified where they're named, apart from where a
    /// function's parameter or local of the same name shadows one, as in any program.
    #[test]
    fn a_parameter_or_local_shadows_a_modules_function() {
        let source = "export def password(text: str) -> str:\n    return text\n\n\
            export def message(kind: int) -> int:\n    return kind\n\n\
            export def started(password: str) -> str:\n    return password + password(\"x\")\n\n\
            export def mac(key: int) -> int:\n    message = key + 1\n    return message\n\n\
            export def plain() -> str:\n    return password(\"y\")\n";
        let module = super::parse_module("postgres", source).unwrap();
        let mut set = vec![("postgres", module)];
        super::qualify_functions(&mut set);
        let names = |function: &str| -> Vec<String> {
            let mut found = Vec::new();
            let mut module = set[0].1.clone();
            module.items.retain(|item| matches!(item, crate::Item::Function(def) if def.name == function));
            crate::visit::exprs_mut(&mut module, &mut |expr| {
                if let crate::ExprKind::Name(name) = &expr.kind {
                    found.push(name.clone());
                }
            });
            found
        };
        // In `started`, both are the parameter: it shadows the function for the whole body, as
        // in a program.
        assert_eq!(names("postgres.started"), ["password", "password"]);
        assert_eq!(names("postgres.mac"), ["message", "key", "message"]);
        assert_eq!(names("postgres.plain"), ["postgres.password"]);
    }

    /// How many typed empty collections, like `list[int]()`, a set of modules makes.
    fn typed_empties(modules: &[crate::Module]) -> usize {
        let mut found = 0;
        for module in modules {
            crate::visit::exprs_mut(&mut module.clone(), &mut |expr| {
                found += usize::from(super::is_typed_empty(expr));
            });
        }
        found
    }

    #[test]
    fn the_library_runs_its_typed_empty_collections_as_empty_ones() {
        assert!(typed_empties(super::prelude_modules().unwrap()) > 0, "the library writes some, like csv's");
        assert_eq!(typed_empties(super::prelude_to_run().unwrap()), 0);
        let mut module = crate::parse("def f():\n    a = dict[str, int]()\n    b = set[int]()\n").unwrap();
        crate::visit::exprs_mut(&mut module, &mut |expr| {
            if super::is_typed_empty(expr) {
                crate::visit::empty_collection(expr);
            }
        });
        assert_eq!(typed_empties(std::slice::from_ref(&module)), 0);
    }

    #[test]
    fn a_module_parsed_alone_is_what_parsing_the_whole_library_makes_of_it() {
        let whole = super::prelude_to_run().unwrap();
        let core = super::core_to_run().unwrap();
        assert_eq!(whole.get(..core.len()), Some(core));
        let alone: Vec<&crate::Module> =
            super::MODULES.iter().filter_map(|module| super::module_to_run(module.name).unwrap()).collect();
        assert_eq!(alone.len() + core.len(), whole.len());
        for (alone, whole) in alone.iter().zip(&whole[core.len()..]) {
            assert_eq!(*alone, whole);
        }
        assert_eq!(super::module_to_run("no such module").unwrap(), None);
        assert_eq!(super::module_providing("Duration"), Some("time"));
    }

    #[test]
    fn a_mistake_in_a_module_says_where() {
        let problem = super::parse_module("csv", "struct A:\n    x = 1\n\ndef (\n").err().unwrap();
        assert!(
            problem.message.starts_with("the standard library's `csv.fen`, line 4: "),
            "{}",
            problem.message
        );
    }

    /// Every method that gives back a standard library type says which type it gives.
    #[test]
    fn methods_say_which_types_they_give() {
        let given: Vec<_> = super::given().collect();
        for expected in
            [("now", "Instant"), ("search", "Match"), ("metadata", "Metadata"), ("list_dir", "Path")]
        {
            assert!(given.contains(&expected), "{expected:?} is missing from {given:?}");
        }
    }
}
