//! Capabilities for native code, as blocks. A plain capability has one block for each kind,
//! made the first time it's asked for and never freed. A capability narrowed with `only` has a
//! block of its own, owned like any other, holding the list of what it allows. Native code
//! carries a capability as its block's address, and the runtime reads from the block what the
//! capability may do, so passing one through native code can't widen it.
//!
//! A kind on its own, 0 to 10, still means that plain capability where one is taken: no
//! block's address is that small.

use std::rc::Rc;

use fennec_syntax::{Diagnostic, Span};

use super::heap::{CAPABILITY_SHAPE, NEVER_FREED_COUNT, read_block, text_address};
use super::{State, attempt, span, with};
use crate::limits::{CallWhole, Limited, narrowed};
use crate::packed::Element;
use crate::stdlib::fs::path_text;
use crate::value::{Capability, Value};

/// A capability's block: its owner count, its shape, its kind, and its list of what it
/// allows, which is 0 for a plain one.
const WORDS: usize = 4;

/// The kinds a capability word can be on its own, below any block's address.
const KINDS: i64 = 11;

/// The kind native code numbers a capability by, the inverse of `super::capability`.
fn kind_of(capability: Capability) -> i64 {
    match capability {
        Capability::Stdout => 0,
        Capability::Fs => 1,
        Capability::Clock => 2,
        Capability::Args => 3,
        Capability::Stdin => 4,
        Capability::Process => 5,
        Capability::Entropy => 6,
        Capability::Net => 7,
        Capability::Env => 8,
        Capability::Signals => 9,
        Capability::Stderr => 10,
    }
}

/// The block of a plain capability of `kind`, made the first time it's asked for.
fn plain(state: &mut State, kind: i64) -> i64 {
    let at = usize::try_from(kind.clamp(0, KINDS - 1)).unwrap_or(0);
    if let Some(address) = state.capabilities.get(at).copied().filter(|address| *address != 0) {
        return address;
    }
    let mut block = state.heap.fresh(WORDS);
    block.copy_from_slice(&[NEVER_FREED_COUNT, CAPABILITY_SHAPE, u64::try_from(at).unwrap_or(0), 0]);
    let address = i64::try_from(block.as_ptr().addr()).unwrap_or(0);
    // It lives for the rest of the run, like a literal, so it isn't counted as allocated.
    state.heap.adopt(&mut vec![block]);
    if state.capabilities.len() <= at {
        state.capabilities.resize(at + 1, 0);
    }
    if let Some(slot) = state.capabilities.get_mut(at) {
        *slot = address;
    }
    address
}

/// `fennec_capability_block(kind)`: the block of the plain capability of a kind, which
/// native code needn't count.
pub extern "C" fn block(kind: i64) -> i64 {
    with(|state| plain(state, kind))
}

/// `fennec_signals_listen()`: `main` was given `Signals`, so the signals that ask a program to stop
/// are caught from the start. Native code calls it only then, so a program that isn't given
/// `Signals` links none of what catching them takes, a thread and a socket pair among it. A
/// replay's stops come from its recording, so it catches nothing.
pub extern "C" fn signals_listen() {
    if !crate::replay::replaying() {
        crate::signals::listen();
    }
}

/// What a `Value` holds for a capability word: a kind, or a capability's block.
pub(super) fn value_of(state: &State, word: i64) -> Value {
    if (0..KINDS).contains(&word) {
        return Value::Capability(super::capability(word));
    }
    u64::try_from(word).map_or(Value::Unit, |address| read_block(state, address))
}

/// The value of a capability's block, which `read_block` gives for one.
pub(super) fn read(state: &State, block: &[u64]) -> Value {
    let kind = block.get(2).and_then(|kind| i64::try_from(*kind).ok()).unwrap_or(0);
    let capability = super::capability(kind);
    let allowed = block.get(3).copied().unwrap_or(0);
    if allowed == 0 {
        return Value::Capability(capability);
    }
    let allowed = match read_block(state, allowed).unpacked() {
        Value::List(items) => items
            .iter()
            .filter_map(|item| match item {
                Value::Str(text) => Some(Rc::clone(text)),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    Limited::to(capability, allowed)
}

/// A capability's block, owned once, for a temporary holding a capability: the plain block
/// for a plain one, and a new block for one narrowed with `only`.
pub extern "C" fn from_value(value: i64, start: i64, end: i64) -> i64 {
    attempt(|state: &mut State| match state.temp(value) {
        Value::Capability(capability) => Ok(plain(state, kind_of(capability))),
        Value::Limited(limited) => {
            let allowed = limited.allowed.iter().map(|item| Value::Str(Rc::clone(item))).collect();
            let str = Rc::new(Element::Str);
            let list = super::lists::write_list(state, &str, &Value::list(allowed)).unwrap_or(0);
            let mut block = state.heap.fresh(WORDS);
            let kind = u64::try_from(kind_of(limited.capability)).unwrap_or(0);
            block.copy_from_slice(&[1, CAPABILITY_SHAPE, kind, u64::try_from(list).unwrap_or(0)]);
            Ok(state.heap.insert(block))
        }
        other => Err(Diagnostic::new(
            format!("expected a capability here, but this is a {}", other.type_name()),
            span(start, end),
        )),
    })
}

/// The methods one export runs: its own module's, whole and narrowed, and no other's. The call
/// is compiled once for each module, so each copy names only its own module's functions, and a
/// program links only the modules whose exports it calls: one that reads a file carries no
/// SQLite and no sockets. Compiled code picks the export from the method's name, which it has
/// where the call is written (see `fennec_runtime::MODULE_ENTRIES`).
///
/// It's a type and not a set of functions handed in, as that didn't keep them apart: where only
/// one function is ever handed in for a place, the compiler calls it by name in the body every
/// caller shares.
trait Module {
    /// The export's name, for a bug to say.
    const EXPORT: &'static str;
    /// Whether a capability's method is this module's.
    fn takes(capability: Capability, method: &str) -> bool;
    /// A method of the whole capability.
    fn whole(capability: Capability, method: &str, args: &[Value], at: Span) -> Result<Value, Diagnostic>;
    /// A method of a narrowed one.
    fn narrowed(
        limited: &Rc<Limited>,
        method: &str,
        args: &[Value],
        how: (bool, Span),
        call: &mut CallWhole<'_>,
    ) -> Result<Value, Diagnostic>;
    /// A test's fakes, asked first. Only the export for every module has them: they're one world
    /// of every capability, and a program that isn't a test never has that world.
    fn fakes(_: &Value, _: &str, _: &[Value], _: Span) -> Option<i64> {
        None
    }
}

/// Every capability's methods, with a test's fakes: what a test build calls, and what a name
/// with no export of its own falls back to.
struct EveryModule;

impl Module for EveryModule {
    const EXPORT: &'static str = "fennec_native_capability";

    fn takes(_: Capability, _: &str) -> bool {
        true
    }

    fn whole(capability: Capability, method: &str, args: &[Value], at: Span) -> Result<Value, Diagnostic> {
        native_method(capability, method, args, at)
    }

    fn narrowed(
        limited: &Rc<Limited>,
        method: &str,
        args: &[Value],
        how: (bool, Span),
        call: &mut CallWhole<'_>,
    ) -> Result<Value, Diagnostic> {
        narrowed(limited, method, args, how, call)
    }

    fn fakes(receiver: &Value, name: &str, given: &[Value], at: Span) -> Option<i64> {
        asked_of_fakes(receiver, name, given, at)
    }
}

/// The file system's own methods: all an `Fs` has but the two that open a database.
struct Files;

impl Module for Files {
    const EXPORT: &'static str = "fennec_fs_capability";

    fn takes(capability: Capability, method: &str) -> bool {
        capability == Capability::Fs && !opens_a_database(method)
    }

    fn whole(_: Capability, method: &str, args: &[Value], at: Span) -> Result<Value, Diagnostic> {
        fs_method(method, args, at, crate::stdlib::fs::real_files)
    }

    fn narrowed(
        limited: &Rc<Limited>,
        method: &str,
        args: &[Value],
        how: (bool, Span),
        call: &mut CallWhole<'_>,
    ) -> Result<Value, Diagnostic> {
        crate::limits::narrowed_files(limited, method, args, how, call)
    }
}

/// The two methods of an `Fs` that open a database, which bring SQLite with them.
struct OpeningDatabases;

impl Module for OpeningDatabases {
    const EXPORT: &'static str = "fennec_sqlite_capability";

    fn takes(capability: Capability, method: &str) -> bool {
        capability == Capability::Fs && opens_a_database(method)
    }

    fn whole(_: Capability, method: &str, args: &[Value], at: Span) -> Result<Value, Diagnostic> {
        fs_method(method, args, at, crate::stdlib::fs::real_fs)
    }

    fn narrowed(
        limited: &Rc<Limited>,
        method: &str,
        args: &[Value],
        how: (bool, Span),
        call: &mut CallWhole<'_>,
    ) -> Result<Value, Diagnostic> {
        crate::limits::narrowed_databases(limited, method, args, how, call)
    }
}

/// A `Net`'s methods: requests, connecting and listening.
struct Network;

impl Module for Network {
    const EXPORT: &'static str = "fennec_net_capability";

    fn takes(capability: Capability, _: &str) -> bool {
        capability == Capability::Net
    }

    fn whole(_: Capability, method: &str, args: &[Value], at: Span) -> Result<Value, Diagnostic> {
        net_method(method, args, at)
    }

    fn narrowed(
        limited: &Rc<Limited>,
        method: &str,
        args: &[Value],
        _: (bool, Span),
        call: &mut CallWhole<'_>,
    ) -> Result<Value, Diagnostic> {
        crate::limits::narrowed_net(limited, method, args, call)
    }
}

/// A `Process`'s methods.
struct Processes;

impl Module for Processes {
    const EXPORT: &'static str = "fennec_process_capability";

    fn takes(capability: Capability, _: &str) -> bool {
        capability == Capability::Process
    }

    fn whole(_: Capability, method: &str, args: &[Value], at: Span) -> Result<Value, Diagnostic> {
        process_method(method, args, at)
    }

    fn narrowed(
        limited: &Rc<Limited>,
        method: &str,
        args: &[Value],
        _: (bool, Span),
        call: &mut CallWhole<'_>,
    ) -> Result<Value, Diagnostic> {
        crate::limits::narrowed_process(limited, method, args, call)
    }
}

/// The small ones together: standard input and error, the environment, entropy and signals.
struct SmallOnes;

impl Module for SmallOnes {
    const EXPORT: &'static str = "fennec_io_capability";

    fn takes(capability: Capability, _: &str) -> bool {
        matches!(
            capability,
            Capability::Stdin
                | Capability::Stderr
                | Capability::Env
                | Capability::Entropy
                | Capability::Signals
        )
    }

    fn whole(capability: Capability, method: &str, args: &[Value], at: Span) -> Result<Value, Diagnostic> {
        small_method(capability, method, args, at)
    }

    fn narrowed(
        limited: &Rc<Limited>,
        method: &str,
        args: &[Value],
        _: (bool, Span),
        call: &mut CallWhole<'_>,
    ) -> Result<Value, Diagnostic> {
        call(limited.capability, method, args)
    }
}

/// Whether a method of an `Fs` opens a database.
fn opens_a_database(method: &str) -> bool {
    matches!(method, "_sqlite_open" | "_sqlite_read")
}

/// An export was handed a method that isn't its module's: compiled code picked the wrong one,
/// which is a bug in Fennec, said here where going on would run the wrong code or none.
fn not_this_exports(export: &str, name: &str) -> i64 {
    // The fuzzer hands made-up calls on purpose, and goes on.
    if !super::made_up_inputs() {
        super::heap::runtime_bug(&format!("{export} was asked for `{name}`, which another call is for"));
    }
    0
}

/// `fennec_native_capability(word, method, count, start, end)`: a method of a capability for
/// compiled code, whichever module's it is. A test build calls this one, since a test's
/// capabilities are fakes the runtime asks first.
pub extern "C" fn native_call(word: i64, method: i64, count: i64, start: i64, end: i64) -> i64 {
    call_in::<EveryModule>(word, method, (count, start, end))
}

/// `fennec_fs_capability(word, method, count, start, end)`: `fennec_native_capability` for an
/// `Fs`'s own methods, which is all it reaches.
pub extern "C" fn fs_call(word: i64, method: i64, count: i64, start: i64, end: i64) -> i64 {
    call_in::<Files>(word, method, (count, start, end))
}

/// `fennec_sqlite_capability(word, method, count, start, end)`: `fennec_native_capability` for
/// the two methods of an `Fs` that open a database.
pub extern "C" fn sqlite_call(word: i64, method: i64, count: i64, start: i64, end: i64) -> i64 {
    call_in::<OpeningDatabases>(word, method, (count, start, end))
}

/// `fennec_net_capability(word, method, count, start, end)`: `fennec_native_capability` for a
/// `Net`'s methods.
pub extern "C" fn net_capability_call(word: i64, method: i64, count: i64, start: i64, end: i64) -> i64 {
    call_in::<Network>(word, method, (count, start, end))
}

/// `fennec_process_capability(word, method, count, start, end)`: `fennec_native_capability` for
/// a `Process`'s methods.
pub extern "C" fn process_call(word: i64, method: i64, count: i64, start: i64, end: i64) -> i64 {
    call_in::<Processes>(word, method, (count, start, end))
}

/// `fennec_io_capability(word, method, count, start, end)`: `fennec_native_capability` for the
/// methods of `Stdin`, `Stderr`, `Env`, `Entropy` and `Signals`.
pub extern "C" fn io_call(word: i64, method: i64, count: i64, start: i64, end: i64) -> i64 {
    call_in::<SmallOnes>(word, method, (count, start, end))
}

/// A method of a capability, run by the module `M`: every export for one is this, compiled for
/// its own module.
fn call_in<M: Module>(word: i64, method: i64, (count, start, end): (i64, i64, i64)) -> i64 {
    let at = span(start, end);
    let called = attempt(|state: &mut State| {
        let receiver = value_of(state, word);
        let name = u64::try_from(method)
            .ok()
            .and_then(|address| state.heap.block(address))
            .filter(|block| super::heap::is_text(state, block))
            .map(super::heap::block_text)
            .ok_or_else(|| Diagnostic::new("the native code lost a method's name", at))?;
        let count = usize::try_from(count).unwrap_or(0).min(state.inputs.len());
        let given = state.inputs.split_off(state.inputs.len() - count);
        let given: Vec<Value> = given.into_iter().map(Value::unpacked).collect();
        Ok(Some((receiver, name, given)))
    });
    let Some((receiver, name, given)) = called else { return 0 };
    let capability = match &receiver {
        Value::Capability(capability) => Some(*capability),
        Value::Limited(limited) => Some(limited.capability),
        _ => None,
    };
    // A named argument rides on the method's name (`write_text.durable`), and `durable=` on a
    // whole write is taken off it here, once, so whatever looks at the name, as a read-only
    // `Fs`'s refusal of every write does, sees `write_text`. The flag stays last in what's given.
    let name = match name.strip_suffix(".durable") {
        Some(whole @ ("write_text" | "write_bytes")) if capability == Some(Capability::Fs) => {
            whole.to_owned()
        }
        _ => name,
    };
    if capability.is_some_and(|capability| !M::takes(capability, &name)) {
        return not_this_exports(M::EXPORT, &name);
    }
    // A test's capabilities are fakes the runtime holds, which never wait, so they run with the
    // state borrowed. What they leave to the real ones, like `only`, runs below.
    if let Some(pushed) = M::fakes(&receiver, &name, &given, at) {
        return pushed;
    }
    // A test's task has no fakes on its thread, and mustn't reach the real ones.
    if let Some(refused) = capability.and_then(|capability| super::refused_in_a_tests_task(capability, at)) {
        super::fail_with(refused);
        return 0;
    }
    // The method runs with nothing borrowed, so a task waiting in it, on the network, can park.
    let live = || match &receiver {
        Value::Capability(capability) => M::whole(*capability, &name, &given, at),
        Value::Limited(limited) => {
            M::narrowed(limited, &name, &given, (true, at), &mut |capability, method, args| {
                M::whole(capability, method, args, at)
            })
        }
        other => Err(crate::methods::no_method(other, &name, at)),
    };
    // What a capability gives is an outside input, recorded and replayed (see `crate::replay`):
    // all but the calls that narrow it (see `narrows`), which narrow what they're given. What's
    // been printed goes out first, in a recording and a replay alike, so the bursts standard
    // output goes out in break at the same places, whatever the call does when it runs for real:
    // a replay doesn't wait for input.
    if crate::replay::active() {
        super::write_kept_output();
    }
    let result = match &receiver {
        // Standard error is output, not input: a replay writes it as the run did.
        Value::Capability(Capability::Stderr) => {
            crate::replay::written(format_args!("{:?}.{name}", Capability::Stderr), &given, at, live)
        }
        Value::Capability(capability) if !narrows(&name) => {
            crate::replay::value(format_args!("{capability:?}.{name}"), &given, at, live)
        }
        Value::Limited(limited) if !narrows(&name) => {
            crate::replay::value(format_args!("{:?}.{name}", limited.capability), &given, at, live)
        }
        _ => live(),
    };
    // A task that wrote to standard error waits here if its queue is full, as one that prints does.
    super::writer::wait_for_room();
    attempt(|state: &mut State| result.map(|value| state.push(value)))
}

/// What a test's fakes give for a capability's method, pushed for native code, or nothing where
/// there are no fakes or they leave the method to the real capability.
fn asked_of_fakes(receiver: &Value, name: &str, given: &[Value], at: Span) -> Option<i64> {
    attempt(|state: &mut State| {
        let done = state
            .in_world(|fakes| match receiver {
                // Narrowing a whole capability touches nothing, so a test's is narrowed as the real one is.
                Value::Capability(_) if narrows(name) => None,
                Value::Capability(capability) => fakes.method(*capability, name, given, at),
                Value::Limited(limited) => {
                    let real = fakes.real();
                    Some(narrowed(limited, name, given, (real, at), &mut |capability, method, args| {
                        fakes
                            .method(capability, method, args, at)
                            .unwrap_or_else(|| native_method(capability, method, args, at))
                    }))
                }
                _ => None,
            })
            .flatten();
        match done {
            Some(done) => done.map(|value| Some(state.push(value))),
            None => Ok(None),
        }
    })
}

/// The name and the arguments native code handed a call that names what it wants: the last
/// `count` inputs, and `name`, a string block.
fn named_call(
    state: &mut State,
    name: i64,
    count: i64,
    at: Span,
) -> Result<(String, Vec<Value>), Diagnostic> {
    let name = u64::try_from(name)
        .ok()
        .and_then(|address| state.heap.block(address))
        .filter(|block| super::heap::is_text(state, block))
        .map(super::heap::block_text)
        .ok_or_else(|| Diagnostic::new("the native code lost a function's name", at))?;
    let count = usize::try_from(count).unwrap_or(0).min(state.inputs.len());
    let given = state.inputs.split_off(state.inputs.len() - count);
    Ok((name, given.into_iter().map(Value::unpacked).collect()))
}

/// One of the functions the runtime runs by name with nothing of a program's: `std.crypto`'s,
/// `std.compress`'s or `std.unicode`'s.
type Pure = fn(&str, &[Value], Span) -> Result<Value, Diagnostic>;

/// `fennec_crypto_call(name, count, start, end)`: one of `std.crypto`'s functions, or
/// `std.compress`'s or `std.unicode`'s, with the last `count` temporaries handed in as its
/// arguments. `name` is a string block with its full name.
pub extern "C" fn crypto_call(name: i64, count: i64, start: i64, end: i64) -> i64 {
    let at = span(start, end);
    let Some((name, given)) = attempt(|state: &mut State| named_call(state, name, count, at).map(Some))
    else {
        return 0;
    };
    // It runs with the runtime's state let go of, so one that waits, as hashing a password does,
    // can park its task.
    let result = if name.starts_with("compress.") {
        crate::stdlib::compress::run(&name, &given, at)
    } else if name.starts_with("unicode.") {
        crate::stdlib::unicode::run(&name, &given, at)
    } else {
        crate::stdlib::crypto::run(&name, &given, at)
    };
    attempt(|state: &mut State| Ok(state.push(result?)))
}

/// A function of one module, by a name that has to start with `prefix`: what each of the three
/// exports below is, differing in the function it hands in.
fn pure_call(
    (export, prefix): (&str, &str),
    run: Pure,
    (name, count, start, end): (i64, i64, i64, i64),
) -> i64 {
    let at = span(start, end);
    let Some((name, given)) = attempt(|state: &mut State| named_call(state, name, count, at).map(Some))
    else {
        return 0;
    };
    if !name.starts_with(prefix) {
        return not_this_exports(export, &name);
    }
    // It runs with the runtime's state let go of, so one that waits, as hashing a password does,
    // can park its task.
    let result = run(&name, &given, at);
    attempt(|state: &mut State| Ok(state.push(result?)))
}

/// `fennec_compress_call(name, count, start, end)`: `fennec_crypto_call` for `std.compress`.
pub extern "C" fn compress_call(name: i64, count: i64, start: i64, end: i64) -> i64 {
    pure_call(("fennec_compress_call", "compress."), crate::stdlib::compress::run, (name, count, start, end))
}

/// `fennec_unicode_call(name, count, start, end)`: `fennec_crypto_call` for `std.unicode`.
pub extern "C" fn unicode_call(name: i64, count: i64, start: i64, end: i64) -> i64 {
    pure_call(("fennec_unicode_call", "unicode."), crate::stdlib::unicode::run, (name, count, start, end))
}

/// `fennec_crypto_alone_call(name, count, start, end)`: `fennec_crypto_call` for `std.crypto`
/// alone.
pub extern "C" fn crypto_alone_call(name: i64, count: i64, start: i64, end: i64) -> i64 {
    pure_call(("fennec_crypto_alone_call", "crypto."), crate::stdlib::crypto::run, (name, count, start, end))
}

/// Which module a handle's method is: by the type its name starts with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Handle {
    Database,
    File,
    Socket,
}

impl Handle {
    fn of(name: &str) -> Handle {
        if name.starts_with("Database.") || name.starts_with("Transaction.") {
            Handle::Database
        } else if name.starts_with("File.") {
            Handle::File
        } else {
            Handle::Socket
        }
    }
}

/// The name and arguments of a handle's method, as native code handed them over.
fn handle_call(method: i64, count: i64, at: Span) -> Option<(String, Vec<Value>)> {
    attempt(|state: &mut State| {
        let name = u64::try_from(method)
            .ok()
            .and_then(|address| state.heap.block(address))
            .filter(|block| super::heap::is_text(state, block))
            .map(super::heap::block_text)
            .ok_or_else(|| Diagnostic::new("the native code lost a method's name", at))?;
        let count = usize::try_from(count).unwrap_or(0).min(state.inputs.len());
        let given = state.inputs.split_off(state.inputs.len() - count);
        Ok(Some((name, given.into_iter().map(Value::unpacked).collect::<Vec<Value>>())))
    })
}

/// `fennec_net_call(handle, method, count, start, end)`: a method of a socket, a file or a
/// database by its handle, with the last `count` inputs native code handed over as its arguments.
/// `method` is a string block like `Connection.read_line`. Nothing's borrowed while it waits.
pub extern "C" fn net_call(handle: i64, method: i64, count: i64, start: i64, end: i64) -> i64 {
    let at = span(start, end);
    let Some((name, given)) = handle_call(method, count, at) else { return 0 };
    match Handle::of(&name) {
        Handle::Database => database_method(handle, &name, &given, at),
        Handle::File => file_method(handle, &name, &given, at),
        Handle::Socket => socket_method(handle, &name, &given, at),
    }
}

/// A method of one kind of handle, which is all the export reaches.
fn one_kind_of_handle(
    (export, kind): (&str, Handle),
    run: fn(i64, &str, &[Value], Span) -> i64,
    (handle, method, count, start, end): (i64, i64, i64, i64, i64),
) -> i64 {
    let at = span(start, end);
    let Some((name, given)) = handle_call(method, count, at) else { return 0 };
    if Handle::of(&name) != kind {
        return not_this_exports(export, &name);
    }
    run(handle, &name, &given, at)
}

/// `fennec_database_call(handle, method, count, start, end)`: `fennec_net_call` for a `Database`'s
/// and a `Transaction`'s methods.
pub extern "C" fn database_call(handle: i64, method: i64, count: i64, start: i64, end: i64) -> i64 {
    one_kind_of_handle(
        ("fennec_database_call", Handle::Database),
        database_method,
        (handle, method, count, start, end),
    )
}

/// `fennec_file_call(handle, method, count, start, end)`: `fennec_net_call` for a `File`'s methods.
pub extern "C" fn file_call(handle: i64, method: i64, count: i64, start: i64, end: i64) -> i64 {
    one_kind_of_handle(("fennec_file_call", Handle::File), file_method, (handle, method, count, start, end))
}

/// `fennec_socket_call(handle, method, count, start, end)`: `fennec_net_call` for the methods of a
/// `Connection`, a `Server` and a `UdpSocket`.
pub extern "C" fn socket_call(handle: i64, method: i64, count: i64, start: i64, end: i64) -> i64 {
    one_kind_of_handle(
        ("fennec_socket_call", Handle::Socket),
        socket_method,
        (handle, method, count, start, end),
    )
}

/// A database's handle, like a file's, is in a table of its own, a test's with the rest. What a
/// database gives is an outside input too, recorded under the task asking, so a replay gives it
/// back without opening the database, as it never opened its file.
fn database_method(handle: i64, name: &str, given: &[Value], at: Span) -> i64 {
    let method = name.strip_prefix("Database.").or_else(|| name.strip_prefix("Transaction.")).unwrap_or(name);
    if crate::replay::active() {
        super::write_kept_output();
    }
    let done = crate::replay::value(format_args!("{name}"), given, at, || {
        crate::stdlib::sqlite::call(handle, method, given, at)
    });
    attempt(|state: &mut State| done.map(|value| state.push(value)))
}

/// A `File` is a handle in the same table in a test as anywhere, its fake files with the rest,
/// so it never goes to the fake network.
fn file_method(handle: i64, name: &str, given: &[Value], at: Span) -> i64 {
    let method = name.strip_prefix("File.").unwrap_or(name);
    if crate::replay::active() {
        super::write_kept_output();
    }
    let done = crate::replay::value(format_args!("{name}"), given, at, || {
        crate::stdlib::fs::real_file(handle, method, given, at)
    });
    attempt(|state: &mut State| done.map(|value| state.push(value)))
}

pub(in crate::embed) fn socket_method(handle: i64, name: &str, given: &[Value], at: Span) -> i64 {
    // A test's network is a fake the runtime holds, which never waits, so it runs here with the
    // state borrowed. The real one runs below with nothing borrowed, so a socket's wait can park
    // its task.
    if with(|state| state.faked()) {
        return attempt(|state: &mut State| {
            let done = match state.in_world(|world| world.net.socket_method(handle, name, given, at)) {
                Some(done) => done?,
                None => crate::stdlib::net::failed(&crate::stdlib::net::Failure::Closed),
            };
            Ok(state.push(done))
        });
    }
    super::write_kept_output();
    // Whether a wait timed out is in what it gave, so a replay doesn't time it again.
    let done = crate::replay::value(format_args!("{name}"), given, at, || {
        crate::stdlib::net::timed(name, given, at).and_then(|(method, args, timeout)| {
            let args = args.as_slice();
            match method.split_once('.') {
                Some(("Server", method)) => {
                    crate::stdlib::net::real_server(handle, method, args, timeout, at)
                }
                Some(("UdpSocket", method)) => {
                    crate::stdlib::net::real_udp(handle, method, args, timeout, at)
                }
                Some((_, method)) => super::serve::served_call(handle, method, args, timeout, at)
                    .unwrap_or_else(|| {
                        crate::stdlib::net::real_connection(handle, method, args, timeout, at)
                    }),
                None => Err(Diagnostic::new("the native code lost a method's name", at)),
            }
        })
    });
    attempt(|state: &mut State| done.map(|value| state.push(value)))
}

/// Whether `method` narrows a capability, which reads nothing from outside, so it's neither
/// recorded nor faked.
fn narrows(method: &str) -> bool {
    matches!(method, "only" | "read_only" | "client" | "server" | "hosts")
}

/// A whole `Fs` narrowed with `read_only`, or a whole `Net` with `client`, `server` or `hosts`,
/// or `None` for arguments that aren't what they should be.
fn narrowed_whole(capability: Capability, method: &str, args: &[Value]) -> Option<Value> {
    use crate::limits::{CLIENT, EVERYWHERE, READ_ONLY, SERVER};
    let marked = |marks: &[&str]| Limited::to(capability, marks.iter().map(|mark| Rc::from(*mark)).collect());
    match (method, args) {
        ("read_only", []) => Some(marked(&[EVERYWHERE, READ_ONLY])),
        ("client", []) => Some(marked(&[EVERYWHERE, CLIENT])),
        ("server", []) => Some(marked(&[EVERYWHERE, SERVER])),
        ("hosts", [Value::List(hosts)]) => {
            let mut allowed = vec![Rc::from(CLIENT)];
            for host in hosts.iter() {
                let Value::Str(host) = host else { return None };
                allowed.push(Rc::from(host.to_ascii_lowercase()));
            }
            Some(Limited::to(capability, allowed))
        }
        _ => None,
    }
}

/// A method of a whole capability, whichever it is.
fn native_method(
    capability: Capability,
    method: &str,
    args: &[Value],
    at: Span,
) -> Result<Value, Diagnostic> {
    match capability {
        Capability::Fs => fs_method(method, args, at, crate::stdlib::fs::real_fs),
        Capability::Net => net_method(method, args, at),
        Capability::Process => process_method(method, args, at),
        _ => small_method(capability, method, args, at),
    }
}

/// What a method of a capability called with the wrong arguments fails with.
fn wrong_arguments(method: &str, at: Span) -> Diagnostic {
    Diagnostic::new(format!("`{method}` was called with the wrong arguments"), at)
}

/// A method of the whole `Fs`: narrowing it, or one of the file system's, which `on_disk` runs:
/// every one, or all but those that open a database.
fn fs_method(
    method: &str,
    args: &[Value],
    at: Span,
    on_disk: fn(&str, &[Value], Span) -> Result<Value, Diagnostic>,
) -> Result<Value, Diagnostic> {
    match (method, args) {
        ("only", [path, ..]) => {
            let Value::Str(folder) = path_text(path) else { return Err(wrong_arguments(method, at)) };
            // A path holding a NUL names no folder, and the `Fs` it gives reaches nothing.
            let named = (!folder.contains('\0')).then(|| Rc::from(crate::limits::absolute(&folder)));
            Ok(Limited::to(Capability::Fs, named.into_iter().collect()))
        }
        ("read_only", []) => {
            narrowed_whole(Capability::Fs, method, args).ok_or_else(|| wrong_arguments(method, at))
        }
        _ => {
            let paths: Vec<Value> = args.iter().map(path_text).collect();
            on_disk(method, &paths, at)
        }
    }
}

/// A method of the whole `Net`.
fn net_method(method: &str, args: &[Value], at: Span) -> Result<Value, Diagnostic> {
    if matches!(method, "client" | "server" | "hosts") {
        return narrowed_whole(Capability::Net, method, args).ok_or_else(|| wrong_arguments(method, at));
    }
    // What's been printed comes out first, as it does before anything else that waits.
    super::write_kept_output();
    crate::stdlib::net::native_net(method, args, at)
}

/// A method of the whole `Process`.
fn process_method(method: &str, args: &[Value], at: Span) -> Result<Value, Diagnostic> {
    match (method, args) {
        (run, _) if run == "run" || run.starts_with("run.") => {
            let (program, arguments, options) = match crate::stdlib::process::run_of(run, args, at)? {
                Ok(ran) => ran,
                Err(refused) => return Ok(refused),
            };
            // A prompt this program printed shows before the other program starts.
            super::write_kept_output();
            Ok(crate::stdlib::process::run_program(&program, &arguments, &options))
        }
        ("only", [Value::Str(program)]) => Ok(Limited::to(Capability::Process, vec![Rc::clone(program)])),
        _ => Err(crate::methods::no_method(&Value::Capability(Capability::Process), method, at)),
    }
}

/// A method of `Stdin`, `Stderr`, `Env`, `Entropy` or `Signals`, and what any other capability
/// gets for a method the runtime doesn't run.
fn small_method(capability: Capability, method: &str, args: &[Value], at: Span) -> Result<Value, Diagnostic> {
    match (capability, method, args) {
        (Capability::Stdin, "lines", []) => {
            // A prompt shows before the program waits for an answer.
            super::write_kept_output();
            crate::inputs::lines_of(&mut super::aot::StdinLines::default(), at)
        }
        (Capability::Stdin, "read_line", []) => {
            super::write_kept_output();
            Ok(crate::inputs::read_line())
        }
        (Capability::Stdin, "read_chunk", [Value::Int(size)]) => {
            let Ok(size) = usize::try_from(*size) else {
                return Err(Diagnostic::new(format!("`read_chunk` can't give {size} bytes"), at)
                    .with_help("give it how many bytes you want, 0 or more"));
            };
            super::write_kept_output();
            Ok(crate::inputs::read_chunk(size))
        }
        (Capability::Entropy, "bytes", [Value::Int(count)]) => {
            let Ok(count) = usize::try_from(*count) else {
                return Err(Diagnostic::new(format!("`bytes` can't give {count} bytes"), at)
                    .with_help("give it how many bytes you want, 0 or more"));
            };
            Ok(Value::Bytes(Rc::from(crate::entropy::os_random(count, at)?)))
        }
        (Capability::Entropy, "seed", []) => {
            let drawn = crate::entropy::os_random(8, at)?;
            let word: [u8; 8] = drawn
                .try_into()
                .map_err(|_| Diagnostic::new("the operating system gave too few bytes", at))?;
            Ok(Value::Int(i64::from_le_bytes(word)))
        }
        (Capability::Env, "get", [Value::Str(name)]) => Ok(crate::env::variable(name)),
        (Capability::Env, "all", []) => Ok(crate::env::variables()),
        (Capability::Stderr, _, _) => {
            // A task or range a test started writes into the test's capture, and so does a test
            // run with `fennec test --real`, whose writes go out too.
            if let Some(capture) = super::capture_here() {
                let kept = crate::stderr::faked(&capture, method, args, at)?;
                if !capture.is_real() {
                    return Ok(kept);
                }
            }
            // What's been printed to standard output comes out first, so the two read in order.
            super::write_kept_output();
            crate::stderr::written(method, args, at)
        }
        (Capability::Signals, "stopping", []) => Ok(Value::Bool(crate::signals::stopping())),
        (Capability::Signals, "wait", []) => {
            // What's been printed comes out first, as it does before anything else that waits.
            super::write_kept_output();
            crate::signals::wait().map_err(|why| Diagnostic::new(why, at))?;
            Ok(Value::Unit)
        }
        _ => Err(crate::methods::no_method(&Value::Capability(capability), method, at)),
    }
}

/// `fennec_use_tls()`: compiled code that makes a request calls this, which is all that brings TLS
/// into a program.
pub extern "C" fn use_tls() {
    crate::stdlib::http::use_tls();
}

/// `clock.now()`, as the nanoseconds of an `Instant`.
pub extern "C" fn clock_now() -> i64 {
    if let Some(nanos) = fake_clock() {
        return nanos;
    }
    if clock_refused() {
        return 0;
    }
    recorded_word("Clock.now", crate::collections::monotonic_nanos)
}

/// A test's fake clock's reading, which stands still but for sleeping, if a test's running.
fn fake_clock() -> Option<i64> {
    with(|state| state.in_world(|world| (!world.real()).then(|| world.now())).flatten())
}

/// Whether the clock is refused here, as a test's task is refused the real one, having failed if
/// so. The clock's calls carry no place, so the failure's is the task's call chain.
fn clock_refused() -> bool {
    match super::refused_in_a_tests_task(Capability::Clock, Span::default()) {
        Some(refused) => {
            super::fail_with(refused);
            true
        }
        None => false,
    }
}

/// A word an outside call gives, recorded and replayed (see `crate::replay`). A replay that's
/// diverged from its recording fails, at once.
fn recorded_word(call: &str, live: impl FnOnce() -> i64) -> i64 {
    crate::replay::word(call, live).unwrap_or_else(|why| {
        super::fail_with(Diagnostic::new(why, Span::default()));
        0
    })
}

/// `clock.time()`, as the nanoseconds of a `Time`.
pub extern "C" fn clock_time() -> i64 {
    if let Some(elapsed) = fake_clock() {
        return crate::collections::FAKE_TIME.saturating_add(elapsed);
    }
    if clock_refused() {
        return 0;
    }
    recorded_word("Clock.time", crate::collections::wall_nanos)
}

/// `clock.sleep(duration)`, by the nanoseconds of a `Duration`. What's been printed comes out
/// first, as it does before anything else that waits. It's recorded like the clock's readings,
/// so a replay doesn't wait it out, and a replay that sleeps where its recording didn't stops.
pub extern "C" fn clock_sleep(nanos: i64) {
    if let Some(refused) = super::sleep_refused_in_a_tests_task(Span::default()) {
        super::fail_with(refused);
        return;
    }
    // A test's sleep passes no time at all.
    let faked = with(|state| {
        state.in_world(|world| {
            let faked = !world.real();
            if faked {
                world.sleep(u64::try_from(nanos).unwrap_or(0));
            }
            faked
        })
    });
    let faked = faked.unwrap_or(false);
    if faked || clock_refused() {
        return;
    }
    super::write_kept_output();
    recorded_word("Clock.sleep", || {
        wait(nanos);
        0
    });
}

/// Waits a sleep out: by parking, for a task, so its thread runs others meanwhile.
fn wait(nanos: i64) {
    let length = std::time::Duration::from_nanos(u64::try_from(nanos).unwrap_or(0));
    // Asleep, a task counts as waiting for the code that launched it, should another have crashed.
    #[cfg(any(test, feature = "threads"))]
    let _resting = super::threads::Launcher::rests_here(None);
    #[cfg(any(test, feature = "threads"))]
    if super::serve::can_park() {
        // A task parks for it, so its thread runs others meanwhile, and a stop cuts it short.
        let deadline = std::time::Instant::now() + length;
        let token = super::serve::next_token();
        while std::time::Instant::now() < deadline {
            if super::serve::park_on(token, Some(deadline)) == super::serve::Parked::Cancelled {
                return;
            }
        }
        return;
    }
    std::thread::sleep(length);
}

/// `len(args)`.
pub extern "C" fn args_len() -> i64 {
    with(|state| i64::try_from(state.arguments.len()).unwrap_or(i64::MAX))
}

/// `args.program`, as a new string.
pub extern "C" fn args_program() -> i64 {
    with(|state| {
        let program = state.program.clone();
        text_address(state, &program)
    })
}

/// `args[index]`, as a new string.
pub extern "C" fn args_item(index: i64, start: i64, end: i64) -> i64 {
    attempt(|state: &mut State| {
        let at = crate::ops::position(index, state.arguments.len(), span(start, end))?;
        let argument = state.arguments.get(at).cloned().unwrap_or_default();
        Ok(text_address(state, &argument))
    })
}

/// A new list of the arguments, for `for arg in args`.
pub extern "C" fn args_list(element: i64) -> i64 {
    super::made_with("fennec_args_list", |state| {
        let arguments = state.arguments.clone();
        let strings: Vec<&str> = arguments.iter().map(String::as_str).collect();
        super::lists::list_of_strings(state, element, &strings)
    })
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::super::{Tables, finish, heap, start, with};
    use crate::limits::Limited;
    use crate::packed::Element;
    use crate::value::{Capability, Value};

    fn value(word: i64) -> Value {
        with(|state| Some(super::value_of(state, word))).unwrap()
    }

    #[test]
    fn a_capability_crosses_native_code_as_a_block_that_keeps_what_it_allows() {
        let tables = Tables { shapes: vec![Rc::new(Element::Str)], ..Tables::default() };
        start(tables, crate::Inputs::default());
        let fs = super::block(1);
        assert_eq!(super::block(1), fs);
        assert!(fs >= super::KINDS);
        assert_eq!(value(fs), Value::Capability(Capability::Fs));
        assert_eq!(value(1), Value::Capability(Capability::Fs));
        // A plain capability is never freed: letting go of it never brings its count to zero.
        with(|state| heap::release(state, u64::try_from(fs).unwrap()));
        assert_eq!(value(fs), Value::Capability(Capability::Fs));
        let live = with(|state| state.heap.live());
        let narrowed = Limited::to(Capability::Process, vec![Rc::from("git"), Rc::from("ls")]);
        let temp = with(|state| Some(state.push(narrowed.clone()))).unwrap();
        let block = super::from_value(temp, 0, 0);
        assert_ne!(block, 0);
        let (Value::Limited(read), Value::Limited(made)) = (value(block), &narrowed) else {
            panic!("narrowed")
        };
        assert_eq!(read, *made);
        let plain = with(|state| Some(state.push(Value::Capability(Capability::Stdout)))).unwrap();
        assert_eq!(super::from_value(plain, 0, 0), super::block(0));
        heap::free(block);
        assert_eq!(with(|state| state.heap.live()), live);
        let not = with(|state| Some(state.push(Value::Int(3)))).unwrap();
        assert_eq!(super::from_value(not, 0, 0), 0);
        let (_, failure, _) = finish();
        assert!(failure.is_some_and(|failure| failure.message.contains("expected a capability")));
    }

    #[test]
    fn a_narrowed_capability_s_methods_run_from_native_code() {
        let tables = Tables { shapes: vec![Rc::new(Element::Str)], ..Tables::default() };
        start(tables, crate::Inputs::default());
        let string = |text: &str| with(|state| heap::text_address(state, text));
        let input = |value: Value| {
            let temp = with(|state| Some(state.push(value))).unwrap();
            super::super::eval::input(temp);
        };
        // `process.only("echo")` gives a narrowed capability, which crosses as a block.
        input(Value::str("echo"));
        let narrowed = super::native_call(super::block(5), string("only"), 1, 0, 0);
        let block = super::from_value(narrowed, 0, 0);
        let Value::Limited(limited) = value(block) else { panic!("narrowed") };
        assert_eq!(limited.allowed, vec![Rc::<str>::from("echo")]);
        // Running something else is refused as a `ProcessError`, and nothing is started.
        input(Value::str("rm"));
        input(Value::list(vec![Value::str("-rf"), Value::str("/")]));
        let refused = super::native_call(block, string("run"), 2, 0, 0);
        let Value::Err(error) = with(|state| Some(state.temp(refused))).unwrap() else { panic!("refused") };
        assert!(format!("{error:?}").contains("can run only `echo`"), "{error:?}");
        heap::free(block);
        finish();
    }

    /// What stopping the program said, for a call that's a bug in Fennec: in a test the runtime
    /// panics with it, where a program would say it and stop.
    fn stops<T>(call: impl FnOnce() -> T) -> String {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(call)) {
            Ok(_) => "it went on".to_owned(),
            Err(why) => why.downcast_ref::<String>().cloned().unwrap_or_default(),
        }
    }

    /// An export for one module runs its own module's methods, as the export for every module
    /// does, and stops the program when it's handed another's: compiled code picks the export
    /// from the method's name, and a wrong pick is a bug in Fennec that has to be loud.
    #[test]
    fn an_export_for_one_module_runs_its_own_methods_and_stops_on_anothers() {
        use super::{
            Files, Handle, Module, Network, OpeningDatabases, Processes, SmallOnes, call_in, kind_of,
        };
        let tables = Tables { shapes: vec![Rc::new(Element::Str)], ..Tables::default() };
        start(tables, crate::Inputs::default());
        let string = |text: &str| with(|state| heap::text_address(state, text));
        let given = |pushed: i64| with(|state| Some(state.temp(pushed))).unwrap();
        let (fs, net) = (kind_of(Capability::Fs), kind_of(Capability::Net));
        let (process, env) = (kind_of(Capability::Process), kind_of(Capability::Env));
        // Its own: narrowing a file system and a network, a process narrowed to a program, and
        // the environment read.
        let only_reads = given(call_in::<Files>(fs, string("read_only"), (0, 0, 0)));
        let by_every = given(super::native_call(fs, string("read_only"), 0, 0, 0));
        let (Value::Limited(only_reads), Value::Limited(by_every)) = (only_reads, by_every) else {
            panic!("narrowed")
        };
        assert_eq!(only_reads, by_every);
        let client = given(call_in::<Network>(net, string("client"), (0, 0, 0)));
        assert!(matches!(client, Value::Limited(_)), "{client:?}");
        let temp = with(|state| Some(state.push(Value::str("echo")))).unwrap();
        super::super::eval::input(temp);
        let echo = given(call_in::<Processes>(process, string("only"), (1, 0, 0)));
        assert!(matches!(echo, Value::Limited(_)), "{echo:?}");
        let variables = given(call_in::<SmallOnes>(env, string("all"), (0, 0, 0)));
        assert!(matches!(variables, Value::Dict(_)), "{variables:?}");
        // Another's: each says which export was asked for which method.
        let asked = |export: &str, method: &str, said: String| {
            assert!(said.contains(export) && said.contains(method), "{export}: {said}");
        };
        for method in ["_sqlite_open", "_sqlite_read"] {
            asked(Files::EXPORT, method, stops(|| call_in::<Files>(fs, string(method), (0, 0, 0))));
        }
        asked(Files::EXPORT, "get", stops(|| call_in::<Files>(net, string("get"), (0, 0, 0))));
        let opening = OpeningDatabases::EXPORT;
        asked(
            opening,
            "read_text",
            stops(|| call_in::<OpeningDatabases>(fs, string("read_text"), (0, 0, 0))),
        );
        asked(opening, "listen", stops(|| call_in::<OpeningDatabases>(net, string("listen"), (0, 0, 0))));
        asked(Network::EXPORT, "exists", stops(|| call_in::<Network>(fs, string("exists"), (0, 0, 0))));
        asked(Processes::EXPORT, "get", stops(|| call_in::<Processes>(env, string("get"), (0, 0, 0))));
        asked(SmallOnes::EXPORT, "exists", stops(|| call_in::<SmallOnes>(fs, string("exists"), (0, 0, 0))));
        asked(SmallOnes::EXPORT, "run", stops(|| call_in::<SmallOnes>(process, string("run"), (0, 0, 0))));
        // A handle's method, and one of the runtime's own functions, the same way.
        let name = string("Database.query");
        let said = stops(|| {
            super::one_kind_of_handle(
                ("fennec_file_call", Handle::File),
                super::file_method,
                (0, name, 0, 0, 0),
            )
        });
        assert!(said.contains("fennec_file_call") && said.contains("Database.query"), "{said}");
        let name = string("File.read_line");
        let said = stops(|| {
            super::one_kind_of_handle(
                ("fennec_socket_call", Handle::Socket),
                super::socket_method,
                (0, name, 0, 0, 0),
            )
        });
        assert!(said.contains("fennec_socket_call") && said.contains("File.read_line"), "{said}");
        let name = string("crypto.sha256");
        let said = stops(|| {
            super::pure_call(
                ("fennec_compress_call", "compress."),
                crate::stdlib::compress::run,
                (name, 0, 0, 0),
            )
        });
        assert!(said.contains("fennec_compress_call") && said.contains("crypto.sha256"), "{said}");
        finish();
    }

    /// How much each part of the runtime's state holds: its live blocks, temporaries, inputs and
    /// strings' texts.
    fn sizes() -> (usize, usize, usize, usize) {
        with(|state| {
            Some((state.heap.live(), state.temps.len(), state.inputs.len(), state.heap.texts.borrow().len()))
        })
        .unwrap()
    }

    /// A capability's method that can fail, called from native code over and over the way it calls
    /// one, `fs.read_text(path)?`, leaves nothing behind in the runtime's state.
    #[test]
    fn a_capability_call_from_native_code_leaves_nothing_behind() {
        let tables = Tables { shapes: vec![Rc::new(Element::Str)], ..Tables::default() };
        start(tables, crate::Inputs::default());
        let dir = fennec_temp::Temp::at(
            std::env::temp_dir().join(format!("fennec-capability-calls-{}", std::process::id())),
        );
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("w.txt");
        std::fs::write(&path, "z".repeat(500)).unwrap();
        let path = path.to_string_lossy().into_owned();
        let round = || {
            let mark = super::super::temps::mark();
            let text = with(|state| heap::text_address(state, &path));
            let value = heap::to_value(text);
            super::super::eval::input(value);
            let name = with(|state| heap::text_address(state, "read_text"));
            let result = super::native_call(1, name, 1, 0, 0);
            assert_eq!(super::super::temps::is_err(result), 0);
            let read = super::super::temps::unwrap(result);
            let block = super::super::strings::from_value(read, 0, 0);
            heap::free(text);
            heap::free(name);
            heap::free(block);
            super::super::temps::truncate(mark);
        };
        for _ in 0..100 {
            round();
        }
        let before = sizes();
        for _ in 0..1000 {
            round();
        }
        assert_eq!(sizes(), before);
        finish();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
