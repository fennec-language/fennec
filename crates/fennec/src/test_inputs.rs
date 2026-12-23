//! Inputs for property tests through LLVM, as ordinary Fennec functions a test calls, so building
//! them takes nothing but what any program takes. They draw the same values from the same seed, in
//! the same order, every run, so a test fails on the same inputs each time.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use fennec_syntax::rename::RENAMED;
use fennec_syntax::{Field, Item, KIT_MARK, Module, TypeDef, TypeExpr, written_type};

/// What the functions here are called until `crate::llvm_tests` gives them names no program can
/// write.
pub(crate) const PREFIX: &str = "fennec_test_";

/// The functions every type's function uses: the next random number below a limit, and how long a
/// string or list is, which is empty once it's deep inside another.
const SHARED: &str = "\
def fennec_test_random(ref state: int, limit: int) -> int:
    state = state * 48271 % 2147483647
    return state % limit

def fennec_test_length(ref state: int, depth: int) -> int:
    if depth > 2:
        return 0
    return fennec_test_random(ref state, 8)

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
        Inputs { module, made, simpler, source: SHARED.to_owned(), unmade: None }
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
        let body = match (ty.name.as_str(), ty.args.as_slice(), ty.optional) {
            // Toward 0: 0, half of it rounded toward 0, and one step nearer.
            ("int", [], false) => "    if value == 0:\n        return []\n    mut half = value // 2\n    if value < 0 and half * 2 != value:\n        half += 1\n    if value > 0:\n        return [0, half, value - 1]\n    return [0, half, value + 1]\n".to_owned(),
            ("bool", [], false) => "    if value:\n        return [False]\n    return []\n".to_owned(),
            ("str", [], false) => "    if len(value) == 0:\n        return []\n    return [\"\", value[0:len(value) - 1]]\n".to_owned(),
            // Empty, then each item left out in turn.
            ("list", [item], false) => {
                self.function_for(item)?;
                format!(
                    "    if len(value) == 0:\n        return []\n    mut options: list[{shown}] = [[]]\n    for skip in range(len(value)):\n        options.append(value[:skip] + value[skip + 1:])\n    return options\n"
                )
            }
            // Toward 0, as a whole number first.
            ("float", [], false) => "    if value == 0.0:\n        return []\n    if value % 1.0 == 0.0:\n        return [0.0]\n    whole = value - value % 1.0\n    if value < 0.0:\n        return [0.0, whole + 1.0]\n    return [0.0, whole]\n".to_owned(),
            // Tuples, structs and optionals have nothing simpler yet. Shrinking structs by their
            // fields is still to come.
            _ => {
                self.function_for(ty)?;
                "    return []\n".to_owned()
            }
        };
        let name = format!("{PREFIX}simpler_{}", self.simpler.len());
        self.simpler.insert(shown.clone(), name.clone());
        let _ = write!(self.source, "def {name}(value: {shown}) -> list[{shown}]:\n{body}\n");
        Some(name)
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
            ("str", []) => "    letters = \"abcdefghijklmnopqrstuvwxyz\"\n    mut text = \"\"\n    for _ in range(fennec_test_length(ref state, depth)):\n        text += letters[fennec_test_random(ref state, 26)]\n    return text\n".to_owned(),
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
        let alias = self.module.items.iter().find_map(|item| match item {
            Item::TypeAlias { name: alias, ty, .. } if alias == name && args.is_empty() => Some(ty),
            _ => None,
        });
        if let Some(stands_for) = alias {
            return Some(format!("    return {}(ref state, depth)\n", self.function_for(stands_for)?));
        }
        let Some(def) = self.declared(name, args).filter(|def| !def.shared) else {
            self.unmade.get_or_insert_with(|| shown(name));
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
