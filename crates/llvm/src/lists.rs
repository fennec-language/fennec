//! Plain structs, tuples and lists, laid out as the runtime lays them out.

use std::fmt::Write as _;

use fennec_ir::{InstKind, LocalId, Operand, PlaceStep};
use fennec_layout::ListItem;
use fennec_rt::embed::layout::{FIELDS, LIST_ITEMS, LIST_LENGTH, LIST_ROOM};
use fennec_syntax::{BinOp, Span};

use crate::analysis::Reserved;
use crate::emit::{Emit, FIELD_ACCESS, HEADER_ACCESS, ITEM_ACCESS, VALUE_ACCESS};
use crate::kinds::{Kind, element_symbol};
use crate::uniqueness::{FieldPath, item_step, list_place};

/// Something an inline struct or enum owns, at its offset.
#[derive(Clone)]
pub(crate) enum InlinePart {
    /// A block, always there.
    Block(u32, Kind),
    /// An enum of this layout, whose blocks depend on its case.
    Enum(u32, u32),
    /// An array's items, from where it starts: how many, how far apart, and what each owns,
    /// counted in a loop rather than item by item.
    Items(u32, u32, u32, Vec<InlinePart>),
}

/// Where a shared enum case's block starts counting: 2^62, which is 2^14 times the mark for a
/// block that's never freed (`IMMORTAL`, 2^48), so a count off by one now and then stays above it.
const SHARED_CASE_COUNT: u64 = fennec_rt::embed::heap::IMMORTAL << 14;

/// How many blocks an inline value can hold with counting them written out where it's copied or let
/// go of. One holding more is counted by a function of its own: written out everywhere, a function
/// with a few such values came to 200,000 lines of LLVM and half a minute of building.
const COUNTED_IN_PLACE: usize = 12;

impl InlinePart {
    fn shifted(self, by: u32) -> InlinePart {
        match self {
            InlinePart::Block(offset, held) => InlinePart::Block(offset + by, held),
            InlinePart::Enum(offset, id) => InlinePart::Enum(offset + by, id),
            InlinePart::Items(offset, count, stride, parts) => {
                InlinePart::Items(offset + by, count, stride, parts)
            }
        }
    }
}

/// A case's field: its name, where it goes, and how it's held if the compiler builds it.
type CaseField = (String, u32, Option<Kind>);

/// Where a block's fields start.
pub(crate) const FIELDS_OFFSET: u32 = FIELDS.unsigned_abs();
/// The room a string that pieces are added to starts with, in bytes.
const PIECES_ROOM: u32 = 64;

/// How many items a list a loop fills is made with room for, at most, when the loop may leave long
/// before its last turn.
const SOME_ROOM: u32 = 4096;

impl Emit<'_, '_, '_> {
    /// The address `offset` bytes into something.
    pub(crate) fn offset(&mut self, base: &str, offset: u32) -> String {
        let at = self.temp();
        self.line(&format!("{at} = getelementptr inbounds i8, ptr {base}, i64 {offset}"));
        at
    }

    pub(crate) fn layout_of(&self, id: u32) -> Result<&'_ fennec_layout::Layout, String> {
        self.module.layouts.get(id).ok_or_else(|| "no such layout".to_owned())
    }

    pub(crate) fn field(&self, kind: &Kind, name: &str) -> Result<(u32, Kind), String> {
        let (Kind::Struct(id) | Kind::Boxed(id)) = kind else {
            return Err(format!("it reads a field of a {kind}, which the compiler can't build yet"));
        };
        let layout = self.layout_of(*id)?;
        let field = layout.fields.iter().find(|field| field.name == name).ok_or("no such field")?;
        let held = Kind::from_ty(self.module.layouts, field.ty)
            .ok_or_else(|| format!("its `{name}` field is one the compiler can't build yet"))?;
        Ok((field.offset, held))
    }

    /// A new block of a boxed type, its shape's number read from a symbol.
    pub(crate) fn new_block(&mut self, id: u32) -> Result<String, String> {
        if self.is_native(id) {
            return self.new_native_block(id);
        }
        let shape = self.shape_of(id)?;
        self.declare("declare ptr @fennec_alloc(i64) nounwind");
        let block = self.temp();
        self.line(&format!("{block} = call ptr @fennec_alloc(i64 {shape})"));
        Ok(block)
    }

    /// The runtime's number for the shape of a layout's blocks, which a plain layout has too.
    pub(crate) fn shape_of(&mut self, id: u32) -> Result<String, String> {
        let name = self.layout_of(id)?.name.clone();
        let symbol = format!("h_{name}");
        self.module.add_shape(&symbol, id);
        self.declare(&format!("@\"{symbol}\" = external dso_local global i64"));
        let shape = self.temp();
        self.line(&format!("{shape} = load i64, ptr @\"{symbol}\", !invariant.load !1"));
        Ok(shape)
    }

    /// Writes a value inside something that hasn't held one before, with an owner if it needs one.
    pub(crate) fn fill(
        &mut self,
        kind: &Kind,
        operand: &Operand,
        at: &str,
        access: &str,
    ) -> Result<(), String> {
        let (value, fresh) = self.value_for(operand, kind)?;
        // A block in a local read only here is handed over, as a copy from one is: the list a
        // struct is made with, built just before, then has one owner.
        let handed = match operand {
            Operand::Local(local)
                if kind.counted()
                    && !fresh
                    && self.owns(*local)
                    && (self.known.moves(*local) || self.made_here_last(*local)) =>
            {
                Some(*local)
            }
            _ => None,
        };
        if kind.counted() && !fresh && handed.is_none() {
            self.retain_value(&value, kind);
        }
        self.store_field(kind, &value, at, access);
        if let Some(local) = handed {
            let (slot, text) = (self.slot(local), self.text_of(kind));
            self.line(&format!("store {text} zeroinitializer, ptr {slot}"));
        }
        // An inline struct in a local read only here moves its blocks over; any other gets
        // another owner for each.
        let moved = !fresh
            && matches!(operand, Operand::Local(local) if self.owns_inline(*local) && self.known.moves(*local));
        if moved {
            let zero = self.zero_line(kind, &value);
            self.line(&zero);
        } else if !fresh {
            self.retain_inline(kind, at);
        }
        Ok(())
    }

    /// What an optional held as an enum is as one word: what its `Some` holds, where, and how it's
    /// read. As `None` never writes that word, it's null for `None`.
    pub(crate) fn word_of_optional<'a>(
        &mut self,
        kind: &Kind,
        at: &str,
        access: &'a str,
    ) -> Result<(Option<Kind>, String, &'a str), String> {
        let (_, fields) = self.case_of(kind, "Some")?;
        let (_, offset, field) = fields.first().cloned().ok_or("an optional with nothing in it")?;
        let (base, inner) = if matches!(kind, Kind::Boxed(_)) {
            let block = self.temp();
            self.line(&format!("{block} = load ptr, ptr {at}{access}"));
            (self.fields_at(&block, kind), "")
        } else {
            (at.to_owned(), access)
        };
        Ok((field, self.offset(&base, offset), inner))
    }

    /// An optional at `at` in a list, a dict or a table, as the `T??` it goes into holds it: that has
    /// it as one word, where they have it as an enum. `None` for anything both hold the same way.
    pub(crate) fn word_for_optional(
        &mut self,
        held: &Kind,
        optional: &Kind,
        at: &str,
        access: &str,
    ) -> Result<Option<(Kind, String)>, String> {
        let Some(word @ (Kind::Maybe(_) | Kind::MaybeText)) = self.some_kind(optional) else {
            return Ok(None);
        };
        if !self.is_optional(held) {
            return Ok(None);
        }
        let (_, place, access) = self.word_of_optional(held, at, access)?;
        let value = self.load_field(&word, &place, access);
        Ok(Some((word, value)))
    }

    /// Reads a value inside something into a local, with an owner if it needs one.
    pub(crate) fn read_into(
        &mut self,
        dest: LocalId,
        kind: &Kind,
        at: &str,
        access: &str,
    ) -> Result<(), String> {
        let wanted = self.kind_of(dest)?.clone();
        // A list's items hold an optional as an enum, where a local holds it as one word.
        let (kind, at, access) =
            if matches!(wanted, Kind::Maybe(_) | Kind::MaybeText) && self.is_optional(kind) {
                let (field, place, inner) = self.word_of_optional(kind, at, access)?;
                // A header in the enum and in the local: `None` leaves it all zero.
                if field == Some(Kind::Str) && wanted == Kind::MaybeText {
                    let header = self.load_field(&Kind::Str, &place, inner);
                    if !self.known.is_borrowed(dest) && !self.known.is_taken(dest) {
                        self.retain_text(&header);
                    }
                    return self.assign(dest, &header);
                }
                (wanted.clone(), place, inner)
            } else {
                (kind.clone(), at.to_owned(), access)
            };
        let (kind, at) = (&kind, at.as_str());
        if kind.in_memory() {
            return self.assign_memory(dest, at, access);
        }
        // A string a dict holds as a block, read into a local that holds a header: with an owner
        // of its own, except in a borrowed local, which nothing lets go of (#1986).
        if *kind == Kind::TextBlock && matches!(wanted, Kind::Str | Kind::MaybeText) {
            let block = self.load_field(kind, at, access);
            let header = if self.known.is_borrowed(dest) {
                self.text_of_held_block(&block)
            } else {
                self.text_from_borrowed_block(&block)
            };
            return self.assign(dest, &header);
        }
        let value = self.load_field(kind, at, access);
        if kind.counted() && !self.known.is_borrowed(dest) && !self.known.is_taken(dest) {
            self.retain_value(&value, kind);
        }
        self.assign(dest, &value)
    }

    /// What's owned inside an inline struct or enum, its inner structs' fields too. Nothing for
    /// anything else, or for an enum whose cases are all plain.
    pub(crate) fn inline_parts(&self, kind: &Kind) -> Vec<InlinePart> {
        if let Some(shape) = self.array_shape(kind).filter(|shape| !shape.boxed) {
            let each = match &shape.item {
                Kind::Struct(_) => self.inline_parts(&shape.item),
                Kind::Enum(id) if !self.case_parts(*id).is_empty() => vec![InlinePart::Enum(0, *id)],
                held if held.counted() => vec![InlinePart::Block(0, held.clone())],
                _ => Vec::new(),
            };
            return if each.is_empty() {
                Vec::new()
            } else {
                vec![InlinePart::Items(0, shape.count, shape.stride, each)]
            };
        }
        match kind {
            Kind::Struct(id) => {
                self.module.layouts.get(*id).map_or_else(Vec::new, |layout| self.parts_of(&layout.fields))
            }
            Kind::Enum(id) if !self.case_parts(*id).is_empty() => vec![InlinePart::Enum(0, *id)],
            _ => Vec::new(),
        }
    }

    /// Whether an inline struct or enum owns anything.
    pub(crate) fn holds_inline(&self, kind: &Kind) -> bool {
        !self.inline_parts(kind).is_empty()
    }

    fn parts_of(&self, fields: &[fennec_layout::Field]) -> Vec<InlinePart> {
        let mut found = Vec::new();
        for field in fields {
            match Kind::from_ty(self.module.layouts, field.ty) {
                Some(inner @ Kind::Struct(_)) => {
                    found
                        .extend(self.inline_parts(&inner).into_iter().map(|part| part.shifted(field.offset)));
                }
                Some(Kind::Enum(id)) if !self.case_parts(id).is_empty() => {
                    found.push(InlinePart::Enum(field.offset, id));
                }
                Some(held) if held.counted() => found.push(InlinePart::Block(field.offset, held)),
                _ => {}
            }
        }
        found
    }

    /// Each case of an enum that owns anything: its number, and what it owns.
    fn case_parts(&self, id: u32) -> Vec<(usize, Vec<InlinePart>)> {
        let Some(cases) = self.module.layouts.get(id).and_then(|layout| layout.cases.as_ref()) else {
            return Vec::new();
        };
        cases
            .iter()
            .enumerate()
            .map(|(number, case)| (number, self.parts_of(&case.fields)))
            .filter(|(_, parts)| !parts.is_empty())
            .collect()
    }

    /// One more owner, or one fewer, for each block in what an inline part holds: for an enum,
    /// by the case it's in now.
    fn count_part(&mut self, part: InlinePart, at: &str, more: bool) {
        match part {
            InlinePart::Block(offset, held) => {
                let (place, block, text) = (self.offset(at, offset), self.temp(), self.text_of(&held));
                self.line(&format!("{block} = load {text}, ptr {place}"));
                if more {
                    self.retain_value(&block, &held);
                } else {
                    self.release_kind(&block, &held);
                }
            }
            InlinePart::Enum(offset, id) => {
                let base = self.offset(at, offset);
                let whole = [InlinePart::Enum(0, id)];
                if self.counted_apart(&whole) {
                    self.count_by_call((id, &whole), &base, more);
                } else {
                    self.count_case(id, &base, more);
                }
            }
            InlinePart::Items(offset, count, stride, parts) => {
                let base = self.offset(at, offset);
                self.each_position(&count.to_string(), |emit, position| {
                    let item = emit.temp();
                    emit.line(&format!(
                        "{item} = getelementptr inbounds [{stride} x i8], ptr {base}, i64 {position}"
                    ));
                    for part in parts.clone() {
                        emit.count_part(part, &item, more);
                    }
                    Ok(())
                })
                .unwrap_or_default();
            }
        }
    }

    /// Counts what the enum of layout `id` at `base` holds, by the case it's in now.
    fn count_case(&mut self, id: u32, base: &str, more: bool) {
        let (tag, done) = (self.temp(), self.label("counted"));
        self.line(&format!("{tag} = load i64, ptr {base}"));
        for (number, parts) in self.case_parts(id) {
            let (this, next, same) = (self.label("case"), self.label("not_case"), self.temp());
            self.line(&format!("{same} = icmp eq i64 {tag}, {number}"));
            self.line(&format!("br i1 {same}, label %{this}, label %{next}"));
            self.start_block(&this);
            for part in parts {
                self.count_part(part, base, more);
            }
            self.line(&format!("br label %{done}"));
            self.start_block(&next);
        }
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
    }

    /// Marks each block a constant held in place holds as living for the whole run, as a constant
    /// held in a block is, so a task anywhere can read it and it's never counted as left over.
    pub(crate) fn keep_inline(&mut self, kind: &Kind, at: &str) {
        for part in self.inline_parts(kind) {
            self.keep_part(part, at);
        }
    }

    fn keep_part(&mut self, part: InlinePart, at: &str) {
        match part {
            InlinePart::Block(offset, held) => {
                let place = self.offset(at, offset);
                let block = match &held {
                    // A string's block, when its header holds one: null when it's inline or `None`.
                    Kind::Str | Kind::MaybeText => {
                        let header = self.temp();
                        self.line(&format!("{header} = load {}, ptr {place}", crate::headers::HEADER));
                        self.header_block(&header)
                    }
                    Kind::List(_)
                    | Kind::Dict(..)
                    | Kind::Boxed(_)
                    | Kind::Bytes
                    | Kind::Closure(..)
                    // A closure in a field, where a generator is held the same way.
                    | Kind::Gen
                    | Kind::Maybe(_) => {
                        let block = self.temp();
                        self.line(&format!("{block} = load ptr, ptr {place}"));
                        block
                    }
                    // A capability: never a constant's.
                    _ => return,
                };
                let none = self.temp();
                self.line(&format!("{none} = icmp eq ptr {block}, null"));
                let (keep, done) = (self.label("keep_block"), self.label("kept_block"));
                self.line(&format!("br i1 {none}, label %{done}, label %{keep}"));
                self.start_block(&keep);
                self.declare("declare void @fennec_constant_kept(ptr) nounwind");
                self.line(&format!("call void @fennec_constant_kept(ptr {block})"));
                self.line(&format!("br label %{done}"));
                self.start_block(&done);
            }
            InlinePart::Enum(offset, id) => {
                let (base, tag, done) = (self.offset(at, offset), self.temp(), self.label("kept_case"));
                self.line(&format!("{tag} = load i64, ptr {base}"));
                for (number, parts) in self.case_parts(id) {
                    let (this, next, same) =
                        (self.label("keep_case"), self.label("not_kept_case"), self.temp());
                    self.line(&format!("{same} = icmp eq i64 {tag}, {number}"));
                    self.line(&format!("br i1 {same}, label %{this}, label %{next}"));
                    self.start_block(&this);
                    for part in parts {
                        self.keep_part(part, &base);
                    }
                    self.line(&format!("br label %{done}"));
                    self.start_block(&next);
                }
                self.line(&format!("br label %{done}"));
                self.start_block(&done);
            }
            InlinePart::Items(offset, count, stride, parts) => {
                let base = self.offset(at, offset);
                self.each_position(&count.to_string(), |emit, position| {
                    let item = emit.temp();
                    emit.line(&format!(
                        "{item} = getelementptr inbounds [{stride} x i8], ptr {base}, i64 {position}"
                    ));
                    for part in parts.clone() {
                        emit.keep_part(part, &item);
                    }
                    Ok(())
                })
                .unwrap_or_default();
            }
        }
    }

    /// One more owner for each block an inline struct or enum at `at` holds.
    pub(crate) fn retain_inline(&mut self, kind: &Kind, at: &str) {
        self.count_inline(kind, at, true);
    }

    /// One owner fewer for each block an inline struct or enum at `at` holds.
    pub(crate) fn release_inline(&mut self, kind: &Kind, at: &str) {
        self.count_inline(kind, at, false);
    }

    fn count_inline(&mut self, kind: &Kind, at: &str, more: bool) {
        let parts = self.inline_parts(kind);
        // An enum is counted apart, or not, as a part of what holds it.
        if let Kind::Struct(id) = kind
            && self.counted_apart(&parts)
        {
            return self.count_by_call((*id, &parts), at, more);
        }
        for part in parts {
            self.count_part(part, at, more);
        }
    }

    /// Whether what `parts` hold is counted by a function of its own, called: when that's a lot of
    /// text to write at every place a value is copied or let go of, on every way out of a function.
    fn counted_apart(&self, parts: &[InlinePart]) -> bool {
        self.blocks_held(parts) > COUNTED_IN_PLACE
    }

    /// How many blocks counting `parts` is written for, an enum's in every case.
    fn blocks_held(&self, parts: &[InlinePart]) -> usize {
        parts
            .iter()
            .map(|part| match part {
                InlinePart::Block(..) => 1,
                InlinePart::Enum(_, id) => {
                    self.case_parts(*id).iter().map(|(_, held)| self.blocks_held(held)).sum()
                }
                InlinePart::Items(.., held) => self.blocks_held(held),
            })
            .sum()
    }

    /// Counts an inline value of layout `id` at `at` by calling the function that does, written
    /// once in this module and named for the layout.
    fn count_by_call(&mut self, (id, parts): (u32, &[InlinePart]), at: &str, more: bool) {
        let named = self.module.layouts.get(id).map(|layout| layout.name.clone()).unwrap_or_default();
        let helper = format!("@\"{}_{named}\"", if more { "fen_keep_inline" } else { "fen_let_go_inline" });
        if !self.module.has_helper(&helper) {
            let body = self.written_apart(|emit| {
                "entry".clone_into(&mut emit.current);
                for part in parts.iter().cloned() {
                    match part {
                        InlinePart::Enum(0, held) if held == id => emit.count_case(held, "%value", more),
                        part => emit.count_part(part, "%value", more),
                    }
                }
            });
            let text =
                format!("define internal void {helper}(ptr %value) #0 {{\nentry:\n{body}  ret void\n}}\n\n");
            self.module.add_helper(&helper, text);
        }
        self.line(&format!("call void {helper}(ptr {at})"));
        if !more && !parts.iter().all(|part| self.part_goes_quietly(part)) {
            self.owe_free_check();
        }
    }

    /// Whether letting go of what a part holds can't run program code, as
    /// [`Self::lets_go_quietly`] says of a kind.
    fn part_goes_quietly(&self, part: &InlinePart) -> bool {
        match part {
            InlinePart::Block(_, held) => self.lets_go_quietly(held),
            InlinePart::Enum(_, id) => self
                .case_parts(*id)
                .iter()
                .flat_map(|(_, held)| held)
                .all(|held| self.part_goes_quietly(held)),
            InlinePart::Items(.., held) => held.iter().all(|held| self.part_goes_quietly(held)),
        }
    }

    /// Where the fields of what's in `base` start: inline, or in a block.
    pub(crate) fn fields_at(&mut self, base: &str, kind: &Kind) -> String {
        if matches!(kind, Kind::Boxed(_)) { self.offset(base, FIELDS_OFFSET) } else { base.to_owned() }
    }

    /// Whether the struct being made here is the last thing to read a local it's made with.
    fn made_here_last(&self, local: LocalId) -> bool {
        self.known.is_last_made((self.at.0, self.at.1), local)
    }

    pub(crate) fn make(&mut self, dest: LocalId, fields: &[Operand]) -> Result<(), String> {
        let kind = self.kind_of(dest)?.clone();
        let (Kind::Struct(id) | Kind::Boxed(id)) = kind else {
            return Err("it makes something the compiler can't build yet".to_owned());
        };
        let written: Vec<(u32, Option<Kind>)> = self
            .layout_of(id)?
            .fields
            .iter()
            .map(|field| (field.offset, Kind::from_ty(self.module.layouts, field.ty)))
            .collect();
        let block = if matches!(kind, Kind::Boxed(_)) { Some(self.new_block(id)?) } else { None };
        // Holding blocks, it's made beside what the local holds, which may be read for it.
        let beside = (block.is_none() && self.holds_inline(&kind)).then(|| self.place_for(&kind));
        let base = match (&block, &beside) {
            (Some(block), _) => self.offset(block, FIELDS_OFFSET),
            (None, Some(place)) => place.clone(),
            (None, None) => self.slot(dest),
        };
        let access = if block.is_some() { FIELD_ACCESS } else { "" };
        let given = fields.len();
        for ((offset, held), value) in written.iter().cloned().zip(fields) {
            let held = held.ok_or("a field the compiler can't build yet")?;
            let at = self.offset(&base, offset);
            self.fill(&held, value, &at, access)?;
        }
        // What the IR doesn't give, an error's notes, starts with none.
        for (offset, _) in written.iter().skip(given) {
            let at = self.offset(&base, *offset);
            self.line(&format!("store i64 0, ptr {at}{access}"));
        }
        if let (Some(block), true) = (&block, self.module.threads && self.is_cell(&kind)) {
            // Before anything else holds it: what it was given goes in its table.
            self.declare("declare ptr @fennec_shared_new(ptr) nounwind");
            let made = self.temp();
            self.line(&format!("{made} = call ptr @fennec_shared_new(ptr {block})"));
            self.leave_if_failed();
        }
        if let Some(block) = block {
            self.assign(dest, &block)?;
        }
        if let Some(place) = beside {
            self.assign_memory_owned(dest, &place)?;
        }
        Ok(())
    }

    pub(crate) fn get_field(&mut self, dest: LocalId, object: &Operand, field: &str) -> Result<(), String> {
        // A field that's taken out only when its append comes isn't read where it's written: the
        // item read just before has failed if it isn't there, and nothing is out meanwhile.
        if self.known.path_waits(dest) && self.known.path_due(self.at).is_none_or(|(due, ..)| *due != dest) {
            return Ok(());
        }
        if let Some((root, list_path, index)) = self.known.path_home(dest).cloned() {
            let held = self.place_kind(root, &list_path)?;
            if self.is_id_map(&held) {
                let span = self.here_span();
                return self.take_from_table_item(dest, (root, &list_path, &index), field, span);
            }
            if matches!(held, Kind::Dict(..)) {
                let span = self.here_span();
                return self.take_from_dict_value(dest, (root, &list_path, &index), field, span);
            }
            return self.take_from_item(dest, (root, &list_path, &index), field);
        }
        let (base, kind) = self.operand(object)?;
        // A field taken out to change: its count only means something if what holds it is alone.
        let base = match object {
            Operand::Local(local) if self.known.is_taken(dest) && matches!(kind, Kind::Boxed(_)) => {
                let place = self.slot(*local);
                self.block_to_change((*local, &[]), &place, &kind)
            }
            _ => base,
        };
        let (offset, held) = self.field(&kind, field)?;
        let fields = self.fields_at(&base, &kind);
        let at = self.offset(&fields, offset);
        // Taken out of what a lock holds, and put back changed, which saves nothing itself: what
        // was there is saved first. Text is then shared with the log, so what first adds to it
        // copies it, and the rest add to it where it is.
        if let Operand::Local(local) = object
            && self.known.is_taken(dest)
            && self.saving.contains(&local.0)
            && self.saved_as_taken(dest)
        {
            self.save_words_or_block(&base, &at, &held)?;
        }
        let access = if matches!(kind, Kind::Boxed(_)) { FIELD_ACCESS } else { "" };
        // A call given the field changes it out of its place, and a crash there would leave what it
        // was in it, let go of already.
        if let Operand::Local(from) = object
            && self.known.is_taken(dest)
            && self.left_out_at(self.at, dest)
        {
            self.note_taken_out(dest, *from, (&at, &held, access));
        }
        self.read_into(dest, &held, &at, access)
    }

    /// `root.list[index].field` or `list[index].field`, taken out to change and put back: the
    /// root, the list and the item are each made alone first, so the field's one owner is the
    /// item it goes back to.
    fn take_from_item(
        &mut self,
        dest: LocalId,
        (root, list_path, index): (LocalId, &[String], &Operand),
        field: &str,
    ) -> Result<(), String> {
        let index_operand = index;
        let (index, _) = self.operand(index)?;
        self.save_for_take(root, list_path)?;
        let list = self.list_for_item_at(root, list_path, &index)?;
        let item_kind = self.place_kind(root, list_path)?;
        let Kind::List(item) = item_kind else { return Err("an item of something else".to_owned()) };
        let held = self.item_kind(item)?;
        if !matches!(held, Kind::Boxed(_) | Kind::Struct(_)) {
            return Err(format!("it takes a field of a {held} item, which the compiler can't build yet"));
        }
        // The item was read at this index just before, so it's inside the list, counting from
        // the end if it's negative.
        let length = self.list_length(&list);
        let (negative, from_end, position) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{negative} = icmp slt i64 {index}, 0"));
        self.line(&format!("{from_end} = add i64 {index}, {length}"));
        self.line(&format!("{position} = select i1 {negative}, i64 {from_end}, i64 {index}"));
        let span = self.here_span();
        self.proof_inside(&list, &position, "item read just before still inside its list", span);
        // An item in place: its field is right there in the list, which is alone.
        if matches!(held, Kind::Struct(_)) {
            let memory = held.memory(self.module.layouts);
            let at = self.item_address(&list, &memory, &position);
            let (offset, inner) = self.field(&held, field)?;
            let place = self.offset(&at, offset);
            if self.left_out_at(self.at, dest) {
                self.note_taken_out(dest, root, (&place, &inner, ITEM_ACCESS));
            }
            let value = self.load_field(&inner, &place, ITEM_ACCESS);
            return self.assign(dest, &value);
        }
        let at = self.item_address(&list, "ptr", &position);
        let block = match item_step(index_operand) {
            Some(step) => {
                let along: Vec<String> = list_path.iter().cloned().chain([step]).collect();
                self.block_to_change((root, &along), &at, &held)
            }
            None if self.is_cell(&held) => {
                let block = self.temp();
                self.line(&format!("{block} = load ptr, ptr {at}"));
                block
            }
            None => self.alone_at(&at, "fennec_unshare"),
        };
        let (offset, inner) = self.field(&held, field)?;
        let fields = self.fields_at(&block, &held);
        let place = self.offset(&fields, offset);
        if self.left_out_at(self.at, dest) {
            self.note_taken_out(dest, root, (&place, &inner, FIELD_ACCESS));
        }
        let value = self.load_field(&inner, &place, FIELD_ACCESS);
        self.assign(dest, &value)
    }

    /// What's done for an instruction reading a place out for a call or writing it back, if it
    /// is one: the place is taken out when it's reached, from the root down, each block on the
    /// way made alone before anything inside it is. So its one owner is the place, and a block's
    /// count is only given up where this thread holds it. Everything else on the way isn't read.
    pub(crate) fn place_inst(&mut self, inst: &InstKind, span: Span) -> Option<Result<(), String>> {
        match inst {
            InstKind::GetField { dest, .. }
            | InstKind::GetIndex { dest, .. }
            | InstKind::GetSome { dest, .. }
            | InstKind::GetMember { dest, .. } => {
                if self.known.is_place_part(*dest) {
                    return Some(Ok(()));
                }
                self.known.place_taken(self.function, *dest)?;
                // Failing to reach it comes first, as it's written, and the rest can wait.
                if self.known.place_waits(*dest) {
                    return Some(self.walk_place(*dest, false, span).map(|_| ()));
                }
                Some(self.take_place(*dest, span))
            }
            // Wrapped on the way back in what already holds it.
            InstKind::MakeSome { dest, .. } | InstKind::MakeMember { dest, .. }
                if self.known.is_place_part(*dest) =>
            {
                Some(Ok(()))
            }
            InstKind::SetField { object, value: Operand::Local(put), .. }
            | InstKind::SetIndex { object, value: Operand::Local(put), .. }
            | InstKind::Copy { dest: object, value: Operand::Local(put) } => {
                if self.known.is_place_part(*object) {
                    return Some(Ok(()));
                }
                let holder = self.known.place_holder(*put)?;
                Some(self.put_place_back(holder))
            }
            _ => None,
        }
    }

    /// Takes out each place this instruction changes that was waiting for it. Letting go of the
    /// local, as a lock's end does, changes no place, so it takes nothing out: a take there would
    /// leave the slot saying the place is out with nothing to put it back, and a crash later in
    /// the function would write the emptied local over what holds it (#2516). Whether the place
    /// was put back can't say so here, as a lock's end may be written before the loop body
    /// that puts it back.
    pub(crate) fn take_waiting_places(&mut self, inst: &InstKind, span: Span) -> Result<(), String> {
        let args = match inst {
            InstKind::Builtin { name, .. }
                if matches!(name.as_str(), "shared.drop" | "shared.keeps" | "value.let_go") =>
            {
                return Ok(());
            }
            InstKind::Call { args, .. } | InstKind::Builtin { args, .. } => args.as_slice(),
            InstKind::GetIndex { object, .. } => std::slice::from_ref(object),
            InstKind::SetIndex { object, .. } | InstKind::SetField { object, .. } => {
                &[Operand::Local(*object)]
            }
            _ => return Ok(()),
        };
        for arg in args {
            if let Operand::Local(local) = arg
                && self.known.place_waits(*local)
            {
                self.take_place(*local, span)?;
            }
        }
        Ok(())
    }

    fn take_place(&mut self, value: LocalId, span: Span) -> Result<(), String> {
        let (at, kind, access) = self.walk_place(value, true, span)?;
        self.place_homes.insert(value.0, (at.clone(), kind.clone(), access));
        if let Some(root) = self.known.place_taken(self.function, value).map(|place| place.root) {
            self.taken_from.insert(value.0, root);
        }
        self.note_place_out(value, &at);
        self.read_into(value, &kind, &at, access)
    }

    /// Where a place is, from its root. Taking it, each block on the way is made alone first;
    /// otherwise this only fails if an index is outside its list.
    fn walk_place(
        &mut self,
        value: LocalId,
        taking: bool,
        span: Span,
    ) -> Result<(String, Kind, &'static str), String> {
        let function = self.function;
        let place = self.known.place_taken(function, value).ok_or("a place that isn't taken")?;
        let root = place.root;
        // What a call changes through it is put back by a crash or a failure, if it's a lock's.
        if taking && !self.saving.is_empty() {
            let fields: Vec<String> = place
                .steps
                .iter()
                .map_while(|step| match step {
                    PlaceStep::Field(name) => Some(name.clone()),
                    PlaceStep::Item(_) | PlaceStep::Inside | PlaceStep::Member(_) => None,
                })
                .collect();
            self.save_along(root, &fields)?;
        }
        let mut kind = self.kind_of(root)?.clone();
        let mut at = self.slot(root);
        let mut along: Vec<String> = Vec::new();
        let mut access = "";
        // What's known of a path says nothing past a narrowed optional or union, so each block there
        // is asked about as it's reached.
        let mut narrowed = false;
        for step in &place.steps {
            let case = match step {
                PlaceStep::Inside => Some("Some"),
                PlaceStep::Member(member) => Some(member.as_str()),
                _ => None,
            };
            if let Some(case) = case {
                (kind, at, access) = self.step_inside(&kind, &at, access, (case, taking))?;
                narrowed = true;
                continue;
            }
            match step {
                PlaceStep::Inside | PlaceStep::Member(_) => {}
                PlaceStep::Field(name) => {
                    let boxed = matches!(kind, Kind::Boxed(_));
                    let inside = if boxed {
                        // A `shared` value's block is the same one for every name.
                        let block = if taking && narrowed {
                            self.block_there(&at, &kind)
                        } else if taking {
                            self.block_to_change((root, &along), &at, &kind)
                        } else {
                            self.load_block(&at)
                        };
                        self.offset(&block, FIELDS_OFFSET)
                    } else {
                        at
                    };
                    let (offset, field) = self.field(&kind, name)?;
                    at = self.offset(&inside, offset);
                    kind = field;
                    if boxed {
                        access = FIELD_ACCESS;
                    }
                    along.push(name.clone());
                }
                PlaceStep::Item(index_operand) => {
                    let list = match (taking, along.is_empty()) {
                        (true, _) if narrowed && !self.asks_the_log() => {
                            self.alone_at(&at, "fennec_list_unshare")
                        }
                        // A list handed in to change may be one a lock's log marked.
                        (true, true) if self.sets_ask_the_log(root) => {
                            let (index, _) = self.operand(index_operand)?;
                            self.item_to_set(&at, &index)
                        }
                        (true, true) => self.unshared(root),
                        (true, false) if self.asks_the_log() => {
                            let (index, _) = self.operand(index_operand)?;
                            self.item_to_set(&at, &index)
                        }
                        (true, false) => self.alone_along((root, &along), &at, "fennec_list_unshare"),
                        (false, _) => self.load_block(&at),
                    };
                    let held = self.item_kind(list_item(&kind)?)?;
                    let (index, _) = self.operand(index_operand)?;
                    let position = if narrowed {
                        self.position_once((None, None), (&list, index_operand, &index), span)
                    } else if along.is_empty() && self.known.inside(root, index_operand) {
                        self.proof_inside(&list, &index, "index inside its list", span);
                        index
                    } else {
                        let known_as = self.list_key(root, &along);
                        let from = along.is_empty().then_some(root);
                        self.position_once((known_as, from), (&list, index_operand, &index), span)
                    };
                    let memory = held.memory(self.module.layouts);
                    at = self.item_address(&list, &memory, &position);
                    kind = held;
                    access = ITEM_ACCESS;
                    along.push(item_step(index_operand).ok_or("an index a path can't name")?);
                }
            }
        }
        // What's known of it is known of the place, however long the local lasts.
        if !narrowed && let Some((step, list)) = along.split_last() {
            self.taken_items.insert(value.0, (root, list.to_vec(), step.clone()));
        }
        Ok((at, kind, access))
    }

    /// What an optional or a union at `at` holds as `case`, which it was checked to hold: its kind,
    /// where it is, and how that's read. Taking it, a block it's in is made alone first.
    fn step_inside(
        &mut self,
        kind: &Kind,
        at: &str,
        access: &'static str,
        (case, taking): (&str, bool),
    ) -> Result<(Kind, String, &'static str), String> {
        // One word, or a string's header, is what it holds when that isn't `None`.
        match kind {
            Kind::Maybe(held) => return Ok(((**held).clone(), at.to_owned(), access)),
            Kind::MaybeText => return Ok((Kind::Str, at.to_owned(), access)),
            _ => {}
        }
        let (_, fields) = self.case_of(kind, case)?;
        let (_, offset, held) = fields.into_iter().next().ok_or("a case with nothing in it")?;
        let held = held.ok_or("a field the compiler can't build yet")?;
        let (base, access) = if matches!(kind, Kind::Boxed(_)) {
            let block = if taking { self.block_there(at, kind) } else { self.load_block(at) };
            (self.offset(&block, FIELDS_OFFSET), FIELD_ACCESS)
        } else {
            (at.to_owned(), access)
        };
        Ok((held, self.offset(&base, offset), access))
    }

    /// A struct's or an enum's block at a place nothing's known of, ready to change.
    fn block_there(&mut self, at: &str, kind: &Kind) -> String {
        if self.is_cell(kind) {
            self.load_block(at)
        } else if self.asks_the_log() {
            self.changeable_at(at)
        } else {
            self.alone_at(at, "fennec_unshare")
        }
    }

    fn load_block(&mut self, place: &str) -> String {
        let block = self.temp();
        self.line(&format!("{block} = load ptr, ptr {place}"));
        block
    }

    /// While a place is out, in a function a crash lets go of what it owns, where it goes back to
    /// is kept beside the function's locals, for the crash to put it back there: what holds it
    /// still has the address of what's been changed, maybe moved or freed, since.
    pub(crate) fn note_place_out(&mut self, value: LocalId, at: &str) {
        if !self.lets_go_after_crash() {
            return;
        }
        let slot = self.place_out_slot(value);
        self.line(&format!("store ptr {at}, ptr {slot}"));
    }

    /// The stack slot saying where a place goes back while it's out, null on the way in and
    /// whenever it's in: the same one wherever it's asked for first, as the blocks aren't written
    /// in the order they run.
    fn place_out_slot(&mut self, value: LocalId) -> String {
        if let Some(slot) = self.places_out.get(&value.0) {
            return slot.clone();
        }
        let slot = self.label("%place");
        let _ = writeln!(self.allocas, "  {slot} = alloca ptr");
        let _ = writeln!(self.allocas, "  store ptr null, ptr {slot}");
        self.places_out.insert(value.0, slot.clone());
        slot
    }

    /// In a build that checks proofs, where a lock's block ends, or a failure has it put back what
    /// it changed: nothing taken out of the lock's own value is out of its place, `why` saying
    /// which. A failure's rollback puts back what the value's dicts and lists hold, and unlike a
    /// crash's way out, doesn't put back what's taken out first; a place left out at the block's end,
    /// as one taken out again after its put back was, is written over the value by a crash later
    /// in the function (#2516). A failure leaves a lock's body through a branch of its own, so none
    /// comes between a take and its put back, which are in one block; this says so if that ever
    /// stops holding. A value taken out of something else, a dict's value read to set back or a
    /// `for ref` loop's item, may stay out across the lock, and isn't the lock's to check. Every
    /// place a call takes out of the lock's value is checked, those taken in blocks written after
    /// this one too, as a loop in the lock's body is.
    pub(crate) fn proof_nothing_out(&mut self, handle: &Operand, why: &str) {
        if !self.checks_proofs() || !self.lets_go_after_crash() {
            return;
        }
        let Operand::Local(handle) = handle else { return };
        let under_the_lock = |root: LocalId| root == *handle || self.known.alias(root) == Some(*handle);
        let function = self.function;
        let mut values: Vec<LocalId> = function
            .places
            .iter()
            .map(|place| place.value)
            .filter(|value| {
                self.known.place_taken(function, *value).is_some_and(|place| under_the_lock(place.root))
            })
            .collect();
        values.sort_unstable_by_key(|value| value.0);
        values.dedup();
        let span = self.here_span();
        for value in values {
            let slot = self.place_out_slot(value);
            let (home, out) = (self.temp(), self.temp());
            self.line(&format!("{home} = load ptr, ptr {slot}"));
            self.line(&format!("{out} = icmp ne ptr {home}, null"));
            self.proof_held(&out, why, span);
        }
    }

    /// Where a crash leaves the function: each place still out goes back, before what holds it is
    /// let go of.
    pub(crate) fn put_places_back_after_crash(&mut self) -> Result<(), String> {
        let mut out: Vec<(usize, String)> =
            self.places_out.iter().map(|(value, slot)| (*value, slot.clone())).collect();
        // What's out of another goes back before it does, so each is whole by then.
        out.sort_unstable_by_key(|(value, _)| std::cmp::Reverse((self.times_out(*value), *value)));
        for (value, slot) in out {
            // A slot a lock's end checked, for a place no block takes out, is never anything but
            // null.
            let Some((_, kind, access)) = self.place_homes.get(&value).cloned() else { continue };
            let (home, is_out) = (self.temp(), self.temp());
            self.line(&format!("{home} = load ptr, ptr {slot}"));
            self.line(&format!("{is_out} = icmp ne ptr {home}, null"));
            let (back, next) = (self.label("crash_place"), self.label("crash_placed"));
            self.line(&format!("br i1 {is_out}, label %{back}, label %{next}"));
            self.start_block(&back);
            self.store_place(LocalId(value), (&home, &kind, access))?;
            self.line(&format!("br label %{next}"));
            self.start_block(&next);
        }
        Ok(())
    }

    /// How many values one that's out is inside, each out of its own place too: a text in an array
    /// in a dict's value, each taken out to be changed, is inside two.
    fn times_out(&self, value: usize) -> usize {
        let mut times = 0;
        let mut at = value;
        while let Some(from) = self.taken_from.get(&at).map(|from| self.holder_of(*from).0)
            && self.places_out.contains_key(&from)
            && times < self.places_out.len()
        {
            at = from;
            times += 1;
        }
        times
    }

    fn put_place_back(&mut self, value: LocalId) -> Result<(), String> {
        let (at, kind, access) = self.place_homes.get(&value.0).cloned().ok_or("a place never taken out")?;
        if let Some(slot) = self.places_out.get(&value.0).cloned() {
            self.line(&format!("store ptr null, ptr {slot}"));
        }
        self.store_place(value, (&at, &kind, access))
    }

    fn store_place(&mut self, value: LocalId, (at, kind, access): (&str, &Kind, &str)) -> Result<(), String> {
        let (held, _) = self.value_going_back(&Operand::Local(value), kind)?;
        if kind.counted() {
            let text = self.text_of(kind);
            self.line(&format!("store {text} {held}, ptr {at}{access}"));
        } else {
            self.store_field(kind, &held, at, access);
        }
        Ok(())
    }

    /// A block at `place` with no other owner, so it can change.
    pub(crate) fn alone_at(&mut self, place: &str, helper: &str) -> String {
        if self.alone_slots_contains(place) {
            let block = self.temp();
            self.line(&format!("{block} = load ptr, ptr {place}"));
            if self.alone_in_loop(place) {
                let span = self.here_span();
                self.proof_alone(&block, "made alone before its loop, which gives it no other owner", span);
            }
            return block;
        }
        self.declare(&format!("declare ptr @{helper}(ptr) nounwind"));
        let block = self.temp();
        let (ok, shared) = (self.label("alone"), self.label("shared"));
        self.line(&format!("{block} = load ptr, ptr {place}"));
        let alone = self.alone(&block);
        let came_from = self.current.clone();
        self.line(&format!("br i1 {alone}, label %{ok}, label %{shared}, !prof !8"));
        let (copy, resolved) = (self.temp(), self.temp());
        self.cold_block(&format!(
            "{shared}:\n  {copy} = call ptr @{helper}(ptr {block})\n  store ptr {copy}, ptr {place}\n  br label %{ok}\n"
        ));
        self.start_block(&ok);
        self.line(&format!("{resolved} = phi ptr [ {block}, %{came_from} ], [ {copy}, %{shared} ]"));
        self.alone_from_now(&resolved);
        resolved
    }

    pub(crate) fn set_field(
        &mut self,
        object: LocalId,
        path: &[String],
        value: &Operand,
    ) -> Result<(), String> {
        let put_back = self.known.goes_back_to_a_field(value);
        if put_back {
            // It's in what it's set in from here on, which goes back in its turn.
            self.taken_is_back(value);
        }
        let field_kind = self.place_kind(object, path)?;
        let (value, fresh) = if put_back {
            self.value_going_back(value, &field_kind)?
        } else {
            self.value_for(value, &field_kind)?
        };
        let mut place = self.slot(object);
        let mut kind = self.kind_of(object)?.clone();
        let mut in_block = false;
        // The block the field is in, for a `lock ... as ref` block to save it before it changes.
        let mut holder = None;
        for (step, name) in path.iter().enumerate() {
            let inside = if matches!(kind, Kind::Boxed(_)) {
                in_block = true;
                let block =
                    self.block_to_change((object, path.get(..step).unwrap_or_default()), &place, &kind);
                holder = Some(block.clone());
                self.offset(&block, FIELDS_OFFSET)
            } else {
                place
            };
            let (offset, inner) = self.field(&kind, name)?;
            place = self.offset(&inside, offset);
            kind = inner;
        }
        let access = if in_block { FIELD_ACCESS } else { VALUE_ACCESS };
        // In a `lock ... as ref` block, the old value goes to the lock's log, which may take over
        // its count, so a crash can put it back.
        let saved = match &holder {
            Some(block) if self.saving.contains(&object.0) && !put_back => {
                self.save_before_store(block, &place, &kind)
            }
            _ => false,
        };
        if put_back && kind.counted() {
            // The field's old value was taken out, and this is what became of it.
            let text = self.text_of(&kind);
            self.line(&format!("store {text} {value}, ptr {place}{access}"));
        } else if kind.counted() {
            if !fresh {
                self.retain_value(&value, &kind);
            }
            let (old, text) = (self.temp(), self.text_of(&kind));
            self.line(&format!("{old} = load {text}, ptr {place}{access}"));
            self.line(&format!("store {text} {value}, ptr {place}{access}"));
            if !saved {
                self.release_kind(&old, &kind);
            }
        } else {
            if !put_back && !saved {
                self.release_inline(&kind, &place);
            }
            self.store_field(&kind, &value, &place, access);
            if !put_back && !fresh {
                self.retain_inline(&kind, &place);
            }
        }
        Ok(())
    }

    /// An enum's case, by name: its number, and its fields with where they go.
    pub(crate) fn case_of(&self, kind: &Kind, name: &str) -> Result<(i64, Vec<CaseField>), String> {
        let (Kind::Enum(id) | Kind::Boxed(id)) = kind else {
            return Err(format!("it reads a case of a {kind}, which the compiler can't build yet"));
        };
        let cases = self.layout_of(*id)?.cases.as_ref().ok_or("a case of a struct")?;
        let number = cases.iter().position(|case| case.name == name).ok_or("no such case")?;
        let case = cases.get(number).ok_or("no such case")?;
        let fields = case
            .fields
            .iter()
            .map(|field| (field.name.clone(), field.offset, Kind::from_ty(self.module.layouts, field.ty)))
            .collect();
        Ok((i64::try_from(number).unwrap_or(0), fields))
    }

    pub(crate) fn make_case(&mut self, dest: LocalId, case: &str, fields: &[Operand]) -> Result<(), String> {
        let kind = self.kind_of(dest)?.clone();
        // An optional string is a header, all zero for `None`.
        if kind == Kind::MaybeText {
            return match (case, fields) {
                ("None", _) => self.assign(dest, "zeroinitializer"),
                (_, [value]) => {
                    let (value, _) = self.operand(value)?;
                    self.retain_text(&value);
                    self.assign(dest, &value)
                }
                _ => Err("an optional string with no string".to_owned()),
            };
        }
        let (number, mut written) = self.case_of(&kind, case)?;
        // An error's notes start as 0, where the case's words are zero.
        written.retain(|(name, _, _)| !fennec_rt::packed::hidden(name));
        if let (Kind::Boxed(id), true) = (&kind, written.is_empty())
            && !crate::notes::has_notes(self.layout_of(*id)?)
        {
            let shared = self.shared_case(*id, number)?;
            self.retain_value(&shared, &kind);
            return self.assign(dest, &shared);
        }
        let block = if let Kind::Boxed(id) = kind { Some(self.new_block(id)?) } else { None };
        // Holding blocks, it's made beside what the local holds, which may be read for it.
        let beside = (block.is_none() && self.holds_inline(&kind)).then(|| self.place_for(&kind));
        let base = if let Some(block) = &block {
            self.offset(block, FIELDS_OFFSET)
        } else {
            // Words a case doesn't use are zero, so equal enums have equal words.
            let place = beside.clone().unwrap_or_else(|| self.slot(dest));
            let zero = self.zero_line(&kind, &place);
            self.line(&zero);
            place
        };
        self.line(&format!("store i64 {number}, ptr {base}"));
        for ((_, offset, held), value) in written.into_iter().zip(fields) {
            let held = held.ok_or("a field the compiler can't build yet")?;
            let at = self.offset(&base, offset);
            self.fill(&held, value, &at, "")?;
        }
        if let Some(block) = block {
            self.assign(dest, &block)?;
        }
        if let Some(place) = beside {
            self.assign_memory_owned(dest, &place)?;
        }
        Ok(())
    }

    /// The one block for case `number` of the boxed enum `id`, a case with no fields, so making
    /// one allocates nothing: the block is made the first time, counted as never freed, and
    /// kept in a global every module shares. Each value made from it is retained, so its count
    /// stays where it starts, too high for anything to take it as having one owner and change
    /// it in place, and other threads don't count it at all, as with a string literal's block. Two threads making the
    /// first one at once each make a block, and either serves.
    ///
    /// It starts at [`SHARED_CASE_COUNT`], far above the mark for a block that's never freed: a
    /// closure on the program's own thread counts as a worker does, so it skips the block, while
    /// that thread's other code and its runtime count it. A value one makes and another lets go
    /// of takes one off, and this way no run lets that many go.
    fn shared_case(&mut self, id: u32, number: i64) -> Result<String, String> {
        use fennec_rt::embed::heap::{NEVER_FREED_OWNER, OWNER_SHIFT};
        // By the enum's name, which stays the same while the program's numbering moves.
        let global =
            format!("@\"fen_case_{}_{number}\"", crate::kinds::layout_named(self.module.layouts, id));
        self.declare(&format!("{global} = linkonce_odr hidden global ptr null, align 8"));
        let (kept, none) = (self.temp(), self.temp());
        // Acquire, pairing with the release below: a thread that sees the block sees what was
        // written in it, its count and tag, before it was put here.
        self.line(&format!("{kept} = load atomic ptr, ptr {global} acquire, align 8"));
        self.line(&format!("{none} = icmp eq ptr {kept}, null"));
        let (first, ready) = (self.label("case_first"), self.label("case_ready"));
        let before = self.current.clone();
        self.line(&format!("br i1 {none}, label %{first}, label %{ready}, !prof !0"));
        self.start_block(&first);
        let made = self.new_block(id)?;
        if self.is_native(id) {
            self.uncount_native();
        }
        self.line(&format!("store i64 {SHARED_CASE_COUNT}, ptr {made}{HEADER_ACCESS}"));
        // No thread's, as every block that's never freed is, so no thread but this one, which
        // hasn't shared it yet, reads its count.
        let (shape_at, was, shape, never) = (self.offset(&made, 8), self.temp(), self.temp(), self.temp());
        self.line(&format!("{was} = load i64, ptr {shape_at}{HEADER_ACCESS}"));
        self.line(&format!("{shape} = and i64 {was}, {}", (1_u64 << OWNER_SHIFT) - 1));
        self.line(&format!("{never} = or i64 {shape}, {}", NEVER_FREED_OWNER << OWNER_SHIFT));
        self.line(&format!("store i64 {never}, ptr {shape_at}{HEADER_ACCESS}"));
        let tag_at = self.offset(&made, FIELDS_OFFSET);
        self.line(&format!("store i64 {number}, ptr {tag_at}"));
        // Whichever thread is first, or whichever `shared` value's lock it holds, the runtime has to
        // find the block from every other. It never looks for a native one.
        if self.module.threads && !self.is_native(id) {
            self.declare("declare void @fennec_case_kept(ptr) nounwind");
            self.line(&format!("call void @fennec_case_kept(ptr {made})"));
        }
        self.line(&format!("store atomic ptr {made}, ptr {global} release, align 8"));
        let made_end = self.current.clone();
        self.line(&format!("br label %{ready}"));
        self.start_block(&ready);
        let shared = self.temp();
        self.line(&format!("{shared} = phi ptr [ {kept}, %{before} ], [ {made}, %{made_end} ]"));
        Ok(shared)
    }

    /// Whether this is one of several error types, laid out with a case for each, named for it.
    /// Whether a value is of a union of plain types, like `int | str`: each of its cases holds one
    /// value.
    pub(crate) fn is_union(&self, kind: &Kind) -> bool {
        let (Kind::Enum(id) | Kind::Boxed(id)) = kind else { return false };
        self.module.layouts.get(*id).is_some_and(|layout| {
            union_at_top(&layout.name)
                && layout.cases.as_ref().is_some_and(|cases| cases.iter().all(|case| case.fields.len() == 1))
        })
    }

    /// Whether this is one of several error types, laid out with a case for each, named for it. A
    /// `Table[int | Point]` has the same mark in its name, and no cases.
    pub(crate) fn is_one_of_several(&self, kind: &Kind) -> bool {
        let (Kind::Enum(id) | Kind::Boxed(id)) = kind else { return false };
        self.module.layouts.get(*id).is_some_and(|layout| {
            layout.name.contains(" | ")
                && layout.cases.as_ref().is_some_and(|cases| {
                    cases
                        .iter()
                        .all(|case| matches!(case.fields.as_slice(), [field] if field.name == "error"))
                })
        })
    }

    /// Whether what's held has to change to go where `wanted` goes: an error, or a result, going
    /// where more kinds of error can be.
    pub(crate) fn widens(&self, held: &Kind, wanted: &Kind) -> bool {
        let result = |kind: &Kind| match kind {
            Kind::Enum(id) | Kind::Boxed(id) => {
                self.module.layouts.get(*id).is_some_and(|layout| layout.name.starts_with("Result["))
            }
            _ => false,
        };
        // What's in a one-word optional is that word: taking it out widens nothing.
        let inside = matches!(held, Kind::Maybe(inner) if **inner == *wanted);
        held != wanted && !inside && (self.is_one_of_several(wanted) || (result(held) && result(wanted)))
    }

    /// `value` as a `wanted`, with owners of its own: a block, or an address in this frame.
    pub(crate) fn widened(&mut self, value: &str, held: &Kind, wanted: &Kind) -> Result<String, String> {
        let at = self.label("%widened");
        let text = self.text_of(wanted);
        let _ = writeln!(self.allocas, "  {at} = alloca {text}");
        self.widen_into(value, held, wanted, &at)?;
        if wanted.in_memory() {
            return Ok(at);
        }
        let block = self.temp();
        self.line(&format!("{block} = load ptr, ptr {at}"));
        Ok(block)
    }

    /// Where an enum's words start, whether it's a block or in place.
    fn enum_words(&mut self, value: &str, kind: &Kind) -> String {
        if matches!(kind, Kind::Boxed(_)) { self.offset(value, FIELDS_OFFSET) } else { value.to_owned() }
    }

    /// The value in a field at `place`, as `kind` passes it around.
    fn field_at(&mut self, place: String, kind: &Kind) -> String {
        if kind.in_memory() { place } else { self.load_field(kind, &place, "") }
    }

    /// Writes `value` at `at` as a `wanted`, with owners of its own.
    fn widen_into(&mut self, value: &str, held: &Kind, wanted: &Kind, at: &str) -> Result<(), String> {
        if !self.widens(held, wanted) {
            self.store_field(wanted, value, at, "");
            if wanted.counted() {
                self.retain_value(value, wanted);
            } else {
                self.retain_inline(wanted, at);
            }
            return Ok(());
        }
        let block = if let Kind::Boxed(id) = wanted { Some(self.new_block(*id)?) } else { None };
        let base = if let Some(block) = &block {
            self.offset(block, FIELDS_OFFSET)
        } else {
            let zero = self.zero_line(wanted, at);
            self.line(&zero);
            at.to_owned()
        };
        if self.is_one_of_several(wanted) && !self.is_one_of_several(held) {
            let (Kind::Struct(id) | Kind::Enum(id) | Kind::Boxed(id)) = held else {
                return Err(format!("it gives a {held:?} where one of several errors goes"));
            };
            let name = self.module.layouts.get(*id).ok_or("no such layout")?.name.clone();
            let (number, written) = self.case_of(wanted, &name)?;
            let (_, offset, _) = written.into_iter().next().ok_or("a case of an error holds nothing")?;
            self.line(&format!("store i64 {number}, ptr {base}"));
            let inside = self.offset(&base, offset);
            self.widen_into(value, held, held, &inside)?;
        } else {
            self.widen_cases(value, held, wanted, &base)?;
        }
        if let Some(block) = block {
            self.line(&format!("store ptr {block}, ptr {at}"));
        }
        Ok(())
    }

    /// Writes each case `value` might be as the case of `wanted` with the same name.
    fn widen_cases(&mut self, value: &str, held: &Kind, wanted: &Kind, base: &str) -> Result<(), String> {
        let (Kind::Enum(id) | Kind::Boxed(id)) = held else {
            return Err(format!("it gives a {held:?} where a result goes"));
        };
        let layouts = self.module.layouts;
        let cases =
            layouts.get(*id).and_then(|layout| layout.cases.as_ref()).ok_or("an enum with no cases")?;
        let from = self.enum_words(value, held);
        let tag = self.temp();
        self.line(&format!("{tag} = load i64, ptr {from}"));
        let done = self.label("widened");
        for (number, case) in cases.iter().enumerate() {
            let (same, this, next) = (self.temp(), self.label("widen"), self.label("widen_not"));
            self.line(&format!("{same} = icmp eq i64 {tag}, {number}"));
            self.line(&format!("br i1 {same}, label %{this}, label %{next}"));
            self.start_block(&this);
            let (mine, written) = self.case_of(wanted, &case.name)?;
            self.line(&format!("store i64 {mine}, ptr {base}"));
            for (field, (_, offset, to)) in case.fields.iter().zip(written) {
                let from_kind =
                    Kind::from_ty(layouts, field.ty).ok_or("a field the compiler can't build yet")?;
                let to = to.ok_or("a field the compiler can't build yet")?;
                let place = self.offset(&from, field.offset);
                let inside = self.field_at(place, &from_kind);
                let target = self.offset(base, offset);
                self.widen_into(&inside, &from_kind, &to, &target)?;
            }
            self.line(&format!("br label %{done}"));
            self.start_block(&next);
        }
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        Ok(())
    }

    /// One of several errors read as the one type a test has shown it is.
    pub(crate) fn as_error(&mut self, dest: LocalId, value: &Operand) -> Result<(), String> {
        let (Kind::Struct(id) | Kind::Enum(id) | Kind::Boxed(id)) = *self.kind_of(dest)? else {
            return Err("an error read as something else".to_owned());
        };
        let name = self.module.layouts.get(id).ok_or("no such layout")?.name.clone();
        self.get_case_field(dest, value, &name, "error")
    }

    pub(crate) fn is_case(&mut self, dest: LocalId, value: &Operand, case: &str) -> Result<(), String> {
        let (base, kind) = self.operand(value)?;
        if kind == Kind::MaybeText {
            let none = self.header_is_none(&base);
            if case == "None" {
                return self.assign(dest, &none);
            }
            let some = self.temp();
            self.line(&format!("{some} = xor i1 {none}, true"));
            return self.assign(dest, &some);
        }
        if matches!(kind, Kind::Maybe(_)) {
            let cc = if case == "None" { "eq" } else { "ne" };
            let same = self.temp();
            self.line(&format!("{same} = icmp {cc} ptr {base}, null"));
            return self.assign(dest, &same);
        }
        let (number, _) = self.case_of(&kind, case)?;
        let fields = self.fields_at(&base, &kind);
        let (word, same) = (self.temp(), self.temp());
        self.line(&format!("{word} = load i64, ptr {fields}"));
        self.line(&format!("{same} = icmp eq i64 {word}, {number}"));
        self.assign(dest, &same)
    }

    pub(crate) fn get_case_field(
        &mut self,
        dest: LocalId,
        value: &Operand,
        case: &str,
        field: &str,
    ) -> Result<(), String> {
        // What's in an optional string that isn't `None` is its header.
        if matches!(value, Operand::Local(local) if *self.kind_of(*local)? == Kind::MaybeText) {
            let (held, _) = self.operand(value)?;
            self.retain_text(&held);
            return self.assign(dest, &held);
        }
        let (base, kind) = self.operand(value)?;
        let (_, written) = self.case_of(&kind, case)?;
        let (_, offset, held) =
            written.into_iter().find(|(name, _, _)| name == field).ok_or("no such field")?;
        let held = held.ok_or("a field the compiler can't build yet")?;
        let fields = self.fields_at(&base, &kind);
        let at = self.offset(&fields, offset);
        self.read_into(dest, &held, &at, "")
    }

    /// After a result's value or error is read out with an owner of its own, where that's the
    /// last anything does with a result kept in place: the result is let go of and left holding
    /// nothing, so what was read has one owner again, and a change to it copies nothing.
    pub(crate) fn let_go_after_last_read(&mut self, dest: LocalId, value: &Operand) -> Result<(), String> {
        let Operand::Local(result) = value else { return Ok(()) };
        let kind = self.kind_of(*result)?.clone();
        if !matches!(kind, Kind::Enum(_))
            || !self.holds_inline(&kind)
            || self.known.is_borrowed(dest)
            || !self.known.is_last_read(self.at.0, self.at.1)
        {
            return Ok(());
        }
        let slot = self.slot(*result);
        self.release_inline(&kind, &slot);
        let zero = self.zero_line(&kind, &slot);
        self.line(&zero);
        Ok(())
    }

    /// An operator on two plain structs or tuples at these addresses: `==` field by field, and
    /// an order by the first field that differs.
    pub(crate) fn compare_structs(
        &mut self,
        op: BinOp,
        id: u32,
        (a, b): (&str, &str),
        span: Span,
    ) -> Result<String, String> {
        if self.layout_of(id)?.cases.is_some() {
            return Err("it orders an enum, which the compiler can't build yet".to_owned());
        }
        if matches!(op, BinOp::Eq | BinOp::NotEq) {
            let same = self.same_structs(id, (a, b))?;
            if op == BinOp::Eq {
                return Ok(same);
            }
            let differ = self.temp();
            self.line(&format!("{differ} = xor i1 {same}, true"));
            return Ok(differ);
        }
        let ordering = self.struct_order(id, (a, b), span)?;
        let cc = match op {
            BinOp::Lt => "slt",
            BinOp::LtEq => "sle",
            BinOp::Gt => "sgt",
            BinOp::GtEq => "sge",
            other => {
                return Err(format!(
                    "it uses `{}` on a struct, which the compiler can't build yet",
                    other.symbol()
                ));
            }
        };
        let result = self.temp();
        self.line(&format!("{result} = icmp {cc} i64 {ordering}, 0"));
        Ok(result)
    }

    /// The fields of a plain struct, with where they are and how they're held: not an error's
    /// notes, which `==` and ordering pass over.
    pub(crate) fn struct_fields(&self, id: u32) -> Result<Vec<(u32, Kind)>, String> {
        let layout = self.layout_of(id)?;
        layout
            .fields
            .iter()
            .filter(|field| !fennec_rt::packed::hidden(&field.name))
            .map(|field| {
                Kind::from_ty(self.module.layouts, field.ty)
                    .map(|kind| (field.offset, kind))
                    .ok_or_else(|| "a field the compiler can't build yet".to_owned())
            })
            .collect()
    }

    fn same_structs(&mut self, id: u32, places: (&str, &str)) -> Result<String, String> {
        if let Some(shape) = self.array_shape(&Kind::Struct(id)) {
            return self.same_arrays(&shape, places);
        }
        let fields = self.struct_fields(id)?;
        self.same_fields(&fields, places)
    }

    /// Whether these fields of what's at two addresses are all the same.
    pub(crate) fn same_fields(
        &mut self,
        fields: &[(u32, Kind)],
        (a, b): (&str, &str),
    ) -> Result<String, String> {
        let mut same = "true".to_owned();
        for (offset, kind) in fields {
            let (x_at, y_at) = (self.offset(a, *offset), self.offset(b, *offset));
            let equal = match kind {
                Kind::Struct(inner) => self.same_structs(*inner, (&x_at, &y_at))?,
                Kind::Enum(inner) => self.same_enums(BinOp::Eq, *inner, (&x_at, &y_at))?,
                _ => {
                    let (x, y) = (self.load_field(kind, &x_at, ""), self.load_field(kind, &y_at, ""));
                    match kind {
                        Kind::Int | Kind::U64 | Kind::Bool => {
                            let equal = self.temp();
                            let text = if *kind == Kind::Bool { "i1" } else { "i64" };
                            self.line(&format!("{equal} = icmp eq {text} {x}, {y}"));
                            equal
                        }
                        // An `f32` is held as the `double` that's exactly its value.
                        Kind::Float | Kind::F32 => self.float_compare(BinOp::Eq, (&x, &y)),
                        Kind::Str => self.same_headers(&x, &y),
                        Kind::MaybeText => self.same_maybe_headers(&x, &y),
                        // A block of any kind goes to the runtime, which compares it by its shape,
                        // as it does a boxed value's.
                        Kind::Boxed(_)
                        | Kind::List(_)
                        | Kind::Dict(..)
                        | Kind::Bytes
                        | Kind::Cap
                        | Kind::TextBlock
                        | Kind::Closure(..)
                        | Kind::Gen => self.same_blocks(BinOp::Eq, (&x, &y)),
                        Kind::Maybe(_) => self.same_maybe_blocks(&x, &y),
                        other => {
                            return Err(format!(
                                "it compares a struct holding a {other}, which the compiler can't build yet"
                            ));
                        }
                    }
                }
            };
            let both = self.temp();
            self.line(&format!("{both} = and i1 {same}, {equal}"));
            same = both;
        }
        Ok(same)
    }

    /// `==` on two optionals of a block, each the block's address or null for `None`: the same
    /// address is equal, a `None` equals only a `None`, and two blocks compare by their shape.
    fn same_maybe_blocks(&mut self, x: &str, y: &str) -> String {
        let (same, x_none, y_none, either, decided) =
            (self.temp(), self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{same} = icmp eq ptr {x}, {y}"));
        self.line(&format!("{x_none} = icmp eq ptr {x}, null"));
        self.line(&format!("{y_none} = icmp eq ptr {y}, null"));
        self.line(&format!("{either} = or i1 {x_none}, {y_none}"));
        self.line(&format!("{decided} = or i1 {same}, {either}"));
        let (quick, blocks, joined) =
            (self.label("maybe_decided"), self.label("maybe_blocks"), self.label("maybe_compared"));
        self.line(&format!("br i1 {decided}, label %{quick}, label %{blocks}"));
        self.start_block(&blocks);
        let equal = self.same_blocks(BinOp::Eq, (x, y));
        let blocks_end = self.current.clone();
        self.line(&format!("br label %{joined}"));
        self.start_block(&quick);
        self.line(&format!("br label %{joined}"));
        self.start_block(&joined);
        let result = self.temp();
        self.line(&format!("{result} = phi i1 [ {same}, %{quick} ], [ {equal}, %{blocks_end} ]"));
        result
    }

    /// -1, 0 or 1, by the first field that differs, and no field after it is read. A list field
    /// orders as `<` orders lists.
    pub(crate) fn struct_order(
        &mut self,
        id: u32,
        (a, b): (&str, &str),
        span: Span,
    ) -> Result<String, String> {
        let done = self.label("fields_ordered");
        let mut settled = Vec::new();
        for (offset, kind) in self.struct_fields(id)? {
            let (x_at, y_at) = (self.offset(a, offset), self.offset(b, offset));
            let this = if let Kind::Struct(inner) = &kind {
                self.struct_order(*inner, (&x_at, &y_at), span)?
            } else if let Kind::Boxed(inner) = &kind {
                let (x, y) = (self.temp(), self.temp());
                self.line(&format!("{x} = load ptr, ptr {x_at}"));
                self.line(&format!("{y} = load ptr, ptr {y_at}"));
                let (x_fields, y_fields) = (self.offset(&x, FIELDS_OFFSET), self.offset(&y, FIELDS_OFFSET));
                self.struct_order(*inner, (&x_fields, &y_fields), span)?
            } else {
                {
                    let (x, y) = (self.load_field(&kind, &x_at, ""), self.load_field(&kind, &y_at, ""));
                    let (less, more) = (self.temp(), self.temp());
                    match &kind {
                        Kind::Int => {
                            self.line(&format!("{less} = icmp slt i64 {x}, {y}"));
                            self.line(&format!("{more} = icmp sgt i64 {x}, {y}"));
                        }
                        Kind::U64 => {
                            self.line(&format!("{less} = icmp ult i64 {x}, {y}"));
                            self.line(&format!("{more} = icmp ugt i64 {x}, {y}"));
                        }
                        Kind::Bool => {
                            self.line(&format!("{less} = icmp ult i1 {x}, {y}"));
                            self.line(&format!("{more} = icmp ugt i1 {x}, {y}"));
                        }
                        Kind::Float | Kind::F32 => {
                            let (is_less, is_more) = (
                                self.float_compare(BinOp::Lt, (&x, &y)),
                                self.float_compare(BinOp::Gt, (&x, &y)),
                            );
                            self.line(&format!("{less} = or i1 {is_less}, false"));
                            self.line(&format!("{more} = or i1 {is_more}, false"));
                        }
                        Kind::Str => {
                            let order = self.on_blocks([&x, &y], |emit, [a, b]| emit.text_order(&a, &b));
                            self.line(&format!("{less} = icmp slt i64 {order}, 0"));
                            self.line(&format!("{more} = icmp sgt i64 {order}, 0"));
                        }
                        Kind::Bytes => {
                            let order = self.bytes_order(&x, &y);
                            self.line(&format!("{less} = icmp slt i64 {order}, 0"));
                            self.line(&format!("{more} = icmp sgt i64 {order}, 0"));
                        }
                        Kind::List(item) => {
                            let before = self.lists_in_order(BinOp::Lt, *item, (&x, &y), span)?;
                            let after = self.lists_in_order(BinOp::Gt, *item, (&x, &y), span)?;
                            self.line(&format!("{less} = or i1 {before}, false"));
                            self.line(&format!("{more} = or i1 {after}, false"));
                        }
                        other => {
                            return Err(format!(
                                "it orders a struct holding a {other}, which the compiler can't build yet"
                            ));
                        }
                    }
                    let (low, order) = (self.temp(), self.temp());
                    self.line(&format!("{low} = select i1 {less}, i64 -1, i64 0"));
                    self.line(&format!("{order} = select i1 {more}, i64 1, i64 {low}"));
                    order
                }
            };
            // The first field that differs decides.
            let (differs, next) = (self.temp(), self.label("field_next"));
            self.line(&format!("{differs} = icmp ne i64 {this}, 0"));
            settled.push((this, self.current.clone()));
            self.line(&format!("br i1 {differs}, label %{done}, label %{next}"));
            self.start_block(&next);
        }
        settled.push(("0".to_owned(), self.current.clone()));
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        let arms: Vec<String> =
            settled.iter().map(|(order, block)| format!("[ {order}, %{block} ]")).collect();
        let ordering = self.temp();
        self.line(&format!("{ordering} = phi i64 {}", arms.join(", ")));
        Ok(ordering)
    }

    /// An order on two boxed structs or tuples, by their fields.
    pub(crate) fn compare_boxed(
        &mut self,
        op: BinOp,
        id: u32,
        (a, b): (&str, &str),
        span: Span,
    ) -> Result<String, String> {
        let (a_fields, b_fields) = (self.offset(a, FIELDS_OFFSET), self.offset(b, FIELDS_OFFSET));
        self.compare_structs(op, id, (&a_fields, &b_fields), span)
    }

    /// `==` on two enums in place: their words, one by one, or their cases' fields if they hold
    /// blocks, whose words can differ when what they hold doesn't.
    pub(crate) fn same_enums(&mut self, op: BinOp, id: u32, (a, b): (&str, &str)) -> Result<String, String> {
        // A float doesn't compare by its bits, as `0.0` is the same as `-0.0`.
        let plain = self.case_parts(id).is_empty() && !self.holds_a_float(id);
        let same = if plain {
            let words = self.module.layouts.get(id).map_or(0, |layout| layout.size / 8);
            let mut same = "true".to_owned();
            for word in 0..words {
                let (x_at, y_at) = (self.offset(a, word * 8), self.offset(b, word * 8));
                let (x, y, equal, both) = (self.temp(), self.temp(), self.temp(), self.temp());
                self.line(&format!("{x} = load i64, ptr {x_at}"));
                self.line(&format!("{y} = load i64, ptr {y_at}"));
                self.line(&format!("{equal} = icmp eq i64 {x}, {y}"));
                self.line(&format!("{both} = and i1 {same}, {equal}"));
                same = both;
            }
            same
        } else {
            self.same_cases(id, (a, b))?
        };
        if op == BinOp::NotEq {
            let flipped = self.temp();
            self.line(&format!("{flipped} = xor i1 {same}, true"));
            return Ok(flipped);
        }
        Ok(same)
    }

    /// Whether a boxed value of this layout is an enum's, whose case is the first word of its fields.
    pub(crate) fn is_boxed_enum(&self, id: u32) -> bool {
        self.module.layouts.get(id).is_some_and(|layout| layout.cases.is_some())
    }

    /// Whether two boxed enums are equal. Another case is unequal at once, with no call, which is
    /// what most compares of a value against a case find; the same case asks the runtime, which
    /// compares that case's fields.
    pub(crate) fn same_boxed_enums(&mut self, op: BinOp, (a, b): (&str, &str)) -> String {
        if self.checks_proofs() {
            // A value read is always there: no block is only a slot not written yet, or let go.
            let (no_a, no_b, either) = (self.temp(), self.temp(), self.temp());
            self.line(&format!("{no_a} = icmp eq ptr {a}, null"));
            self.line(&format!("{no_b} = icmp eq ptr {b}, null"));
            self.line(&format!("{either} = or i1 {no_a}, {no_b}"));
            let span = self.here_span();
            self.proof_held(&either, "an enum in a block is there", span);
        }
        let (a_at, b_at) = (self.offset(a, FIELDS_OFFSET), self.offset(b, FIELDS_OFFSET));
        let (a_case, b_case, other_case) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{a_case} = load i64, ptr {a_at}"));
        self.line(&format!("{b_case} = load i64, ptr {b_at}"));
        self.line(&format!("{other_case} = icmp ne i64 {a_case}, {b_case}"));
        let (ask, done) = (self.label("same_case"), self.label("compared"));
        let came = self.current.clone();
        self.line(&format!("br i1 {other_case}, label %{done}, label %{ask}"));
        self.start_block(&ask);
        let asked = self.same_blocks(BinOp::Eq, (a, b));
        let asked_from = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        let same = self.temp();
        self.line(&format!("{same} = phi i1 [ false, %{came} ], [ {asked}, %{asked_from} ]"));
        if op == BinOp::Eq {
            return same;
        }
        let flipped = self.temp();
        self.line(&format!("{flipped} = xor i1 {same}, true"));
        flipped
    }

    /// Whether a value of this layout has a float anywhere in it, in place.
    pub(crate) fn holds_a_float(&self, id: u32) -> bool {
        let Some(layout) = self.module.layouts.get(id) else { return false };
        let fields = layout.fields.iter().chain(layout.cases.iter().flatten().flat_map(|case| &case.fields));
        fields.into_iter().any(|field| match Kind::from_ty(self.module.layouts, field.ty) {
            Some(Kind::Float | Kind::F32) => true,
            Some(Kind::Struct(inner) | Kind::Enum(inner)) => self.holds_a_float(inner),
            _ => false,
        })
    }

    /// Whether two enums at these addresses are in the same case with the same fields.
    fn same_cases(&mut self, id: u32, (a, b): (&str, &str)) -> Result<String, String> {
        let layouts = self.module.layouts;
        let cases =
            layouts.get(id).and_then(|layout| layout.cases.as_ref()).ok_or("the cases of a struct")?;
        let (x_tag, y_tag, same_tag) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{x_tag} = load i64, ptr {a}"));
        self.line(&format!("{y_tag} = load i64, ptr {b}"));
        self.line(&format!("{same_tag} = icmp eq i64 {x_tag}, {y_tag}"));
        let result = self.label("%same");
        let _ = writeln!(self.allocas, "  {result} = alloca i1");
        self.line(&format!("store i1 {same_tag}, ptr {result}"));
        let done = self.label("compared");
        for (number, case) in cases.iter().enumerate().filter(|(_, case)| !case.fields.is_empty()) {
            // An error's notes aren't compared.
            let fields: Vec<(u32, Kind)> = case
                .fields
                .iter()
                .filter(|field| !fennec_rt::packed::hidden(&field.name))
                .map(|field| {
                    Kind::from_ty(self.module.layouts, field.ty)
                        .map(|kind| (field.offset, kind))
                        .ok_or_else(|| "a field the compiler can't build yet".to_owned())
                })
                .collect::<Result<_, _>>()?;
            let (this, next, here, both) =
                (self.label("case"), self.label("not_case"), self.temp(), self.temp());
            self.line(&format!("{here} = icmp eq i64 {x_tag}, {number}"));
            self.line(&format!("{both} = and i1 {same_tag}, {here}"));
            self.line(&format!("br i1 {both}, label %{this}, label %{next}"));
            self.start_block(&this);
            let same = self.same_fields(&fields, (a, b))?;
            self.line(&format!("store i1 {same}, ptr {result}"));
            self.line(&format!("br label %{done}"));
            self.start_block(&next);
        }
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        let same = self.temp();
        self.line(&format!("{same} = load i1, ptr {result}"));
        Ok(same)
    }

    /// Whether the items of the list in `list` hold no blocks: nothing counted, held or inline,
    /// as the runtime's `holds_blocks` says of its element.
    pub(crate) fn items_hold_no_blocks(&self, list: LocalId) -> Result<bool, String> {
        let Kind::List(item) = self.kind_of(list)?.clone() else { return Ok(false) };
        let held = self.item_kind(item)?;
        Ok(!held.counted() && !self.holds_inline(&held))
    }

    pub(crate) fn item_kind(&self, item: ListItem) -> Result<Kind, String> {
        Kind::from_ty(self.module.layouts, item.ty())
            .ok_or_else(|| "a list item the compiler can't build yet".to_owned())
    }

    /// A new list of `count` zeroed items.
    pub(crate) fn new_list(&mut self, item: ListItem, count: &str) -> String {
        self.new_list_with(item, count, "fennec_list_new")
    }

    fn new_list_with(&mut self, item: ListItem, count: &str, helper: &str) -> String {
        let symbol = element_symbol(self.module.layouts, item);
        self.module.add_element(&symbol, item);
        self.declare(&format!("@\"{symbol}\" = external dso_local global i64"));
        self.declare(&format!("declare ptr @{helper}(i64, i64) nounwind"));
        let (element, list) = (self.temp(), self.temp());
        self.line(&format!("{element} = load i64, ptr @\"{symbol}\", !invariant.load !1"));
        self.line(&format!("{list} = call ptr @{helper}(i64 {element}, i64 {count})"));
        self.new_list_facts(&list, count, helper);
        list
    }

    /// Says what a list just made by `helper` is: one with a single owner, and as long as it was
    /// asked for when it was made whole. LLVM doesn't see either past the calls that made it: it
    /// kept a path where someone else held the list, with a copy, and checked each index into it
    /// against a length read back, though the loop there went no further than the list was made.
    fn new_list_facts(&mut self, list: &str, count: &str, helper: &str) {
        // A constant's count is too high for any to have it alone.
        if helper == "fennec_list_constant" {
            return;
        }
        let span = self.here_span();
        // Only its count, not `alone`: on a worker that also asks whose heap it's in, and one made
        // in a lock may be in the heap of what's locked.
        let (owners, one) = (self.temp(), self.temp());
        self.line(&format!("{owners} = load i64, ptr {list}{HEADER_ACCESS}"));
        self.line(&format!("{one} = icmp eq i64 {owners}, 1"));
        self.assumed(&one, "a new list has one owner", span);
        if helper == "fennec_list_new" {
            let (length, whole) = (self.list_length(list), self.temp());
            self.line(&format!("{whole} = icmp eq i64 {length}, {count}"));
            self.assumed(&whole, "a list made whole is as long as it was asked for", span);
        }
    }

    pub(crate) fn list_length(&mut self, list: &str) -> String {
        let (at, length) = (self.temp(), self.temp());
        self.line(&format!("{at} = getelementptr inbounds i8, ptr {list}, i64 {LIST_LENGTH}"));
        self.load_length(&length, &at);
        length
    }

    pub(crate) fn item_address(&mut self, list: &str, memory: &str, position: &str) -> String {
        let (items, at) = (self.temp(), self.temp());
        self.line(&format!("{items} = getelementptr inbounds i8, ptr {list}, i64 {LIST_ITEMS}"));
        self.line(&format!("{at} = getelementptr inbounds {memory}, ptr {items}, i64 {position}"));
        at
    }

    /// The list a field path from a local leads to, named as what's known of it is.
    fn list_key(&self, object: LocalId, path: &[String]) -> Option<FieldPath> {
        let (root, mut along) = if self.taken_items.contains_key(&object.0) {
            self.fact_key(object, &[], 8)
        } else {
            list_place(self.known, object)?
        };
        along.extend(path.iter().cloned());
        Some((root, along))
    }

    /// In a build that checks proofs, ends the program if `position` isn't inside `list`, as a
    /// proof says it is: from 0 to before its length.
    fn proof_inside(&mut self, list: &str, position: &str, proof: &str, span: Span) {
        if !self.checks_proofs() {
            return;
        }
        let length = self.list_length(list);
        let outside = self.temp();
        self.line(&format!("{outside} = icmp uge i64 {position}, {length}"));
        self.proof_held(&outside, proof, span);
    }

    /// Where an index points in a list, checked once: until something shortens or replaces
    /// the list, or writes the index, it's read back from where the first check left it. `from` is
    /// the local the list was read from, whose length may be kept (`length_of_list`).
    fn position_once(
        &mut self,
        (place, from): (Option<FieldPath>, Option<LocalId>),
        (list, index_operand, index): (&str, &Operand, &str),
        span: Span,
    ) -> String {
        let fact = place.zip(item_step(index_operand)).map(|((root, mut path), step)| {
            path.push(step);
            (root, path)
        });
        if let Some(fact) = &fact
            && self.inside_items.contains(fact)
            && let Some(slot) = self.inside_slots.get(fact).cloned()
        {
            let position = self.temp();
            self.line(&format!("{position} = load i64, ptr {slot}"));
            self.proof_inside(list, &position, "index checked before still inside its list", span);
            return position;
        }
        let length = self.length_of_list(from, list);
        // A pair is found by the read's place, so it's taken only where this is that read's own
        // index: a path's earlier steps, read at the same place, aren't the pair's.
        let position = match self.known.adjacent_reads.get(&self.at).copied() {
            Some((low, own)) if matches!(index_operand, Operand::Local(read_at) if *read_at == own) => {
                self.adjacent_position((list, &length), low, index, span)
            }
            _ => match self.ranged_flag(from) {
                // In a loop written twice on this read's own check, the copy decides: checked in the
                // first, not in the second (`Emit::write_second_copies`).
                Some((id, _)) if self.known.versioned_at(self.at.0).is_some_and(|loop_| loop_.scan == id) => {
                    self.ranged_position((list, &length), None, index, span)
                }
                // Anywhere else the check covers, its flag decides at the read.
                Some((_, flag)) => self.ranged_position((list, &length), Some(&flag), index, span),
                None if self.indexes_here(index_operand) => self.position_checked(&length, index, span),
                None => self.position_in(&length, index, span),
            },
        };
        if let Some(fact) = fact {
            let slot = if let Some(slot) = self.inside_slots.get(&fact) {
                slot.clone()
            } else {
                let slot = self.place_for(&Kind::Int);
                self.inside_slots.insert(fact.clone(), slot.clone());
                slot
            };
            self.line(&format!("store i64 {position}, ptr {slot}"));
            self.inside_items.push(fact);
        }
        position
    }

    /// Where an index points in a list this long, checked on its own.
    fn position_checked(&mut self, length: &str, index: &str, span: Span) -> String {
        if self.index_not_negative() {
            self.position_not_negative(length, index, span)
        } else {
            self.position_in(length, index, span)
        }
    }

    /// Where a read paired with a read of the next index points (`find_adjacent_reads`): both
    /// are inside when `low` is from 0 to below the length less one, which the two reads test
    /// alike, so LLVM tests it once and both loads follow. When it fails, this read is checked
    /// on its own, as any read is, so the first of the two that's outside fails, as it would.
    fn adjacent_position(
        &mut self,
        (list, length): (&str, &str),
        low: LocalId,
        index: &str,
        span: Span,
    ) -> String {
        let Ok((low, _)) = self.operand(&Operand::Local(low)) else {
            return self.position_checked(length, index, span);
        };
        let (last, from_zero, below, both) = (self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{last} = sub i64 {length}, 1"));
        self.line(&format!("{from_zero} = icmp sge i64 {low}, 0"));
        self.line(&format!("{below} = icmp slt i64 {low}, {last}"));
        self.line(&format!("{both} = and i1 {from_zero}, {below}"));
        let (inside, alone, joined) = (self.label("both_inside"), self.label("alone"), self.label("placed"));
        self.line(&format!("br i1 {both}, label %{inside}, label %{alone}, !prof !8"));
        self.start_block(&alone);
        let checked = self.position_checked(length, index, span);
        let checked_in = self.current.clone();
        self.line(&format!("br label %{joined}"));
        self.start_block(&inside);
        self.proof_inside(list, index, "both of two reads next to each other inside their list", span);
        self.line(&format!("br label %{joined}"));
        let inside_in = self.current.clone();
        self.start_block(&joined);
        let position = self.temp();
        self.line(&format!("{position} = phi i64 [ {index}, %{inside_in} ], [ {checked}, %{checked_in} ]"));
        position
    }

    /// The flag of the check of item ranges that covers the read being written from `from`, if
    /// one does (`find_ranged_reads`).
    fn ranged_flag(&self, from: Option<LocalId>) -> Option<(usize, String)> {
        let (id, scan) = self.known.ranged_read(self.at)?;
        if from != Some(LocalId(scan.read)) {
            return None;
        }
        Some((id, self.ranged_flags.get(&id).cloned()?))
    }

    /// At the end of the block going into a loop, the checks of item ranges reads in the loop
    /// lean on (`find_ranged_reads`): whether every item of a list bounding their index is from 0
    /// to the read list's length. Neither list can change in the function, so a check that held
    /// holds at every read after it. The greatest item is found as unsigned, where a negative item
    /// is greater than any length. A check costs a step an item, so it's made only for a list of
    /// at most 64 items or at most 4 for each turn the loop is to take, and its flag is left clear
    /// otherwise: it never costs much more than the loop would. It's made once a call: a loop
    /// entered again, as one inside a `while` is, finds it made and goes by what it found, since
    /// neither list can have changed since.
    pub(crate) fn check_item_ranges(&mut self, before: usize) -> Result<(), String> {
        let scans: Vec<(usize, crate::analysis::RangeScan)> = self
            .known
            .range_scans
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, scan)| scan.before == before)
            .collect();
        for (id, scan) in scans {
            let flag = self.ranged_flags.get(&id).cloned().ok_or("a check of item ranges with no flag")?;
            let made = self.ranged_made.get(&id).cloned().ok_or("a check of item ranges with no mark")?;
            let (was, trying, kept) = (self.temp(), self.label("range_try"), self.label("range_kept"));
            self.line(&format!("{was} = load i1, ptr {made}"));
            self.line(&format!("br i1 {was}, label %{kept}, label %{trying}"));
            self.start_block(&trying);
            let (list, slot) = (self.temp(), self.slot(LocalId(scan.bounds)));
            self.line(&format!("{list} = load ptr, ptr {slot}"));
            let count = self.list_length(&list);
            let (first, _) = self.operand(&Operand::Local(LocalId(scan.count)))?;
            let (stop, _) = self.operand(&Operand::Local(LocalId(scan.stop)))?;
            let (turns, quarter, enough, small, worth) =
                (self.temp(), self.temp(), self.temp(), self.temp(), self.temp());
            self.line(&format!("{turns} = sub i64 {stop}, {first}"));
            self.line(&format!("{quarter} = lshr i64 {count}, 2"));
            // A loop that can be left early may take far fewer turns than its count says.
            let enough_turns = if scan.early { "false".to_owned() } else { enough.clone() };
            self.line(&format!("{enough} = icmp sle i64 {quarter}, {turns}"));
            self.line(&format!("{small} = icmp ule i64 {count}, 64"));
            self.line(&format!("{worth} = or i1 {small}, {enough_turns}"));
            let (checking, walk, done) =
                (self.label("range_check"), self.label("range_walk"), self.label("range_walked"));
            let skipped = self.current.clone();
            self.line(&format!("br i1 {worth}, label %{checking}, label %{done}"));
            self.start_block(&checking);
            let (other, other_slot) = (self.temp(), self.slot(LocalId(scan.read)));
            self.line(&format!("{other} = load ptr, ptr {other_slot}"));
            let limit = self.length_of_list(Some(LocalId(scan.read)), &other);
            let (items, empty) = (self.temp(), self.temp());
            self.line(&format!("{items} = getelementptr inbounds i8, ptr {list}, i64 {LIST_ITEMS}"));
            self.line(&format!("{empty} = icmp eq i64 {count}, 0"));
            let (summed, walked) = (self.label("range_measured"), self.label("range_none"));
            self.line(&format!("br i1 {empty}, label %{walked}, label %{walk}"));
            self.start_block(&walk);
            let (at, most, place, item, greater, next, end) =
                (self.temp(), self.temp(), self.temp(), self.temp(), self.temp(), self.temp(), self.temp());
            self.line(&format!("{at} = phi i64 [ 0, %{checking} ], [ {next}, %{walk} ]"));
            self.line(&format!("{most} = phi i64 [ 0, %{checking} ], [ {greater}, %{walk} ]"));
            self.line(&format!("{place} = getelementptr inbounds i64, ptr {items}, i64 {at}"));
            self.line(&format!("{item} = load i64, ptr {place}"));
            self.declare("declare i64 @llvm.umax.i64(i64, i64)");
            self.line(&format!("{greater} = call i64 @llvm.umax.i64(i64 {most}, i64 {item})"));
            self.line(&format!("{next} = add nuw i64 {at}, 1"));
            self.line(&format!("{end} = icmp eq i64 {next}, {count}"));
            self.line(&format!("br i1 {end}, label %{summed}, label %{walk}"));
            self.start_block(&walked);
            self.line(&format!("br label %{summed}"));
            self.start_block(&summed);
            let (greatest, ok) = (self.temp(), self.temp());
            self.line(&format!("{greatest} = phi i64 [ 0, %{walked} ], [ {greater}, %{walk} ]"));
            self.line(&format!("{ok} = icmp ule i64 {greatest}, {limit}"));
            self.line(&format!("br label %{done}"));
            self.start_block(&done);
            let (held, checked) = (self.temp(), self.temp());
            self.line(&format!("{held} = phi i1 [ false, %{skipped} ], [ {ok}, %{summed} ]"));
            // Made only once it's walked the list: one left for too few turns can be made later.
            self.line(&format!("{checked} = phi i1 [ false, %{skipped} ], [ true, %{summed} ]"));
            self.line(&format!("store i1 {held}, ptr {flag}"));
            self.line(&format!("store i1 {checked}, ptr {made}"));
            self.line(&format!("br label %{kept}"));
            self.start_block(&kept);
        }
        Ok(())
    }

    /// Where a read `find_ranged_reads` found points: where the function's check of the items
    /// bounding its index held, the index itself, and otherwise checked as any read is, to fail
    /// where it always did.
    /// With no flag, in a loop written twice on the read's own check, the way taken is written
    /// `false`, to the check, ending in [`crate::emit::CHECKED_ONCE`], which the loop's second copy
    /// turns to `true`.
    fn ranged_position(
        &mut self,
        (list, length): (&str, &str),
        flag: Option<&str>,
        index: &str,
        span: Span,
    ) -> String {
        let (inside, alone, joined) = (self.label("ranged"), self.label("unranged"), self.label("placed"));
        if let Some(flag) = flag {
            let held = self.temp();
            self.line(&format!("{held} = load i1, ptr {flag}"));
            self.line(&format!("br i1 {held}, label %{inside}, label %{alone}, !prof !8"));
        } else {
            let once = crate::emit::CHECKED_ONCE;
            self.line(&format!("br i1 false, label %{inside}, label %{alone} {once}"));
        }
        self.start_block(&alone);
        let checked = self.position_checked(length, index, span);
        let checked_in = self.current.clone();
        self.line(&format!("br label %{joined}"));
        self.start_block(&inside);
        self.proof_inside(list, index, "a count between two items checked to be inside the list", span);
        self.line(&format!("br label %{joined}"));
        let inside_in = self.current.clone();
        self.start_block(&joined);
        let position = self.temp();
        self.line(&format!("{position} = phi i64 [ {index}, %{inside_in} ], [ {checked}, %{checked_in} ]"));
        position
    }

    /// Whether this is the index of the instruction being written, which what's proven there is
    /// of. A place with more steps than one, as `parts[-1].cores[0]` is, is walked at its last.
    fn indexes_here(&self, given: &Operand) -> bool {
        let (block, at) = self.at;
        let inst = self.function.blocks.get(block).and_then(|block| block.insts.get(at));
        matches!(inst.map(|inst| &inst.kind),
            Some(InstKind::GetIndex { index, .. } | InstKind::SetIndex { index, .. }) if index == given)
    }

    /// Whether the index of the instruction being written is proven not negative (see `signs`).
    fn index_not_negative(&self) -> bool {
        self.module
            .reads
            .non_negative(self.function.name.as_str())
            .is_some_and(|found| found.contains(&self.at))
    }

    /// Where an index proven not negative points: one unsigned comparison with the length, with
    /// no way back from the end. A build that checks proofs checks it isn't negative.
    fn position_not_negative(&mut self, length: &str, index: &str, span: Span) -> String {
        if self.checks_proofs() {
            let negative = self.temp();
            self.line(&format!("{negative} = icmp slt i64 {index}, 0"));
            self.proof_held(&negative, "index not negative", span);
        }
        let (inside, ok, fail) = (self.temp(), self.label("ok"), self.label("outside"));
        self.line(&format!("{inside} = icmp ult i64 {index}, {length}"));
        self.line(&format!("br i1 {inside}, label %{ok}, label %{fail}, !prof !8"));
        self.start_block(&ok);
        self.declare("declare void @fennec_out_of_range(i64, i64, i64, i64) #1");
        let (place, args) = self.span_values(&fail, span);
        self.next_check(span, Some(crate::CheckKind::Bounds));
        let failed = self.failed_exit();
        self.cold_block(&format!(
            "{fail}:\n{place}  call void @fennec_out_of_range(i64 {index}, i64 {length}, {args})\n  {failed}\n"
        ));
        index.to_owned()
    }

    /// Where an index points: from the start, or the end if it's negative, failing outside.
    pub(crate) fn position(&mut self, list: &str, index: &str, span: Span) -> String {
        let length = self.list_length(list);
        self.position_in(&length, index, span)
    }

    /// Where an index points in something this long, as [`Self::position`] says.
    pub(crate) fn position_in(&mut self, length: &str, index: &str, span: Span) -> String {
        let (inside, from, ok, fail) =
            (self.temp(), self.label("from_end"), self.label("ok"), self.label("outside"));
        self.line(&format!("{inside} = icmp ult i64 {index}, {length}"));
        let came_from = self.current.clone();
        self.line(&format!("br i1 {inside}, label %{ok}, label %{from}, !prof !8"));
        self.start_block(&ok);
        let (back, back_inside, resolved) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{resolved} = phi i64 [ {index}, %{came_from} ], [ {back}, %{from} ]"));
        self.declare("declare void @fennec_out_of_range(i64, i64, i64, i64) #1");
        let (place, args) = self.span_values(&fail, span);
        self.next_check(span, Some(crate::CheckKind::Bounds));
        let failed = self.failed_exit();
        self.cold_block(&format!(
            "{from}:\n  {back} = add i64 {index}, {length}\n  {back_inside} = icmp ult i64 {back}, {length}\n  br i1 {back_inside}, label %{ok}, label %{fail}\n{fail}:\n{place}  call void @fennec_out_of_range(i64 {index}, i64 {length}, {args})\n  {failed}\n"
        ));
        resolved
    }

    pub(crate) fn get_index(
        &mut self,
        dest: LocalId,
        object: &Operand,
        index: &Operand,
        span: Span,
    ) -> Result<(), String> {
        if let Some(shape) = self.array_in(object) {
            return self.array_get(dest, (object, shape), index, span);
        }
        if let Some((map, _)) = self.known.walk_items.get(&dest.0).copied() {
            if matches!(self.kind_of(map)?, Kind::Dict(..)) {
                return self.dict_walk_to_next(dest, map, index, span);
            }
            return self.walk_to_next(dest, map, index, span);
        }
        // A pair from an `enumerate` never made isn't made either: where it points in the list
        // is checked, and kept for its parts.
        if let Some((list, _)) = self.known.pairs.get(&dest.0).cloned() {
            // The pairs have the list's length, so an index known inside them is inside it.
            let inside = matches!(object, Operand::Local(pairs) if self.known.inside(*pairs, index));
            let (list, _) = self.operand(&Operand::Local(list))?;
            let (index, _) = self.operand(index)?;
            let position = if inside {
                self.proof_inside(&list, &index, "index inside its list", span);
                index
            } else {
                self.position(&list, &index, span)
            };
            // One slot for the pair, wherever it's made, as the blocks aren't written in the order
            // they run.
            let slot = if let Some(slot) = self.pair_slots.get(&dest.0) {
                slot.clone()
            } else {
                let slot = self.place_for(&Kind::Int);
                self.pair_slots.insert(dest.0, slot.clone());
                slot
            };
            self.line(&format!("store i64 {position}, ptr {slot}"));
            // Holding nothing, letting go of it lets go of nothing.
            let kind = self.kind_of(dest)?.clone();
            let held = self.slot(dest);
            if kind.in_memory() || kind.counted() {
                let zero = self.zero_line(&kind, &held);
                self.line(&zero);
            }
            return Ok(());
        }
        let proven = matches!(object, Operand::Local(local) if self.known.inside(*local, index));
        let guarded = !proven && self.known.guarded_read(self.at);
        let inside = proven || guarded;
        if let Operand::Local(local) = object
            && self.is_id_map(&self.kind_of(*local)?.clone())
        {
            return self.id_map_index(dest, object, index, span);
        }
        let (list, kind) = self.operand(object)?;
        if kind == Kind::Cap {
            return self.args_item(dest, index, span);
        }
        if let Kind::Dict(key, value) = kind {
            return self.dict_read(dest, &list, (key, value), index, span);
        }
        if kind == Kind::Str {
            return self.header_index(dest, &list, index, span);
        }
        if kind == Kind::Bytes {
            return self.bytes_index(dest, &list, index, span);
        }
        let item = list_item(&kind)?;
        let held = self.item_kind(item)?;
        // An item taken out to change: its count only means something once the list is alone,
        // and with the list alone from here, putting it back needs no checks between.
        // A local list's own check is made once, ahead of its loop, so that stays as it is.
        // So does a `for mut` item, which lets go of nothing until it's put back.
        let over_loop = self.known.taken_over_loop(dest);
        // A struct or enum item holding a counted value is one too: letting go of what it held,
        // changed, mustn't let go of what another list still holds.
        let holds_counted =
            matches!(held, Kind::Struct(id) | Kind::Enum(id) if self.module.layouts.holds_counted(id));
        let taken = self
            .known
            .item_home(dest)
            .filter(|(_, path)| held.counted() || holds_counted || !path.is_empty() || over_loop)
            .cloned();
        let index_operand = index;
        let (index, _) = self.operand(index)?;
        let list = match &taken {
            Some(_) if self.known.taken_from_its_own(dest) => list,
            Some((home, path)) if over_loop && path.is_empty() && !self.sets_ask_the_log(*home) => {
                self.unshared(*home)
            }
            Some((home, path)) => {
                self.save_for_take(*home, path)?;
                self.list_for_item_at(*home, path, &index)?
            }
            None => list,
        };
        let position = if inside {
            let proof =
                if guarded { "index inside its list, by the guard before" } else { "index inside its list" };
            self.proof_inside(&list, &index, proof, span);
            index
        } else {
            let from = match object {
                Operand::Local(local) => Some(*local),
                _ => None,
            };
            let place = from.and_then(|local| self.list_key(local, &[]));
            self.position_once((place, from), (&list, index_operand, &index), span)
        };
        let memory = held.memory(self.module.layouts);
        let at = self.item_address(&list, &memory, &position);
        if let Some((home, path)) = taken {
            self.taken_at.insert(dest.0, at.clone());
            if let Some(step) = item_step(index_operand) {
                self.taken_items.insert(dest.0, (home, path, step));
            }
            // What goes back is the local the item's changed in, as for a dict's value.
            let holder = self.holder_of(dest);
            if self.left_out_at(self.at, holder) {
                self.note_taken_out(holder, home, (&at, &held, ITEM_ACCESS));
            }
        }
        if self.stays_in_its_list(dest) {
            let item = self.slot(dest);
            self.line(&format!("{item} = getelementptr inbounds i8, ptr {at}, i64 0"));
            return Ok(());
        }
        self.read_into(dest, &held, &at, ITEM_ACCESS)
    }

    /// The list a `pop` takes its last item off: the local's, when it has one owner, and otherwise
    /// what the runtime gives back, a copy, or the same list when a lock's rollback log has marked
    /// it, which then holds the item for a crash to put back. A marked list never reads as having
    /// one owner, so nothing here says it has one after. One checked once already, on the way in,
    /// was made alone then, a marked one copied, so it isn't asked about again.
    pub(crate) fn popped_from(&mut self, local: LocalId) -> String {
        if self.once_checked(local) {
            let (list, slot) = (self.temp(), self.slot(local));
            self.line(&format!("{list} = load ptr, ptr {slot}"));
            let span = self.here_span();
            self.proof_alone(&list, "list made alone once still alone", span);
            return list;
        }
        self.declare("declare ptr @fennec_list_pop_unshare(ptr) nounwind");
        let slot = self.slot(local);
        let list = self.temp();
        let (ok, shared) = (self.label("alone"), self.label("shared"));
        self.line(&format!("{list} = load ptr, ptr {slot}"));
        let alone = self.alone(&list);
        let came_from = self.current.clone();
        self.line(&format!("br i1 {alone}, label %{ok}, label %{shared}, !prof !8"));
        let (copy, resolved) = (self.temp(), self.temp());
        self.cold_block(&format!(
            "{shared}:\n  {copy} = call ptr @fennec_list_pop_unshare(ptr {list})\n  store ptr {copy}, ptr {slot}\n  br label %{ok}\n"
        ));
        self.start_block(&ok);
        self.line(&format!("{resolved} = phi ptr [ {list}, %{came_from} ], [ {copy}, %{shared} ]"));
        resolved
    }

    /// The list at `place`, ready for its item at `index` to be set, under a lock that saves what it
    /// changes. A list the lock's log marked stays where it is, the item noted for a crash to put
    /// back, so every set asks the runtime, and the list is never taken as alone after.
    pub(crate) fn item_to_set(&mut self, place: &str, index: &str) -> String {
        self.declare("declare ptr @fennec_list_item_unshare(ptr, i64) nounwind");
        let list = self.temp();
        let (ok, shared) = (self.label("alone"), self.label("shared"));
        self.line(&format!("{list} = load ptr, ptr {place}"));
        let alone = self.alone(&list);
        let came_from = self.current.clone();
        self.line(&format!("br i1 {alone}, label %{ok}, label %{shared}"));
        let (copy, resolved) = (self.temp(), self.temp());
        self.cold_block(&format!(
            "{shared}:\n  {copy} = call ptr @fennec_list_item_unshare(ptr {list}, i64 {index})\n  store ptr {copy}, ptr {place}\n  br label %{ok}\n"
        ));
        self.start_block(&ok);
        self.line(&format!("{resolved} = phi ptr [ {list}, %{came_from} ], [ {copy}, %{shared} ]"));
        resolved
    }

    /// Sees that the local's list has no other owner, copying it if it has, and gives it back.
    pub(crate) fn check_alone(&mut self, local: LocalId) -> String {
        self.declare("declare ptr @fennec_list_unshare(ptr) nounwind");
        let slot = self.slot(local);
        if self.alone_in_loop(&slot) {
            let list = self.temp();
            self.line(&format!("{list} = load ptr, ptr {slot}"));
            let span = self.here_span();
            self.proof_alone(&list, "made alone before its loop, which gives it no other owner", span);
            return list;
        }
        let list = self.temp();
        let (ok, shared) = (self.label("alone"), self.label("shared"));
        self.line(&format!("{list} = load ptr, ptr {slot}"));
        let alone = self.alone(&list);
        let came_from = self.current.clone();
        self.line(&format!("br i1 {alone}, label %{ok}, label %{shared}, !prof !8"));
        let (copy, resolved) = (self.temp(), self.temp());
        self.cold_block(&format!(
            "{shared}:\n  {copy} = call ptr @fennec_list_unshare(ptr {list})\n  store ptr {copy}, ptr {slot}\n  br label %{ok}\n"
        ));
        self.start_block(&ok);
        self.line(&format!("{resolved} = phi ptr [ {list}, %{came_from} ], [ {copy}, %{shared} ]"));
        self.alone_from_now(&resolved);
        resolved
    }

    /// A block just made alone, either way, has one owner: saying so lets LLVM drop the next
    /// check of it when nothing between could have given it another.
    fn alone_from_now(&mut self, block: &str) {
        let one = self.alone(block);
        self.assumed(&one, "a block just made alone has one owner", Span::default());
    }

    /// The local's list, ready to change. One nothing else here comes to hold was checked
    /// when the local got it, which leaves LLVM free to see through the writes.
    pub(crate) fn unshared(&mut self, local: LocalId) -> String {
        if self.once_checked(local) {
            let (list, slot) = (self.temp(), self.slot(local));
            self.line(&format!("{list} = load ptr, ptr {slot}"));
            let span = self.here_span();
            self.proof_alone(&list, "list made alone once still alone", span);
            return list;
        }
        self.check_alone(local)
    }

    /// What's at a field path from a local.
    pub(crate) fn place_kind(&self, object: LocalId, path: &[String]) -> Result<Kind, String> {
        let mut kind = self.kind_of(object)?.clone();
        for name in path {
            let (_, field) = self.field(&kind, name)?;
            kind = field;
        }
        Ok(kind)
    }

    /// Where a field path from a local leads, with no other owner of anything on the way.
    pub(crate) fn place_of(&mut self, object: LocalId, path: &[String]) -> Result<String, String> {
        let mut kind = self.kind_of(object)?.clone();
        let mut place = self.slot(object);
        for (step, name) in path.iter().enumerate() {
            let inner = if matches!(kind, Kind::Boxed(_)) {
                let block =
                    self.block_to_change((object, path.get(..step).unwrap_or_default()), &place, &kind);
                self.offset(&block, FIELDS_OFFSET)
            } else {
                place
            };
            let (offset, field) = self.field(&kind, name)?;
            place = self.offset(&inner, offset);
            kind = field;
        }
        Ok(place)
    }

    /// The list at a field path from a local, with no other owner, nor anything it's inside.
    /// The list at a field path from a local, for its item at `index` to be changed: with no
    /// other owner, as [`Self::alone_list`] gives it, or, in a function that asks a lock's log
    /// first, one the log marked where it is, the item noted as it was. Making a marked list alone
    /// copies every item of it for the one that changes.
    fn list_for_item_at(&mut self, object: LocalId, path: &[String], index: &str) -> Result<String, String> {
        if !self.asks_the_log() || (path.is_empty() && !self.sets_ask_the_log(object)) {
            return self.alone_list(object, path);
        }
        let place = if path.is_empty() { self.slot(object) } else { self.list_place(object, path)? };
        Ok(self.item_to_set(&place, index))
    }

    fn alone_list(&mut self, object: LocalId, path: &[String]) -> Result<String, String> {
        if path.is_empty() {
            return Ok(self.check_alone(object));
        }
        let place = self.list_place(object, path)?;
        Ok(self.alone_along((object, path), &place, "fennec_list_unshare"))
    }

    /// Where the list at a field path from a local is, with nothing it's inside having another
    /// owner.
    fn list_place(&mut self, object: LocalId, path: &[String]) -> Result<String, String> {
        let mut kind = self.kind_of(object)?.clone();
        let mut place = self.slot(object);
        for (step, name) in path.iter().enumerate() {
            let inner = if matches!(kind, Kind::Boxed(_)) {
                let block =
                    self.block_to_change((object, path.get(..step).unwrap_or_default()), &place, &kind);
                self.offset(&block, FIELDS_OFFSET)
            } else {
                place
            };
            let (offset, field) = self.field(&kind, name)?;
            place = self.offset(&inner, offset);
            kind = field;
        }
        Ok(place)
    }

    /// The block at a field path from a local, made alone unless that's known already, and
    /// known from here.
    /// Whether a value of this kind is a `shared` type's handle.
    pub(crate) fn is_cell(&self, kind: &Kind) -> bool {
        matches!(kind, Kind::Boxed(id) if self.module.layouts.get(*id).is_some_and(|layout| layout.cell))
    }

    /// The block at `place` for changing what's in it: a handle's own, which every name for it
    /// sees change, and otherwise one with no other owner.
    pub(crate) fn block_to_change(
        &mut self,
        (root, path): (LocalId, &[String]),
        place: &str,
        kind: &Kind,
    ) -> String {
        if self.is_cell(kind) {
            let block = self.temp();
            self.line(&format!("{block} = load ptr, ptr {place}"));
            return block;
        }
        if self.asks_the_log() {
            return self.changeable_along((root, path), place);
        }
        self.alone_along((root, path), place, "fennec_unshare")
    }

    /// The struct's block at `place`, ready to change under a lock that saves what it changes. One
    /// the lock's log marked stays where it is, its fields saved already, so it's never taken as
    /// alone after: its count still has the mark.
    fn changeable_along(&mut self, (root, path): (LocalId, &[String]), place: &str) -> String {
        let key = self.fact_key(root, path, 8);
        if self.alone_fields.contains(&key) {
            return self.load_block(place);
        }
        let resolved = self.changeable_at(place);
        self.alone_fields.push(key);
        resolved
    }

    /// The block at `place`, ready to change, in a function that asks a lock's log first. One with
    /// another owner is asked for: the log gives back one it marked where it is, its fields saved
    /// when it was marked, and a copy of any other. It may still have the mark, so nothing here
    /// says it's alone.
    pub(crate) fn changeable_at(&mut self, place: &str) -> String {
        self.declare("declare ptr @fennec_lock_to_change(ptr) nounwind");
        let block = self.temp();
        let (ok, shared) = (self.label("alone"), self.label("shared"));
        self.line(&format!("{block} = load ptr, ptr {place}"));
        let alone = self.alone(&block);
        let came_from = self.current.clone();
        self.line(&format!("br i1 {alone}, label %{ok}, label %{shared}"));
        let (copy, resolved) = (self.temp(), self.temp());
        self.cold_block(&format!(
            "{shared}:\n  {copy} = call ptr @fennec_lock_to_change(ptr {block})\n  store ptr {copy}, ptr {place}\n  br label %{ok}\n"
        ));
        self.start_block(&ok);
        self.line(&format!("{resolved} = phi ptr [ {block}, %{came_from} ], [ {copy}, %{shared} ]"));
        resolved
    }

    pub(crate) fn alone_along(
        &mut self,
        (root, path): (LocalId, &[String]),
        place: &str,
        helper: &str,
    ) -> String {
        let key = self.fact_key(root, path, 8);
        if self.alone_fields.contains(&key) {
            let block = self.temp();
            self.line(&format!("{block} = load ptr, ptr {place}"));
            return block;
        }
        let block = self.alone_at(place, helper);
        self.alone_fields.push(key);
        block
    }

    /// A field path from a local, from the list and index it was taken from, if it's an item
    /// taken out to change: so what's known of the item outlives the local.
    fn fact_key(&self, root: LocalId, path: &[String], depth: usize) -> FieldPath {
        if let Some((home, list, step)) = self.taken_items.get(&root.0)
            && let Some(deeper) = depth.checked_sub(1)
        {
            let (home, mut along) = self.fact_key(*home, list, deeper);
            along.push(step.clone());
            along.extend(path.iter().cloned());
            return (home, along);
        }
        (root, path.to_vec())
    }

    /// Makes each block along a field path alone, unless it's known to be already: what a
    /// function changing through it, given the root, counts on.
    pub(crate) fn see_to(&mut self, root: LocalId, path: &[String]) -> Result<(), String> {
        let mut kind = self.kind_of(root)?.clone();
        let mut place = self.slot(root);
        for step in 0..=path.len() {
            let along = path.get(..step).unwrap_or_default();
            let block = match kind {
                Kind::Boxed(_) => Some(self.block_to_change((root, along), &place, &kind)),
                Kind::List(_) if step > 0 => {
                    self.alone_along((root, along), &place, "fennec_list_unshare");
                    None
                }
                _ => None,
            };
            let Some(name) = path.get(step) else { break };
            let inside = match block {
                Some(block) => self.offset(&block, FIELDS_OFFSET),
                None => place,
            };
            let Ok((offset, inner)) = self.field(&kind, name) else { break };
            place = self.offset(&inside, offset);
            kind = inner;
        }
        Ok(())
    }

    /// Whether `local` was read from `object` along `path`, a field at a time.
    fn reads_from(&self, local: LocalId, object: LocalId, path: &[String]) -> bool {
        match path.split_last() {
            None => local == object,
            Some((last, rest)) => self
                .known
                .field_of(local)
                .is_some_and(|(from, name)| name == last && self.reads_from(*from, object, rest)),
        }
    }

    /// A loop reading the list at this place goes on over the one that's there now.
    pub(crate) fn goes_on_over(&mut self, object: LocalId, path: &[String], list: &str) {
        for reading in self.known.read_from(object, path) {
            let slot = self.slot(reading);
            self.line(&format!("store ptr {list}, ptr {slot}"));
        }
    }

    pub(crate) fn set_index(
        &mut self,
        object: LocalId,
        path: &[String],
        index: &Operand,
        value: &Operand,
        span: Span,
    ) -> Result<(), String> {
        let Some(done) = self.put_in_place(object, path, index, value, span)? else {
            return self.set_index_as_ever(object, path, index, value, span);
        };
        // What the old way learns holds only on that way: the put in place learned nothing.
        let alone_fields = self.alone_fields.clone();
        self.set_index_as_ever(object, path, index, value, span)?;
        self.alone_fields = alone_fields;
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        Ok(())
    }

    /// Under a lock that saves what it changes, a dict put where the lookup finds the key, written
    /// in place when the dict and the blocks on the way to it have one owner (see
    /// `put_found_in_place`). Gives back the label the two ways join at, with the old way's block
    /// started, or `None`, writing nothing, when it doesn't fit.
    fn put_in_place(
        &mut self,
        object: LocalId,
        path: &[String],
        index: &Operand,
        value: &Operand,
        span: Span,
    ) -> Result<Option<String>, String> {
        if self.saving.is_empty() {
            return Ok(None);
        }
        let kind = self.place_kind(object, path)?;
        let Kind::Dict(key_word, value_word) = kind else { return Ok(None) };
        if self.is_id_map(&kind)
            || matches!(index, Operand::Local(sliced) if self.known.slice_keys.contains_key(&sliced.0))
        {
            return Ok(None);
        }
        let same_dict = |dict: LocalId| match path {
            [] => dict == object,
            [field] => self.known.field_of(dict).is_some_and(|(from, name)| *from == object && name == field),
            _ => false,
        };
        // A lookup on a local read from this place however deep, as a lock's `held.counts` is the
        // shared value's `value.counts`: the put uses its entry only if it searched the dict
        // that's there now (see `put_found_in_place`).
        let found = self
            .found_entries
            .iter()
            .rev()
            .find(|(dict, looked_up, _)| {
                (same_dict(*dict) || self.reads_from(*dict, object, path)) && looked_up == index
            })
            .map(|(_, _, entry)| entry.clone());
        let Some((place, alone)) = self.dict_alone_along(object, path)? else { return Ok(None) };
        self.put_found_in_place((&place, &alone), (key_word, value_word), (index, value, found), span)
    }

    /// `object.path[index] = value` as it's always been written.
    fn set_index_as_ever(
        &mut self,
        object: LocalId,
        path: &[String],
        index: &Operand,
        value: &Operand,
        span: Span,
    ) -> Result<(), String> {
        if !self.saving.is_empty() {
            self.save_along(object, path)?;
        }
        let kind = self.place_kind(object, path)?;
        if let Some(shape) = self.array_shape(&kind) {
            return self.array_set((object, path), shape, index, value, span);
        }
        let inside = path.is_empty() && self.known.inside(object, index);
        if self.is_id_map(&kind) {
            let place = self.place_of(object, path)?;
            return self.id_map_store(&place, &kind, index, value, span);
        }
        if let Kind::Dict(key, value_word) = kind {
            let place = self.place_of(object, path)?;
            if matches!(value, Operand::Local(local) if self.known.is_taken(*local)) {
                return self.dict_put_back(&place, (key, value_word), index, value, span);
            }
            // A lookup on this dict, or on a local read from this field holding it: where it
            // found the key, or for a slice where it found the value.
            let same_dict = |dict: LocalId| match path {
                [] => dict == object,
                [field] => {
                    self.known.field_of(dict).is_some_and(|(from, name)| *from == object && name == field)
                }
                _ => false,
            };
            let found = self
                .found_entries
                .iter()
                .rev()
                .find(|(dict, looked_up, _)| same_dict(*dict) && looked_up == index)
                .map(|(_, _, entry)| entry.clone());
            // In the store's own local the dict is the one the lookup searched; a field may hold
            // another by now, so there the store looks first.
            let for_store = found.clone().map(|entry| crate::dicts::Found { entry, sure: path.is_empty() });
            if let Operand::Local(sliced) = index
                && let Some(slice) = self.known.slice_keys.get(&sliced.0).cloned()
            {
                return self.slice_set(&place, (key, value_word), (&slice, for_store), value);
            }
            // In a function whose locks keep what they change ready to put back, where a dict the
            // lock marked is changed in place: a lookup on a local read from this place however
            // deep, as a lock's `held.counts` is the shared value's `value.counts`. Only for the
            // runtime, which checks the entry is still that key's in this dict before writing
            // there. Other functions' stores are as they were.
            let checked = if self.saving.is_empty() {
                None
            } else {
                found.clone().or_else(|| {
                    self.found_entries
                        .iter()
                        .rev()
                        .find(|(dict, looked_up, _)| {
                            self.reads_from(*dict, object, path) && looked_up == index
                        })
                        .map(|(_, _, entry)| entry.clone())
                })
            };
            return self.dict_store_checked(&place, (key, value_word), index, value, (for_store, checked));
        }
        // Changed where it is all along, so it's back already.
        if matches!(value, Operand::Local(local) if self.stays_in_its_list(*local)) {
            return Ok(());
        }
        let item = list_item(&kind)?;
        let held = self.item_kind(item)?;
        let put_back = matches!(value, Operand::Local(local) if self.known.is_taken(*local));
        // Taken from here, when the list was made alone, and nothing's touched it since.
        let from_here = match value {
            Operand::Local(local)
                if self
                    .known
                    .item_home(*local)
                    .is_some_and(|(home, at)| *home == object && at.as_slice() == path) =>
            {
                self.taken_at.get(&local.0).cloned()
            }
            _ => None,
        };
        let index_operand = index;
        let (index, _) = self.operand(index)?;
        let value_operand = value;
        let (value, fresh) =
            if put_back { self.value_going_back(value, &held)? } else { self.value_for(value, &held)? };
        let memory = held.memory(self.module.layouts);
        let at = if let Some(at) = from_here {
            at
        } else {
            let handed = path.is_empty() && self.sets_ask_the_log(object);
            let list = if path.is_empty() && !handed {
                self.unshared(object)
            } else if self.asks_the_log() {
                // Where a change asks a lock's log first, a list the log marked is set in place.
                let place = self.list_place(object, path)?;
                self.item_to_set(&place, &index)
            } else {
                self.alone_list(object, path)?
            };
            self.goes_on_over(object, path, &list);
            let position = if inside {
                self.proof_inside(&list, &index, "index inside its list", span);
                index
            } else {
                let place = self.list_key(object, path);
                let from = path.is_empty().then_some(object);
                self.position_once((place, from), (&list, index_operand, &index), span)
            };
            self.item_address(&list, &memory, &position)
        };
        if put_back && held.counted() {
            self.proof_goes_back(value_operand, &at);
            let text = self.text_of(&held);
            self.line(&format!("store {text} {value}, ptr {at}{ITEM_ACCESS}"));
        } else if held.counted() {
            if !fresh {
                self.retain_value(&value, &held);
            }
            let (old, text) = (self.temp(), self.text_of(&held));
            self.line(&format!("{old} = load {text}, ptr {at}{ITEM_ACCESS}"));
            self.line(&format!("store {text} {value}, ptr {at}{ITEM_ACCESS}"));
            self.release_kind(&old, &held);
        } else {
            if put_back {
                self.proof_goes_back(value_operand, &at);
            }
            // An inline struct's blocks: the old item's let go of, the new one's owned, unless
            // it's the item that was taken out coming back.
            if !put_back {
                self.release_inline(&held, &at);
            }
            self.store_field(&held, &value, &at, ITEM_ACCESS);
            // A value made for this, as an optional text made an optional held in place, already
            // has its owner here: owning it again left it one too many (#2833).
            if !put_back && !fresh {
                self.retain_inline(&held, &at);
            }
        }
        if put_back {
            self.taken_is_back(value_operand);
        }
        Ok(())
    }

    /// `object[start:end]`, a missing end being the lowest int, as the runtime reads it.
    pub(crate) fn slice(
        &mut self,
        dest: LocalId,
        object: &Operand,
        start: Option<&Operand>,
        end: Option<&Operand>,
        span: Span,
    ) -> Result<(), String> {
        let (object, kind) = self.operand(object)?;
        if matches!(kind, Kind::Struct(_) | Kind::Boxed(_)) {
            return self.tuple_slice(dest, (&object, &kind), start);
        }
        let lowest = i64::MIN.to_string();
        let start =
            start.map(|start| self.operand(start)).transpose()?.map_or_else(|| lowest.clone(), |held| held.0);
        let end = end.map(|end| self.operand(end)).transpose()?.map_or(lowest, |held| held.0);
        let part = self.temp();
        match kind {
            Kind::Bytes => {
                self.declare("declare ptr @fennec_bytes_slice(ptr, i64, i64) nounwind");
                self.line(&format!(
                    "{part} = call ptr @fennec_bytes_slice(ptr {object}, i64 {start}, i64 {end})"
                ));
                return self.assign(dest, &part);
            }
            Kind::Str => {
                let part = self.header_slice(&object, (&start, &end), span);
                return self.assign(dest, &part);
            }
            Kind::List(_) => {
                self.declare("declare ptr @fennec_list_slice(ptr, i64, i64) nounwind");
                self.line(&format!(
                    "{part} = call ptr @fennec_list_slice(ptr {object}, i64 {start}, i64 {end})"
                ));
            }
            other => return Err(format!("it slices a {other}, which the compiler can't build yet")),
        }
        self.assign(dest, &part)
    }

    pub(crate) fn make_list(&mut self, dest: LocalId, items: &[Operand], block: usize) -> Result<(), String> {
        // Pieces kept as the string they're joined into start as their own text.
        if matches!(self.kind_of(dest)?, Kind::Str | Kind::TextBlock) {
            self.declare("declare ptr @fennec_str_with_room(i64) nounwind");
            let mut text = self.temp();
            self.line(&format!("{text} = call ptr @fennec_str_with_room(i64 {PIECES_ROOM})"));
            for item in items {
                let (piece, _) = self.operand(item)?;
                text = self.append_piece(&text, &piece);
            }
            return self.assign(dest, &text);
        }
        // A list a loop right after fills is made once the loop's count is known.
        if items.is_empty()
            && self.reserved_at(block).iter().any(|one| one.list == dest.0 || one.copied_from == Some(dest.0))
        {
            return Ok(());
        }
        let kind = self.kind_of(dest)?.clone();
        // An array is made as the struct it's laid out as.
        if self.array_shape(&kind).is_some() {
            return self.make(dest, items);
        }
        let item = list_item(&kind)?;
        let held = self.item_kind(item)?;
        let list = self.new_list(item, &items.len().to_string());
        let memory = held.memory(self.module.layouts);
        for (position, value) in items.iter().enumerate() {
            let at = self.item_address(&list, &memory, &position.to_string());
            self.fill(&held, value, &at, ITEM_ACCESS)?;
        }
        self.assign(dest, &list)
    }

    /// A list of constants, `embed_folder`'s paths and files: made the first time each thread
    /// reaches it, by the runtime, as a block that lives for the whole run on that thread, kept in
    /// a global, and handed out with one more owner each time after (#2429). Its items are made
    /// that way too: string literals and `embed_file`'s bytes. With tasks, the global is each
    /// thread's own, as `embed_file`'s is, since only the thread that made a block reads it. Nothing
    /// changes one in place: its count is too high for any to have it alone.
    pub(crate) fn constant_list(
        &mut self,
        dest: LocalId,
        items: &[Operand],
        block: usize,
    ) -> Result<(), String> {
        let kind = self.kind_of(dest)?.clone();
        if !matches!(kind, Kind::List(_)) || self.array_shape(&kind).is_some() {
            return self.make_list(dest, items, block);
        }
        let site = self.label("list");
        let global = format!("@\"f_{}.{site}\"", self.function.name);
        let local = if self.module.threads { "thread_local(initialexec) " } else { "" };
        // One for every module, as another module may have a copy of this function to inline.
        self.declare(&format!("{global} = linkonce_odr hidden {local}global ptr null, align 8"));
        let (kept, none) = (self.temp(), self.temp());
        self.line(&format!("{kept} = load ptr, ptr {global}, align 8"));
        self.line(&format!("{none} = icmp eq ptr {kept}, null"));
        let (first, ready) = (self.label("list_first"), self.label("list_ready"));
        let before = self.current.clone();
        self.line(&format!("br i1 {none}, label %{first}, label %{ready}, !prof !0"));
        self.start_block(&first);
        let item = list_item(&kind)?;
        let held = self.item_kind(item)?;
        let made = self.new_list_with(item, &items.len().to_string(), "fennec_list_constant");
        let memory = held.memory(self.module.layouts);
        for (position, value) in items.iter().enumerate() {
            let at = self.item_address(&made, &memory, &position.to_string());
            self.fill(&held, value, &at, ITEM_ACCESS)?;
        }
        self.line(&format!("store ptr {made}, ptr {global}, align 8"));
        let made_end = self.current.clone();
        self.line(&format!("br label %{ready}"));
        self.start_block(&ready);
        let list = self.temp();
        self.line(&format!("{list} = phi ptr [ {kept}, %{before} ], [ {made}, %{made_end} ]"));
        self.retain_value(&list, &kind);
        self.assign(dest, &list)
    }

    /// The lists made at the end of `block` with room for the loop after it. Only those kept as
    /// lists: a `list[str]` kept as the string it's joined into is made as that string, and so
    /// is the empty one copied into it, as any such list is.
    pub(crate) fn reserved_at(&self, block: usize) -> Vec<Reserved> {
        let is_list = |local: usize| matches!(self.kind_of(LocalId(local)), Ok(Kind::List(_)));
        self.known.reservations.get(&block).map_or_else(Vec::new, |reserved| {
            reserved
                .iter()
                .filter(|one| is_list(one.list) && one.copied_from.is_none_or(is_list))
                .cloned()
                .collect()
        })
    }

    /// Makes an empty list with room for what the loop after this block adds, or, for a loop
    /// adding only zeros, the whole list, as a new one is zero.
    pub(crate) fn reserve(&mut self, reserved: &Reserved) -> Result<(), String> {
        let dest = LocalId(reserved.list);
        let kind = self.kind_of(dest)?.clone();
        let item = list_item(&kind)?;
        let (mut count, _) = self.operand(&reserved.limit)?;
        if let Some(from) = reserved.count {
            let ((from, _), turns) = (self.operand(&Operand::Local(from))?, self.temp());
            self.declare("declare i64 @llvm.ssub.sat.i64(i64, i64)");
            self.line(&format!("{turns} = call i64 @llvm.ssub.sat.i64(i64 {count}, i64 {from})"));
            count = turns;
        }
        if reserved.some {
            let turns = self.temp();
            self.declare("declare i64 @llvm.smin.i64(i64, i64)");
            self.line(&format!("{turns} = call i64 @llvm.smin.i64(i64 {count}, i64 {SOME_ROOM})"));
            count = turns;
        }
        let (above, room) = (self.temp(), self.temp());
        self.line(&format!("{above} = icmp sgt i64 {count}, 0"));
        self.line(&format!("{room} = select i1 {above}, i64 {count}, i64 0"));
        let helper = if self.known.zero_filled.contains(&dest.0) {
            "fennec_list_new"
        } else {
            "fennec_list_with_room"
        };
        let list = self.new_list_with(item, &room, helper);
        if self.known.length_kept.contains_key(&dest.0) {
            let kept = self.kept_length(dest.0);
            self.line(&format!("store i64 0, ptr {kept}"));
        }
        // Checking proofs, the appends a list made whole of zeros leaves out are counted.
        if self.checks_proofs() && self.known.zero_filled.contains(&dest.0) {
            let counted = self.zeros_counted(dest.0);
            self.line(&format!("store i64 0, ptr {counted}"));
        }
        self.assign(dest, &list)
    }

    /// In a build that checks proofs, how many appends a list made whole of zeros has left out.
    fn zeros_counted(&mut self, list: usize) -> String {
        if let Some(counted) = self.zeros_counted.get(&list) {
            return counted.clone();
        }
        let counted = self.label("%zeros_counted");
        let _ = writeln!(self.allocas, "  {counted} = alloca i64");
        self.zeros_counted.insert(list, counted.clone());
        counted
    }

    /// The local a list's length is kept in while its loop fills it.
    fn kept_length(&mut self, list: usize) -> String {
        if let Some(kept) = self.kept_lengths.get(&list) {
            return kept.clone();
        }
        let kept = self.label("%kept_length");
        // -1 until the list is made, and again once the list holds its length itself: what a
        // crash's way out goes by.
        let _ = writeln!(self.allocas, "  {kept} = alloca i64\n  store i64 -1, ptr {kept}");
        self.kept_lengths.insert(list, kept.clone());
        kept
    }

    /// At the block after a loop that kept a list's length aside, writes it to the list. A
    /// `list[str]` kept as the string it's joined into has no length of its own to write: its
    /// pieces go straight onto the string, which knows how long it is.
    pub(crate) fn write_kept_lengths(&mut self, block: usize) {
        let mut ended: Vec<usize> = self
            .known
            .length_kept
            .iter()
            .filter(|(list, after)| {
                **after == block && matches!(self.kind_of(LocalId(**list)), Ok(Kind::List(_)))
            })
            .map(|(list, _)| *list)
            .collect();
        ended.sort_unstable();
        for list in ended {
            let (kept, slot) = (self.kept_length(list), self.slot(LocalId(list)));
            let (length, block) = (self.temp(), self.temp());
            self.line(&format!("{length} = load i64, ptr {kept}"));
            self.line(&format!("{block} = load ptr, ptr {slot}"));
            let length_at = self.offset(&block, u32::try_from(LIST_LENGTH).unwrap_or(0));
            // Checking proofs: nothing else added to the list while its length was kept aside,
            // so its own still says 0, and what was kept fits the room it was made with.
            if self.checks_proofs() {
                let span = self.here_span();
                let (own, changed) = (self.temp(), self.temp());
                self.line(&format!("{own} = load i64, ptr {length_at}{HEADER_ACCESS}"));
                self.line(&format!("{changed} = icmp ne i64 {own}, 0"));
                self.proof_held(&changed, "nothing else changed a list whose length was kept aside", span);
                let (room_at, room, over) = (self.temp(), self.temp(), self.temp());
                self.line(&format!("{room_at} = getelementptr inbounds i8, ptr {block}, i64 {LIST_ROOM}"));
                self.line(&format!("{room} = load i64, ptr {room_at}{HEADER_ACCESS}"));
                self.line(&format!("{over} = icmp ugt i64 {length}, {room}"));
                self.proof_held(&over, "a length kept aside fits its list's room", span);
            }
            self.line(&format!("store i64 {length}, ptr {length_at}{HEADER_ACCESS}"));
            self.line(&format!("store i64 -1, ptr {kept}"));
        }
    }

    /// At `prop`, writes the length of each list still kept aside to it, but for those let go of
    /// on the way there.
    pub(crate) fn write_kept_lengths_after_crash(&mut self) {
        let mut kept_lists: Vec<usize> = self.known.length_kept.keys().copied().collect();
        kept_lists.retain(|list| !self.holding.in_turn().contains(list));
        kept_lists.sort_unstable();
        for list in kept_lists {
            self.write_kept_length_after_crash(list);
        }
    }

    /// On the way out after a crash, writes a list's length to it if that's still kept aside, in a
    /// loop the crash left partway, so letting go of it lets go of the items it holds. A list whose
    /// length is its own, or that was never made, is left as it is.
    pub(crate) fn write_kept_length_after_crash(&mut self, list: usize) {
        if !self.known.length_kept.contains_key(&list)
            || !matches!(self.kind_of(LocalId(list)), Ok(Kind::List(_)))
        {
            return;
        }
        let (kept, slot) = (self.kept_length(list), self.slot(LocalId(list)));
        let (length, block, none, own, skip) =
            (self.temp(), self.temp(), self.temp(), self.temp(), self.temp());
        let (write, next) = (self.label("kept_write"), self.label("kept_written"));
        self.line(&format!("{length} = load i64, ptr {kept}"));
        self.line(&format!("{block} = load ptr, ptr {slot}"));
        self.line(&format!("{none} = icmp eq ptr {block}, null"));
        self.line(&format!("{own} = icmp slt i64 {length}, 0"));
        self.line(&format!("{skip} = or i1 {none}, {own}"));
        self.line(&format!("br i1 {skip}, label %{next}, label %{write}"));
        self.start_block(&write);
        let length_at = self.offset(&block, u32::try_from(LIST_LENGTH).unwrap_or(0));
        self.line(&format!("store i64 {length}, ptr {length_at}{HEADER_ACCESS}"));
        self.line(&format!("br label %{next}"));
        self.start_block(&next);
    }

    /// `list.append(value)`: in place when nothing else holds the list and there's room.
    pub(crate) fn append(&mut self, args: &[Operand]) -> Result<(), String> {
        let Some(Operand::Local(local)) = args.first() else {
            return Err("it appends to a literal".to_owned());
        };
        // A piece goes on the end of the string it'll be joined into.
        if matches!(self.kind_of(*local)?, Kind::Str | Kind::TextBlock) {
            let (piece, _) = self.operand(args.get(1).ok_or("no argument")?)?;
            let (slot, text) = (self.slot(*local), self.temp());
            self.line(&format!("{text} = load ptr, ptr {slot}"));
            let joined = self.append_piece(&text, &piece);
            self.line(&format!("store ptr {joined}, ptr {slot}"));
            return Ok(());
        }
        // Made whole already, of zeros. Checking proofs, each turn's append is the one at the
        // loop's count, inside the list: so there are as many as it has zeros.
        if self.known.zero_filled.contains(&local.0) {
            if self.checks_proofs()
                && let Some(count) = self.known.zero_counts.get(&local.0).copied()
            {
                let span = self.here_span();
                let counted = self.zeros_counted(local.0);
                let (done, (turn, _), list) =
                    (self.temp(), self.operand(&Operand::Local(count))?, self.temp());
                self.line(&format!("{done} = load i64, ptr {counted}"));
                let (other, slot) = (self.temp(), self.slot(*local));
                self.line(&format!("{other} = icmp ne i64 {done}, {turn}"));
                self.proof_held(&other, "a list made whole of zeros gets one a turn, from 0", span);
                self.line(&format!("{list} = load ptr, ptr {slot}"));
                self.proof_inside(&list, &done, "a list made whole of zeros is as long as its loop", span);
                let next = self.temp();
                self.line(&format!("{next} = add i64 {done}, 1"));
                self.line(&format!("store i64 {next}, ptr {counted}"));
            }
            return Ok(());
        }
        let kind = self.kind_of(*local)?.clone();
        let item = list_item(&kind)?;
        let held = self.item_kind(item)?;
        let new_item = args.get(1).ok_or("no argument")?;
        // Filled by a loop that never appends more than the room it made, with nothing else
        // there touching the list: no room to check, and nobody else holds it. With no call
        // left in the loop, LLVM keeps the length in a register while it fills.
        if self.known.room_enough.contains(&local.0) {
            let slot = self.slot(*local);
            let (list, length, longer) = (self.temp(), self.temp(), self.temp());
            self.line(&format!("{list} = load ptr, ptr {slot}"));
            // Kept aside while the loop runs, when it only leaves by its header; otherwise in
            // the list, for whatever another way out leads to.
            if self.known.length_kept.contains_key(&local.0) {
                let kept = self.kept_length(local.0);
                self.line(&format!("{length} = load i64, ptr {kept}"));
                self.line(&format!("{longer} = add nuw nsw i64 {length}, 1"));
                self.line(&format!("store i64 {longer}, ptr {kept}"));
            } else {
                let length_at = self.offset(&list, u32::try_from(LIST_LENGTH).unwrap_or(0));
                self.load_length(&length, &length_at);
                self.line(&format!("{longer} = add nuw nsw i64 {length}, 1"));
                self.line(&format!("store i64 {longer}, ptr {length_at}{HEADER_ACCESS}"));
            }
            if self.checks_proofs() {
                let span = self.here_span();
                self.proof_alone(&list, "list filled by its loop has one owner", span);
                let (room_at, room, full) = (self.temp(), self.temp(), self.temp());
                self.line(&format!("{room_at} = getelementptr inbounds i8, ptr {list}, i64 {LIST_ROOM}"));
                self.line(&format!("{room} = load i64, ptr {room_at}{HEADER_ACCESS}"));
                self.line(&format!("{full} = icmp uge i64 {length}, {room}"));
                self.proof_held(&full, "room enough for its loop's appends", span);
            }
            let memory = held.memory(self.module.layouts);
            let at = self.item_address(&list, &memory, &length);
            return self.fill(&held, new_item, &at, ITEM_ACCESS);
        }
        self.declare("declare ptr @fennec_list_grow(ptr) nounwind");
        let slot = self.slot(*local);
        let (list, length, room_at, room) = (self.temp(), self.temp(), self.temp(), self.temp());
        let (fits, ready, longer) = (self.temp(), self.temp(), self.temp());
        let (quick, grow, done) = (self.label("quick"), self.label("grow"), self.label("done"));
        self.line(&format!("{list} = load ptr, ptr {slot}"));
        let length_at = self.offset(&list, u32::try_from(LIST_LENGTH).unwrap_or(0));
        self.load_length(&length, &length_at);
        self.line(&format!("{room_at} = getelementptr inbounds i8, ptr {list}, i64 {LIST_ROOM}"));
        self.line(&format!("{room} = load i64, ptr {room_at}{HEADER_ACCESS}"));
        self.line(&format!("{fits} = icmp ult i64 {length}, {room}"));
        if self.once_checked(*local) {
            let span = self.here_span();
            self.proof_alone(&list, "list made alone once still alone", span);
            self.line(&format!("{ready} = and i1 {fits}, true"));
        } else {
            let alone = self.alone(&list);
            self.line(&format!("{ready} = and i1 {alone}, {fits}"));
        }
        self.line(&format!("br i1 {ready}, label %{quick}, label %{grow}, !prof !8"));
        let grown = self.temp();
        self.cold_block(&format!(
            "{grow}:\n  {grown} = call ptr @fennec_list_grow(ptr {list})\n  store ptr {grown}, ptr {slot}\n  br label %{done}\n"
        ));
        self.start_block(&quick);
        self.line(&format!("{longer} = add i64 {length}, 1"));
        self.line(&format!("store i64 {longer}, ptr {length_at}{HEADER_ACCESS}"));
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        let resolved = self.temp();
        self.line(&format!("{resolved} = phi ptr [ {list}, %{quick} ], [ {grown}, %{grow} ]"));
        let memory = held.memory(self.module.layouts);
        let at = self.item_address(&resolved, &memory, &length);
        self.fill(&held, new_item, &at, ITEM_ACCESS)?;
        Ok(())
    }
}

pub(crate) fn list_item(list: &Kind) -> Result<ListItem, String> {
    match list {
        Kind::List(item) => Ok(*item),
        other => Err(format!("it indexes a {other}, which the compiler can't build yet")),
    }
}

impl Emit<'_, '_, '_> {
    /// `insert` on a list or a buffer: the runtime opens a zeroed slot at the place, failing
    /// outside it, and the item goes in it. A negative place counts from the end, as the runtime
    /// counts it: the slot is the place plus the length before it, one less than the list's now.
    pub(crate) fn insert(&mut self, args: &[Operand], call: &str, span: Span) -> Result<(), String> {
        let [Operand::Local(list), at, value] = args else {
            return Err("`insert` with the wrong arguments".to_owned());
        };
        let (from, to) = self.place_in_source(span);
        let item = list_item(&self.kind_of(*list)?.clone())?;
        let held = self.item_kind(item)?;
        let (place, _) = self.operand(at)?;
        self.declare(&format!("declare ptr @{call}(ptr, i64, i64, i64) nounwind"));
        let (slot, old, grown) = (self.slot(*list), self.temp(), self.temp());
        self.line(&format!("{old} = load ptr, ptr {slot}"));
        self.line(&format!("{grown} = call ptr @{call}(ptr {old}, i64 {place}, i64 {from}, i64 {to})"));
        self.leave_if_failed();
        self.line(&format!("store ptr {grown}, ptr {slot}"));
        let length = self.list_length(&grown);
        let (negative, before, from_end, opened_at) = (self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{negative} = icmp slt i64 {place}, 0"));
        self.line(&format!("{before} = sub i64 {length}, 1"));
        self.line(&format!("{from_end} = add i64 {place}, {before}"));
        self.line(&format!("{opened_at} = select i1 {negative}, i64 {from_end}, i64 {place}"));
        let memory = held.memory(self.module.layouts);
        let opened = self.item_address(&grown, &memory, &opened_at);
        self.fill(&held, value, &opened, ITEM_ACCESS)
    }

    /// A list's room: `capacity()` reads it from the list's header, and `reserve(n)` makes room for
    /// `n` more, the runtime taking the owner over and giving back the list to keep.
    pub(crate) fn list_room(
        &mut self,
        dest: Option<LocalId>,
        name: &str,
        args: &[Operand],
    ) -> Result<(), String> {
        match (name, args) {
            ("list.capacity", [list]) => {
                let (list, _) = self.operand(list)?;
                let (at, room) = (self.temp(), self.temp());
                self.line(&format!("{at} = getelementptr inbounds i8, ptr {list}, i64 {LIST_ROOM}"));
                self.line(&format!("{room} = load i64, ptr {at}{HEADER_ACCESS}"));
                self.assign(dest.ok_or("no result")?, &room)
            }
            ("list.reserve", [Operand::Local(list), count]) => {
                let (count, _) = self.operand(count)?;
                self.declare("declare ptr @fennec_list_reserve(ptr, i64) nounwind");
                let (slot, held, changed) = (self.slot(*list), self.temp(), self.temp());
                self.line(&format!("{held} = load ptr, ptr {slot}"));
                self.line(&format!("{changed} = call ptr @fennec_list_reserve(ptr {held}, i64 {count})"));
                self.line(&format!("store ptr {changed}, ptr {slot}"));
                Ok(())
            }
            _ => Err(format!("it calls `{name}`, which the compiler can't build yet")),
        }
    }
}

/// Whether a type's name is a union's, with ` | ` outside any brackets: `list[int] | str` is one,
/// and `Result[str, TooWeak | NotFound]` isn't.
fn union_at_top(name: &str) -> bool {
    let mut depth = 0_i32;
    for (at, byte) in name.bytes().enumerate() {
        match byte {
            b'[' | b'(' => depth += 1,
            b']' | b')' => depth -= 1,
            b'|' if depth == 0 && at > 0 => return true,
            _ => {}
        }
    }
    false
}
