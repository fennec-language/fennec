//! Rollback in `lock x as ref s:`: a crash inside puts back every value the block changed. The
//! runtime keeps a log for each such lock (`crates/rt/src/embed/guarded/rollback.rs`), and
//! native code tells it what changes: it begins the log when the lock is taken, saves each word
//! before writing it, and keeps the log at a normal end.
//!
//! A `lock ... as ref` is lowered onto a generated `shared` type, `Shared__[T]`, with one field, `value`, so
//! a lock to write on a local of such a type is one whose changes are saved. A read lock never
//! saves, and neither does a plain `with` on a `shared` type of the program's own.

use std::fmt::Write as _;

use fennec_check::Type;
use fennec_ir::{Block, Function, Inst, InstKind, LocalId, Operand, Terminator};
use fennec_syntax::{BinOp, UnaryOp};

use crate::emit::Emit;
use crate::kinds::Kind;
use crate::lists::FIELDS_OFFSET;

/// The prefix of every `shared` value's hidden type, `Shared__[T]`, which `lock` is lowered onto.
pub(crate) const LOCKED: &str = fennec_syntax::SHARED_DECLARATION;

/// What a word of a lock's own cell holds, for the runtime to know what it's putting back.
#[derive(Clone, Copy)]
enum Word {
    /// A number, or a bool.
    Plain,
    /// A block's address.
    Block,
    /// The first of a string header's three words.
    Header,
}

/// Whether a local is a lock's handle, a `Shared__[T]` that `lock ... as ref` is lowered onto.
pub(crate) fn is_lock_handle(function: &Function, local: LocalId) -> bool {
    matches!(
        function.locals.get(local.0).map(|local| &local.ty),
        Some(Type::Named(name)) if name.starts_with(LOCKED)
    )
}

/// The handles a function locks to write that save their changes, in the order they're first
/// locked: each `lock ... as ref` is lowered onto a handle of its own, so its `unlock` is known by
/// the handle alone.
pub(crate) fn saving_handles(function: &Function) -> Vec<usize> {
    let locked = |local: &LocalId| {
        matches!(
            function.locals.get(local.0).map(|local| &local.ty),
            Some(Type::Named(name)) if name.starts_with(LOCKED)
        )
    };
    let mut found = Vec::new();
    let mut add = |local: usize| {
        if !found.contains(&local) {
            found.push(local);
        }
    };
    for inst in function.blocks.iter().flat_map(|block| &block.insts) {
        match &inst.kind {
            InstKind::Lock { handle: Operand::Local(local), write: true } if locked(local) => add(local.0),
            InstKind::LockAll { handles } => {
                for (handle, write) in handles {
                    if let Operand::Local(local) = handle
                        && *write
                        && locked(local)
                    {
                        add(local.0);
                    }
                }
            }
            _ => {}
        }
    }
    found
}

/// The handles a function locks to read, which a crash gives back, in the order they're first
/// locked, beside the handles that save their changes, and the cleanups a crash runs, each a
/// closure from a `lend x except:`, in the order they're first set: a crash goes through them all
/// innermost first.
pub(crate) fn given_back_on_crash(function: &Function) -> Vec<usize> {
    let saving = saving_handles(function);
    let mut found = Vec::new();
    let mut add = |handle: &Operand, write: bool| {
        if let Operand::Local(local) = handle
            && (!write || saving.contains(&local.0))
            && !found.contains(&local.0)
        {
            found.push(local.0);
        }
    };
    for inst in function.blocks.iter().flat_map(|block| &block.insts) {
        match &inst.kind {
            InstKind::Lock { handle, write } => add(handle, *write),
            InstKind::LockAll { handles } => handles.iter().for_each(|(handle, write)| add(handle, *write)),
            InstKind::CrashCleanup { cleanup, .. } => add(cleanup, false),
            _ => {}
        }
    }
    found
}

/// The handles each `lock` of several values takes together, among `on_crash`, where there are
/// two or more: a crash gives them back as their own unlock does (see `roll_back_on_crash`).
fn taken_together(function: &Function, on_crash: &[usize]) -> Vec<Vec<usize>> {
    function
        .blocks
        .iter()
        .flat_map(|block| &block.insts)
        .filter_map(|inst| match &inst.kind {
            InstKind::LockAll { handles } => Some(
                handles
                    .iter()
                    .filter_map(|(handle, _)| match handle {
                        Operand::Local(local) if on_crash.contains(&local.0) => Some(local.0),
                        _ => None,
                    })
                    .collect::<Vec<usize>>(),
            ),
            _ => None,
        })
        .filter(|together| together.len() > 1)
        .collect()
}

/// A plain save, written into this thread's buffer as the runtime would (`rollback::Buffer` in
/// `crates/rt`), inline. Its record is four words: how many saves the buffer holds, how many it
/// has room for, where they are, and where the innermost lock's start. A save of the same word as
/// the last of this lock's is the same place written again, which needs nothing. With no room, the
/// runtime saves it, making room.
const SAVE_PLAIN: &str =
    "define internal void @fen_lock_save(i64 %record, i64 %block, i64 %word, i64 %old) #2 {
entry:
  %rec = inttoptr i64 %record to ptr
  %len = load i64, ptr %rec
  %room.at = getelementptr i64, ptr %rec, i64 1
  %room = load i64, ptr %room.at
  %saves.at = getelementptr i64, ptr %rec, i64 2
  %saves.address = load i64, ptr %saves.at
  %saves = inttoptr i64 %saves.address to ptr
  %start.at = getelementptr i64, ptr %rec, i64 3
  %start = load i64, ptr %start.at
  %any = icmp ugt i64 %len, %start
  br i1 %any, label %last, label %check
last:
  %last.index = sub i64 %len, 1
  %last.first = mul i64 %last.index, 3
  %last.at = getelementptr i64, ptr %saves, i64 %last.first
  %last.block = load i64, ptr %last.at
  %last.word.at = getelementptr i64, ptr %last.at, i64 1
  %last.word = load i64, ptr %last.word.at
  %same.block = icmp eq i64 %last.block, %block
  %same.word = icmp eq i64 %last.word, %word
  %same = and i1 %same.block, %same.word
  br i1 %same, label %done, label %check
check:
  %has.room = icmp ult i64 %len, %room
  br i1 %has.room, label %write, label %call, !prof !8
write:
  %first = mul i64 %len, 3
  %at = getelementptr i64, ptr %saves, i64 %first
  store i64 %block, ptr %at
  %word.at = getelementptr i64, ptr %at, i64 1
  store i64 %word, ptr %word.at
  %old.at = getelementptr i64, ptr %at, i64 2
  store i64 %old, ptr %old.at
  %next = add i64 %len, 1
  store i64 %next, ptr %rec
  br label %done
call:
  call void @fennec_lock_save(i64 %block, i64 %word, i64 %old, i64 0)
  br label %done
done:
  ret void
}

";

/// A lock that saves its changes begins, giving the address of this thread's record of saves. With
/// the record made and no such lock held, which the record says, the lock is noted there as pending,
/// without a call: the runtime makes its log when it's next asked. Otherwise the runtime begins it,
/// and gives the record, which this thread keeps in `@fennec_lock_record`. Its words are those of
/// `rollback::Buffer` in `crates/rt`: 0 how many saves there are, 3 where the innermost lock's
/// start, 4 how many locks are held, and 5 the pending lock's cell.
const BEGIN: &str = "define internal i64 @fen_lock_begin(i64 %cell) #2 {
entry:
  %record = load i64, ptr @fennec_lock_record
  %made = icmp ne i64 %record, 0
  br i1 %made, label %look, label %call, !prof !8
look:
  %rec = inttoptr i64 %record to ptr
  %locks.at = getelementptr i64, ptr %rec, i64 4
  %locks = load i64, ptr %locks.at
  %none = icmp eq i64 %locks, 0
  br i1 %none, label %pending, label %call, !prof !8
pending:
  %pending.at = getelementptr i64, ptr %rec, i64 5
  store i64 %cell, ptr %pending.at
  store i64 1, ptr %locks.at
  %len = load i64, ptr %rec
  %start.at = getelementptr i64, ptr %rec, i64 3
  store i64 %len, ptr %start.at
  ret i64 %record
call:
  %given = call i64 @fennec_lock_begin(i64 %cell)
  store i64 %given, ptr @fennec_lock_record
  ret i64 %given
}

";

/// The innermost lock that saves its changes ends normally. One still pending saved only plain
/// words, which stay as they are, so the buffer's emptied back to where it started, without a call.
/// Otherwise the runtime ends it.
const KEPT: &str = "define internal void @fen_lock_kept(i64 %record) #2 {
entry:
  %rec = inttoptr i64 %record to ptr
  %pending.at = getelementptr i64, ptr %rec, i64 5
  %pending = load i64, ptr %pending.at
  %is = icmp ne i64 %pending, 0
  br i1 %is, label %alone, label %call, !prof !8
alone:
  store i64 0, ptr %pending.at
  %locks.at = getelementptr i64, ptr %rec, i64 4
  store i64 0, ptr %locks.at
  %start.at = getelementptr i64, ptr %rec, i64 3
  %start = load i64, ptr %start.at
  store i64 %start, ptr %rec
  ret void
call:
  call void @fennec_lock_kept()
  ret void
}

";

/// How a write's walk to its lock's end takes an instruction: as that end, as something that may
/// crash or fail, or as safe to pass.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    End,
    MayFail,
    Passes,
}

/// Whether `insts`, then the blocks `end` goes to, reach the lock's end with nothing that can crash
/// or fail on the way, given which blocks do (`clean`) and how each instruction is taken (`step`).
/// Leaving any other way, as by `return`, or the program stopping, doesn't count.
fn clean_to_end(insts: &[Inst], end: &Terminator, clean: &[bool], step: &dyn Fn(&InstKind) -> Step) -> bool {
    for inst in insts {
        match step(&inst.kind) {
            Step::End => return true,
            Step::MayFail => return false,
            Step::Passes => {}
        }
    }
    let reaches = |block: &fennec_ir::BlockId| clean.get(block.0).copied().unwrap_or(false);
    match end {
        Terminator::Jump(next) => reaches(next),
        Terminator::Branch { then, otherwise, .. } => reaches(then) && reaches(otherwise),
        _ => false,
    }
}

/// Which of a function's blocks reach the lock's end with nothing that can crash or fail on the
/// way, from their start. A block is only counted once every way on from it is, so no block of a
/// loop is: a write anywhere a loop's way back reaches is always saved.
fn clean_blocks(function: &Function, step: &dyn Fn(&InstKind) -> Step) -> Vec<bool> {
    let mut clean = vec![false; function.blocks.len()];
    loop {
        let mut changed = false;
        for (at, Block { insts, end }) in function.blocks.iter().enumerate() {
            if !clean.get(at).copied().unwrap_or(true) && clean_to_end(insts, end, &clean, step) {
                if let Some(this) = clean.get_mut(at) {
                    *this = true;
                }
                changed = true;
            }
        }
        if !changed {
            return clean;
        }
    }
}

/// The locks among `saving` held after `insts`, from those held before, sorted.
fn held_after(mut held: Vec<usize>, insts: &[Inst], saving: &[usize]) -> Vec<usize> {
    let local = |handle: &Operand| match handle {
        Operand::Local(local) if saving.contains(&local.0) => Some(local.0),
        _ => None,
    };
    for inst in insts {
        match &inst.kind {
            InstKind::Lock { handle, .. } => held.extend(local(handle)),
            InstKind::LockAll { handles } => {
                held.extend(handles.iter().filter_map(|(handle, _)| local(handle)));
            }
            InstKind::Unlock { handle } => held.retain(|at| Some(*at) != local(handle)),
            InstKind::UnlockAll { handles } => {
                held.retain(|at| !handles.iter().any(|handle| local(handle) == Some(*at)));
            }
            _ => continue,
        }
        held.sort_unstable();
        held.dedup();
    }
    held
}

/// The locks among `saving` that may be held at each block's start: any held on some way in.
fn locks_held(function: &Function, saving: &[usize]) -> Vec<Vec<usize>> {
    let mut held: Vec<Vec<usize>> = vec![Vec::new(); function.blocks.len()];
    loop {
        let mut changed = false;
        for (at, Block { insts, end }) in function.blocks.iter().enumerate() {
            let out = held_after(held.get(at).cloned().unwrap_or_default(), insts, saving);
            let next: Vec<usize> = match end {
                Terminator::Jump(next) => vec![next.0],
                Terminator::Branch { then, otherwise, .. } => vec![then.0, otherwise.0],
                _ => Vec::new(),
            };
            for to in next {
                let Some(theirs) = held.get_mut(to) else { continue };
                for lock in &out {
                    if !theirs.contains(lock) {
                        theirs.push(*lock);
                        theirs.sort_unstable();
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            return held;
        }
    }
}

/// The functions that may be given, to change, part of what a `lock ... as ref` block holds: those
/// called by name while such a lock is held with something handed to a `mut` parameter, and those
/// they hand a `mut` parameter on to. What one of them changes may be in a block the lock's log
/// marked, which stays where it is only if each change asks the log. So they make nothing alone for
/// their callers to count on, and ask at each change (`Emit::asks_the_log`).
pub(crate) fn changing_under_locks<'p>(
    functions: &std::collections::HashMap<&'p str, &'p Function>,
) -> std::collections::HashSet<&'p str> {
    // What a call hands to a `mut` parameter of a function the program defines.
    let handed = |inst: &'p InstKind| -> Option<&'p str> {
        let InstKind::Call { function: callee, args, .. } = inst else { return None };
        let (name, target) = functions.get_key_value(callee.as_str())?;
        target
            .mut_params
            .iter()
            .any(|param| matches!(args.get(*param), Some(Operand::Local(_))))
            .then_some(*name)
    };
    let mut found = std::collections::HashSet::new();
    let mut waiting: Vec<&'p str> = Vec::new();
    #[expect(clippy::iter_over_hash_type, reason = "what's found goes into a set")]
    for function in functions.values() {
        let saving = saving_handles(function);
        if saving.is_empty() {
            continue;
        }
        let held = locks_held(function, &saving);
        for (at, block) in function.blocks.iter().enumerate() {
            let mut now = held.get(at).cloned().unwrap_or_default();
            for inst in &block.insts {
                if !now.is_empty()
                    && let Some(callee) = handed(&inst.kind)
                    && found.insert(callee)
                {
                    waiting.push(callee);
                }
                now = held_after(now, std::slice::from_ref(inst), &saving);
            }
        }
    }
    while let Some(name) = waiting.pop() {
        let Some(function) = functions.get(name) else { continue };
        for inst in function.blocks.iter().flat_map(|block| &block.insts) {
            if let Some(callee) = handed(&inst.kind)
                && found.insert(callee)
            {
                waiting.push(callee);
            }
        }
    }
    found
}

impl Emit<'_, '_, '_> {
    /// Whether this function's changes ask a lock's log before making a block alone: it holds a
    /// lock that saves what it changes, or it may be handed part of what one holds. A block the log
    /// marked then stays where it is, the change noted, where plain code would copy all of it.
    pub(crate) fn asks_the_log(&self) -> bool {
        !self.saving.is_empty() || self.module.reads.under_locks(self.function.name.as_str())
    }

    /// Whether the local's list had its one check when the local got it, and no change here needs
    /// another. A list the log may have marked, set a time or two, is asked about at each instead:
    /// that check would copy all of it.
    pub(crate) fn once_checked(&self, local: LocalId) -> bool {
        self.known.alone_once_checked(local) && !(self.asks_the_log() && self.known.set_a_few_times(local))
    }

    /// Whether an item set in the local's list asks the log first: the list was handed in to
    /// change, or came out of something that was, so it may be one the log marked.
    pub(crate) fn sets_ask_the_log(&self, local: LocalId) -> bool {
        self.asks_the_log() && (self.is_mut_param(local) || self.known.set_a_few_times(local))
    }

    /// Whether a crash gives back `handle`'s lock with nothing to put back: it's a read lock.
    pub(crate) fn read_lock_given_back(&self, handle: &Operand) -> bool {
        !self.saves_changes(handle)
            && matches!(handle, Operand::Local(local) if self.on_crash.contains(&local.0))
    }

    /// Notes whether `handle`'s read lock is held, for a crash to give it back.
    pub(crate) fn note_read_lock(&mut self, handle: &Operand, held: bool) {
        if let Some(flag) = self.held_flag(handle) {
            self.line(&format!("store i1 {held}, ptr {flag}"));
        }
    }

    /// Whether `handle` is the value of a `lock ... as ref` block, whose changes are saved.
    pub(crate) fn saves_changes(&self, handle: &Operand) -> bool {
        matches!(handle, Operand::Local(local) if self.saving.contains(&local.0))
    }

    /// The flag saying `handle`'s lock is held, for a crash to know to put back what it changed.
    fn held_flag(&mut self, handle: &Operand) -> Option<String> {
        let Operand::Local(local) = handle else { return None };
        if let Some(slot) = self.saving_slots.get(&local.0) {
            return Some(slot.clone());
        }
        let slot = self.flag_slot();
        self.saving_slots.insert(local.0, slot.clone());
        Some(slot)
    }

    /// The lock on `handle`'s cell has just been taken: its log begins.
    pub(crate) fn rollback_begin(&mut self, handle: &Operand, cell: &str) {
        self.declare("declare i64 @fennec_lock_begin(i64) nounwind");
        // Each thread's own, when there are threads; each module has it, and the linker keeps one.
        let local = if self.module.threads { "thread_local(initialexec) " } else { "" };
        self.declare(&format!("@fennec_lock_record = linkonce_odr {local}global i64 0"));
        self.module.add_helper("fen_lock_begin", BEGIN.to_owned());
        let (address, record) = (self.temp(), self.temp());
        self.line(&format!("{address} = ptrtoint ptr {cell} to i64"));
        self.line(&format!("{record} = call i64 @fen_lock_begin(i64 {address})"));
        let slot = self.record_slot();
        self.line(&format!("store i64 {record}, ptr {slot}"));
        if let Some(flag) = self.held_flag(handle) {
            self.line(&format!("store i1 true, ptr {flag}"));
        }
        if self.checks_proofs() {
            let dropped = self.dropped_saves_slot();
            self.line(&format!("store i1 false, ptr {dropped}"));
        }
    }

    /// The slot saying a save was left out since the last lock began, made zero on entry.
    fn dropped_saves_slot(&mut self) -> String {
        if let Some(slot) = &self.dropped_saves {
            return slot.clone();
        }
        let at = self.label("%place");
        let _ = writeln!(self.allocas, "  {at} = alloca i1");
        let _ = writeln!(self.allocas, "  store i1 false, ptr {at}");
        self.dropped_saves = Some(at.clone());
        at
    }

    /// The innermost lock that saves its changes ends normally: what it changed is kept.
    pub(crate) fn rollback_kept(&mut self, handle: &Operand) {
        if let Some(flag) = self.held_flag(handle) {
            self.line(&format!("store i1 false, ptr {flag}"));
        }
        self.declare("declare void @fennec_lock_kept() nounwind");
        self.module.add_helper("fen_lock_kept", KEPT.to_owned());
        let (slot, record) = (self.record_slot(), self.temp());
        self.line(&format!("{record} = load i64, ptr {slot}"));
        // The record's from the lock's begin, which comes before every normal end, so a 0 here is
        // a path to an end that missed it.
        if self.checks_proofs() {
            let unset = self.temp();
            self.line(&format!("{unset} = icmp eq i64 {record}, 0"));
            let span = self.here_span();
            self.proof_held(&unset, "a lock's normal end comes after its begin", span);
        }
        self.line(&format!("call void @fen_lock_kept(i64 {record})"));
    }

    /// `lock.roll_back(handle)`: a failure is leaving this lock's block, so what the block changed
    /// is put back, as for a crash, and the unlock just after it keeps nothing. Any other lock has
    /// saved nothing to put back.
    pub(crate) fn roll_back_on_failure(&mut self, handle: &Operand) -> Result<(), String> {
        if !self.saves_changes(handle) {
            return Ok(());
        }
        if !matches!(handle, Operand::Local(_)) {
            return Ok(());
        }
        self.proof_nothing_out(
            handle,
            "nothing is out of its place when a failure has a lock put back what it changed",
        );
        self.undo_changes(handle)
    }

    /// Whether `handle`'s block has just had its changes put back, so there's nothing to keep: a
    /// `lock.roll_back` of it is among those just before the unlock being written, as lowering puts
    /// them. Read from the instructions, not noted as they're written, as the blocks aren't
    /// written in the order they run.
    pub(crate) fn rolled_back(&self, handle: &Operand) -> bool {
        let (block, index) = self.at;
        let Some(insts) = self.function.blocks.get(block).and_then(|block| block.insts.get(..index)) else {
            return false;
        };
        insts
            .iter()
            .rev()
            .map_while(|inst| match &inst.kind {
                InstKind::Builtin { name, args, .. } if name == "lock.roll_back" => args.first(),
                _ => None,
            })
            .any(|rolled| rolled == handle)
    }

    /// Puts back what `handle`'s block changed: in the runtime's tables, then its own cell.
    fn undo_changes(&mut self, handle: &Operand) -> Result<(), String> {
        self.declare("declare void @fennec_lock_undo() nounwind");
        self.declare("declare i64 @fennec_lock_undo_word(i64, i64, i64) nounwind");
        if let Some(flag) = self.held_flag(handle) {
            self.line(&format!("store i1 false, ptr {flag}"));
        }
        if self.checks_proofs() {
            // A save was left out because nothing after it could crash or fail: a rollback here
            // means that was wrong, and what it changed would stay.
            let (dropped, slot) = (self.temp(), self.dropped_saves_slot());
            self.line(&format!("{dropped} = load i1, ptr {slot}"));
            let span = self.here_span();
            self.proof_held(
                &dropped,
                "nothing after a write left unsaved under a lock crashes or fails",
                span,
            );
        }
        self.line("call void @fennec_lock_undo()");
        let (cell, kind) = self.operand(handle)?;
        let (Kind::Boxed(id) | Kind::Struct(id)) = &kind else { return Ok(()) };
        let names: Vec<String> = self.layout_of(*id)?.fields.iter().map(|field| field.name.clone()).collect();
        let base = if matches!(kind, Kind::Boxed(_)) { FIELDS_OFFSET } else { 0 };
        for name in names {
            let (offset, inner) = self.field(&kind, &name)?;
            self.undo_in_cell(&cell, base + offset, &inner)?;
        }
        Ok(())
    }

    /// Puts back a value of `kind` at `offset` in the lock's own cell, a word at a time: a struct
    /// held in place field by field, and an enum held in place that holds blocks by the case it's
    /// in now. A word that wasn't saved stays as it is.
    fn undo_in_cell(&mut self, cell: &str, offset: u32, kind: &Kind) -> Result<(), String> {
        match kind {
            Kind::Struct(id) => {
                let fields: Vec<(u32, Option<Kind>)> = self
                    .layout_of(*id)?
                    .fields
                    .iter()
                    .map(|field| (field.offset, Kind::from_ty(self.module.layouts, field.ty)))
                    .collect();
                for (field_offset, field) in fields {
                    let field = field.ok_or("a field the compiler can't build yet")?;
                    self.undo_in_cell(cell, offset + field_offset, &field)?;
                }
                Ok(())
            }
            Kind::Enum(id) if self.holds_inline(kind) => self.undo_case_in_cell(cell, offset, *id),
            _ => {
                let mut words = Vec::new();
                self.words_of(kind, offset, &mut words)?;
                for (at, word) in words {
                    self.undo_word(cell, at, word);
                }
                Ok(())
            }
        }
    }

    /// Puts back an enum held in place in the lock's own cell that holds blocks. Which of its
    /// words hold a block now, to let go of as the old word goes back, depends on the case it's
    /// in now, so that's read before any word goes back, and each case's words go back as that
    /// case holds them. The words a case doesn't use hold no block, and go back as they are, as
    /// does the word that says the case.
    fn undo_case_in_cell(&mut self, cell: &str, offset: u32, id: u32) -> Result<(), String> {
        let cases: Vec<Vec<(u32, Option<Kind>)>> = self
            .layout_of(id)?
            .cases
            .as_ref()
            .ok_or("an enum with no cases")?
            .iter()
            .map(|case| {
                case.fields
                    .iter()
                    .map(|field| (field.offset, Kind::from_ty(self.module.layouts, field.ty)))
                    .collect()
            })
            .collect();
        let size = Kind::Enum(id).size(self.module.layouts);
        let (tag_at, tag) = (self.offset(cell, offset), self.temp());
        self.line(&format!("{tag} = load i64, ptr {tag_at}"));
        let (done, no_case) = (self.label("undone_case"), self.label("undo_no_case"));
        let labels: Vec<String> = cases.iter().map(|_| self.label("undo_case")).collect();
        let arms: Vec<String> = labels
            .iter()
            .enumerate()
            .map(|(number, label)| format!("i64 {number}, label %{label}"))
            .collect();
        self.line(&format!("switch i64 {tag}, label %{no_case} [ {} ]", arms.join(" ")));
        for (fields, label) in cases.iter().zip(&labels) {
            self.start_block(label);
            let mut taken = Vec::new();
            for (field_offset, field) in fields {
                let field = field.clone().ok_or("a field the compiler can't build yet")?;
                self.undo_in_cell(cell, offset + field_offset, &field)?;
                taken.push((*field_offset, *field_offset + field.size(self.module.layouts)));
            }
            for word in (8..size).step_by(8) {
                if !taken.iter().any(|(from, to)| (*from..*to).contains(&word)) {
                    self.undo_word(cell, offset + word, Word::Plain);
                }
            }
            self.line(&format!("br label %{done}"));
        }
        self.start_block(&no_case);
        for word in (8..size).step_by(8) {
            self.undo_word(cell, offset + word, Word::Plain);
        }
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        self.undo_word(cell, offset, Word::Plain);
        Ok(())
    }

    /// Where a crash leaves the function: each `lock ... as ref` block still held, the last taken
    /// first, has what it changed put back, then its lock given back, before the failure goes on.
    /// A read lock still held is only given back.
    /// The runtime puts back the words of blocks in its tables, and native code the words of the
    /// lock's own cell, which it's told one at a time.
    ///
    /// Values one `lock` takes together go as their own unlock has them go (`roll_back_together`):
    /// taken in order of address, they're given back in the opposite order, whatever order they're
    /// named in.
    pub(crate) fn roll_back_on_crash(&mut self) -> Result<(), String> {
        let together = taken_together(self.function, &self.on_crash);
        let mut done: Vec<usize> = Vec::new();
        for local in self.on_crash.clone().into_iter().rev() {
            if done.contains(&local) {
                continue;
            }
            if let Some(group) = together.iter().find(|group| group.contains(&local)) {
                self.roll_back_together(group)?;
                done.extend(group);
                continue;
            }
            let handle = Operand::Local(LocalId(local));
            if self.is_crash_cleanup(local) {
                self.run_crash_cleanup(&handle)?;
                // Let go of while any lock it was set under is still held, as every other local a
                // crash lets go of is (#2859).
                self.release_local(local, None);
                continue;
            }
            let Some(flag) = self.held_flag(&handle) else { continue };
            let (held, undo, next) = (self.temp(), self.label("crash_undo"), self.label("crash_next"));
            self.line(&format!("{held} = load i1, ptr {flag}"));
            self.line(&format!("br i1 {held}, label %{undo}, label %{next}"));
            self.start_block(&undo);
            if self.saves_changes(&handle) {
                self.undo_changes(&handle)?;
            } else {
                self.line(&format!("store i1 false, ptr {flag}"));
            }
            self.give_back_on_crash(&handle)?;
            self.line(&format!("br label %{next}"));
            self.start_block(&next);
        }
        Ok(())
    }

    /// Where a crash leaves values one `lock` took together: each still held has what it changed put
    /// back, the last named first, as each began its log, and only then are their locks given back,
    /// in the opposite order from how they were taken, which was by address. Each value's table is
    /// a stack with the others', so given back in the order they're named, as a lone lock's is, two
    /// named against their order of address each went back with the other's table, and their lists
    /// and dicts, whose blocks are in those tables, read as `None` (#2223).
    fn roll_back_together(&mut self, group: &[usize]) -> Result<(), String> {
        // Whether each is held, read before any is put back, which clears it.
        let mut held = Vec::with_capacity(group.len());
        for local in group {
            let handle = Operand::Local(LocalId(*local));
            let Some(flag) = self.held_flag(&handle) else { continue };
            let now = self.temp();
            self.line(&format!("{now} = load i1, ptr {flag}"));
            held.push((handle, flag, now));
        }
        for (handle, flag, now) in held.iter().rev() {
            let (undo, next) = (self.label("crash_undo"), self.label("crash_next"));
            self.line(&format!("br i1 {now}, label %{undo}, label %{next}"));
            self.start_block(&undo);
            if self.saves_changes(handle) {
                self.undo_changes(handle)?;
            } else {
                self.line(&format!("store i1 false, ptr {flag}"));
            }
            self.line(&format!("br label %{next}"));
            self.start_block(&next);
        }
        let held: Vec<(Operand, String)> = held.into_iter().map(|(handle, _, now)| (handle, now)).collect();
        self.give_back_all_on_crash(&held)
    }

    /// Whether `local` is a cleanup a crash runs, a closure, where the rest a crash goes through
    /// are lock handles.
    fn is_crash_cleanup(&self, local: usize) -> bool {
        matches!(self.kind_of(LocalId(local)), Ok(Kind::Closure(..)))
    }

    /// `CrashCleanup` and `CrashCleanupDone`: a crash from here on runs `cleanup`, or no longer
    /// does, as the block it's for ends or its failure runs the cleanup itself.
    pub(crate) fn crash_cleanup(&mut self, cleanup: &Operand, set: bool) {
        if let Some(flag) = self.held_flag(cleanup) {
            self.line(&format!("store i1 {set}, ptr {flag}"));
        }
    }

    /// Runs `cleanup` on the way out after a crash, when the block it's for hasn't ended. The crash
    /// is held aside meanwhile, so the cleanup's own calls run as normal, and goes on after; a
    /// failure or crash of the cleanup's own doesn't replace it. The cleanup gives back how it
    /// failed, as text, or nothing, which the runtime notes on the crash.
    ///
    /// In a function that fails, it takes the failure passing, `None` here, and gives back a result:
    /// the text, or the failure the crash would be caught with, which the function that says it,
    /// named where it was marked, says for the note.
    fn run_crash_cleanup(&mut self, cleanup: &Operand) -> Result<(), String> {
        let Some(flag) = self.held_flag(cleanup) else { return Ok(()) };
        let said_by = self.said_by(cleanup);
        let (closure, kind) = self.operand(cleanup)?;
        let Kind::Closure(params, returns) = kind else {
            return Err("a crash's cleanup that isn't a closure".to_owned());
        };
        match (params.as_slice(), said_by, returns.as_ref()) {
            ([], None, Kind::Str) => {}
            ([Kind::Maybe(_)], Some(said_by), Kind::Enum(_) | Kind::Boxed(_)) => {
                return self.run_failing_cleanup(&flag, &closure, &returns, &said_by);
            }
            _ => return Err("a crash's cleanup of a shape the compiler doesn't make".to_owned()),
        }
        self.declare("declare i64 @fennec_crash_hold() nounwind");
        self.declare("declare void @fennec_crash_resume(i64) nounwind");
        self.declare("declare void @fennec_crash_note(i64, i64) nounwind");
        let (held, run, next) = (self.temp(), self.label("crash_cleanup"), self.label("crash_cleaned"));
        self.line(&format!("{held} = load i1, ptr {flag}"));
        self.line(&format!("br i1 {held}, label %{run}, label %{next}"));
        self.start_block(&run);
        self.line(&format!("store i1 false, ptr {flag}"));
        let number = self.temp();
        self.line(&format!("{number} = call i64 @fennec_crash_hold()"));
        self.line("store ptr null, ptr %err");
        let (said, failed) = self.call_closure_unchecked(&closure, &returns, &[]);
        // A cleanup that crashed too, or failed some way it can't, gave back nothing to read: the
        // runtime says its crash on resuming.
        let broke = self.cleanup_broke(&failed);
        let (noted, resume) = (self.label("crash_noted"), self.label("crash_resume"));
        self.line(&format!("br i1 {broke}, label %{resume}, label %{noted}"));
        self.start_block(&noted);
        let said = if returns.in_memory() {
            let header = self.temp();
            self.line(&format!("{header} = load {}, ptr {said}", self.text_of(&returns)));
            header
        } else {
            said
        };
        let block = self.owned_text_block(&said);
        self.release_kind(&said, &returns);
        self.note_crash_block(&number, &block);
        self.line(&format!("br label %{resume}"));
        self.start_block(&resume);
        self.line(&format!("call void @fennec_crash_resume(i64 {number})"));
        self.line(&format!("br label %{next}"));
        self.start_block(&next);
        Ok(())
    }

    /// What says the failure of the crash cleanup in `cleanup`, as it was marked, if anything.
    fn said_by(&self, cleanup: &Operand) -> Option<String> {
        self.function.blocks.iter().flat_map(|block| &block.insts).find_map(|inst| match &inst.kind {
            InstKind::CrashCleanup { cleanup: marked, said } if marked == cleanup => said.clone(),
            _ => None,
        })
    }

    /// Whether a cleanup just called broke: it failed some way it can't, which `failed` says, or
    /// crashed, which leaves the failure flag set.
    fn cleanup_broke(&mut self, failed: &str) -> String {
        let flag_at = self.failure_flag();
        let (flag, crashed, broke) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{flag} = load i8, ptr {flag_at}"));
        self.line(&format!("{crashed} = icmp ne i8 {flag}, 0"));
        self.line(&format!("{broke} = or i1 {failed}, {crashed}"));
        broke
    }

    /// Whether a crash is in flight now, an `i1`.
    fn crash_in_flight(&mut self) -> String {
        let flag_at = self.failure_flag();
        let (flag, crashed) = (self.temp(), self.temp());
        self.line(&format!("{flag} = load i8, ptr {flag_at}"));
        self.line(&format!("{crashed} = icmp ne i8 {flag}, 0"));
        crashed
    }

    /// Runs a crash's cleanup in a function that fails, `closure`, giving back a result of kind
    /// `returns`, when the block it's for hasn't ended, as the crash or the failure passing has it.
    ///
    /// - **A crash in flight** is held aside while it runs, given `None`, as any crash's cleanup.
    ///   Its text is a note on the crash. What it fails with is what a `with launch` line's failure
    ///   is caught with (`fennec_crash_caught`): caught, the crash ends and the failure passes on
    ///   with the crash's notes; not caught, the runtime notes it as `said_by` says it, and the crash
    ///   goes on.
    /// - **A failure passing**, one a crash was caught with nearer in, it's given, and runs as a
    ///   failure's cleanup: what it fails with passes on in its place.
    ///
    /// A crash that comes while a failure passes, a second stop, makes the failure a note on it.
    fn run_failing_cleanup(
        &mut self,
        flag: &str,
        closure: &str,
        returns: &Kind,
        said_by: &str,
    ) -> Result<(), String> {
        let (ok, text_at, failure_at, failure) = self.cleanup_result(returns)?;
        // A function that can't give the failure back catches nothing.
        let caught = self.gives_back_failure(&failure).then(|| self.caught_slot(said_by, &failure));
        self.declare("declare i64 @fennec_crash_hold() nounwind");
        self.declare("declare void @fennec_crash_resume(i64) nounwind");
        self.declare("declare void @fennec_crash_note(i64, i64) nounwind");
        let (armed, run, next) = (self.temp(), self.label("crash_cleanup"), self.label("crash_cleaned"));
        self.line(&format!("{armed} = load i1, ptr {flag}"));
        self.line(&format!("br i1 {armed}, label %{run}, label %{next}"));
        self.start_block(&run);
        self.line(&format!("store i1 false, ptr {flag}"));
        let passing = caught.as_ref().map(|caught| self.crash_or_failure(caught));

        // A crash: held aside, the failure passing, if any, a note on it.
        let number = self.temp();
        self.line(&format!("{number} = call i64 @fennec_crash_hold()"));
        if let (Some(caught), Some((passing, held, _))) = (&caught, &passing) {
            let (noting, call) = (self.label("crash_stops_failure"), self.label("crash_cleanup_call"));
            self.line(&format!("br i1 {held}, label %{noting}, label %{call}"));
            self.start_block(&noting);
            self.note_failure_on_crash(&number, passing, (said_by, &failure))?;
            self.line(&format!("store ptr null, ptr {caught}"));
            self.line(&format!("br label %{call}"));
            self.start_block(&call);
        }
        self.line("store ptr null, ptr %err");
        let (result, failed) = self.call_closure_unchecked(closure, returns, &["ptr null".to_owned()]);
        let broke = self.cleanup_broke(&failed);
        let (read, resume) = (self.label("crash_noted"), self.label("crash_resume"));
        self.line(&format!("br i1 {broke}, label %{resume}, label %{read}"));
        self.start_block(&read);
        let fields = self.fields_at(&result, returns);
        let (said_text, said_failure) = (self.label("crash_said_text"), self.label("crash_said_failure"));
        self.branch_on_case(&fields, ok, &said_text, &said_failure);
        // What it gave back is read where it's held, and copied for the note.
        self.start_block(&said_text);
        let at = self.offset(&fields, text_at);
        let said = self.temp();
        self.line(&format!("{said} = load {}, ptr {at}", self.text_of(&Kind::Str)));
        let block = self.owned_text_block(&said);
        self.note_crash_block(&number, &block);
        self.release_crash_result(&result, returns);
        self.line(&format!("br label %{resume}"));
        // What it failed with may catch the crash.
        self.start_block(&said_failure);
        let at = self.offset(&fields, failure_at);
        let failed_with = self.temp();
        self.line(&format!("{failed_with} = load ptr, ptr {at}"));
        let said = self.crash_failure_said(said_by, &failed_with)?;
        let block = self.owned_text_block(&said);
        self.release_kind(&said, &Kind::Str);
        match &caught {
            Some(caught) => self.catch_with(&number, &block, (&failed_with, &failure), caught)?,
            None => self.note_crash_block(&number, &block),
        }
        self.release_crash_result(&result, returns);
        self.line(&format!("br label %{}", if caught.is_some() { &next } else { &resume }));
        self.start_block(&resume);
        self.line(&format!("call void @fennec_crash_resume(i64 {number})"));
        self.line(&format!("br label %{next}"));
        if let (Some(caught), Some((passing, _, as_failure))) = (&caught, &passing) {
            self.start_block(as_failure);
            self.clean_up_failing(closure, returns, (passing, &failure), (caught, ok, failure_at), &next);
        }
        self.start_block(&next);
        Ok(())
    }

    /// Goes on as a crash's cleanup, unless no crash is in flight and a failure a crash was caught
    /// with, in `caught`, is passing: then to the block it gives back, for a failure's cleanup. It
    /// gives back the failure passing, or null, whether there's one, and that block.
    fn crash_or_failure(&mut self, caught: &str) -> (String, String, String) {
        let crashed = self.crash_in_flight();
        let (passing, held, failing) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{passing} = load ptr, ptr {caught}"));
        self.line(&format!("{held} = icmp ne ptr {passing}, null"));
        self.line(&format!("{failing} = select i1 {crashed}, i1 false, i1 {held}"));
        let (as_crash, as_failure) = (self.label("crash_as_crash"), self.label("crash_as_failure"));
        self.line(&format!("br i1 {failing}, label %{as_failure}, label %{as_crash}"));
        self.start_block(&as_crash);
        (passing, held, as_failure)
    }

    /// Asks whether the crash held as `number` is caught with `failure`, of its kind, which the
    /// result it's in still owns, `said` in the block `said` for a note if not. Caught, the crash is
    /// over, and the failure, with the crash's notes, waits in `caught`. Not caught, the runtime
    /// noted it and the crash went on. Either way the crash is no longer held.
    fn catch_with(
        &mut self,
        number: &str,
        said: &str,
        (failure, kind): (&str, &Kind),
        caught: &str,
    ) -> Result<(), String> {
        self.declare("declare i64 @fennec_crash_caught(i64, i64, ptr) nounwind");
        let (address, notes, answer, took) =
            (self.temp(), self.place_for(&Kind::Int), self.temp(), self.temp());
        self.line(&format!("{address} = ptrtoint ptr {said} to i64"));
        self.line(&format!("store i64 0, ptr {notes}"));
        self.line(&format!(
            "{answer} = call i64 @fennec_crash_caught(i64 {number}, i64 {address}, ptr {notes})"
        ));
        self.line(&format!("{took} = icmp eq i64 {answer}, 1"));
        let (caught_here, after) = (self.label("crash_caught"), self.label("crash_asked"));
        self.line(&format!("br i1 {took}, label %{caught_here}, label %{after}"));
        self.start_block(&caught_here);
        self.retain_value(failure, kind);
        let kept = self.with_crash_notes(failure, kind, &notes)?;
        self.line(&format!("store ptr {kept}, ptr {caught}"));
        self.line(&format!("br label %{after}"));
        self.start_block(&after);
        Ok(())
    }

    /// Runs `closure`, a crash's cleanup in a function that fails, as a failure's cleanup, given
    /// `passing`, the failure a crash was caught with, of kind `kind`, which `caught` holds: what it
    /// fails with passes on in its place there, the result's `Err` case at `failure_at`. A cleanup
    /// that crashed leaves the failure where it is, for the crash to take as a note. Then to `next`.
    fn clean_up_failing(
        &mut self,
        closure: &str,
        returns: &Kind,
        (passing, kind): (&str, &Kind),
        (caught, ok, failure_at): (&str, i64, u32),
        next: &str,
    ) {
        self.line("store ptr null, ptr %err");
        let (result, failed) = self.call_closure_unchecked(closure, returns, &[format!("ptr {passing}")]);
        let broke = self.cleanup_broke(&failed);
        let read = self.label("failure_cleaned");
        self.line(&format!("br i1 {broke}, label %{next}, label %{read}"));
        self.start_block(&read);
        let fields = self.fields_at(&result, returns);
        let (gave_text, passed_on) = (self.label("failure_cleaned_text"), self.label("failure_passed_on"));
        self.branch_on_case(&fields, ok, &gave_text, &passed_on);
        self.start_block(&gave_text);
        self.release_crash_result(&result, returns);
        self.line(&format!("br label %{next}"));
        self.start_block(&passed_on);
        let at = self.offset(&fields, failure_at);
        let instead = self.temp();
        self.line(&format!("{instead} = load ptr, ptr {at}"));
        self.retain_value(&instead, kind);
        self.release_crash_result(&result, returns);
        self.release_kind(passing, kind);
        self.line(&format!("store ptr {instead}, ptr {caught}"));
        self.line(&format!("br label %{next}"));
    }

    /// Goes to `ok` when the result whose words are at `fields` is the case numbered `number`, and
    /// to `other` when it isn't.
    fn branch_on_case(&mut self, fields: &str, number: i64, ok: &str, other: &str) {
        let (word, gave) = (self.temp(), self.temp());
        self.line(&format!("{word} = load i64, ptr {fields}"));
        self.line(&format!("{gave} = icmp eq i64 {word}, {number}"));
        self.line(&format!("br i1 {gave}, label %{ok}, label %{other}"));
    }

    /// What a crash's cleanup in a function that fails gives back, a result of kind `returns`: its
    /// `Ok` case's number, where its text is, where its failure is, and the failure's kind.
    fn cleanup_result(&mut self, returns: &Kind) -> Result<(i64, u32, u32, Kind), String> {
        let (ok, ok_fields) = self.case_of(returns, "Ok")?;
        let (_, err_fields) = self.case_of(returns, "Err")?;
        let field = |fields: Vec<(String, u32, Option<Kind>)>, name: &str| {
            fields
                .into_iter()
                .find(|(named, _, _)| named == name)
                .and_then(|(_, offset, held)| Some((offset, held?)))
                .ok_or_else(|| "a crash cleanup's result the compiler can't read".to_owned())
        };
        let (text_at, text) = field(ok_fields, "value")?;
        let (failure_at, failure) = field(err_fields, "error")?;
        if text != Kind::Str || failure.in_memory() || self.text_of(&failure) != "ptr" {
            return Err("a crash cleanup's result the compiler can't read".to_owned());
        }
        Ok((ok, text_at, failure_at, failure))
    }

    /// The slot that holds the failure a crash was caught with on the way out of this function,
    /// null until one is: what its cleanups further out are given, and what it gives back after
    /// them (`give_back_caught`). The first cleanup to ask makes it, with what says its failure.
    fn caught_slot(&mut self, said_by: &str, failure: &Kind) -> String {
        if let Some((slot, _, _)) = &self.caught {
            return slot.clone();
        }
        let slot = self.label("%caught");
        let _ = writeln!(self.allocas, "  {slot} = alloca ptr");
        let _ = writeln!(self.allocas, "  store ptr null, ptr {slot}");
        self.caught = Some((slot.clone(), said_by.to_owned(), failure.clone()));
        slot
    }

    /// Notes `failure`, of kind `kind` as `said_by` says it, on the crash held as `number`, and
    /// lets go of it: a failure passing that a crash took the place of.
    fn note_failure_on_crash(
        &mut self,
        number: &str,
        failure: &str,
        (said_by, kind): (&str, &Kind),
    ) -> Result<(), String> {
        let said = self.crash_failure_said(said_by, failure)?;
        let block = self.owned_text_block(&said);
        self.release_kind(&said, &Kind::Str);
        self.note_crash_block(number, &block);
        self.release_kind(failure, kind);
        Ok(())
    }

    /// `failure`, of kind `kind`, with the notes `fennec_crash_caught` gave back in the slot
    /// `notes`, as text or 0, added to its own: the block to keep, which may be another.
    fn with_crash_notes(&mut self, failure: &str, kind: &Kind, notes: &str) -> Result<String, String> {
        let slot = self.temp_slot(failure);
        let (given, any) = (self.temp(), self.temp());
        self.line(&format!("{given} = load i64, ptr {notes}"));
        self.line(&format!("{any} = icmp ne i64 {given}, 0"));
        let (adding, added) = (self.label("crash_notes"), self.label("crash_noted_all"));
        self.line(&format!("br i1 {any}, label %{adding}, label %{added}"));
        self.start_block(&adding);
        if let Some(at) = self.notes_in(&slot, kind, true)? {
            self.declare("declare i64 @fennec_notes_add(i64, i64) nounwind");
            let (old, new) = (self.temp(), self.temp());
            self.line(&format!("{old} = load i64, ptr {at}"));
            self.line(&format!("{new} = call i64 @fennec_notes_add(i64 {old}, i64 {given})"));
            self.line(&format!("store i64 {new}, ptr {at}"));
        } else {
            let text = self.temp();
            self.line(&format!("{text} = inttoptr i64 {given} to ptr"));
            self.release_quietly(&text);
        }
        self.line(&format!("br label %{added}"));
        self.start_block(&added);
        let kept = self.temp();
        self.line(&format!("{kept} = load ptr, ptr {slot}"));
        Ok(kept)
    }

    /// Where a crash's way out ends once its cleanups have run, in a function one of whose cleanups
    /// can catch a crash: with a failure caught and no crash in flight, it gives the failure back
    /// as its own, as the line's `?` would; with a crash in flight again, the failure is a note on
    /// it; and then it leaves as `leave` says, as before.
    pub(crate) fn give_back_caught(&mut self) -> Result<(), String> {
        let Some((caught, said_by, failure)) = self.caught.clone() else { return Ok(()) };
        let (passing, held) = (self.temp(), self.temp());
        self.line(&format!("{passing} = load ptr, ptr {caught}"));
        self.line(&format!("{held} = icmp ne ptr {passing}, null"));
        let (check, leave) = (self.label("caught_check"), self.label("caught_none"));
        self.line(&format!("br i1 {held}, label %{check}, label %{leave}"));
        self.start_block(&check);
        let crashed = self.crash_in_flight();
        let (stopped, give) = (self.label("caught_stopped"), self.label("caught_given_back"));
        self.line(&format!("br i1 {crashed}, label %{stopped}, label %{give}"));
        self.start_block(&give);
        self.give_back_failure(&passing, &failure)?;
        self.start_block(&stopped);
        let number = self.temp();
        self.line(&format!("{number} = call i64 @fennec_crash_hold()"));
        self.note_failure_on_crash(&number, &passing, (&said_by, &failure))?;
        self.line(&format!("call void @fennec_crash_resume(i64 {number})"));
        self.line(&format!("br label %{leave}"));
        self.start_block(&leave);
        Ok(())
    }

    /// Where this function's failure of kind `kind` goes in what it gives back, the `Err` case's
    /// number and the failure's offset, when it gives back a result holding one.
    fn failure_in_result(&self, kind: &Kind) -> Option<(i64, u32)> {
        if !matches!(self.returns, Kind::Enum(_) | Kind::Boxed(_)) {
            return None;
        }
        let (number, fields) = self.case_of(&self.returns, "Err").ok()?;
        let at =
            fields.into_iter().find(|(named, _, held)| named == "error" && held.as_ref() == Some(kind))?;
        Some((number, at.1))
    }

    /// Whether this function can give back a failure of kind `kind` a crash was caught with: what
    /// it gives back is a result holding one, or it runs a generator that fails with one. One that
    /// can't catches nothing.
    fn gives_back_failure(&self, kind: &Kind) -> bool {
        self.failure_in_result(kind).is_some() || self.generator_fails_with(kind)
    }

    /// Whether this is what runs a generator on to its next item, and it fails with a `kind`.
    fn generator_fails_with(&self, kind: &Kind) -> bool {
        let Some(def) = self.module.generator(&self.function.name) else { return false };
        // One held in place where it's read is in the same block here.
        let fails_with = def.failure.as_ref().and_then(|failure| self.module.kind(failure).ok());
        def.resume == self.function.name
            && match (fails_with, kind) {
                (Some(Kind::Enum(of) | Kind::Boxed(of)), Kind::Enum(id) | Kind::Boxed(id)) => of == *id,
                (Some(held), kind) => held == *kind,
                (None, _) => false,
            }
    }

    /// Gives back `failure`, of kind `kind`, which it owns, as this function's failure: the `Err`
    /// case of what it gives back, or, in a generator, what it ended with.
    fn give_back_failure(&mut self, failure: &str, kind: &Kind) -> Result<(), String> {
        if self.generator_fails_with(kind) {
            return self.end_generator_failed(failure);
        }
        let returns = self.returns.clone();
        let (number, at) = self
            .failure_in_result(kind)
            .ok_or("a function whose failure a crash's cleanup can't give back")?;
        match returns {
            Kind::Enum(_) => {
                let zero = self.zero_line(&returns, "%ret");
                self.line(&zero);
                self.line(&format!("store i64 {number}, ptr %ret"));
                let place = self.offset("%ret", at);
                self.line(&format!("store ptr {failure}, ptr {place}"));
                self.line("ret void");
            }
            Kind::Boxed(id) => {
                let block = self.new_block(id)?;
                let base = self.offset(&block, FIELDS_OFFSET);
                self.line(&format!("store i64 {number}, ptr {base}"));
                let place = self.offset(&base, at);
                self.line(&format!("store ptr {failure}, ptr {place}"));
                self.line(&format!("ret ptr {block}"));
            }
            _ => return Err("a function whose failure a crash's cleanup can't give back".to_owned()),
        }
        Ok(())
    }

    /// Lets go of the result a crash's cleanup gave back, and what's in it.
    fn release_crash_result(&mut self, result: &str, kind: &Kind) {
        if kind.in_memory() {
            self.release_inline(kind, result);
        } else {
            self.release_kind(result, kind);
        }
    }

    /// The text `said_by`, a function taking a failure by its address, gives for `failure`, which
    /// it borrows.
    fn crash_failure_said(&mut self, said_by: &str, failure: &str) -> Result<String, String> {
        let callee = self
            .module
            .reads
            .function(said_by)
            .ok_or_else(|| format!("a crash's cleanup is said by `{said_by}`, which isn't lowered"))?;
        let param = callee.locals.first().ok_or("what says a crash cleanup's failure takes it")?;
        let taken = self.module.kind(&param.ty)?;
        let returns = self.module.kind(&callee.returns)?;
        if taken.in_memory() || self.text_of(&taken) != "ptr" || returns != Kind::Str {
            return Err(
                "what says a crash cleanup's failure is of a shape the compiler doesn't make".to_owned()
            );
        }
        let ret = self.module.ret_text(callee)?;
        if !self.module.defined.contains(said_by) {
            let params = self.module.params(callee, false)?;
            self.declare(&format!("declare swiftcc {ret} {}({params}) #0", crate::emit::symbol(said_by)));
        }
        let mut shown = Vec::new();
        let place = if returns.in_memory() {
            self.module.define_types(&returns);
            let at = self.label("%ret");
            let text = self.text_of(&returns);
            let _ = writeln!(self.allocas, "  {at} = alloca {text}");
            shown.push(format!("ptr {at}"));
            Some(at)
        } else {
            None
        };
        shown.push(format!("ptr {failure}"));
        if self.module.flagged(said_by) {
            shown.push("ptr swifterror %err".to_owned());
        }
        let (target, result) = (crate::emit::symbol(said_by), self.temp());
        if ret == "void" {
            self.line(&format!("call swiftcc void {target}({})", shown.join(", ")));
        } else {
            self.line(&format!("{result} = call swiftcc {ret} {target}({})", shown.join(", ")));
        }
        Ok(match place {
            Some(at) => {
                let header = self.temp();
                self.line(&format!("{header} = load {}, ptr {at}", self.text_of(&returns)));
                header
            }
            None => result,
        })
    }

    /// Notes the text in `block`, which the runtime takes over, on the crash held as `number`.
    fn note_crash_block(&mut self, number: &str, block: &str) {
        let address = self.temp();
        self.line(&format!("{address} = ptrtoint ptr {block} to i64"));
        self.line(&format!("call void @fennec_crash_note(i64 {number}, i64 {address})"));
    }

    /// Puts back the word at `offset` in the lock's own cell, as the runtime says it was.
    fn undo_word(&mut self, cell: &str, offset: u32, word: Word) {
        let at = |emit: &mut Self, extra: u32| {
            let place = emit.offset(cell, offset + extra * 8);
            let index = i64::from((offset + extra * 8) / 8);
            (place, index)
        };
        let one = |emit: &mut Self, extra: u32, holds: &str| {
            let (place, index) = at(emit, extra);
            let (now, back) = (emit.temp(), emit.temp());
            emit.line(&format!("{now} = load i64, ptr {place}"));
            emit.line(&format!(
                "{back} = call i64 @fennec_lock_undo_word(i64 {index}, i64 {now}, i64 {holds})"
            ));
            emit.line(&format!("store i64 {back}, ptr {place}"));
        };
        match word {
            Word::Plain => one(self, 0, "0"),
            Word::Block => one(self, 0, "1"),
            Word::Header => {
                // The first word holds a block when the last's top bit is clear.
                let (last_at, _) = at(self, 2);
                let (last, in_block, holds) = (self.temp(), self.temp(), self.temp());
                self.line(&format!("{last} = load i64, ptr {last_at}"));
                self.line(&format!("{in_block} = icmp sge i64 {last}, 0"));
                self.line(&format!("{holds} = zext i1 {in_block} to i64"));
                one(self, 0, &holds);
                one(self, 1, "0");
                one(self, 2, "0");
            }
        }
    }

    fn words_of(&self, kind: &Kind, at: u32, words: &mut Vec<(u32, Word)>) -> Result<(), String> {
        match kind {
            Kind::Int | Kind::Float | Kind::Bool | Kind::U64 | Kind::F32 => words.push((at, Word::Plain)),
            Kind::Str | Kind::MaybeText => words.push((at, Word::Header)),
            // An enum holding nothing counted is only words.
            Kind::Enum(_) if !self.holds_inline(kind) => {
                let size = kind.size(self.module.layouts);
                words.extend((0..size / 8).map(|word| (at + word * 8, Word::Plain)));
            }
            Kind::Struct(id) => {
                let names: Vec<String> =
                    self.layout_of(*id)?.fields.iter().map(|field| field.name.clone()).collect();
                for name in names {
                    let (offset, inner) = self.field(kind, &name)?;
                    self.words_of(&inner, at + offset, words)?;
                }
            }
            _ if kind.counted() => words.push((at, Word::Block)),
            _ => {}
        }
        Ok(())
    }

    /// The slot holding the address of this thread's record of plain saves, which each lock that
    /// saves its changes stores when it's taken. It starts at 0, so a save no lock's begin came
    /// before would fault at once rather than read whatever the slot held. Every save comes after
    /// one today, which LLVM sees, so it drops the store.
    fn record_slot(&mut self) -> String {
        if let Some(slot) = &self.lock_record {
            return slot.clone();
        }
        let at = self.label("%place");
        let _ = writeln!(self.allocas, "  {at} = alloca i64");
        let _ = writeln!(self.allocas, "  store i64 0, ptr {at}");
        self.lock_record = Some(at.clone());
        at
    }

    /// Saves `old`, the word at `word` in `block`, which holds no block, before it changes: in this
    /// thread's buffer of saves, without a call while it has room (see `fen_lock_save`). When
    /// nothing from this write to the lock's end can crash or fail, nothing can put it back, so
    /// it isn't saved; a build checking proofs notes that, for a rollback to stop at.
    pub(crate) fn save_plain(&mut self, block: &str, word: &str, old: &str) {
        if self.nothing_after_can_fail() {
            if let Some(slot) = self.dropped_saves.clone() {
                self.line(&format!("store i1 true, ptr {slot}"));
            }
            return;
        }
        self.declare("declare void @fennec_lock_save(i64, i64, i64, i64) nounwind");
        self.module.add_helper("fen_lock_save", SAVE_PLAIN.to_owned());
        let (slot, record) = (self.record_slot(), self.temp());
        self.line(&format!("{record} = load i64, ptr {slot}"));
        self.line(&format!("call void @fen_lock_save(i64 {record}, i64 {block}, i64 {word}, i64 {old})"));
    }

    /// Whether every instruction after the one being written, on every path to the lock's end,
    /// is one that can't crash or fail (`cannot_fail`): then no rollback can come before the end.
    ///
    /// The end is the one that gives back every lock held at the write, which a write's place is
    /// one of; giving back any other lock first counts as able to fail, so a lock taken inside
    /// another never ends an outer write's walk.
    fn nothing_after_can_fail(&mut self) -> bool {
        let function = self.function;
        let (at, index) = self.at;
        let Some(block) = function.blocks.get(at) else { return false };
        let held_in = self.locks_held.get_or_insert_with(|| locks_held(function, &self.saving));
        let before = held_in.get(at).cloned().unwrap_or_default();
        let held = held_after(before, block.insts.get(..index).unwrap_or_default(), &self.saving);
        if held.is_empty() {
            return false;
        }
        let ends = |handle: &Operand| matches!(handle, Operand::Local(local) if held == [local.0]);
        let step = |kind: &InstKind| match kind {
            InstKind::Unlock { handle } if ends(handle) => Step::End,
            InstKind::UnlockAll { handles }
                if held.iter().all(|lock| handles.contains(&Operand::Local(LocalId(*lock)))) =>
            {
                Step::End
            }
            InstKind::Unlock { .. } | InstKind::UnlockAll { .. } => Step::MayFail,
            _ if self.cannot_fail(kind) => Step::Passes,
            _ => Step::MayFail,
        };
        let worked_out = (!self.clean_blocks.contains_key(&held)).then(|| clean_blocks(function, &step));
        let clean = worked_out.as_deref().or_else(|| self.clean_blocks.get(&held).map(Vec::as_slice));
        let rest = block.insts.get(index + 1..).unwrap_or_default();
        let nothing = clean_to_end(rest, &block.end, clean.unwrap_or_default(), &step);
        if let Some(clean) = worked_out {
            self.clean_blocks.insert(held, clean);
        }
        nothing
    }

    /// Whether an instruction can't crash or fail. It reads, moves or tests a value; compares two
    /// numbers or bools, or ands, ors or xors them; or lets go of a value it can't be the last
    /// owner of. Anything that may allocate, check (arithmetic, an index, a conversion), call, or
    /// let go of a last owner, which frees and may do more, may.
    fn cannot_fail(&self, kind: &InstKind) -> bool {
        let scalar = |operand: &Operand| match operand {
            Operand::Int(_) | Operand::Float(_) | Operand::Bool(_) => true,
            Operand::Local(local) => matches!(
                self.kind_of(*local).ok(),
                Some(Kind::Int | Kind::Bool | Kind::Float | Kind::U64 | Kind::F32)
            ),
            _ => false,
        };
        match kind {
            InstKind::Copy { .. }
            | InstKind::GetField { .. }
            | InstKind::IsNone { .. }
            | InstKind::GetSome { .. }
            | InstKind::IsCase { .. }
            | InstKind::GetCaseField { .. }
            | InstKind::IsMember { .. }
            | InstKind::GetMember { .. }
            | InstKind::IsErr { .. }
            | InstKind::GetOk { .. }
            | InstKind::GetErr { .. }
            | InstKind::IsError { .. }
            | InstKind::AsError { .. }
            | InstKind::GetTupleItem { .. } => true,
            InstKind::Unary { op, value, .. } => {
                matches!(op, UnaryOp::Not | UnaryOp::BitNot) && scalar(value)
            }
            InstKind::Binary { op, lhs, rhs, .. } => {
                matches!(
                    op,
                    BinOp::Eq
                        | BinOp::NotEq
                        | BinOp::Lt
                        | BinOp::LtEq
                        | BinOp::Gt
                        | BinOp::GtEq
                        | BinOp::BitAnd
                        | BinOp::BitOr
                        | BinOp::BitXor
                ) && scalar(lhs)
                    && scalar(rhs)
            }
            InstKind::Builtin { name, .. } if name == "shared.keeps" => true,
            InstKind::Builtin { name, args, .. }
                if matches!(name.as_str(), "shared.drop" | "value.let_go") =>
            {
                matches!(args.as_slice(), [Operand::Local(local)] if self.never_last_owner(*local))
            }
            _ => false,
        }
    }

    /// Whether letting go of `local` can't free anything: it holds nothing counted, or it's the
    /// `value` read from a lock's handle, which the lock's cell holds an owner of throughout, as
    /// nothing in the function sets the cell's `value` whole.
    fn never_last_owner(&self, local: LocalId) -> bool {
        let Ok(kind) = self.kind_of(local) else { return false };
        if !kind.counted() && !self.holds_inline(kind) {
            return true;
        }
        let Some((handle, field)) = self.known.field_of(local) else { return false };
        field == "value"
            && self.saving.contains(&handle.0)
            && !self.function.blocks.iter().flat_map(|block| &block.insts).any(|inst| {
                matches!(&inst.kind, InstKind::SetField { object, path, .. }
                    if object == handle && path.first().is_some_and(|first| first == "value") && path.len() == 1)
            })
    }

    /// `block` as an address, and the index of the word at `place` in it, counting its count
    /// word as the first.
    pub(crate) fn word_in(&mut self, block: &str, place: &str) -> (String, String) {
        let (at, from, bytes, word) = (self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{at} = ptrtoint ptr {place} to i64"));
        self.line(&format!("{from} = ptrtoint ptr {block} to i64"));
        self.line(&format!("{bytes} = sub i64 {at}, {from}"));
        self.line(&format!("{word} = lshr i64 {bytes}, 3"));
        (from, word)
    }

    /// Saves the field at `place`, inside `block`, before a store of a `kind` writes it. Gives
    /// back whether the log took over the old value's count, so the store mustn't let go of it.
    pub(crate) fn save_before_store(&mut self, block: &str, place: &str, kind: &Kind) -> bool {
        // An optional string is a header too, all zero for `None`: saved as one word, its other
        // two stayed as the failed write left them, and what came back was a mix of the two.
        if matches!(kind, Kind::Str | Kind::MaybeText) {
            self.declare("declare void @fennec_lock_save_text(i64, i64, i64, i64, i64) nounwind");
            let (block, word) = self.word_in(block, place);
            let mut words = Vec::with_capacity(3);
            for at in 0..3_u32 {
                let (word_at, old) = (self.offset(place, at * 8), self.temp());
                self.line(&format!("{old} = load i64, ptr {word_at}"));
                words.push(old);
            }
            let [w0, w1, w2] = [0, 1, 2].map(|at| words.get(at).cloned().unwrap_or_default());
            self.line(&format!(
                "call void @fennec_lock_save_text(i64 {block}, i64 {word}, i64 {w0}, i64 {w1}, i64 {w2})"
            ));
            return true;
        }
        let holds = if kind.counted() {
            true
        } else if matches!(kind, Kind::Int | Kind::Float | Kind::Bool | Kind::U64 | Kind::F32) {
            false
        } else {
            // A value of several words is saved a word at a time. The store then lets go of what
            // it holds as usual, and the log has counts of its own.
            let _ = self.save_words(block, place, kind);
            return false;
        };
        let (block, word) = self.word_in(block, place);
        let old = self.temp();
        self.line(&format!("{old} = load i64, ptr {place}"));
        if holds {
            self.declare("declare void @fennec_lock_save(i64, i64, i64, i64) nounwind");
            self.line(&format!("call void @fennec_lock_save(i64 {block}, i64 {word}, i64 {old}, i64 1)"));
        } else {
            self.save_plain(&block, &word, &old);
        }
        holds
    }

    /// Saves each word of the value at `place`, inside `block`, keeping a count of each block in it
    /// for the log. An enum holding blocks is saved by its case, read where it's written: which of
    /// its words hold blocks depends on it.
    fn save_words(&mut self, block: &str, place: &str, kind: &Kind) -> Result<(), String> {
        match kind {
            Kind::Struct(id) => {
                let fields: Vec<(u32, Option<Kind>)> = self
                    .layout_of(*id)?
                    .fields
                    .iter()
                    .map(|field| (field.offset, Kind::from_ty(self.module.layouts, field.ty)))
                    .collect();
                for (offset, field) in fields {
                    let field = field.ok_or("a field the compiler can't build yet")?;
                    let at = self.offset(place, offset);
                    self.save_words(block, &at, &field)?;
                }
                Ok(())
            }
            Kind::Enum(id) if self.holds_inline(kind) => self.save_case_words(block, place, *id),
            _ => {
                let mut words = Vec::new();
                self.words_of(kind, 0, &mut words)?;
                for (offset, word) in words {
                    let at = self.offset(place, offset);
                    self.save_word(block, &at, word);
                }
                Ok(())
            }
        }
    }

    /// Saves an enum held in place that holds blocks: its tag, then the words of the case it's in.
    fn save_case_words(&mut self, block: &str, place: &str, id: u32) -> Result<(), String> {
        let cases: Vec<Vec<(u32, Option<Kind>)>> = self
            .layout_of(id)?
            .cases
            .as_ref()
            .ok_or("an enum with no cases")?
            .iter()
            .map(|case| {
                case.fields
                    .iter()
                    .map(|field| (field.offset, Kind::from_ty(self.module.layouts, field.ty)))
                    .collect()
            })
            .collect();
        self.save_word(block, place, Word::Plain);
        let tag = self.temp();
        self.line(&format!("{tag} = load i64, ptr {place}"));
        let done = self.label("saved_case");
        let labels: Vec<String> = cases.iter().map(|_| self.label("save_case")).collect();
        let arms: Vec<String> = labels
            .iter()
            .enumerate()
            .map(|(number, label)| format!("i64 {number}, label %{label}"))
            .collect();
        self.line(&format!("switch i64 {tag}, label %{done} [ {} ]", arms.join(" ")));
        let size = Kind::Enum(id).size(self.module.layouts);
        for (fields, label) in cases.iter().zip(&labels) {
            self.start_block(label);
            // The words this case's fields take, each saved as its field is held.
            let mut taken = Vec::new();
            for (offset, field) in fields {
                let field = field.clone().ok_or("a field the compiler can't build yet")?;
                let at = self.offset(place, *offset);
                self.save_words(block, &at, &field)?;
                taken.push((*offset, *offset + field.size(self.module.layouts)));
            }
            // The rest of the enum's words, which this case doesn't use, are saved too. What's
            // written over it may be a wider case, with a block in one of them: only a saved word
            // is put back, and only there is what a crash or a failure finds let go of.
            for word in (8..size).step_by(8) {
                if !taken.iter().any(|(from, to)| (*from..*to).contains(&word)) {
                    let at = self.offset(place, word);
                    self.save_word(block, &at, Word::Plain);
                }
            }
            self.line(&format!("br label %{done}"));
        }
        self.start_block(&done);
        Ok(())
    }

    /// Saves one word of what a lock holds, at `at` inside `block`, as `word` says it's held.
    fn save_word(&mut self, block: &str, at: &str, word: Word) {
        let (from, index) = self.word_in(block, at);
        match word {
            Word::Plain => {
                let old = self.temp();
                self.line(&format!("{old} = load i64, ptr {at}"));
                self.save_plain(&from, &index, &old);
            }
            Word::Block => {
                self.declare("declare void @fennec_lock_save_ref(i64, i64, i64) nounwind");
                let old = self.temp();
                self.line(&format!("{old} = load i64, ptr {at}"));
                self.line(&format!("call void @fennec_lock_save_ref(i64 {from}, i64 {index}, i64 {old})"));
            }
            Word::Header => {
                self.declare("declare void @fennec_lock_save_text(i64, i64, i64, i64, i64) nounwind");
                let header = self.temp();
                self.line(&format!("{header} = load {}, ptr {at}", crate::headers::HEADER));
                // The log takes over a count of its block, so it has one of its own.
                self.retain_value(&header, &Kind::Str);
                let mut held = Vec::with_capacity(3);
                for part in 0..3_u32 {
                    let (part_at, old) = (self.offset(at, part * 8), self.temp());
                    self.line(&format!("{old} = load i64, ptr {part_at}"));
                    held.push(old);
                }
                let [w0, w1, w2] = [0, 1, 2].map(|part| held.get(part).cloned().unwrap_or_default());
                self.line(&format!(
                    "call void @fennec_lock_save_text(i64 {from}, i64 {index}, i64 {w0}, i64 {w1}, i64 {w2})"
                ));
            }
        }
    }

    /// Before a value, or a field of one, is taken out of what's at `path` from `root`, to change
    /// and put back: where `root` is the handle of a lock this function holds that saves what it
    /// changes, the path is saved first, as a write along it is. The dict or list on it is then
    /// one the log marked, changed where it is rather than copied, and put back by a crash. A
    /// function handed part of the lock's value finds it marked already.
    pub(crate) fn save_for_take(&mut self, root: LocalId, path: &[String]) -> Result<(), String> {
        if self.saving.contains(&root.0) { self.save_along(root, path) } else { Ok(()) }
    }

    /// Whether what `taken` is read from has to be saved as it's taken: a call it's given to, or a
    /// `+` that adds to it, changes it before it goes back. A builtin that changes it, or a write
    /// into it, saves what was there itself. Text only added to, with nothing after it goes back
    /// that can crash or fail, isn't saved, as in `save_plain`, so it grows without a copy.
    pub(crate) fn saved_as_taken(&mut self, taken: LocalId) -> bool {
        let (at, index) = self.at;
        let held = Operand::Local(taken);
        let Some(block) = self.function.blocks.get(at) else { return true };
        let mut added_to = false;
        for (put, inst) in block.insts.iter().enumerate().skip(index + 1) {
            match &inst.kind {
                InstKind::SetField { value, .. } if *value == held => {
                    if !added_to {
                        return false;
                    }
                    self.at = (at, put);
                    let kept = self.nothing_after_can_fail();
                    self.at = (at, index);
                    if kept && let Some(slot) = self.dropped_saves.clone() {
                        self.line(&format!("store i1 true, ptr {slot}"));
                    }
                    return !kept;
                }
                InstKind::Call { args, .. } if args.contains(&held) => return true,
                InstKind::Binary { dest, .. } if *dest == taken => added_to = true,
                _ => {}
            }
        }
        true
    }

    /// Before a write reaches along `path` from a local into what a `lock ... as ref` block's value
    /// holds: the first block on the way is saved, so the write copies it and a crash or failure
    /// can put the old one back, and if there's none, the words the path comes to.
    pub(crate) fn save_along(&mut self, object: LocalId, path: &[String]) -> Result<(), String> {
        let (handle, whole) = if self.saving.contains(&object.0) {
            (object, path.to_vec())
        } else if let Some((handle, mut along)) = self.read_from_saving(object) {
            along.extend_from_slice(path);
            (handle, along)
        } else {
            return Ok(());
        };
        let (cell, kind) = self.operand(&Operand::Local(handle))?;
        if !matches!(kind, Kind::Boxed(_)) {
            return Ok(());
        }
        let (mut place, mut kind) = (self.offset(&cell, FIELDS_OFFSET), kind);
        for name in &whole {
            let (offset, inner) = self.field(&kind, name)?;
            place = self.offset(&place, offset);
            kind = inner;
            if kind.counted() || !matches!(kind, Kind::Struct(_)) {
                break;
            }
        }
        self.save_words_or_block(&cell, &place, &kind)
    }

    /// Saves what's at `place` in the lock's own `cell` before it's changed where it is: a block
    /// for the log to mark, so the change isn't a copy, and anything else a word at a time. Text is
    /// three words, not a block's address.
    pub(crate) fn save_words_or_block(&mut self, cell: &str, place: &str, kind: &Kind) -> Result<(), String> {
        if !kind.counted() || matches!(kind, Kind::Str | Kind::MaybeText) {
            return self.save_words(cell, place, kind);
        }
        self.declare("declare void @fennec_lock_save_ref(i64, i64, i64) nounwind");
        let (from, index) = self.word_in(cell, place);
        let old = self.temp();
        self.line(&format!("{old} = load i64, ptr {place}"));
        self.line(&format!("call void @fennec_lock_save_ref(i64 {from}, i64 {index}, i64 {old})"));
        Ok(())
    }

    /// For a put into the dict at `object.path` under a lock that saves what it changes, written in
    /// place: where the dict's address is, and an `i1` that holds when every block on the way to it
    /// from the lock's cell has one owner, the dict's own included. `None`, writing nothing, when
    /// the way there isn't only fields of blocks, and of structs held in place in them.
    pub(crate) fn dict_alone_along(
        &mut self,
        object: LocalId,
        path: &[String],
    ) -> Result<Option<(String, String)>, String> {
        let (handle, whole) = if self.saving.contains(&object.0) {
            (object, path.to_vec())
        } else if let Some((handle, mut along)) = self.read_from_saving(object) {
            along.extend_from_slice(path);
            (handle, along)
        } else {
            return Ok(None);
        };
        let cell_kind = self.kind_of(handle)?.clone();
        if !matches!(cell_kind, Kind::Boxed(_)) {
            return Ok(None);
        }
        // What each step reaches, worked out before anything's written.
        let mut steps = Vec::with_capacity(whole.len());
        let mut kind = cell_kind;
        for (step, name) in whole.iter().enumerate() {
            let (offset, inner) = self.field(&kind, name)?;
            let last = step + 1 == whole.len();
            let fits = match &inner {
                Kind::Dict(..) => last,
                Kind::Boxed(_) | Kind::Struct(_) => !last,
                _ => false,
            };
            if !fits {
                return Ok(None);
            }
            steps.push((offset, matches!(inner, Kind::Boxed(_))));
            kind = inner;
        }
        let (cell, _) = self.operand(&Operand::Local(handle))?;
        let mut place = self.offset(&cell, FIELDS_OFFSET);
        let mut all = "true".to_owned();
        let mut and = |emit: &mut Self, alone: String| {
            let both = emit.temp();
            emit.line(&format!("{both} = and i1 {all}, {alone}"));
            all = both;
        };
        let last = steps.len().saturating_sub(1);
        for (step, (offset, boxed)) in steps.into_iter().enumerate() {
            place = self.offset(&place, offset);
            if step < last && boxed {
                let block = self.temp();
                self.line(&format!("{block} = load ptr, ptr {place}"));
                let alone = self.alone(&block);
                and(self, alone);
                place = self.offset(&block, FIELDS_OFFSET);
            }
        }
        let dict = self.temp();
        self.line(&format!("{dict} = load ptr, ptr {place}"));
        let alone = self.alone(&dict);
        and(self, alone);
        Ok(Some((place, all)))
    }

    /// Before a builtin changes in place a value read from a field of a `lock ... as ref` block's
    /// value, like `payer.log.append(x)`, the runtime is told, so the change copies it and a
    /// crash can put the old one back. The value was read as `field = (handle.value).name`.
    pub(crate) fn save_before_change(&mut self, changed: &Operand) -> Result<(), String> {
        let Operand::Local(changed) = changed else { return Ok(()) };
        let Some((handle, path)) = self.read_from_saving(*changed) else { return Ok(()) };
        let (cell, kind) = self.operand(&Operand::Local(handle))?;
        let Kind::Boxed(_) = kind else { return Ok(()) };
        // The cell's fields, then each named step into the value held in place.
        let mut place = self.offset(&cell, FIELDS_OFFSET);
        let mut kind = kind;
        for (step, name) in path.iter().enumerate() {
            let (offset, inner) = self.field(&kind, name)?;
            place = self.offset(&place, offset);
            kind = inner;
            // Only the last step may lead to a block; the steps before stay inside the cell.
            if step + 1 < path.len() && !matches!(kind, Kind::Struct(_)) {
                return Ok(());
            }
        }
        if !kind.counted() {
            return Ok(());
        }
        self.save_words_or_block(&cell, &place, &kind)
    }

    /// Where a local's value was read from in a saving lock's value, in the block being written:
    /// the handle, and the path of fields from it, like `["value", "log"]`.
    fn read_from_saving(&self, local: LocalId) -> Option<(LocalId, Vec<String>)> {
        let (at, index) = self.at;
        let insts = self.function.blocks.get(at)?.insts.get(..index)?;
        let mut path = Vec::new();
        let mut wanted = local;
        for inst in insts.iter().rev() {
            if inst.kind.dest() != Some(wanted) {
                continue;
            }
            let InstKind::GetField { object: Operand::Local(object), field, .. } = &inst.kind else {
                return None;
            };
            path.push(field.clone());
            if self.saving.contains(&object.0) {
                path.reverse();
                return Some((*object, path));
            }
            wanted = *object;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    fn texts(source: &str) -> Result<String, String> {
        let mut module = fennec_syntax::parse(source).map_err(|err| format!("{err:?}"))?;
        let checked = fennec_check::check_and_resolve(&mut module).map_err(|err| format!("{err:?}"))?;
        let (units, _, _) = crate::emit::emit(&fennec_ir::lower(&module, &checked))?;
        Ok(units.into_iter().map(|unit| unit.text).collect())
    }

    /// A `with launch` line in a function that fails asks, at its crash's way out, whether its
    /// task's failure catches the crash, and, caught, gives the failure back as the function's
    /// own once its cleanups have run.
    #[test]
    fn a_with_launch_line_that_fails_asks_whether_it_catches_the_crash() -> Result<(), String> {
        let source = "\
from std.concurrent import Crashed

error Broke:
    pass

def work() fails Broke:
    fail Broke()

def run() -> int fails Broke | Crashed:
    with launch(() => work())?:
        return 1
    return 0

def main(stdout: Stdout) fails Broke | Crashed:
    stdout.print(run()?)
";
        let text = texts(source)?;
        let start = text.find(" @\"f_run\"(").ok_or("no `run`")?;
        let run = text.get(start..).unwrap_or_default();
        let run = run.get(..run.find("\n}\n").unwrap_or(run.len())).unwrap_or_default();
        assert!(run.contains("call i64 @fennec_crash_caught("), "{run}");
        assert!(run.contains("caught_given_back"), "{run}");
        Ok(())
    }

    /// A lock to write begins a log, saves each field before writing it, saves a list before
    /// appending to it, and keeps the log at its end. A lock to read does none of it.
    #[test]
    fn a_lock_to_write_saves_what_it_changes() -> Result<(), String> {
        let source = "\
struct Account:
    owner: str
    log: list[int]
    balance = 0

def pay(account: shared Account, amount: int):
    lock account as ref payer:
        payer.balance -= amount
        payer.owner = \"bo\"
        payer.log.append(amount)

def main(stdout: Stdout):
    shared ana = Account(owner=\"ana\", log=[], balance=10)
    pay(ana, amount=4)
    lock ana as current:
        stdout.print(current.balance)
";
        let text = texts(source)?;
        let pay = text.split("define").find(|function| function.contains("@\"f_pay\"(")).unwrap_or_default();
        // The lock begins and ends inline, asking the runtime only when another lock's held or
        // it saved what the runtime has to see.
        assert!(pay.contains("call i64 @fen_lock_begin("), "{pay}");
        assert!(pay.contains("call void @fen_lock_kept("), "{pay}");
        for call in ["save_text", "save_ref"] {
            assert!(pay.contains(&format!("call void @fennec_lock_{call}(")), "{call}: {pay}");
        }
        for helper in ["define internal i64 @fen_lock_begin(", "define internal void @fen_lock_kept("] {
            assert!(text.contains(helper), "{helper}: {text}");
        }
        assert!(
            text.contains("call i64 @fennec_lock_begin(") && text.contains("call void @fennec_lock_kept()")
        );
        assert!(text.contains("@fennec_lock_record = linkonce_odr global i64 0"), "{text}");
        // The balance, a number, is saved without a call while there's room.
        assert!(pay.contains("call void @fen_lock_save("), "{pay}");
        // The record's slot starts at 0, before any lock's begin stores the record in it.
        let lines: Vec<&str> = pay.lines().map(str::trim).collect();
        let zeroed = lines.windows(2).any(|pair| {
            pair[0]
                .strip_suffix(" = alloca i64")
                .is_some_and(|slot| pair[1] == format!("store i64 0, ptr {slot}"))
        });
        assert!(zeroed, "{pay}");
        assert!(text.contains("define internal void @fen_lock_save("), "{text}");
        let main =
            text.split("define").find(|function| function.contains("@\"f_main\"(")).unwrap_or_default();
        crate::absent::assert_absent(main, "@fennec_lock_begin(", main);
        assert!(!main.contains("@fen_lock_begin("), "{main}");
        Ok(())
    }

    /// A function with a lock to write leaves on every failure through `prop`, which puts back
    /// what the lock changed, word by word for its own cell, before the failure goes on.
    #[test]
    fn a_crash_in_a_lock_to_write_goes_through_the_undo() -> Result<(), String> {
        let source = "\
struct Tally:
    names: list[str]
    count = 0

def hit(tally: shared Tally):
    lock tally as ref held:
        held.count += 1
        held.names.append(\"x\")
        empty: list[int] = []
        held.count += empty[3]

def main(stdout: Stdout):
    shared tally = Tally(names=[])
    hit(tally)
";
        let text = texts(source)?;
        let hit = text.split("define").find(|function| function.contains("@\"f_hit\"(")).unwrap_or_default();
        let prop = hit.split("\nprop:\n").nth(1).unwrap_or_default();
        assert!(prop.contains("call void @fennec_lock_undo()"), "{hit}");
        assert!(prop.contains("call i64 @fennec_lock_undo_word("), "{hit}");
        assert!(hit.contains("br label %prop"), "{hit}");
        Ok(())
    }

    /// Checking proofs, a lock's end checks every place a call takes out of the lock's value, as
    /// the append's row in a loop in the lock's body is. The loop's body is written after the
    /// lock's end, so going by the places taken in what's written before it, the end checked
    /// nothing (#2621's program).
    #[test]
    fn a_locks_end_checks_a_place_taken_in_a_loop_in_its_body() -> Result<(), String> {
        let source = "\
struct Row:
    items: list[str]
    seen = 0

struct Shelf:
    rows: list[Row]

def appended(shelf: shared Shelf, count: int, limits: list[int]):
    lock shelf as ref held:
        for turn in range(count):
            held.rows[0].items.append(f\"row {turn}, a text long enough for a block\")
    held_seen = limits[count]
    lock shelf as ref held:
        held.rows[0].seen += held_seen

def main(stdout: Stdout):
    shared shelf = Shelf(rows=[Row(items=[])])
    appended(shelf, count=2, limits=[1, 2, 3])
    lock shelf as kept:
        stdout.print(len(kept.rows[0].items))
";
        let mut module = fennec_syntax::parse(source).map_err(|err| format!("{err:?}"))?;
        let checked = fennec_check::check_and_resolve(&mut module).map_err(|err| format!("{err:?}"))?;
        let program = fennec_ir::lower(&module, &checked);
        let checking = crate::Shared { proofs: crate::Proofs::Checked, ..crate::Shared::default() };
        let (units, shared, _) = crate::emit::emit_with(&program, crate::emit::Cpu::default(), checking)?;
        let text: String = units.into_iter().map(|unit| unit.text).collect();
        let appended =
            text.split("define").find(|function| function.contains("@\"f_appended\"(")).unwrap_or_default();
        let proof = "proof broken: nothing is out of its place when a lock's block ends";
        let symbol = shared
            .literals
            .iter()
            .find(|(_, said)| said.as_str() == proof)
            .map(|(symbol, _)| format!("load ptr, ptr @\"{symbol}\""))
            .ok_or_else(|| format!("no lock's end checks a place:\n{appended}"))?;
        assert!(appended.contains(&symbol), "{appended}");
        Ok(())
    }

    /// A put after a lookup of the same key in the same dict, under a lock, uses the lookup's
    /// entry when the dict there now is the block it searched. A different key, a different dict,
    /// a key worked out again by a call, a put between that may grow the dict, and a key's local
    /// changed between each look on their own, with no entry to reuse.
    #[test]
    fn a_put_reuses_a_lookup_of_its_own_key_and_dict_only() -> Result<(), String> {
        let source = "\
struct Table:
    counts = dict[int, int]()
    others = dict[int, int]()

def next(key: int) -> int:
    return key + 1

def same(table: shared Table, key: int):
    lock table as ref held:
        held.counts[key] = (held.counts.get(key) else 0) + 1

def other_key(table: shared Table, key: int):
    lock table as ref held:
        held.counts[key + 1] = (held.counts.get(key) else 0) + 1

def other_dict(table: shared Table, key: int):
    lock table as ref held:
        held.others[key] = (held.counts.get(key) else 0) + 1

def called(table: shared Table, key: int):
    lock table as ref held:
        held.counts[next(key)] = (held.counts.get(next(key)) else 0) + 1

def grown(table: shared Table, key: int):
    lock table as ref held:
        through = held.counts
        found = through.get(key) else 0
        held.counts[key + 50] = 1
        held.counts[key] = found + 1

def moved(table: shared Table, key: int):
    lock table as ref held:
        mut moving = key
        found = held.counts.get(moving) else 0
        moving = moving + 1
        held.counts[moving] = found + 1

def main(stdout: Stdout):
    shared table = Table()
    same(table, key=1)
    grown(table, key=1)
    moved(table, key=1)
    other_key(table, key=1)
    other_dict(table, key=1)
    called(table, key=1)
    lock table as held:
        stdout.print(held.counts, held.others)
";
        let text = texts(source)?;
        let function = |name: &str| {
            text.split("define")
                .find(|function| function.contains(&format!("@\"f_{name}\"(")))
                .unwrap_or_default()
        };
        // The block a reused entry comes into: `have` and its number, not `have_bytes`.
        let reuses = |body: &str| {
            body.match_indices("label %have").any(|(at, found)| {
                body.get(at + found.len()..)
                    .and_then(|rest| rest.chars().next())
                    .is_some_and(|next| next.is_ascii_digit())
            })
        };
        assert!(reuses(function("same")), "{}", function("same"));
        for name in ["other_key", "other_dict", "called", "grown", "moved"] {
            let body = function(name);
            assert!(body.contains("label %in_place"), "{name} still writes in place: {body}");
            assert!(!reuses(body), "{name}: {body}");
        }
        Ok(())
    }

    /// A plain write under a lock is saved only if something after it, before the lock ends, can
    /// crash or fail. The kernel's two lines aren't: each ends its lock with the write, its sum's
    /// check before it. Writes followed only by reads and compares of numbers aren't either. One
    /// followed by a sum, a write that may copy, a call that allocates, or the rest of a loop is.
    #[test]
    fn only_a_write_something_after_can_undo_is_saved() -> Result<(), String> {
        let source = "\
struct Tally:
    a = 0
    b = 0
    counts = dict[int, int]()

def made(n: int) -> list[int]:
    return [n, n]

def counter(tally: shared Tally):
    lock tally as ref held:
        held.a += 1

def counted(tally: shared Tally, key: int):
    lock tally as ref held:
        held.counts[key] = (held.counts.get(key) else 0) + 1

def compared(tally: shared Tally):
    lock tally as ref held:
        held.a += 1
        same = held.a == held.b
        bigger = held.a > 3
        both = same and bigger

def two(tally: shared Tally):
    lock tally as ref held:
        held.a += 1
        held.b += 1

def written_twice(tally: shared Tally):
    lock tally as ref held:
        held.a = 1
        held.b = 2

def looped(tally: shared Tally, times: int):
    lock tally as ref held:
        for step in range(times):
            held.a = step

def allocating(tally: shared Tally):
    lock tally as ref held:
        held.a = 5
        held.b = len(made(held.a))

def together(tally: shared Tally, other: shared Tally):
    lock tally, other as ref one, ref two:
        one.a += 1
        two.a += 1

def main(stdout: Stdout):
    shared tally = Tally()
    shared other = Tally()
    together(tally, other=other)
    counter(tally)
    counted(tally, key=1)
    compared(tally)
    two(tally)
    written_twice(tally)
    looped(tally, times=3)
    allocating(tally)
    lock tally as held:
        stdout.print(held.a, held.b)
";
        let text = texts(source)?;
        let saves = |name: &str| {
            let body = text
                .split("define")
                .find(|function| function.contains(&format!("@\"f_{name}\"(")))
                .unwrap_or_default();
            body.matches("call void @fen_lock_save(").count()
        };
        assert_eq!(saves("counter"), 0, "the kernel's int line");
        assert_eq!(saves("counted"), 0, "the kernel's dict line");
        assert_eq!(saves("compared"), 0, "a write followed by compares of numbers");
        assert_eq!(saves("two"), 1, "the first of two sums, which the second's overflow can undo");
        assert_eq!(saves("written_twice"), 1, "the first of two writes, as the second may copy");
        assert_eq!(saves("looped"), 1, "a write in a loop, which the next turn can undo");
        assert_eq!(saves("allocating"), 1, "a write before a call that allocates");
        assert_eq!(saves("together"), 1, "two locks taken together: the first sum is saved, the last isn't");
        Ok(())
    }
}
