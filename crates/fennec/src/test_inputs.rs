//! Inputs for property tests through LLVM, as ordinary Fennec functions a test calls, so building
//! them takes nothing but what any program takes. They draw the same values from the same seed, in
//! the same order, every run, so a test fails on the same inputs each time.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use fennec_syntax::rename::RENAMED;
use fennec_syntax::{Field, Item, KIT_MARK, Module, Span, TestDef, TypeDef, TypeExpr, written_type};

/// What the functions here are called until `crate::llvm_tests` gives them names no program can
/// write.
pub(crate) const PREFIX: &str = "fennec_test_";

/// The functions every type's function uses: the next random number below a limit, and how long a
/// string or list is, which is shorter the deeper it is inside another.
const SHARED: &str = "\
def fennec_test_random(ref state: int, limit: int) -> int:
    state = state * 48271 % 2147483647
    return state % limit

def fennec_test_length(ref state: int, depth: int) -> int:
    if depth < 2:
        return fennec_test_random(ref state, 8)
    if depth < 4:
        return fennec_test_random(ref state, 4)
    if depth < 6:
        return fennec_test_random(ref state, 2)
    return 0

";

/// The functions for what a batch of tests take.
pub(crate) struct Inputs<'m> {
    module: &'m Module,
    /// The function for each type, by how the type is written.
    made: HashMap<String, String>,
    /// The function giving the simpler values of each type, by how the type is written.
    simpler: HashMap<String, String>,
    source: String,
    /// The first type whose values can't be made here, as a message shows it.
    unmade: Option<String>,
    /// How far the spans of what's written for the tests reach, from `Span::WRITTEN`.
    spans: u32,
}

/// What stands in the source here for each mark a type's name can have that no program can write:
/// the one between a kit's name and its type's, and the one on a type named like one of std's.
const MARKS: &[(&str, &str)] = &[("·", "_fennec_kit_"), (RENAMED, "_fennec_own_")];

/// How `ty` is written in the source here.
pub(crate) fn written(ty: &TypeExpr) -> String {
    MARKS.iter().fold(written_type(ty), |written, (mark, word)| written.replace(mark, word))
}

/// Each type `source` names whose name has a mark, as it's written there, with its real name.
pub(crate) fn marked(source: &str) -> BTreeMap<String, String> {
    let words = source.split(|c: char| !c.is_alphanumeric() && c != '_');
    let real = |word: &str| MARKS.iter().fold(word.to_owned(), |name, (mark, word)| name.replace(word, mark));
    words.map(|word| (word.to_owned(), real(word))).filter(|(word, real)| word != real).collect()
}

/// A type's name as a message shows it.
fn shown(name: &str) -> String {
    name.replace(KIT_MARK, ".").replace(RENAMED, "")
}

/// How deep in other values a value goes before it's made of as little as it can be.
const DEEP: usize = 4;

/// The most items of an `array` made here, which are written out one by one.
const LONGEST_ARRAY: usize = 256;

/// `ty` with each of a generic type's parameters as what it's given.
fn with_given(ty: &TypeExpr, given: &HashMap<&str, &TypeExpr>) -> TypeExpr {
    if let Some(found) = given.get(ty.name.as_str()) {
        let found = (*found).clone();
        return TypeExpr { optional: found.optional || ty.optional, ..found };
    }
    TypeExpr { args: ty.args.iter().map(|arg| with_given(arg, given)).collect(), ..ty.clone() }
}

impl<'m> Inputs<'m> {
    pub(crate) fn new(module: &'m Module) -> Self {
        let (made, simpler) = (HashMap::new(), HashMap::new());
        Inputs { module, made, simpler, source: SHARED.to_owned(), unmade: None, spans: 0 }
    }

    /// Where the spans of `source` start, written for the tests: apart from every other written so
    /// far, and from all of the program's own text, whose places they'd be taken for.
    pub(crate) fn spans_for(&mut self, source: &str) -> u32 {
        let start = Span::WRITTEN + self.spans;
        self.spans += u32::try_from(source.len() + 1).unwrap_or(0);
        start
    }

    /// The source of every function so far.
    pub(crate) fn source(&self) -> &str {
        &self.source
    }

    /// The first type whose values couldn't be made, as a message shows it.
    pub(crate) fn unmade(self) -> Option<String> {
        self.unmade
    }

    /// The function that makes a value of `ty`, written if it hasn't been, or None for a type whose
    /// values can't be made here yet.
    pub(crate) fn function_for(&mut self, ty: &TypeExpr) -> Option<String> {
        let shown = written(ty);
        if let Some(name) = self.made.get(&shown) {
            return Some(name.clone());
        }
        // Named before its body is written, for a type that holds itself.
        let name = format!("{PREFIX}input_{}", self.made.len());
        self.made.insert(shown.clone(), name.clone());
        let body = if ty.optional {
            let inner = self.function_for(&TypeExpr { optional: false, ..ty.clone() })?;
            format!(
                "    if depth > {DEEP} or fennec_test_random(ref state, 5) == 0:\n        return None\n    return {inner}(ref state, depth)\n"
            )
        } else {
            self.body_for(ty)?
        };
        let _ = write!(self.source, "def {name}(ref state: int, depth: int) -> {shown}:\n{body}\n");
        Some(name)
    }

    /// The function giving a value's simpler values to try, simplest first, written if it hasn't
    /// been, or None for a type whose values can't be made here.
    pub(crate) fn simpler_for(&mut self, ty: &TypeExpr) -> Option<String> {
        let shown = written(ty);
        if let Some(name) = self.simpler.get(&shown) {
            return Some(name.clone());
        }
        // What can't be made has nothing to shrink, and says so before anything is written.
        self.function_for(ty)?;
        // Named before its body is written, for a type that holds itself.
        let name = format!("{PREFIX}simpler_{}", self.simpler.len());
        self.simpler.insert(shown.clone(), name.clone());
        let body = if ty.optional {
            let inner = self.simpler_for(&TypeExpr { optional: false, ..ty.clone() })?;
            format!(
                "    if value is None:\n        return []\n    mut options: list[{shown}] = [None]\n    for simpler in {inner}(value):\n        options.append(simpler)\n    return options\n"
            )
        } else {
            self.simpler_body(ty, &shown)?
        };
        let _ = write!(self.source, "def {name}(value: {shown}) -> list[{shown}]:\n{body}\n");
        Some(name)
    }

    /// The body of the function giving a value's simpler values, for a type that isn't optional.
    fn simpler_body(&mut self, ty: &TypeExpr, shown: &str) -> Option<String> {
        let plain =
            |name: &str| TypeExpr { name: name.to_owned(), args: Vec::new(), optional: false, span: ty.span };
        // Each item's own simpler values, in a value that's the same but for that item.
        let by_item = |simpler: &str| {
            format!(
                "    for at in range(len(value)):\n        for simpler in {simpler}(value[at]):\n            mut changed = value\n            changed[at] = simpler\n            options.append(changed)\n    return options\n"
            )
        };
        let start = format!("    mut options: list[{shown}] = []\n");
        Some(match (ty.name.as_str(), ty.args.as_slice()) {
            // 0, then nearer the value by half of what's left each time, down to one step.
            ("int", []) => "    mut options: list[int] = []\n    mut gap = value\n    while gap != 0:\n        options.append(value - gap)\n        half = gap // 2\n        gap = half + 1 if gap < 0 and half * 2 != gap else half\n    return options\n".to_owned(),
            ("bool", []) => "    if value:\n        return [False]\n    return []\n".to_owned(),
            ("u8" | "i8" | "u16" | "i16" | "u32" | "i32" | "u64", []) => {
                let int = self.simpler_for(&plain("int"))?;
                format!("{start}    for simpler in {int}(int(value)):\n        options.append({}(simpler))\n    return options\n", ty.name)
            }
            // The whole number it's just past, then as whole numbers go.
            ("float", []) => {
                let int = self.simpler_for(&plain("int"))?;
                format!("    whole = int(value)\n    if float(whole) != value:\n        return [0.0, float(whole)]\n{start}    for simpler in {int}(whole):\n        options.append(float(simpler))\n    return options\n")
            }
            ("f32", []) => {
                let float = self.simpler_for(&plain("float"))?;
                format!("{start}    for simpler in {float}(float(value)):\n        options.append(f32(simpler))\n    return options\n")
            }
            // Empty, then each letter left out in turn, then each as an `a`, a capital as an `A`, and
            // one that isn't ASCII as an `é`.
            ("str", []) => "    if len(value) == 0:\n        return []\n    mut options: list[str] = [\"\"]\n    for skip in range(len(value)):\n        options.append(value[:skip] + value[skip + 1:])\n    for at in range(len(value)):\n        if value[at] != \"a\":\n            options.append(value[:at] + \"a\" + value[at + 1:])\n        plain = \"A\" if \"A\" <= value[at] <= \"Z\" else \"é\" if value[at] > \"~\" else \"a\"\n        if value[at] != plain and plain != \"a\":\n            options.append(value[:at] + plain + value[at + 1:])\n    return options\n".to_owned(),
            ("bytes", []) => {
                let list = self.simpler_for(&TypeExpr { name: "list".to_owned(), args: vec![plain("int")], ..ty.clone() })?;
                format!("{start}    for simpler in {list}([item for item in value]):\n        options.append(bytes(simpler))\n    return options\n")
            }
            // Empty, then each item left out in turn, then each made simpler.
            ("list", [item]) => {
                let item = self.simpler_for(item)?;
                format!(
                    "    if len(value) == 0:\n        return []\n    mut options: list[{shown}] = [[]]\n    for skip in range(len(value)):\n        options.append(value[:skip] + value[skip + 1:])\n{}",
                    by_item(&item)
                )
            }
            ("set", [item]) => {
                let item = self.simpler_for(item)?;
                format!(
                    "    if len(value) == 0:\n        return []\n    mut options: list[{shown}] = [{shown}()]\n    for item in value:\n        mut fewer = value\n        fewer.discard(item)\n        options.append(fewer)\n        for simpler in {item}(item):\n            mut changed = fewer\n            changed.add(simpler)\n            options.append(changed)\n    return options\n"
                )
            }
            ("dict", [key, item]) => {
                let (key, item) = (self.simpler_for(key)?, self.simpler_for(item)?);
                format!(
                    "    if len(value) == 0:\n        return []\n    mut options: list[{shown}] = [{shown}()]\n    for key, item in value.items():\n        mut fewer = value\n        fewer.discard(key)\n        options.append(fewer)\n        for simpler in {key}(key):\n            mut changed = fewer\n            changed[simpler] = item\n            options.append(changed)\n        for simpler in {item}(item):\n            mut changed = value\n            changed[key] = simpler\n            options.append(changed)\n    return options\n"
                )
            }
            ("array", [item, _]) => {
                let item = self.simpler_for(item)?;
                format!("{start}{}", by_item(&item))
            }
            ("tuple", items) => self.simpler_of_tuple(items, start)?,
            ("|", members) => self.simpler_of_union(members, start)?,
            (name, args) => self.simpler_of_type(name, args, &start)?,
        })
    }

    /// The body for a tuple: the same one with an item made simpler.
    fn simpler_of_tuple(&mut self, items: &[TypeExpr], mut body: String) -> Option<String> {
        for (at, item) in items.iter().enumerate() {
            let item = self.simpler_for(item)?;
            let made: Vec<String> = (0..items.len())
                .map(|place| if place == at { "simpler".to_owned() } else { format!("value[{place}]") })
                .collect();
            let _ = writeln!(
                body,
                "    for simpler in {item}(value[{at}]):\n        options.append(({}))",
                made.join(", ")
            );
        }
        body.push_str("    return options\n");
        Some(body)
    }

    /// The body for a union: a member's own simpler values. `is` asks about no type that takes types
    /// in brackets, so one of those is told apart as what's left.
    fn simpler_of_union(&mut self, members: &[TypeExpr], mut body: String) -> Option<String> {
        let (bracketed, plain): (Vec<_>, Vec<_>) = members.iter().partition(|member| !member.args.is_empty());
        let mut said = "if";
        for member in plain {
            let simpler = self.simpler_for(member)?;
            let _ = writeln!(
                body,
                "    {said} value is {}:\n        for simpler in {simpler}(value):\n            options.append(simpler)",
                written(member)
            );
            said = "elif";
        }
        if let ([member], "elif") = (bracketed.as_slice(), said) {
            let simpler = self.simpler_for(member)?;
            let _ = writeln!(
                body,
                "    else:\n        for simpler in {simpler}(value):\n            options.append(simpler)"
            );
        }
        body.push_str("    return options\n");
        Some(body)
    }

    /// The body for a type a program declares: a value of the same type held inside one, then an
    /// enum's cases that hold nothing, then the value with each of its fields made simpler.
    fn simpler_of_type(&mut self, name: &str, args: &[TypeExpr], start: &str) -> Option<String> {
        if let Some(stands_for) = self.alias(name, args) {
            return Some(format!("    return {}(value)\n", self.simpler_for(stands_for)?));
        }
        let def = self.declared(name, args)?;
        let given: HashMap<&str, &TypeExpr> =
            def.generics.iter().map(|generic| generic.name.as_str()).zip(args).collect();
        let own = |ty: &TypeExpr| ty.name == name && ty.args.iter().map(written).eq(args.iter().map(written));
        let mut body = start.to_owned();
        if def.cases.is_empty() {
            let fields: Vec<(&str, TypeExpr)> = typed_fields(&def.fields, &given);
            for (field, ty) in &fields {
                body.push_str(&held_inside(&format!("value.{field}"), ty, &own, "    "));
            }
            for (field, ty) in &fields {
                let simpler = self.simpler_for(ty)?;
                let _ = writeln!(
                    body,
                    "    for simpler in {simpler}(value.{field}):\n        mut changed = value\n        changed.{field} = simpler\n        options.append(changed)"
                );
            }
            body.push_str("    return options\n");
            return Some(body);
        }
        body.push_str("    match value:\n");
        // A case that holds nothing is simpler than any that holds something, and than one like it
        // declared after it.
        let mut empty: Vec<&str> = Vec::new();
        for case in def.cases.iter().filter(|case| case.fields.is_empty()) {
            let _ = writeln!(body, "        case .{}:", case.name);
            for name in &empty {
                let _ = writeln!(body, "            options.append(.{name})");
            }
            if empty.is_empty() {
                body.push_str("            pass\n");
            }
            empty.push(&case.name);
        }
        for case in def.cases.iter().filter(|case| !case.fields.is_empty()) {
            let fields = typed_fields(&case.fields, &given);
            let names: Vec<String> = (0..fields.len()).map(|at| format!("part{at}")).collect();
            let _ = writeln!(body, "        case .{}({}):", case.name, names.join(", "));
            for name in &empty {
                let _ = writeln!(body, "            options.append(.{name})");
            }
            for ((_, ty), part) in fields.iter().zip(&names) {
                body.push_str(&held_inside(part, ty, &own, "            "));
            }
            for (at, (_, ty)) in fields.iter().enumerate() {
                let simpler = self.simpler_for(ty)?;
                let made: Vec<String> = fields
                    .iter()
                    .zip(&names)
                    .enumerate()
                    .map(|(place, ((field, _), part))| {
                        format!("{field}={}", if place == at { "simpler" } else { part.as_str() })
                    })
                    .collect();
                let _ = writeln!(
                    body,
                    "            for simpler in {simpler}(part{at}):\n                options.append(.{}({}))",
                    case.name,
                    made.join(", ")
                );
            }
        }
        body.push_str("    return options\n");
        Some(body)
    }

    fn body_for(&mut self, ty: &TypeExpr) -> Option<String> {
        let plain =
            |name: &str| TypeExpr { name: name.to_owned(), args: Vec::new(), optional: false, span: ty.span };
        let shown = written(ty);
        Some(match (ty.name.as_str(), ty.args.as_slice()) {
            ("int", []) => "    kind = fennec_test_random(ref state, 10)\n    if kind == 0:\n        return 0\n    if kind == 1:\n        return 1\n    if kind == 2:\n        return -1\n    return fennec_test_random(ref state, 2001) - 1000\n".to_owned(),
            ("float", []) => {
                let int = self.function_for(&plain("int"))?;
                format!("    return float({int}(ref state, depth)) / 8.0\n")
            }
            ("f32", []) => {
                let float = self.function_for(&plain("float"))?;
                format!("    return f32({float}(ref state, depth))\n")
            }
            ("u8", []) => sized("u8", "0", "255", (256, 0)),
            ("i8", []) => sized("i8", "-128", "127", (256, 128)),
            ("u16", []) => sized("u16", "0", "65535", (2001, 0)),
            ("i16", []) => sized("i16", "-32768", "32767", (2001, 1000)),
            ("u32", []) => sized("u32", "0", "4294967295", (2001, 0)),
            ("i32", []) => sized("i32", "-2147483648", "2147483647", (2001, 1000)),
            ("u64", []) => sized("u64", "0", "9223372036854775807", (2001, 0)),
            ("bool", []) => "    return fennec_test_random(ref state, 2) == 0\n".to_owned(),
            // Mostly small letters, with a capital, a space and a letter that isn't ASCII among them:
            // what breaks `text.split(" ")`, `lower()`, and counting letters as bytes.
            ("str", []) => format!("    small = \"abcdefghijklmnopqrstuvwxyz\"\n    other = \"éñßøλж日\"\n    mut text = \"\"\n{EACH}        kind = fennec_test_random(ref state, 10)\n        letter = small[fennec_test_random(ref state, 26)]\n        if kind < 7:\n            text += letter\n        elif kind == 7:\n            text += letter.upper()\n        elif kind == 8:\n            text += \" \"\n        else:\n            text += other[fennec_test_random(ref state, 7)]\n    return text\n"),
            ("bytes", []) => format!("    mut items: list[int] = []\n{EACH}        items.append(fennec_test_random(ref state, 256))\n    return bytes(items)\n"),
            ("list", [item]) => {
                let item = self.function_for(item)?;
                format!("    mut items: {shown} = []\n{EACH}        items.append({item}(ref state, depth + 1))\n    return items\n")
            }
            ("set", [item]) => {
                let item = self.function_for(item)?;
                format!("    mut items = {shown}()\n{EACH}        items.add({item}(ref state, depth + 1))\n    return items\n")
            }
            ("dict", [key, value]) => {
                let (key, value) = (self.function_for(key)?, self.function_for(value)?);
                format!("    mut items = {shown}()\n{EACH}        key = {key}(ref state, depth + 1)\n        items[key] = {value}(ref state, depth + 1)\n    return items\n")
            }
            ("array", [item, size]) if let Some(size) = size.name.parse().ok().filter(|size| *size <= LONGEST_ARRAY) => {
                let item = self.function_for(item)?;
                let items = vec![format!("{item}(ref state, depth + 1)"); size];
                format!("    return [{}]\n", items.join(", "))
            }
            ("tuple", items) => {
                let mut body = String::new();
                let mut names = Vec::with_capacity(items.len());
                for (at, item) in items.iter().enumerate() {
                    let inner = self.function_for(item)?;
                    let _ = writeln!(body, "    item{at} = {inner}(ref state, depth + 1)");
                    names.push(format!("item{at}"));
                }
                let _ = writeln!(body, "    return ({})", names.join(", "));
                body
            }
            ("|", members) => {
                let mut body = format!("    kind = fennec_test_random(ref state, {})\n", members.len());
                for (at, member) in members.iter().enumerate() {
                    let inner = self.function_for(member)?;
                    if at + 1 < members.len() {
                        let _ = writeln!(body, "    if kind == {at}:\n        return {inner}(ref state, depth)");
                    } else {
                        let _ = writeln!(body, "    return {inner}(ref state, depth)");
                    }
                }
                body
            }
            (name, args) => self.body_of_type(name, args, &shown)?,
        })
    }

    /// What the alias called `name` stands for, if it's one.
    fn alias(&self, name: &str, args: &[TypeExpr]) -> Option<&'m TypeExpr> {
        self.module.items.iter().find_map(|item| match item {
            Item::TypeAlias { name: alias, ty, .. } if alias == name && args.is_empty() => Some(ty),
            _ => None,
        })
    }

    /// The type a program declares as `name`, unless it takes type parameters it isn't given.
    fn declared(&self, name: &str, args: &[TypeExpr]) -> Option<&'m TypeDef> {
        self.module.items.iter().find_map(|item| match item {
            Item::Struct(def) | Item::Enum(def) | Item::Error(def)
                if def.name == name && def.generics.len() == args.len() =>
            {
                Some(def)
            }
            _ => None,
        })
    }

    /// A struct's fields, or one of an enum's cases with its fields, or what an alias stands for.
    fn body_of_type(&mut self, name: &str, args: &[TypeExpr], written: &str) -> Option<String> {
        if let Some(stands_for) = self.alias(name, args) {
            return Some(format!("    return {}(ref state, depth)\n", self.function_for(stands_for)?));
        }
        let Some(def) = self.declared(name, args).filter(|def| !def.shared) else {
            // A function's type is named by all of it, as `(int) -> int`.
            self.unmade.get_or_insert_with(|| shown(if name == "->" { written } else { name }));
            return None;
        };
        let given: HashMap<&str, &TypeExpr> =
            def.generics.iter().map(|generic| generic.name.as_str()).zip(args).collect();
        if def.cases.is_empty() {
            let (lines, made) = self.fields(def, &def.fields, &given, "    ")?;
            return Some(format!("{lines}    return {written}({made})\n"));
        }
        let mut body = format!("    mut kind = fennec_test_random(ref state, {})\n", def.cases.len());
        // One that holds itself stops somewhere: deep down, it's a case that doesn't.
        let (holding, ending): (Vec<usize>, Vec<usize>) = (0..def.cases.len()).partition(|at| {
            let fields = def.cases.get(*at).map(|case| case.fields.as_slice()).unwrap_or_default();
            fields
                .iter()
                .filter_map(|field| field.ty.as_ref())
                .any(|ty| self.holds(ty, name, &mut Vec::new()))
        });
        if !holding.is_empty() && !ending.is_empty() {
            let _ =
                writeln!(body, "    if depth > {DEEP}:\n        kind = {ending:?}[kind % {}]", ending.len());
        }
        let last = def.cases.len() - 1;
        for (at, case) in def.cases.iter().enumerate() {
            let indent = if at == last { "    " } else { "        " };
            let (lines, made) = self.fields(def, &case.fields, &given, indent)?;
            let made = if case.fields.is_empty() { String::new() } else { format!("({made})") };
            if at < last {
                let _ = writeln!(body, "    if kind == {at}:");
            }
            let _ = writeln!(body, "{lines}{indent}return .{}{made}", case.name);
        }
        Some(body)
    }

    /// Whether each value of `ty` can hold one of the type called `name`, however deep the value is
    /// in others: a list may be empty and an optional None, so what they'd hold doesn't count.
    fn holds(&self, ty: &TypeExpr, name: &str, seen: &mut Vec<String>) -> bool {
        if ty.optional || matches!(ty.name.as_str(), "list" | "set" | "dict") {
            return false;
        }
        if ty.name == name {
            return true;
        }
        if ty.args.iter().any(|arg| self.holds(arg, name, seen)) {
            return true;
        }
        if seen.contains(&ty.name) {
            return false;
        }
        seen.push(ty.name.clone());
        let within: Vec<&TypeExpr> = self
            .module
            .items
            .iter()
            .flat_map(|item| match item {
                Item::TypeAlias { name, ty: stands_for, .. } if *name == ty.name => vec![stands_for],
                Item::Struct(def) | Item::Enum(def) | Item::Error(def) if def.name == ty.name => {
                    let cases = def.cases.iter().flat_map(|case| &case.fields);
                    def.fields.iter().chain(cases).filter_map(|field| field.ty.as_ref()).collect()
                }
                _ => Vec::new(),
            })
            .collect();
        within.into_iter().any(|ty| self.holds(ty, name, seen))
    }

    /// Lines that make a value for each field with a type, and the arguments that pass them on. A
    /// `where` rule could refuse what's made, so a type with one isn't made here.
    fn fields(
        &mut self,
        def: &TypeDef,
        fields: &[Field],
        given: &HashMap<&str, &TypeExpr>,
        indent: &str,
    ) -> Option<(String, String)> {
        let mut lines = String::new();
        let mut args = Vec::with_capacity(fields.len());
        for field in fields {
            if keeps_its_default(field) {
                continue;
            }
            if field.rule.is_some() {
                self.unmade.get_or_insert_with(|| shown(&def.name));
                return None;
            }
            let Some(ty) = &field.ty else { continue };
            let inner = self.function_for(&with_given(ty, given))?;
            let _ = writeln!(lines, "{indent}field_{} = {inner}(ref state, depth + 1)", field.name);
            args.push(format!("{0}=field_{0}", field.name));
        }
        Some((lines, args.join(", ")))
    }
}

/// The fields a value is made with, and the type of each where the type's parameters are `given`.
fn typed_fields<'f>(fields: &'f [Field], given: &HashMap<&str, &TypeExpr>) -> Vec<(&'f str, TypeExpr)> {
    let typed = |field: &'f Field| Some((field.name.as_str(), with_given(field.ty.as_ref()?, given)));
    fields.iter().filter(|field| !keeps_its_default(field)).filter_map(typed).collect()
}

/// Whether a field starts as its default in every value made here: a `_` field, private to its
/// type's file, whose methods count on what it holds, or one with `@skip`.
fn keeps_its_default(field: &Field) -> bool {
    field.is_skipped() && field.default.is_some()
}

/// `module` with the type of every field written out, where a field says only its default, as
/// `hp = 100` does, or None when no test of `tests` takes inputs or no field is missing its type.
/// It's only to make inputs by: a field is made as its type says, and without one was always its
/// default, so a test tried the same value every time.
pub(crate) fn with_field_types(module: &Module, tests: &[&TestDef]) -> Option<Module> {
    let untyped = |fields: &[Field]| {
        fields.iter().any(|field| field.ty.is_none() && field.default.is_some() && !keeps_its_default(field))
    };
    let missing = |item: &Item| match item {
        Item::Struct(def) | Item::Enum(def) | Item::Error(def) => {
            untyped(&def.fields) || def.cases.iter().any(|case| untyped(&case.fields))
        }
        _ => false,
    };
    if tests.iter().all(|test| test.inputs.is_empty()) || !module.items.iter().any(missing) {
        return None;
    }
    let signatures = fennec_check::check_to_emit(module).ok()?;
    let mut typed = module.clone();
    let write = |fields: &mut [Field], types: &[(String, fennec_check::Type)]| {
        for field in fields.iter_mut().filter(|field| field.ty.is_none()) {
            let found = types.iter().find(|(name, _)| *name == field.name);
            field.ty = found.and_then(|(_, ty)| ty.written(field.span));
        }
    };
    for item in &mut typed.items {
        let (Item::Struct(def) | Item::Enum(def) | Item::Error(def)) = item else { continue };
        if let Some(found) = signatures.structure(&def.name).or_else(|| signatures.error_type(&def.name)) {
            write(&mut def.fields, &found.fields);
        }
        let Some(found) = signatures.enumeration(&def.name) else { continue };
        for case in &mut def.cases {
            if let Some((_, types)) = found.cases.iter().find(|(name, _)| *name == case.name) {
                write(&mut case.fields, types);
            }
        }
    }
    Some(typed)
}

/// Lines that add to `options` each value of the type itself that `part`, a `ty`, holds: a tree's
/// branches, which `own` says are trees.
fn held_inside(part: &str, ty: &TypeExpr, own: &dyn Fn(&TypeExpr) -> bool, indent: &str) -> String {
    match (ty.name.as_str(), ty.args.as_slice(), ty.optional) {
        ("list", [item], false) if own(item) && !item.optional => {
            format!("{indent}options.extend({part})\n")
        }
        (_, _, false) if own(ty) => format!("{indent}options.append({part})\n"),
        (_, _, true) if own(ty) => {
            format!("{indent}if {part} is not None:\n{indent}    options.append({part})\n")
        }
        _ => String::new(),
    }
}

/// The start of a loop that adds each item to `items`.
const EACH: &str = "    for _ in range(fennec_test_length(ref state, depth)):\n";

/// The body that makes a whole number of the sized type `name`: its least and its most now and then,
/// and otherwise one of the `(count, below)`: one of `count` whole numbers, from `below` under 0.
fn sized(name: &str, least: &str, most: &str, (count, below): (u32, u32)) -> String {
    format!(
        "    kind = fennec_test_random(ref state, 10)\n    if kind == 0:\n        return {name}({least})\n    if kind == 1:\n        return {name}({most})\n    return {name}(fennec_test_random(ref state, {count}) - {below})\n"
    )
}

#[cfg(test)]
mod tests {
    use super::Inputs;

    /// What makes and shrinks every kind of input checks as Fennec of 2026-11-11: each `def` that
    /// gives a value says `return` and a length is `len(x)`, so a test's generated code never stops
    /// building on a refused old form.
    #[test]
    fn what_it_writes_is_in_the_new_forms() {
        let source = "\
struct Point:
    x: int
    label: str
    others: list[Point]
    above: Point?
    _seen = list[int]()

enum Shape:
    Dot
    Circle(radius: float)
    Line(start: Point, end: Point)

enum Tree[T]:
    Fork(left: Tree[T], right: Tree[T], extra: Tree[T])
    Leaf(value: T)

error Lost:
    at: int?

type Either = int | str
";
        let module = fennec_syntax::parse(source).unwrap();
        let mut inputs = Inputs::new(&module);
        let types = [
            "int",
            "float",
            "bool",
            "str",
            "list[int]",
            "list[str]",
            "(int, str)",
            "int?",
            "Point",
            "Shape",
            "u8",
            "i16",
            "u64",
            "f32",
            "bytes",
            "set[str]",
            "dict[int, Shape]",
            "array[float, 3]",
            "Tree[Point]",
            "Lost",
            "Either",
            "list[(int | Point)?]",
            "(int | bool | list[Point])?",
            "list[int] | dict[str, int]",
        ];
        for ty in types {
            let test = format!("test \"t\" for a: {ty}:\n    pass\n");
            let parsed = fennec_syntax::parse(&test).unwrap();
            let Some(fennec_syntax::Item::Test(test)) = parsed.items.first() else { panic!("no test") };
            let wanted = test.inputs.first().and_then(|input| input.ty.as_ref()).unwrap();
            assert!(inputs.function_for(wanted).is_some(), "{ty}");
            assert!(inputs.simpler_for(wanted).is_some(), "{ty}");
        }
        let written = format!("{source}\n{}", inputs.source());
        assert!(!written.contains(".len()") && !written.contains(".abs()"), "{written}");
        let mut sources = fennec_syntax::Sources::new();
        let base = sources.add("inputs.fen", &written);
        let mut checked = fennec_syntax::parse_at(&written, base).unwrap();
        fennec_check::check_to_build(&mut checked).map_err(|found| format!("{found:?}\n{written}")).unwrap();
    }

    #[test]
    fn it_leaves_what_it_cannot_make() {
        let source = "\
struct Ruled:
    x: int where x > 0

struct Boxed[T]:
    value: T

enum Holds:
    One(inner: Ruled)

test \"t\" for a: Ruled:
    pass
";
        let module = fennec_syntax::parse(source).unwrap();
        for (ty, unmade) in [
            ("Ruled", "Ruled"),
            ("Boxed[Holds]", "Ruled"),
            ("Unknown", "Unknown"),
            ("dict[int, Deque[int]]", "Deque"),
            ("(int) -> bool", "(int) -> bool"),
        ] {
            let test = format!("test \"t\" for a: {ty}:\n    pass\n");
            let parsed = fennec_syntax::parse(&test).unwrap();
            let Some(fennec_syntax::Item::Test(test)) = parsed.items.first() else { panic!("no test") };
            let wanted = test.inputs.first().and_then(|input| input.ty.as_ref()).unwrap();
            let mut inputs = Inputs::new(&module);
            assert_eq!(inputs.function_for(wanted), None, "{ty}");
            assert_eq!(inputs.unmade().as_deref(), Some(unmade), "{ty}");
        }
    }
}
