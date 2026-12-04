//! How a value of each type is held: in LLVM's terms, and in memory the way the runtime lays it
//! out, with `fennec_layout` deciding. Numbers are a word each, a bool included.

use std::collections::BTreeMap;

use fennec_check::Type;
use fennec_layout::{Block, Layouts, ListItem, Ty, Written};
use fennec_rt::embed::dicts::Word;

const WORD: u32 = 8;

/// The name a tuple, optional, result or union goes by, laid out as a struct or enum of that
/// name, so that where one fits in memory, and what it holds on to, works as for any other type.
pub(crate) fn canon(ty: &Type) -> Type {
    match ty {
        // An array kept in place is a struct with a field for each item, named by its position.
        Type::Tuple(_) | Type::Generic(..) | Type::Errors(_) | Type::Array(..) | Type::Union(_) => {
            Type::Named(ty.to_string())
        }
        Type::Optional(inner) => Type::Named(format!("Option[{inner}]")),
        Type::Result(value, error) => Type::Named(format!("Result[{value}, {error}]")),
        // Every `Id` looks the same whatever it's of.
        Type::Id(_) => Type::Named("Id".to_owned()),
        Type::Table(item) => Type::Named(format!("Table[{item}]")),
        Type::List(item) => Type::List(Box::new(canon(item))),
        Type::Set(item) => Type::Set(Box::new(canon(item))),
        Type::Dict(key, value) => Type::Dict(Box::new(canon(key)), Box::new(canon(value))),
        other => other.clone(),
    }
}

/// As [`canon`], but an optional of a block, outside a list or dict, stays an optional: one
/// word, the block or null for `None`. `layouts` says which named types are blocks.
/// With no layouts, as the first is made, an optional of what's a block whatever the layouts say,
/// like a string or a list, is one word already, as it is in the finished layout: only an optional
/// of a named type waits to know whether that type is a block.
pub(crate) fn canon_in(layouts: Option<&Layouts>, ty: &Type) -> Type {
    if let Type::Optional(inner) = ty {
        let one_word = match layouts {
            Some(layouts) => one_word_optional(layouts, inner),
            None => always_a_block(inner),
        };
        if one_word {
            return Type::Optional(Box::new(canon(inner)));
        }
    }
    canon(ty)
}

/// Whether a value of this type is held by a block whatever the layouts say.
fn always_a_block(ty: &Type) -> bool {
    matches!(
        canon(ty),
        Type::Str | Type::List(_) | Type::Dict(..) | Type::Set(_) | Type::Bytes | Type::Buffer(_)
    )
}

/// Whether an optional of `inner` is one word, the address of the block `inner` is held by or null
/// for `None`, which it is when `inner` is held by a block. The one place this is decided, for the
/// layouts and every local alike, so a field and a local never hold the same optional two ways.
pub(crate) fn one_word_optional(layouts: &Layouts, inner: &Type) -> bool {
    Block::of(layouts.ty(&canon(inner))).is_some()
}

/// The definitions of the tuples, optionals and results a type mentions.
pub(crate) fn define_named(ty: &Type, layouts: Option<&Layouts>, out: &mut BTreeMap<String, Written>) {
    let field = |name: &str, ty: &Type| (name.to_owned(), canon_in(layouts, ty), None);
    match ty {
        Type::Tuple(items) => {
            for item in items {
                define_named(item, layouts, out);
            }
            let fields = items.iter().enumerate().map(|(at, item)| field(&format!("_{at}"), item)).collect();
            out.insert(ty.to_string(), Written::Struct(fields));
        }
        Type::Optional(inner) => {
            define_named(inner, layouts, out);
            let cases =
                vec![("None".to_owned(), Vec::new()), ("Some".to_owned(), vec![field("value", inner)])];
            out.insert(format!("Option[{inner}]"), Written::Enum(cases));
        }
        Type::Result(value, error) => {
            define_named(value, layouts, out);
            define_named(error, layouts, out);
            // A result of nothing holds nothing when it succeeds.
            let ok = if **value == Type::Unit { Vec::new() } else { vec![field("value", value)] };
            let cases = vec![("Ok".to_owned(), ok), ("Err".to_owned(), vec![field("error", error)])];
            out.insert(format!("Result[{value}, {error}]"), Written::Enum(cases));
        }
        // A union: a case for each member, by its place among them, holding the member. It's kept
        // in place like a plain enum, the case's number first, sized for its largest member.
        Type::Union(members) => {
            for member in members {
                define_named(member, layouts, out);
            }
            let cases =
                members.iter().map(|member| (member.to_string(), vec![field("value", member)])).collect();
            out.insert(ty.to_string(), Written::Enum(cases));
        }
        // One of several errors: a case for each, named for its type.
        Type::Errors(names) => {
            let held = |name: &String| (name.clone(), vec![field("error", &Type::Named(name.clone()))]);
            out.insert(ty.to_string(), Written::Enum(names.iter().map(held).collect()));
        }
        Type::Id(_) => {
            out.insert(
                "Id".to_owned(),
                // Its slot in the high 32 bits of `key` and its generation in the low 32, so an
                // `Id` is two words.
                Written::Struct(vec![field("key", &Type::Int), field("tag", &Type::Int)]),
            );
        }
        Type::Table(item) => {
            define_named(item, layouts, out);
            let fields = vec![
                field("items", &Type::List(item.clone())),
                // The tag of the `Id` each slot last handed out, or 0 where its item was taken out.
                field("slots", &Type::List(Box::new(Type::Int))),
                field("live", &Type::Int),
                field("free_from", &Type::Int),
            ];
            out.insert(format!("Table[{item}]"), Written::Struct(fields));
        }
        Type::Array(item, size) => {
            define_named(item, layouts, out);
            let fields = (0..*size).map(|at| field(&at.to_string(), item)).collect();
            out.insert(ty.to_string(), Written::Struct(fields));
        }
        Type::List(item) | Type::Set(item) => define_named(item, layouts, out),
        Type::Dict(key, value) => {
            define_named(key, layouts, out);
            define_named(value, layouts, out);
        }
        _ => {}
    }
}

/// How native code holds a value, for each sort of value the compiler builds so far.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Int,
    Float,
    /// A `u64`: its bits in a word, read as unsigned.
    U64,
    /// An `f32`: held as the `f64` that's exactly its value, rounded to an `f32` after each
    /// operation.
    F32,
    Bool,
    Unit,
    /// A capability: the address of a block saying what it may do, owned like any block. The
    /// whole ones are the runtime's, and never go.
    Cap,
    /// A plain struct, by its layout's number, in a slot of its own.
    Struct(u32),
    /// A plain enum, by its layout's number: the case's number, then its fields, a word each.
    Enum(u32),
    /// The address of a boxed struct's or enum's block, which something owns.
    Boxed(u32),
    /// The address of a list's block, which something owns.
    List(ListItem),
    /// The address of a string's block, which something owns; or its 24-byte header, when the
    /// layouts hold strings as headers.
    Str,
    /// The address of a block of `bytes`, which something owns.
    Bytes,
    /// A string as its block's address where strings are otherwise headers: how a dict holds one.
    TextBlock,
    /// An optional string where strings are headers: a header, all zero for `None`.
    MaybeText,
    /// The address of a dict's or set's block, which something owns, by what it holds.
    Dict(Word, Word),
    /// The address of a closure, which something owns: what it takes, and gives back.
    Closure(Vec<Kind>, Box<Kind>),
    /// The address of a generator's block, which something owns. Every generator's block starts
    /// the same way, so this needn't say which.
    Gen,
    /// An optional of a block: the block's address, or null for `None`.
    Maybe(Box<Kind>),
}

/// What a message names a kind as: the sort of Fennec value it holds, as a program would say it,
/// not how native code holds it.
impl std::fmt::Display for Kind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Kind::Int => f.write_str("int"),
            Kind::Float => f.write_str("float"),
            Kind::U64 => f.write_str("u64"),
            Kind::F32 => f.write_str("f32"),
            Kind::Bool => f.write_str("bool"),
            Kind::Unit => f.write_str("nothing"),
            Kind::Cap => f.write_str("capability"),
            Kind::Struct(_) => f.write_str("struct"),
            Kind::Enum(_) => f.write_str("enum"),
            Kind::Boxed(_) => f.write_str("struct or enum"),
            Kind::List(_) => f.write_str("list"),
            Kind::Str | Kind::TextBlock => f.write_str("str"),
            Kind::Bytes => f.write_str("bytes"),
            Kind::MaybeText => f.write_str("str?"),
            Kind::Dict(..) => f.write_str("dict or set"),
            Kind::Closure(..) => f.write_str("function"),
            Kind::Gen => f.write_str("generator"),
            Kind::Maybe(held) => write!(f, "{held}?"),
        }
    }
}

impl Kind {
    pub(crate) fn of(layouts: &Layouts, ty: &Type) -> Result<Kind, String> {
        if let Type::Arrow(params, returns) = ty {
            let params: Result<Vec<Kind>, String> =
                params.iter().map(|param| Kind::of(layouts, param)).collect();
            return Ok(Kind::Closure(params?, Box::new(Kind::of(layouts, returns)?)));
        }
        if let Type::Iterator(..) = ty {
            return Ok(Kind::Gen);
        }
        let held = layouts.ty(&canon_in(Some(layouts), ty));
        Kind::from_ty(layouts, held)
            .ok_or_else(|| format!("it uses a `{ty}`, which the compiler can't build yet"))
    }

    pub(crate) fn from_ty(layouts: &Layouts, ty: Ty) -> Option<Kind> {
        Some(match ty {
            Ty::Int => Kind::Int,
            Ty::Float => Kind::Float,
            Ty::U64 => Kind::U64,
            Ty::F32 => Kind::F32,
            Ty::Bool => Kind::Bool,
            Ty::Unit => Kind::Unit,
            Ty::Cap(_) => Kind::Cap,
            Ty::Struct(id) if layouts.get(id).is_some_and(|layout| layout.cases.is_none()) => {
                Kind::Struct(id)
            }
            Ty::Struct(id) => Kind::Enum(id),
            Ty::Boxed(id) => Kind::Boxed(id),
            Ty::List(item) => Kind::List(item),
            Ty::Str => Kind::Str,
            Ty::Bytes => Kind::Bytes,
            Ty::Gen => Kind::Gen,
            Ty::Dict(key, value) => Kind::Dict(key, value),
            Ty::Maybe(Block::Str) if layouts.text_headers() => Kind::MaybeText,
            Ty::Maybe(block) => Kind::Maybe(Box::new(Kind::from_ty(layouts, block.ty())?)),
            // A list's item that's a block of its own: what that block is.
            Ty::Block(id) => Kind::from_ty(layouts, layouts.block(id)?)?,
            _ => return None,
        })
    }

    /// Whether this is the address of a block with an owner count.
    pub(crate) fn counted(&self) -> bool {
        matches!(
            self,
            Kind::Cap
                | Kind::List(_)
                | Kind::Str
                | Kind::Bytes
                | Kind::TextBlock
                | Kind::MaybeText
                | Kind::Boxed(_)
                | Kind::Dict(..)
                | Kind::Closure(..)
                | Kind::Gen
                | Kind::Maybe(_)
        )
    }

    /// Whether this is held in memory and passed by address.
    pub(crate) fn in_memory(&self) -> bool {
        matches!(self, Kind::Struct(_) | Kind::Enum(_))
    }

    /// How LLVM holds it in a local's slot.
    pub(crate) fn slot(&self, layouts: &Layouts) -> String {
        match self {
            Kind::Bool => "i1".to_owned(),
            other => other.memory(layouts),
        }
    }

    /// How LLVM holds it inside a struct, tuple or list.
    pub(crate) fn memory(&self, layouts: &Layouts) -> String {
        match self {
            Kind::Int | Kind::Bool | Kind::U64 => "i64".to_owned(),
            Kind::Float | Kind::F32 => "double".to_owned(),
            Kind::Unit => "void".to_owned(),
            Kind::Str if layouts.text_headers() => crate::headers::HEADER.to_owned(),
            Kind::MaybeText => crate::headers::HEADER.to_owned(),
            Kind::Cap
            | Kind::List(_)
            | Kind::Str
            | Kind::Bytes
            | Kind::TextBlock
            | Kind::Boxed(_)
            | Kind::Dict(..)
            | Kind::Closure(..)
            | Kind::Gen
            | Kind::Maybe(_) => "ptr".to_owned(),
            Kind::Enum(id) => format!("[{} x i64]", layouts.get(*id).map_or(1, |layout| layout.size / WORD)),
            Kind::Struct(id) => {
                format!("%\"s.{}\"", layout_named(layouts, *id))
            }
        }
    }

    /// How many bytes it takes up inside something else.
    pub(crate) fn size(&self, layouts: &Layouts) -> u32 {
        match self {
            Kind::Unit => 0,
            // A struct with no words is none in place, whatever its layout's size, which is a word at
            // least (#2854).
            Kind::Struct(id) | Kind::Enum(id) => layouts.words_held(*id) * WORD,
            Kind::Str if layouts.text_headers() => 3 * WORD,
            Kind::MaybeText => 3 * WORD,
            _ => WORD,
        }
    }
}

/// The symbol a list item's kind has its number under.
pub(crate) fn element_symbol(layouts: &Layouts, item: ListItem) -> String {
    match item {
        ListItem::Int => "e_int".to_owned(),
        ListItem::Float => "e_float".to_owned(),
        ListItem::Bool => "e_bool".to_owned(),
        ListItem::U64 => "e_u64".to_owned(),
        ListItem::F32 => "e_f32".to_owned(),
        ListItem::Struct(id) => format!("e_s_{}", layout_named(layouts, id)),
        ListItem::Str => "e_str".to_owned(),
        ListItem::Boxed(id) => format!("e_b_{}", layout_named(layouts, id)),
        // Named by what it holds, so the name stays the same while the program's numbering moves.
        ListItem::Block(id) => format!("e_k_{}", block_named(layouts, id)),
    }
}

/// A name for a type that stays the same while the program's numbering moves, for a symbol that
/// modules share: each layout by its name, and each kind of block by what it holds, all the way
/// down. A layout's number follows the order of the program's definitions, and a kind of block's
/// the order each was first asked for, so a symbol holding either named another type once a type
/// was added before it, or a module was written before another.
pub(crate) fn ty_named(layouts: &Layouts, ty: Ty) -> String {
    match ty {
        Ty::Struct(id) => format!("Struct({})", layout_named(layouts, id)),
        Ty::Boxed(id) => format!("Boxed({})", layout_named(layouts, id)),
        Ty::Dict(key, value) => format!("Dict({},{})", word_named(layouts, key), word_named(layouts, value)),
        Ty::List(item) => format!("List({})", item_named(layouts, item)),
        Ty::Maybe(block) => format!("Maybe({})", block_kind_named(layouts, block)),
        Ty::Block(id) => block_named(layouts, id),
        other => format!("{other:?}"),
    }
}

/// [`ty_named`] for a dict's key or value word.
pub(crate) fn word_named(layouts: &Layouts, word: Word) -> String {
    match word {
        Word::Plain(id) => format!("Plain({})", layout_named(layouts, id)),
        Word::Block(id) => format!("Block({})", block_named(layouts, id)),
        Word::InPlace(number) => match layouts.dict_value(number) {
            Some(Ty::Struct(id)) => format!("InPlace({})", layout_named(layouts, id)),
            Some(value) => format!("InPlace({value:?})"),
            None => format!("InPlace(#{number})"),
        },
        other => format!("{other:?}"),
    }
}

/// [`ty_named`] for a list's item.
fn item_named(layouts: &Layouts, item: ListItem) -> String {
    match item {
        ListItem::Struct(id) => format!("Struct({})", layout_named(layouts, id)),
        ListItem::Boxed(id) => format!("Boxed({})", layout_named(layouts, id)),
        ListItem::Block(id) => format!("Block({})", block_named(layouts, id)),
        other => format!("{other:?}"),
    }
}

/// [`ty_named`] for what an optional held in one word holds.
fn block_kind_named(layouts: &Layouts, block: Block) -> String {
    match block {
        Block::Boxed(id) => format!("Boxed({})", layout_named(layouts, id)),
        Block::List(item) => format!("List({})", item_named(layouts, item)),
        Block::Dict(key, value) => {
            format!("Dict({},{})", word_named(layouts, key), word_named(layouts, value))
        }
        other => format!("{other:?}"),
    }
}

/// The type a kind of block holds, by [`ty_named`].
fn block_named(layouts: &Layouts, id: u32) -> String {
    layouts.block(id).map_or_else(|| format!("#{id}"), |held| ty_named(layouts, held))
}

/// A layout by its name, or by its number if it has none: a bug, but never one that gives two
/// layouts one name, so two symbols one definition.
pub(crate) fn layout_named(layouts: &Layouts, id: u32) -> std::borrow::Cow<'_, str> {
    layouts.get(id).map_or_else(|| format!("#{id}").into(), |layout| layout.name.as_str().into())
}

/// The line defining a plain struct's type, and those of the structs in it.
pub(crate) fn struct_definitions(layouts: &Layouts, id: u32, out: &mut Vec<String>) {
    let Some(layout) = layouts.get(id) else { return };
    // An array's items, as LLVM's own array of them: one type however many there are.
    if is_array(layout)
        && let Some(first) = layout.fields.first()
    {
        definitions_inside(layouts, first.ty, out);
        let item =
            Kind::from_ty(layouts, first.ty).map_or_else(|| "i64".to_owned(), |kind| kind.memory(layouts));
        out.push(format!("%\"s.{}\" = type {{ [{} x {item}] }}\n", layout.name, layout.fields.len()));
        return;
    }
    let mut fields = Vec::with_capacity(layout.fields.len());
    for field in &layout.fields {
        definitions_inside(layouts, field.ty, out);
        fields.push(
            Kind::from_ty(layouts, field.ty).map_or_else(|| "i64".to_owned(), |kind| kind.memory(layouts)),
        );
    }
    out.push(format!("%\"s.{}\" = type {{ {} }}\n", layout.name, fields.join(", ")));
}

/// The lines defining the structs a field held in place needs: the struct's own, or, for an enum
/// in place, those of the structs its cases hold. An enum is words with no type of its own, so a
/// struct only ever held inside one, like the `Inner` of an `Inner?`, is found through it. Types
/// held in place never hold themselves, so this ends.
fn definitions_inside(layouts: &Layouts, ty: Ty, out: &mut Vec<String>) {
    let Ty::Struct(inner) = ty else { return };
    match layouts.get(inner).map(|layout| layout.cases.is_some()) {
        Some(false) => struct_definitions(layouts, inner, out),
        Some(true) => case_definitions(layouts, inner, out),
        None => {}
    }
}

/// The lines defining the structs held in place in an enum's cases, and inside those.
pub(crate) fn case_definitions(layouts: &Layouts, id: u32, out: &mut Vec<String>) {
    let cases = layouts.get(id).and_then(|layout| layout.cases.as_ref());
    for field in cases.into_iter().flatten().flat_map(|case| &case.fields) {
        definitions_inside(layouts, field.ty, out);
    }
}

/// Whether a layout is an array kept in place: a field for each item, `0` first.
pub(crate) fn is_array(layout: &fennec_layout::Layout) -> bool {
    layout.name.starts_with("array[") && layout.cases.is_none()
}
