//! Lists packed into flat memory: lists of ints, floats or bools, or of structs and enums
//! made only of those, stored one machine word per number, a struct's fields one after
//! another. An enum is its case's number, then that case's fields, then zeros up to the
//! size of its biggest case. Native code reads and changes them in place. As a `Value` they're
//! ordinary lists, unpacked whenever the runtime uses one.

use std::rc::Rc;

use crate::value::{Instance, Value};

/// A struct's or case's fields, in the order they're written.
pub type Fields = Vec<(Rc<str>, Element)>;

/// What a packed list's items are.
#[derive(Clone, Debug, PartialEq)]
pub enum Element {
    Int,
    Float,
    Bool,
    /// A `u64`, its bits in a word: shown unsigned.
    U64,
    /// An `f32`, in a word as the `f64` that's exactly its value: shown as the shortest text that
    /// reads back as that `f32`.
    F32,
    /// A struct, with its fields in the order they're written, or a tuple laid out as one: its
    /// items are its fields, `_0` and on, and as a `Value` it's a `Value::Tuple`.
    Struct {
        name: Rc<str>,
        fields: Fields,
        tuple: bool,
    },
    /// A boxed value inside another, by the address of its block, with the number of
    /// the block's shape. Packed lists never hold these.
    Boxed(usize),
    /// A string inside a boxed value, by the address of its block. Packed lists never hold
    /// these either.
    Str,
    /// A string held in place as its 24-byte header: up to 23 bytes of text, or a block's
    /// address (see `embed::text`). Packed lists never hold these.
    Text,
    /// A `Value` inside a boxed value, by the address of a cell holding it. Packed lists never
    /// hold these either.
    Object,
    /// A list inside a boxed value, by the address of its block, with the kind of its items.
    /// Packed lists never hold these either.
    List(Rc<Element>),
    /// A list the same way, with the number in `Tables::elements` of the kind of its items, for
    /// a type that holds itself through a list: the number is where the description stops
    /// going round. Packed lists never hold these either.
    ListOf(usize),
    /// An optional of something held by the address of a block: the address, or 0 for
    /// `None`. There's no block for `Some`. Packed lists never hold these.
    Maybe(Rc<Element>),
    /// An enum, with each case's fields in the order they're written, taking `words`
    /// words.
    Enum {
        name: Rc<str>,
        cases: Vec<(Rc<str>, Fields)>,
        words: usize,
    },
}

/// The field holding a `shared` value's lock, last in its cell, which is never shown or read.
pub const LOCK: &str = "\u{1}lock";

/// The field holding an error's notes, a `list[str]` that's 0 until one's added: last in an
/// error struct's layout, and first in each case of an error enum's, so it's at one place
/// whatever the case. Like `LOCK`, it's never shown, compared, matched or saved.
pub const NOTES: &str = "\0notes";

/// Whether a field is one a layout keeps for itself, which a program never sees.
pub fn hidden(field: &str) -> bool {
    field == LOCK || field == NOTES
}

/// How the first field of a generator's block is named: this, then the type it's shown as.
pub const RESUME: &str = "\0resume ";

/// The first field of a closure's block.
pub const CODE: &str = "\0code";

/// Whether a struct's or a case's field is shown when the value is printed: not one the layout
/// keeps for itself, and not a `_` one, private to its type's file, which printing would show to
/// code anywhere.
pub fn shown(field: &str) -> bool {
    !hidden(field) && !field.starts_with('_')
}

impl Element {
    /// How many words one item takes.
    pub fn words(&self) -> usize {
        match self {
            Element::Struct { fields, .. } => fields.iter().map(|(_, field)| field.words()).sum(),
            Element::Enum { words, .. } => *words,
            Element::Text => 3,
            element if element.is_optional_text() => 3,
            _ => 1,
        }
    }

    /// Whether this is an optional string held as a string's header, where all three words
    /// zero means `None`: no real string is that, since the empty string is inline.
    pub fn is_optional_text(&self) -> bool {
        matches!(self, Element::Maybe(inner) if **inner == Element::Text)
    }

    /// Whether a message of this kind is flat, to go between threads as its words with a copy of
    /// each block they name: numbers, bools, strings, bytes, optional strings, and structs and
    /// enums of those, an enum when every case's fields are. Each block such a value names holds
    /// only bytes. This is the one place it's decided, for the runtime's channels and for the
    /// compiler that hands them messages.
    pub fn is_flat_message(&self) -> bool {
        match self {
            Element::Int
            | Element::Float
            | Element::Bool
            | Element::U64
            | Element::F32
            | Element::Text
            | Element::Str => true,
            Element::Boxed(shape) => u64::try_from(*shape) == Ok(crate::embed::heap::BYTES_SHAPE),
            Element::Maybe(inner) => matches!(**inner, Element::Text | Element::Str),
            Element::Struct { fields, .. } => fields.iter().all(|(_, field)| field.is_flat_message()),
            Element::Enum { cases, .. } => {
                cases.iter().all(|(_, fields)| fields.iter().all(|(_, field)| field.is_flat_message()))
            }
            _ => false,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Packed {
    pub(crate) element: Rc<Element>,
    pub(crate) words: Vec<u64>,
    /// How many words one item takes, worked out once.
    pub(crate) stride: usize,
}

impl Packed {
    /// A list's items packed, if every one is the kind of item expected. Items of no words, as
    /// structs with no fields, aren't: packed, they'd be no words, which says nothing of how many
    /// there are (#2911).
    pub(crate) fn pack(element: &Rc<Element>, items: &[Value]) -> Option<Packed> {
        if element.words() == 0 {
            return None;
        }
        let mut words = Vec::with_capacity(items.len() * element.words());
        for item in items {
            pack_item(element, item, &mut words)?;
        }
        Some(Packed::new(Rc::clone(element), words))
    }

    pub(crate) fn new(element: Rc<Element>, words: Vec<u64>) -> Packed {
        let stride = element.words().max(1);
        Packed { element, words, stride }
    }

    /// The list as a `Value` holds lists.
    pub(crate) fn unpack(&self) -> Value {
        let items = self
            .words
            .chunks(self.stride)
            .map(|chunk| unpack_item(&self.element, &mut chunk.iter()))
            .collect();
        Value::list(items)
    }
}

/// A float rounded to the nearest `f32`, held as the `f64` that's exactly it.
#[expect(clippy::cast_possible_truncation, reason = "rounding to an f32 is what's asked")]
pub(crate) fn as_f32(x: f64) -> f64 {
    f64::from(x as f32)
}

fn pack_item(element: &Element, item: &Value, words: &mut Vec<u64>) -> Option<()> {
    match (element, item) {
        // A `Value` holds a `u64` as an `int` of the same bits, and an `f32` as the float that's
        // exactly it.
        (Element::Int | Element::U64, Value::Int(n)) => words.push(u64::from_ne_bytes(n.to_ne_bytes())),
        (Element::Float, Value::Float(x)) => words.push(x.to_bits()),
        (Element::Bool, Value::Bool(b)) => words.push(u64::from(*b)),
        (Element::F32, Value::Float(x)) => words.push(as_f32(*x).to_bits()),
        (Element::Struct { name, fields, .. }, Value::Instance(instance))
            if instance.type_name == *name && instance.case.is_none() && !instance.is_error =>
        {
            for (field, element) in fields {
                pack_item(element, instance.field(field)?, words)?;
            }
        }
        (Element::Enum { name, cases, words: size }, Value::Instance(instance))
            if instance.type_name == *name && !instance.is_error =>
        {
            let case = instance.case.as_ref()?;
            let at = cases.iter().position(|(written, _)| written == case)?;
            let start = words.len();
            words.push(u64::try_from(at).ok()?);
            for (field, element) in &cases.get(at)?.1 {
                pack_item(element, instance.field(field)?, words)?;
            }
            words.resize(start + size, 0);
        }
        _ => return None,
    }
    Some(())
}

fn unpack_item<'w>(element: &Element, words: &mut dyn Iterator<Item = &'w u64>) -> Value {
    let word = |words: &mut dyn Iterator<Item = &'w u64>| words.next().copied().unwrap_or(0);
    match element {
        Element::Int | Element::U64 => Value::Int(i64::from_ne_bytes(word(words).to_ne_bytes())),
        Element::Float | Element::F32 => Value::Float(f64::from_bits(word(words))),
        Element::Bool => Value::Bool(word(words) != 0),
        element if element.is_optional_text() => {
            words.take(3).for_each(drop);
            Value::None
        }
        Element::Boxed(_)
        | Element::Str
        | Element::List(_)
        | Element::ListOf(_)
        | Element::Object
        | Element::Maybe(_) => {
            word(words);
            Value::None
        }
        Element::Text => {
            words.take(3).for_each(drop);
            Value::None
        }
        Element::Struct { name, fields, .. } => {
            let fields = fields
                .iter()
                .map(|(field, element)| (Rc::clone(field), unpack_item(element, words)))
                .collect();
            Value::Instance(Rc::new(Instance {
                type_name: Rc::clone(name),
                case: None,
                fields,
                is_error: false,
                cause: None,
                notes: None,
            }))
        }
        Element::Enum { name, cases, words: size } => {
            let mut mine = (&mut *words).take(*size);
            let at = usize::try_from(word(&mut mine)).unwrap_or(0);
            let (case, fields) = cases.get(at).or_else(|| cases.first()).cloned().unwrap_or_default();
            let fields = fields
                .iter()
                .map(|(field, element)| (Rc::clone(field), unpack_item(element, &mut mine)))
                .collect();
            let item = Value::Instance(Rc::new(Instance {
                type_name: Rc::clone(name),
                case: Some(case),
                fields,
                is_error: false,
                cause: None,
                notes: None,
            }));
            // Skip the words a smaller case leaves zero.
            mine.for_each(drop);
            item
        }
    }
}
