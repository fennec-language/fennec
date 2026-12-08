//! Runtime values. Collections, strings and struct values are reference counted and copied
//! only when changed while shared, which is how Fennec's value semantics stay cheap.

use std::rc::Rc;

#[derive(Clone, Debug)]
pub(crate) enum Value {
    /// What a function returns when it has nothing to return.
    Unit,
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(Rc<str>),
    /// Binary data, each byte from 0 to 255.
    Bytes(Rc<[u8]>),
    List(Rc<Vec<Value>>),
    /// A list native code packed into flat memory. The runtime unpacks it to use it.
    Packed(Rc<crate::packed::Packed>),
    /// A native value, not yet looked inside, as native code's temporaries and cells hold it.
    /// The runtime expands a temporary before it uses one, so it never looks inside this.
    Lent(Rc<Lent>),
    Tuple(Rc<Vec<Value>>),
    /// A dict keeps insertion order.
    Dict(Rc<crate::pairs::Pairs>),
    Set(Rc<Vec<Value>>),
    /// A struct, an error, or an enum case.
    Instance(Rc<Instance>),
    Ok(Rc<Value>),
    Err(Rc<Value>),
    Table(Rc<Table>),
    Id(Id),
    Capability(Capability),
    /// A capability narrowed with `only`, which reaches less than the whole capability.
    Limited(Rc<crate::limits::Limited>),
}

/// One owner of a block native code holds, let go when the last copy of this is dropped.
#[derive(Debug)]
pub(crate) struct Lent {
    pub(crate) address: u64,
}

thread_local! {
    /// Blocks whose `Lent` was dropped, for the runtime to let go of when it's next ready.
    static LET_GO: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
}

impl Drop for Lent {
    fn drop(&mut self) {
        // Dropping can happen while the runtime is busy, so this only makes a note of it.
        let address = self.address;
        let _ = LET_GO.try_with(|let_go| let_go.borrow_mut().push(address));
    }
}

/// The blocks to let go of, leaving none.
pub(crate) fn blocks_let_go() -> Vec<u64> {
    LET_GO.try_with(std::cell::RefCell::take).unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Capability {
    Stdout,
    Fs,
    Clock,
    Args,
    Stdin,
    Process,
    Entropy,
    Net,
    Env,
    Signals,
    Stderr,
}

#[derive(Clone, Debug)]
pub(crate) struct Instance {
    pub(crate) type_name: Rc<str>,
    /// The case, for an enum value.
    pub(crate) case: Option<Rc<str>>,
    pub(crate) fields: Vec<(Rc<str>, Value)>,
    pub(crate) is_error: bool,
    /// The error this one was raised `from`, if any.
    pub(crate) cause: Option<Value>,
    /// An error's notes, last added last, which print under it when it reaches `main`. Kept
    /// apart from its fields, so `==`, printing, `match` and saving never see them. `None`
    /// until a note is added.
    pub(crate) notes: Option<Rc<Vec<Rc<str>>>>,
}

impl Instance {
    fn of(type_name: &str, fields: Vec<(&str, Value)>, is_error: bool) -> Instance {
        Instance {
            type_name: Rc::from(type_name),
            case: None,
            fields: fields.into_iter().map(|(name, value)| (Rc::from(name), value)).collect(),
            is_error,
            cause: None,
            notes: None,
        }
    }
}

impl Instance {
    pub(crate) fn field(&self, name: &str) -> Option<&Value> {
        self.fields.iter().find(|(field, _)| field.as_ref() == name).map(|(_, value)| value)
    }
}

/// Slots that hand out IDs, so a stale ID never finds the wrong thing: each slot keeps the tag of
/// the `Id` it handed out, a new one for every item added, or 0 once it's taken out, so no two
/// items in any copy of any `Table` ever have the same `Id` (#2424).
#[derive(Clone, Debug, Default)]
pub(crate) struct Table {
    pub(crate) slots: Vec<Slot>,
}

/// The next tag. Tags count up from 1 for the whole run and are never used again; a 64-bit count
/// can't run out.
static NEXT_TAG: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

thread_local! {
    /// This thread's run of tags, for native code: the next to hand out and where the run ends, both
    /// 0 until native code takes its first run from `NEXT_TAG`. Nothing here reads or writes it.
    static TAG_RUN: [std::cell::Cell<u64>; 2] = const { [std::cell::Cell::new(0), std::cell::Cell::new(0)] };
}

/// Where this thread's run of tags is: two words, the next tag and where the run ends, which stay
/// where they are while the thread runs.
pub(crate) fn tag_run() -> usize {
    TAG_RUN.with(|run| std::ptr::from_ref(run).addr())
}

/// Where the count of tags is, for native code to take one with an atomic add of its own, the old
/// value being the tag, as `new_tag` takes one: no call an item added to a `Table`.
pub(crate) fn tag_count() -> usize {
    std::ptr::from_ref(&NEXT_TAG).addr()
}

/// A tag no item has had.
pub(crate) fn new_tag() -> u64 {
    NEXT_TAG.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Maps are the same when the same slots hold the same items, as `==` has it: where one's looking for
/// a free slot, and the tags its `Id`s were handed out with, are no part of it.
impl PartialEq for Table {
    fn eq(&self, other: &Table) -> bool {
        self.slots.len() == other.slots.len()
            && self.slots.iter().zip(&other.slots).all(|(one, another)| one.value == another.value)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Slot {
    /// The tag of the `Id` handed out for its item, or 0 once it's taken out.
    pub(crate) tag: u64,
    pub(crate) value: Option<Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Id {
    /// A `u32`, so an `Id` with its tag is as big as a `Value`'s other contents and no bigger.
    pub(crate) slot: u32,
    pub(crate) generation: u32,
    /// The tag of the `Table` that handed it out.
    pub(crate) tag: u64,
}

// An `Id` stays as big as a `str`'s handle, so holding one doesn't make every `Value` bigger.
const _: () = assert!(size_of::<Id>() == 16);

impl Id {
    pub(crate) fn new(slot: usize, generation: u32, tag: u64) -> Id {
        Id { slot: u32::try_from(slot).unwrap_or(u32::MAX), generation, tag }
    }

    /// Where its slot is.
    pub(crate) fn at(self) -> usize {
        self.slot as usize
    }

    /// Its slot and generation in one number, as native code holds them: the slot in the high 32
    /// bits, and the generation in the low 32.
    pub(crate) fn key(self) -> u64 {
        (u64::from(self.slot) << 32) | u64::from(self.generation)
    }

    pub(crate) fn from_key(key: u64, tag: u64) -> Id {
        let slot = u32::try_from(key >> 32).unwrap_or(u32::MAX);
        let generation = u32::try_from(key & u64::from(u32::MAX)).unwrap_or(u32::MAX);
        Id { slot, generation, tag }
    }
}

impl Table {
    pub(crate) fn new(slots: Vec<Slot>) -> Table {
        Table { slots }
    }

    /// The item `id` names: its slot holds the tag it was handed out with.
    pub(crate) fn get(&self, id: Id) -> Option<&Value> {
        self.slots
            .get(id.at())
            .filter(|slot| id.tag != 0 && slot.tag == id.tag)
            .and_then(|slot| slot.value.as_ref())
    }

    /// Live entries, in slot order.
    pub(crate) fn entries(&self) -> impl Iterator<Item = (Id, &Value)> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(at, slot)| slot.value.as_ref().map(|value| (Id::new(at, 0, slot.tag), value)))
    }
}

/// How two floats order: as numbers, with `0.0` the same as `-0.0`, and NaN after everything and
/// the same as any other NaN, so its sign can't change a result.
pub(crate) fn float_order(a: f64, b: f64) -> std::cmp::Ordering {
    match (a.is_nan(), b.is_nan()) {
        (true, true) => std::cmp::Ordering::Equal,
        (true, false) => std::cmp::Ordering::Greater,
        (false, true) => std::cmp::Ordering::Less,
        (false, false) => a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal),
    }
}

/// Whether two floats are the same: equal as numbers, with `0.0` the same as `-0.0`, or both NaN.
#[expect(clippy::float_cmp, reason = "this is what equal means for a float in Fennec")]
pub(crate) fn floats_same(a: f64, b: f64) -> bool {
    a == b || (a.is_nan() && b.is_nan())
}

/// A float's bits as they hash and sort: the one form of each float that's equal to others.
pub(crate) fn float_key(x: f64) -> u64 {
    if x == 0.0 {
        0
    } else if x.is_nan() {
        f64::NAN.to_bits()
    } else {
        x.to_bits()
    }
}

impl Value {
    /// A struct of the standard library, with its fields in the order they're declared.
    pub(crate) fn made(type_name: &str, fields: Vec<(&str, Value)>) -> Value {
        Value::Instance(Rc::new(Instance::of(type_name, fields, false)))
    }

    /// An error of the standard library, with its fields in the order they're declared.
    pub(crate) fn made_error(type_name: &str, fields: Vec<(&str, Value)>) -> Value {
        Value::Instance(Rc::new(Instance::of(type_name, fields, true)))
    }

    /// A case of an error of the standard library, with its fields in the order they're declared.
    pub(crate) fn made_case(type_name: &str, case: &str, fields: Vec<(&str, Value)>) -> Value {
        let mut made = Instance::of(type_name, fields, true);
        made.case = Some(Rc::from(case));
        Value::Instance(Rc::new(made))
    }

    pub(crate) fn str(text: &str) -> Value {
        Value::Str(Rc::from(text))
    }

    pub(crate) fn list(items: Vec<Value>) -> Value {
        Value::List(Rc::new(items))
    }

    pub(crate) fn tuple(items: Vec<Value>) -> Value {
        Value::Tuple(Rc::new(items))
    }

    /// The value as the runtime uses it: a packed list unpacked, anything else as it is.
    pub(crate) fn unpacked(self) -> Value {
        match self {
            Value::Packed(packed) => packed.unpack(),
            other => other,
        }
    }

    pub(crate) fn is_failure(&self) -> bool {
        matches!(self, Value::Err(_))
    }

    pub(crate) fn type_name(&self) -> String {
        match self {
            Value::Unit => "nothing".to_owned(),
            Value::None => "None".to_owned(),
            Value::Bool(_) => "bool".to_owned(),
            Value::Int(_) => "int".to_owned(),
            Value::Float(_) => "float".to_owned(),
            Value::Str(_) => "str".to_owned(),
            Value::Bytes(_) => "bytes".to_owned(),
            Value::List(_) | Value::Packed(_) => "list".to_owned(),
            Value::Lent(_) => "value".to_owned(),
            Value::Tuple(_) => "tuple".to_owned(),
            Value::Dict(_) => "dict".to_owned(),
            Value::Set(_) => "set".to_owned(),
            Value::Instance(instance) => instance.type_name.to_string(),
            Value::Ok(_) | Value::Err(_) => "result".to_owned(),
            Value::Table(_) => "Table".to_owned(),
            Value::Id(_) => "Id".to_owned(),
            Value::Capability(Capability::Stdout) => "Stdout".to_owned(),
            Value::Capability(Capability::Fs) => "Fs".to_owned(),
            Value::Capability(Capability::Clock) => "Clock".to_owned(),
            Value::Capability(Capability::Args) => "Args".to_owned(),
            Value::Capability(Capability::Stdin) => "Stdin".to_owned(),
            Value::Capability(Capability::Process) => "Process".to_owned(),
            Value::Capability(Capability::Entropy) => "Entropy".to_owned(),
            Value::Capability(Capability::Net) => "Net".to_owned(),
            Value::Capability(Capability::Env) => "Env".to_owned(),
            Value::Capability(Capability::Signals) => "Signals".to_owned(),
            Value::Capability(Capability::Stderr) => "Stderr".to_owned(),
            Value::Limited(limited) => Value::Capability(limited.capability).type_name(),
        }
    }
}

impl PartialEq for Value {
    fn eq(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Unit, Value::Unit) | (Value::None, Value::None) => true,
            (Value::Lent(a), Value::Lent(b)) => a.address == b.address,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Float(a), Value::Float(b)) => floats_same(*a, *b),
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Bytes(a), Value::Bytes(b)) => a == b,
            (Value::List(a), Value::List(b)) | (Value::Tuple(a), Value::Tuple(b)) => a == b,
            (Value::Set(a), Value::Set(b)) => a.len() == b.len() && a.iter().all(|item| b.contains(item)),
            (Value::Dict(a), Value::Dict(b)) => {
                a.len() == b.len() && a.iter().all(|(key, value)| b.get(key) == Some(value))
            }
            (Value::Instance(a), Value::Instance(b)) => {
                a.type_name == b.type_name && a.case == b.case && a.fields == b.fields
            }
            (Value::Ok(a), Value::Ok(b)) | (Value::Err(a), Value::Err(b)) => a == b,
            (Value::Table(a), Value::Table(b)) => a == b,
            (Value::Id(a), Value::Id(b)) => a == b,
            (Value::Capability(a), Value::Capability(b)) => a == b,
            _ => false,
        }
    }
}

/// A copy of a value that no thread owns, as a test's fakes keep what the test scripted, for the
/// test's tasks to be answered with on their own threads too. It's made back into a `Value` on the
/// thread that's answered.
#[derive(Debug)]
pub(crate) enum Kept {
    Unit,
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(Box<str>),
    Bytes(Box<[u8]>),
    List(Vec<Kept>),
    Tuple(Vec<Kept>),
    Dict(Vec<(Kept, Kept)>),
    Set(Vec<Kept>),
    Instance(Box<KeptInstance>),
    Ok(Box<Kept>),
    Err(Box<Kept>),
    /// Each slot's tag and item.
    Table(Vec<(u64, Option<Kept>)>),
    Id(Id),
    Capability(Capability),
    Limited(Capability, Vec<Box<str>>),
}

/// An `Instance`, kept.
#[derive(Debug)]
pub(crate) struct KeptInstance {
    type_name: Box<str>,
    case: Option<Box<str>>,
    fields: Vec<(Box<str>, Kept)>,
    is_error: bool,
    cause: Option<Kept>,
    notes: Option<Vec<Box<str>>>,
}

impl Kept {
    /// A copy of `value` no thread owns. `None` for a native value not looked inside, which only
    /// a temporary holds, at its top: the runtime expands it before anything is given it.
    pub(crate) fn of(value: &Value) -> Option<Kept> {
        let all = |items: &[Value]| items.iter().map(Kept::of).collect::<Option<Vec<Kept>>>();
        Some(match value {
            Value::Unit => Kept::Unit,
            Value::None => Kept::None,
            Value::Bool(bool) => Kept::Bool(*bool),
            Value::Int(int) => Kept::Int(*int),
            Value::Float(float) => Kept::Float(*float),
            Value::Str(text) => Kept::Str(Box::from(text.as_ref())),
            Value::Bytes(bytes) => Kept::Bytes(Box::from(bytes.as_ref())),
            Value::List(items) => Kept::List(all(items)?),
            Value::Packed(packed) => return Kept::of(&packed.unpack()),
            Value::Lent(_) => return None,
            Value::Tuple(items) => Kept::Tuple(all(items)?),
            Value::Dict(pairs) => Kept::Dict(
                pairs
                    .iter()
                    .map(|(key, item)| Some((Kept::of(key)?, Kept::of(item)?)))
                    .collect::<Option<_>>()?,
            ),
            Value::Set(items) => Kept::Set(all(items)?),
            Value::Instance(instance) => Kept::Instance(Box::new(KeptInstance {
                type_name: Box::from(instance.type_name.as_ref()),
                case: instance.case.as_deref().map(Box::from),
                fields: instance
                    .fields
                    .iter()
                    .map(|(name, field)| Some((Box::from(name.as_ref()), Kept::of(field)?)))
                    .collect::<Option<_>>()?,
                is_error: instance.is_error,
                cause: match &instance.cause {
                    Some(cause) => Some(Kept::of(cause)?),
                    None => None,
                },
                notes: instance
                    .notes
                    .as_ref()
                    .map(|notes| notes.iter().map(|note| Box::from(note.as_ref())).collect()),
            })),
            Value::Ok(inner) => Kept::Ok(Box::new(Kept::of(inner)?)),
            Value::Err(inner) => Kept::Err(Box::new(Kept::of(inner)?)),
            Value::Table(table) => Kept::Table(
                table
                    .slots
                    .iter()
                    .map(|slot| {
                        let item = match &slot.value {
                            Some(item) => Some(Kept::of(item)?),
                            None => None,
                        };
                        Some((slot.tag, item))
                    })
                    .collect::<Option<_>>()?,
            ),
            Value::Id(id) => Kept::Id(*id),
            Value::Capability(capability) => Kept::Capability(*capability),
            Value::Limited(limited) => Kept::Limited(
                limited.capability,
                limited.allowed.iter().map(|allowed| Box::from(allowed.as_ref())).collect(),
            ),
        })
    }

    /// The value it's a copy of, owned by this thread.
    pub(crate) fn value(&self) -> Value {
        let all = |items: &[Kept]| items.iter().map(Kept::value).collect::<Vec<Value>>();
        match self {
            Kept::Unit => Value::Unit,
            Kept::None => Value::None,
            Kept::Bool(bool) => Value::Bool(*bool),
            Kept::Int(int) => Value::Int(*int),
            Kept::Float(float) => Value::Float(*float),
            Kept::Str(text) => Value::str(text),
            Kept::Bytes(bytes) => Value::Bytes(Rc::from(bytes.as_ref())),
            Kept::List(items) => Value::list(all(items)),
            Kept::Tuple(items) => Value::tuple(all(items)),
            Kept::Dict(pairs) => Value::Dict(Rc::new(crate::pairs::Pairs::from(
                pairs.iter().map(|(key, item)| (key.value(), item.value())).collect::<Vec<_>>(),
            ))),
            Kept::Set(items) => Value::Set(Rc::new(all(items))),
            Kept::Instance(instance) => Value::Instance(Rc::new(Instance {
                type_name: Rc::from(instance.type_name.as_ref()),
                case: instance.case.as_deref().map(Rc::from),
                fields: instance
                    .fields
                    .iter()
                    .map(|(name, field)| (Rc::from(name.as_ref()), field.value()))
                    .collect(),
                is_error: instance.is_error,
                cause: instance.cause.as_ref().map(Kept::value),
                notes: instance
                    .notes
                    .as_ref()
                    .map(|notes| Rc::new(notes.iter().map(|note| Rc::from(note.as_ref())).collect())),
            })),
            Kept::Ok(inner) => Value::Ok(Rc::new(inner.value())),
            Kept::Err(inner) => Value::Err(Rc::new(inner.value())),
            Kept::Table(slots) => Value::Table(Rc::new(Table::new(
                slots
                    .iter()
                    .map(|(tag, item)| Slot { tag: *tag, value: item.as_ref().map(Kept::value) })
                    .collect(),
            ))),
            Kept::Id(id) => Value::Id(*id),
            Kept::Capability(capability) => Value::Capability(*capability),
            Kept::Limited(capability, allowed) => Value::Limited(Rc::new(crate::limits::Limited {
                capability: *capability,
                allowed: allowed.iter().map(|allowed| Rc::from(allowed.as_ref())).collect(),
            })),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Id, Kept, Value};

    /// A value kept apart from its thread comes back the same, through every kind that holds others.
    #[test]
    fn a_kept_value_comes_back_the_same() {
        let error = Value::made_case("ProcessError", "Failed", vec![("code", Value::Int(2))]);
        let pairs = crate::pairs::Pairs::from(vec![(Value::str("a"), Value::Float(1.5))]);
        let value = Value::tuple(vec![
            Value::list(vec![
                Value::Unit,
                Value::None,
                Value::Bool(true),
                Value::Bytes(std::rc::Rc::from(&b"\x00\xff"[..])),
            ]),
            Value::Dict(std::rc::Rc::new(pairs)),
            Value::Set(std::rc::Rc::new(vec![Value::Int(-3)])),
            Value::Ok(std::rc::Rc::new(error.clone())),
            Value::Err(std::rc::Rc::new(error)),
            Value::Id(Id { slot: 1, generation: 2, tag: 3 }),
        ]);
        let kept = Kept::of(&value).expect("nothing native in it");
        let back = std::thread::spawn(move || kept).join().expect("the thread gave it back").value();
        assert_eq!(back, value);
    }

    /// An `Id`'s key packs its slot above its generation, and comes back the same.
    #[test]
    fn an_id_goes_through_its_key_unchanged() {
        let id = Id { slot: 7, generation: u32::MAX, tag: 3 };
        assert_eq!(id.key(), (7 << 32) | u64::from(u32::MAX));
        assert_eq!(Id::from_key(id.key(), 3), id);
    }
}
