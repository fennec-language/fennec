//! Printing and f-strings.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use fennec_check::Type;
use fennec_ir::{FormatPart, LocalId, Operand};
use fennec_rt::embed::layout::{TEXT, TEXT_BYTES, TEXT_CHARS, TEXT_ROOM};
use fennec_syntax::{BinOp, Span};

use crate::emit::{Emit, HEADER_ACCESS};
use crate::kinds::Kind;

/// LLVM text that sets `%name` to whether the ASCII `byte` is whitespace: one from a tab to a
/// carriage return, or from the first of the four separators to a space, 28 to 32.
pub(crate) fn space_test(byte: &str, name: &str) -> String {
    format!(
        "  %{name}_off = sub i8 {byte}, 9\n  %{name}_ctl = icmp ult i8 %{name}_off, 5\n  %{name}_past = sub i8 {byte}, 28\n  %{name}_sp = icmp ult i8 %{name}_past, 5\n  %{name} = or i1 %{name}_ctl, %{name}_sp\n"
    )
}

/// How a value of one of several types is written: as itself, as `print` and `str` write it, or
/// as it's shown inside a list or a failure's message, a string member quoted.
#[derive(Clone, Copy)]
enum Shown {
    Plain,
    Quoted,
}

impl Emit<'_, '_, '_> {
    /// The number of a string, read from its symbol, since it depends on the whole program.
    fn string_number(&mut self, text: &str) -> String {
        let name = format!("s_{}", fennec_blake3::hash(text.as_bytes()).to_hex());
        self.declare(&format!("@\"{name}\" = external dso_local global i64"));
        self.module.add_string(&name, text);
        let temp = self.temp();
        self.line(&format!("{temp} = load i64, ptr @\"{name}\", !invariant.load !1"));
        temp
    }

    /// A literal as a string value: its header.
    pub(crate) fn literal_value(&mut self, text: &str) -> String {
        self.literal_header(text)
    }

    /// The address of a literal's block, filled in when the program starts.
    pub(crate) fn literal(&mut self, text: &str) -> String {
        let symbol = self.literal_symbol(text);
        let temp = self.temp();
        self.line(&format!("{temp} = load ptr, ptr {symbol}, !invariant.load !1"));
        temp
    }

    /// The global that holds a literal's block, for code outside a function's own to load.
    pub(crate) fn literal_symbol(&mut self, text: &str) -> String {
        let name = format!("l_{}", fennec_blake3::hash(text.as_bytes()).to_hex());
        self.declare(&format!("@\"{name}\" = external dso_local global ptr"));
        self.module.add_literal(&name, text);
        format!("@\"{name}\"")
    }

    fn print_text(&mut self, text: &str) {
        let number = self.string_number(text);
        self.declare("declare void @fennec_print_str(i64) nounwind");
        self.line(&format!("call void @fennec_print_str(i64 {number})"));
        self.leave_if_failed();
    }

    pub(crate) fn print(&mut self, args: &[Operand]) -> Result<(), String> {
        self.write(args)?;
        self.print_text("\n");
        Ok(())
    }

    /// `stdout.write`: what `print` shows, with no newline.
    pub(crate) fn write(&mut self, args: &[Operand]) -> Result<(), String> {
        // Everything is worked out before anything prints.
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(match arg {
                Operand::Str(text) => (text.clone(), None),
                // A generator shows the type it's of.
                Operand::Local(local) if *self.kind_of(*local)? == Kind::Gen => {
                    (self.handle_text(*local).unwrap_or_default(), None)
                }
                // An optional one, or an optional function, whose kind doesn't say which it holds.
                Operand::Local(local) if let Some(shown) = self.maybe_handle(*local) => {
                    let none = self.handle_missing(arg)?;
                    let (shown, missing, text) = (self.literal(&shown), self.literal("None"), self.temp());
                    self.line(&format!("{text} = select i1 {none}, ptr {missing}, ptr {shown}"));
                    (text, Some(Kind::TextBlock))
                }
                other => {
                    let (value, kind) = self.operand(other)?;
                    (value, Some(kind))
                }
            });
        }
        for (at, (value, kind)) in values.iter().enumerate() {
            if at > 0 {
                self.print_text(" ");
            }
            match kind {
                None => self.print_text(value),
                Some(kind) => self.print_one(value, kind)?,
            }
        }
        Ok(())
    }

    /// Prints one value: an optional as what it holds, or `None`.
    fn print_one(&mut self, value: &str, kind: &Kind) -> Result<(), String> {
        // An `Id` shows its slot.
        if let Kind::Struct(id) = kind
            && self.module.layouts.get(*id).is_some_and(|layout| layout.name == "Id")
        {
            self.print_text("Id(");
            let (key, slot) = (self.temp(), self.temp());
            self.line(&format!("{key} = load i64, ptr {value}"));
            self.line(&format!("{slot} = lshr i64 {key}, 32"));
            self.print_one(&slot, &Kind::Int)?;
            self.print_text(")");
            return Ok(());
        }
        if *kind == Kind::MaybeText {
            let none = self.header_is_none(value);
            let (holds, missing, joined) = (self.label("holds"), self.label("none"), self.label("printed"));
            self.line(&format!("br i1 {none}, label %{missing}, label %{holds}"));
            self.start_block(&holds);
            self.print_one(value, &Kind::Str)?;
            self.line(&format!("br label %{joined}"));
            self.start_block(&missing);
            self.print_text("None");
            self.line(&format!("br label %{joined}"));
            self.start_block(&joined);
            return Ok(());
        }
        if let Kind::Maybe(inner) = kind {
            let none = self.temp();
            self.line(&format!("{none} = icmp eq ptr {value}, null"));
            let (holds, missing, joined) = (self.label("holds"), self.label("none"), self.label("printed"));
            self.line(&format!("br i1 {none}, label %{missing}, label %{holds}"));
            self.start_block(&holds);
            self.print_one(value, inner)?;
            self.line(&format!("br label %{joined}"));
            self.start_block(&missing);
            self.print_text("None");
            self.line(&format!("br label %{joined}"));
            self.start_block(&joined);
            return Ok(());
        }
        if self.is_optional(kind) {
            let (number, fields) = self.case_of(kind, "Some")?;
            let (_, offset, held) = fields.first().cloned().ok_or("an optional with nothing in it")?;
            let held = held.ok_or("an optional of something the compiler can't build yet")?;
            let base = self.fields_at(value, kind);
            let (tag, some) = (self.temp(), self.temp());
            self.line(&format!("{tag} = load i64, ptr {base}"));
            self.line(&format!("{some} = icmp eq i64 {tag}, {number}"));
            let (holds, none, joined) = (self.label("holds"), self.label("none"), self.label("printed"));
            self.line(&format!("br i1 {some}, label %{holds}, label %{none}"));
            self.start_block(&holds);
            let at = self.offset(&base, offset);
            let inner = if held.in_memory() { at } else { self.load_field(&held, &at, "") };
            self.print_one(&inner, &held)?;
            self.line(&format!("br label %{joined}"));
            self.start_block(&none);
            self.print_text("None");
            self.line(&format!("br label %{joined}"));
            self.start_block(&joined);
            return Ok(());
        }
        match kind {
            Kind::Int => {
                self.declare("declare void @fennec_print_int(i64) nounwind");
                self.line(&format!("call void @fennec_print_int(i64 {value})"));
                self.leave_if_failed();
            }
            Kind::Float => {
                self.declare("declare void @fennec_print_float(double) nounwind");
                self.line(&format!("call void @fennec_print_float(double {value})"));
                self.leave_if_failed();
            }
            Kind::U64 => {
                self.declare("declare void @fennec_print_u64(i64) nounwind");
                self.line(&format!("call void @fennec_print_u64(i64 {value})"));
                self.leave_if_failed();
            }
            Kind::F32 => {
                self.declare("declare void @fennec_print_f32(double) nounwind");
                self.line(&format!("call void @fennec_print_f32(double {value})"));
                self.leave_if_failed();
            }
            Kind::Bool => {
                self.declare("declare void @fennec_print_bool(i8) nounwind");
                let wide = self.temp();
                self.line(&format!("{wide} = zext i1 {value} to i8"));
                self.line(&format!("call void @fennec_print_bool(i8 {wide})"));
                self.leave_if_failed();
            }
            Kind::TextBlock => {
                self.declare("declare void @fennec_str_print(ptr) nounwind");
                self.line(&format!("call void @fennec_str_print(ptr {value})"));
                self.leave_if_failed();
            }
            Kind::Str => {
                self.declare("declare void @fennec_str_print(ptr) nounwind");
                self.on_blocks([value], |emit, [block]| {
                    emit.line(&format!("call void @fennec_str_print(ptr {block})"));
                });
                self.leave_if_failed();
            }
            _ if self.is_one_of_several(kind) || self.is_union(kind) => {
                let text = self.plain_text(value, kind)?;
                self.declare("declare void @fennec_str_print(ptr) nounwind");
                self.line(&format!("call void @fennec_str_print(ptr {text})"));
                self.release_quietly(&text);
                self.leave_if_failed();
            }
            // A capability is a block the runtime shows as its type, as `<Stdout>`.
            Kind::List(_) | Kind::Boxed(_) | Kind::Bytes | Kind::Dict(..) | Kind::Cap => {
                self.declare("declare void @fennec_print_block(ptr) nounwind");
                self.line(&format!("call void @fennec_print_block(ptr {value})"));
                self.leave_if_failed();
            }
            // A plain struct or enum, in place: its text, as an f-string writes it.
            Kind::Struct(_) | Kind::Enum(_) => {
                let text = self.plain_text(value, kind)?;
                self.declare("declare void @fennec_str_print(ptr) nounwind");
                self.line(&format!("call void @fennec_str_print(ptr {text})"));
                self.release_quietly(&text);
                self.leave_if_failed();
            }
            // A name narrowed to `None`, like `x` after `x = None`, holds nothing but prints so.
            Kind::Unit => self.print_text("None"),
            Kind::Closure(..) => self.print_text("<function>"),
            other => {
                return Err(format!("it prints a {other}, which the compiler can't build yet"));
            }
        }
        Ok(())
    }

    /// A new string with a plain value's text, as it prints: `True`, `(1, 2)`,
    /// `Point(x=1, y=2)` or `Kind.Stay`. `value` is a bool, or a plain struct's or enum's address.
    fn plain_text(&mut self, value: &str, kind: &Kind) -> Result<String, String> {
        if self.is_one_of_several(kind) || self.is_union(kind) {
            return self.one_of_several_text(value, kind, Shown::Plain);
        }
        self.declare("declare ptr @fennec_str_concat(ptr, ptr) nounwind");
        self.declare("declare ptr @fennec_int_text(i64) nounwind");
        self.declare("declare ptr @fennec_float_text(double) nounwind");
        match kind {
            Kind::Bool => {
                let (yes, no, text) = (self.literal("True"), self.literal("False"), self.temp());
                self.line(&format!("{text} = select i1 {value}, ptr {yes}, ptr {no}"));
                self.retain(&text);
                Ok(text)
            }
            Kind::Int => {
                let text = self.temp();
                self.line(&format!("{text} = call ptr @fennec_int_text(i64 {value})"));
                Ok(text)
            }
            Kind::Float => {
                let text = self.temp();
                self.line(&format!("{text} = call ptr @fennec_float_text(double {value})"));
                Ok(text)
            }
            Kind::U64 | Kind::F32 => Ok(self.sized_text(value, kind)),
            // Holding strings or lists, or an enum's fields, it's written by the runtime, from a
            // block made of it. So is an array, which is written as a list, and a value that
            // writes its own text or holds one that does, which the runtime writes through it.
            Kind::Struct(id) | Kind::Enum(id)
                if self.holds_inline(kind)
                    || self.array_shape(kind).is_some()
                    || self.holds_own_text(kind)
                    || self.module.layouts.get(*id).is_some_and(|layout| {
                        layout.cases.iter().flatten().any(|case| !case.fields.is_empty())
                    }) =>
            {
                let block = self.new_block(*id)?;
                let fields = self.offset(&block, crate::lists::FIELDS_OFFSET);
                self.store_field(kind, value, &fields, "");
                self.retain_inline(kind, &fields);
                let boxed = Kind::Boxed(*id);
                Ok(self.text_of_block(&block, kind, |emit| emit.release_block(&block, &boxed)))
            }
            // An `Id` shows its slot and never its tag, which differs from run to run.
            Kind::Struct(id) if self.module.layouts.get(*id).is_some_and(|layout| layout.name == "Id") => {
                let (key, slot) = (self.temp(), self.temp());
                self.line(&format!("{key} = load i64, ptr {value}"));
                self.line(&format!("{slot} = lshr i64 {key}, 32"));
                let number = self.temp();
                self.line(&format!("{number} = call ptr @fennec_int_text(i64 {slot})"));
                let opening = self.literal("Id(");
                self.retain(&opening);
                let text = self.joined(&opening, &number, true);
                let closing = self.literal(")");
                Ok(self.joined(&text, &closing, false))
            }
            Kind::Struct(id) => {
                let layouts = self.module.layouts;
                let layout = layouts.get(*id).ok_or("no such layout")?;
                let tuple = layout.tuple;
                let mut text = self.literal(if tuple { "(" } else { "" });
                self.retain(&text);
                if !tuple {
                    let shown = fennec_syntax::rename::printed_type_name(&layout.name);
                    let name = self.literal(&format!("{shown}("));
                    text = self.joined(&text, &name, false);
                }
                // An error's notes aren't shown with its fields, nor are `_` ones.
                let shown = layout.fields.iter().filter(|field| {
                    if tuple {
                        !fennec_rt::packed::hidden(&field.name)
                    } else {
                        fennec_rt::packed::shown(&field.name)
                    }
                });
                for (at, field) in shown.enumerate() {
                    let field_kind = Kind::from_ty(self.module.layouts, field.ty)
                        .ok_or("a field the compiler can't build yet")?;
                    let label = match (at, tuple) {
                        (0, true) => String::new(),
                        (_, true) => ", ".to_owned(),
                        (0, false) => format!("{}=", field.name),
                        (_, false) => format!(", {}=", field.name),
                    };
                    if !label.is_empty() {
                        let label = self.literal(&label);
                        text = self.joined(&text, &label, false);
                    }
                    let place = self.offset(value, field.offset);
                    let held =
                        if field_kind.in_memory() { place } else { self.load_field(&field_kind, &place, "") };
                    let piece = self.plain_text(&held, &field_kind)?;
                    text = self.joined(&text, &piece, true);
                }
                let end = self.literal(if tuple && layout.fields.len() == 1 { ",)" } else { ")" });
                Ok(self.joined(&text, &end, false))
            }
            Kind::Enum(id) => {
                let layouts = self.module.layouts;
                let layout = layouts.get(*id).ok_or("no such layout")?;
                let cases = layout.cases.as_ref().ok_or("an enum with no cases")?;
                let shown = fennec_syntax::rename::printed_type_name(&layout.name);
                let tag = self.temp();
                self.line(&format!("{tag} = load i64, ptr {value}"));
                let first = cases.first().map_or("", |case| case.name.as_str());
                let mut text = self.literal(&format!("{shown}.{first}"));
                for (number, case) in cases.iter().enumerate().skip(1) {
                    let (this, same, picked) =
                        (self.literal(&format!("{shown}.{}", case.name)), self.temp(), self.temp());
                    self.line(&format!("{same} = icmp eq i64 {tag}, {number}"));
                    self.line(&format!("{picked} = select i1 {same}, ptr {this}, ptr {text}"));
                    text = picked;
                }
                self.retain(&text);
                Ok(text)
            }
            Kind::Cap => Ok(self.text_of_block(value, kind, |_| {})),
            Kind::Closure(..) => Ok(self.function_text()),
            other => Err(format!("it formats a {other} inside a struct, which the compiler can't build yet")),
        }
    }

    /// Fails an `assert ... fails`, with what really happened as its help. A block made for that
    /// text is let go of once the runtime has its words: a failed `assert` ends only its task in a
    /// program that launches others, which go on, and under a lock the block is in the lock's table.
    pub(crate) fn assert_said(&mut self, happened: &Operand, span: Span) -> Result<(), String> {
        let (value, kind) = self.operand(happened)?;
        let made = kind == Kind::Str;
        let happened = if made { self.owned_text_block(&value) } else { value };
        self.declare("declare void @fennec_assert_said(ptr, i64, i64) #1");
        let (from, to) = self.place_in_source(span);
        self.line(&format!("call void @fennec_assert_said(ptr {happened}, i64 {from}, i64 {to})"));
        if made {
            self.release_quietly(&happened);
        }
        self.leave_if_failed();
        Ok(())
    }

    /// A failed comparison in an `assert`, saying what each side was. The texts made for the sides
    /// are let go of once the runtime has their words: they were kept, as the program was taken
    /// to be ending, which left two blocks behind for each `assert` that failed in a launched
    /// task, in a lock's table if it held one (#2867). A side with no text leaves the failure to
    /// say only that it failed. A right side that's a type, as in `value is int`, is its name (`named`).
    pub(crate) fn assert_sides(
        &mut self,
        left: &Operand,
        (right, named): (&Operand, bool),
        span: Span,
    ) -> Result<(), String> {
        let left = self.side_text(left)?;
        let held = self.held_pieces.len();
        self.held_pieces
            .extend(left.iter().filter(|(_, made)| *made).map(|(text, _)| Owned::Block(text.clone())));
        let right = match right {
            Operand::Str(name) if named => Some((self.literal(name), false)),
            _ => self.side_text(right)?,
        };
        self.held_pieces.truncate(held);
        let (Some((left_text, _)), Some((right_text, _))) = (&left, &right) else {
            for (text, made) in left.iter().chain(&right) {
                if *made {
                    self.release_quietly(text);
                }
            }
            return Ok(());
        };
        self.declare("declare void @fennec_assert_sides(ptr, ptr, i64, i64) #1");
        let (from, to) = self.place_in_source(span);
        self.line(&format!(
            "call void @fennec_assert_sides(ptr {left_text}, ptr {right_text}, i64 {from}, i64 {to})"
        ));
        for (text, made) in left.iter().chain(&right) {
            if *made {
                self.release_quietly(text);
            }
        }
        self.leave_if_failed();
        Ok(())
    }

    /// Ends the program, saying what `main` failed with: as `shown` has it, its words and then
    /// itself, when it's given, or else as the failure shows. What the IR ends this block with is
    /// never reached, so it goes in a block of its own.
    pub(crate) fn main_failed(
        &mut self,
        error: &Operand,
        shown: Option<&Operand>,
        span: Span,
    ) -> Result<(), String> {
        let start = self.literal("`main` failed: ");
        // What the error shows as, its `message()`, which is the program's: let go of after the stop
        // by taking it out of its local, which leaves the local empty for whichever way out of
        // `main` lets go of its locals (#2577, #2752), and a block made for an inline header with it.
        let (mut shown_local, mut made_block) = (None, None);
        let text = if let Some(shown) = shown {
            if let Operand::Local(local) = shown {
                shown_local = Some(*local);
            }
            let (shown, kind) = self.operand(shown)?;
            if kind == Kind::Str {
                let (block, owned) = self.text_block(&shown);
                let text = self.joined(&start, &block, false);
                made_block = Some((block, owned));
                text
            } else {
                self.joined(&start, &shown, false)
            }
        } else {
            let (value, kind) = self.operand(error)?;
            let shown = self.shown_text(&value, &kind)?;
            self.joined(&start, &shown, true)
        };
        // Its notes go under it, a line each, and its call chain: where it was raised, and each
        // `?` it passed up through.
        let word = self.notes_word(error)?;
        let text = match &word {
            Some(word) => {
                self.declare("declare ptr @fennec_notes_shown(i64) nounwind");
                let notes = self.temp();
                self.line(&format!("{notes} = call ptr @fennec_notes_shown(i64 {word})"));
                self.joined(&text, &notes, true)
            }
            None => text,
        };
        // The message is made for this stop and let go of once the runtime has taken its text, as
        // `failed_with`'s is: kept, the heap audit found it as the program ended, counted once and
        // held by nothing.
        let traced = word.map(|word| format!("call void @fennec_notes_traced(i64 {word})"));
        if traced.is_some() {
            self.declare("declare void @fennec_notes_traced(i64) nounwind");
        }
        let mut dropped = Ok(());
        self.stop_letting_go(&text, span, |emit| {
            if let Some(traced) = &traced {
                emit.line(traced);
            }
            emit.release_quietly(&text);
            if let Some((block, owned)) = &made_block {
                emit.let_go_text_block(block, owned);
            }
            if let Some(local) = shown_local {
                dropped = emit.drop_local(local);
            }
        });
        dropped?;
        let after = self.label("stopped");
        self.start_block(&after);
        Ok(())
    }

    /// Ends the program or a server's task, saying `start` and what it failed with. What the IR ends
    /// this block with is never reached, so it goes in a block of its own.
    pub(crate) fn failed_with(&mut self, start: &str, error: &Operand, span: Span) -> Result<(), String> {
        let (value, kind) = self.operand(error)?;
        let shown = self.shown_text(&value, &kind)?;
        let start = self.literal(start);
        let text = self.joined(&start, &shown, true);
        self.stop_owned(&text, span);
        let after = self.label("stopped");
        self.start_block(&after);
        Ok(())
    }

    /// A new string with the text of the error it is, with no sign of the others it might be.
    fn one_of_several_text(&mut self, value: &str, kind: &Kind, how: Shown) -> Result<String, String> {
        let (Kind::Enum(id) | Kind::Boxed(id)) = kind else { return Err("not one of several".to_owned()) };
        let layouts = self.module.layouts;
        let cases =
            layouts.get(*id).and_then(|layout| layout.cases.as_ref()).ok_or("an enum with no cases")?;
        let base = if matches!(kind, Kind::Boxed(_)) {
            self.offset(value, crate::lists::FIELDS_OFFSET)
        } else {
            value.to_owned()
        };
        let tag = self.temp();
        self.line(&format!("{tag} = load i64, ptr {base}"));
        let empty = self.literal("");
        let shown = self.temp_slot(&empty);
        let joined = self.label("error_shown");
        for (number, case) in cases.iter().enumerate() {
            let field = case.fields.first().ok_or("a case of an error holds nothing")?;
            let held = Kind::from_ty(layouts, field.ty).ok_or("a field the compiler can't build yet")?;
            let (same, this, next) = (self.temp(), self.label("error_is"), self.label("error_not"));
            self.line(&format!("{same} = icmp eq i64 {tag}, {number}"));
            self.line(&format!("br i1 {same}, label %{this}, label %{next}"));
            self.start_block(&this);
            let place = self.offset(&base, field.offset);
            let inside = if held.in_memory() { place } else { self.load_field(&held, &place, "") };
            // Printed as itself, a string member is its text, unquoted; anything else is written
            // as it's shown.
            let text = match (how, &held) {
                // A function is held as a generator is.
                (_, Kind::Gen) if !case.name.starts_with("Iterator[") => self.function_text(),
                // A generator member shows the type it's of, which names its case.
                (_, Kind::Gen) => {
                    let shown = fennec_syntax::rename::printed_type(&case.name);
                    let text = self.literal(&format!("<{shown}>"));
                    self.retain(&text);
                    text
                }
                (Shown::Plain, Kind::Str) => self.owned_text_block(&inside),
                _ => self.shown_text(&inside, &held)?,
            };
            self.line(&format!("store ptr {text}, ptr {shown}"));
            self.line(&format!("br label %{joined}"));
            self.start_block(&next);
        }
        self.line(&format!("br label %{joined}"));
        self.start_block(&joined);
        let text = self.temp();
        self.line(&format!("{text} = load ptr, ptr {shown}"));
        Ok(text)
    }

    /// A string with a side of a comparison, if it has text, and whether it was made for this,
    /// with an owner to let go of, rather than a literal.
    fn side_text(&mut self, side: &Operand) -> Result<Option<(String, bool)>, String> {
        if *side == Operand::None {
            return Ok(Some((self.literal("None"), false)));
        }
        let (value, kind) = self.operand(side)?;
        if !self.has_shown_text(&kind) {
            return Ok(None);
        }
        self.shown_text(&value, &kind).map(|text| Some((text, true)))
    }

    fn has_shown_text(&self, kind: &Kind) -> bool {
        match kind {
            Kind::Maybe(inner) => self.has_shown_text(inner),
            _ if self.is_optional(kind) => self.case_of(kind, "Some").is_ok_and(|(_, fields)| {
                fields
                    .first()
                    .is_some_and(|(_, _, held)| held.as_ref().is_some_and(|held| self.has_shown_text(held)))
            }),
            Kind::Int
            | Kind::Float
            | Kind::U64
            | Kind::F32
            | Kind::Bool
            | Kind::Str
            | Kind::TextBlock
            | Kind::MaybeText
            | Kind::Struct(_)
            | Kind::Enum(_)
            | Kind::List(_)
            | Kind::Boxed(_)
            | Kind::Bytes
            | Kind::Dict(..) => true,
            _ => false,
        }
    }

    /// A new string with a value's text as it's shown, with a string in quotes.
    fn shown_text(&mut self, value: &str, kind: &Kind) -> Result<String, String> {
        if self.is_one_of_several(kind) || self.is_union(kind) {
            return self.one_of_several_text(value, kind, Shown::Quoted);
        }
        let none = self.literal("None");
        if let Kind::Maybe(inner) = kind {
            let (missing, shown) = (self.temp(), self.temp_slot(&none));
            self.line(&format!("{missing} = icmp eq ptr {value}, null"));
            let (holds, joined) = (self.label("holds"), self.label("shown"));
            self.line(&format!("br i1 {missing}, label %{joined}, label %{holds}"));
            self.start_block(&holds);
            let text = self.shown_text(value, inner)?;
            self.line(&format!("store ptr {text}, ptr {shown}"));
            self.line(&format!("br label %{joined}"));
            self.start_block(&joined);
            let text = self.temp();
            self.line(&format!("{text} = load ptr, ptr {shown}"));
            return Ok(text);
        }
        if *kind == Kind::MaybeText {
            let (missing, shown) = (self.header_is_none(value), self.temp_slot(&none));
            let (holds, joined) = (self.label("holds"), self.label("shown"));
            self.line(&format!("br i1 {missing}, label %{joined}, label %{holds}"));
            self.start_block(&holds);
            let text = self.shown_text(value, &Kind::Str)?;
            self.line(&format!("store ptr {text}, ptr {shown}"));
            self.line(&format!("br label %{joined}"));
            self.start_block(&joined);
            let text = self.temp();
            self.line(&format!("{text} = load ptr, ptr {shown}"));
            return Ok(text);
        }
        if self.is_optional(kind) {
            let (number, fields) = self.case_of(kind, "Some")?;
            let (_, offset, held) = fields.first().cloned().ok_or("an optional with nothing in it")?;
            let held = held.ok_or("an optional of something the compiler can't build yet")?;
            let base = self.fields_at(value, kind);
            let (tag, some, shown) = (self.temp(), self.temp(), self.temp_slot(&none));
            self.line(&format!("{tag} = load i64, ptr {base}"));
            self.line(&format!("{some} = icmp eq i64 {tag}, {number}"));
            let (holds, joined) = (self.label("holds"), self.label("shown"));
            self.line(&format!("br i1 {some}, label %{holds}, label %{joined}"));
            self.start_block(&holds);
            let at = self.offset(&base, offset);
            let inner = if held.in_memory() { at } else { self.load_field(&held, &at, "") };
            let text = self.shown_text(&inner, &held)?;
            self.line(&format!("store ptr {text}, ptr {shown}"));
            self.line(&format!("br label %{joined}"));
            self.start_block(&joined);
            let text = self.temp();
            self.line(&format!("{text} = load ptr, ptr {shown}"));
            return Ok(text);
        }
        match kind {
            Kind::Str | Kind::TextBlock => {
                self.declare("declare ptr @fennec_str_repr(ptr) nounwind");
                let text = self.temp();
                if *kind == Kind::Str {
                    // The header's block, lent, or one made for an inline header and let go of
                    // after: the call only reads it.
                    let (block, owned) = self.text_block(value);
                    self.line(&format!("{text} = call ptr @fennec_str_repr(ptr {block})"));
                    self.let_go_text_block(&block, &owned);
                } else {
                    self.line(&format!("{text} = call ptr @fennec_str_repr(ptr {value})"));
                }
                Ok(text)
            }
            Kind::List(_) | Kind::Boxed(_) | Kind::Bytes | Kind::Dict(..) | Kind::Cap => {
                Ok(self.text_of_block(value, kind, |_| {}))
            }
            _ => self.plain_text(value, kind),
        }
    }

    /// Two strings joined into a new one, letting go of the first and, if it's owned, the second.
    pub(crate) fn joined(&mut self, first: &str, second: &str, second_owned: bool) -> String {
        self.declare("declare ptr @fennec_str_concat(ptr, ptr) nounwind");
        let text = self.temp();
        self.line(&format!("{text} = call ptr @fennec_str_concat(ptr {first}, ptr {second})"));
        self.release_quietly(first);
        if second_owned {
            self.release_quietly(second);
        }
        text
    }

    /// Whether a struct or an enum written in place writes its own text with a `def str`, or has a
    /// field that does, however deep. Written field by field here, it would show that field's
    /// fields, as a `Duration` showing `Duration(nanos=300000000)` for `300ms`.
    fn holds_own_text(&self, kind: &Kind) -> bool {
        let own = self.module.reads.own_texts();
        !own.is_empty() && self.own_text_within(kind, own, &mut Vec::new())
    }

    fn own_text_within(&self, kind: &Kind, own: &BTreeSet<u32>, seen: &mut Vec<u32>) -> bool {
        let (Kind::Struct(id) | Kind::Enum(id)) = kind else { return false };
        if own.contains(id) {
            return true;
        }
        if seen.contains(id) {
            return false;
        }
        seen.push(*id);
        let layouts = self.module.layouts;
        let Some(layout) = layouts.get(*id) else { return false };
        let cases = layout.cases.iter().flatten().flat_map(|case| &case.fields);
        layout.fields.iter().chain(cases).any(|field| {
            Kind::from_ty(layouts, field.ty).is_some_and(|held| self.own_text_within(&held, own, seen))
        })
    }

    /// Whether writing a value runs a type's own `def str`, its own or that of anything it holds
    /// in a block, however deep.
    fn runs_own_text(&self, kind: &Kind) -> bool {
        let own = self.module.reads.own_texts();
        let (mut seen, mut waiting) = (BTreeSet::new(), vec![kind.clone()]);
        while !own.is_empty()
            && let Some(kind) = waiting.pop()
        {
            match kind {
                Kind::List(item) => waiting.extend(self.item_kind(item).ok()),
                Kind::Dict(key, value) => {
                    waiting.extend([key, value].into_iter().filter_map(|word| self.word_kind(word)));
                }
                Kind::Maybe(held) => waiting.push(*held),
                Kind::Struct(id) | Kind::Enum(id) | Kind::Boxed(id) if own.contains(&id) => return true,
                Kind::Struct(id) | Kind::Enum(id) | Kind::Boxed(id) if seen.insert(id) => {
                    let layouts = self.module.layouts;
                    let Some(layout) = layouts.get(id) else { continue };
                    let cases = layout.cases.iter().flatten().flat_map(|case| &case.fields);
                    let fields = layout.fields.iter().chain(cases);
                    waiting.extend(fields.filter_map(|field| Kind::from_ty(layouts, field.ty)));
                }
                _ => {}
            }
        }
        false
    }

    /// A new string with the text of a list, a dict or a block of a struct, which the runtime
    /// writes from the block. `let_go` lets go of what was made for that. A `def str` it runs can
    /// fail, and then this leaves.
    pub(crate) fn text_of_block(
        &mut self,
        value: &str,
        kind: &Kind,
        let_go: impl FnOnce(&mut Self),
    ) -> String {
        let own = self.runs_own_text(kind);
        let symbol = if own { "fennec_block_own_text" } else { "fennec_block_text" };
        self.declare(&format!("declare ptr @{symbol}(ptr) nounwind"));
        let text = self.temp();
        self.line(&format!("{text} = call ptr @{symbol}(ptr {value})"));
        let_go(self);
        if own {
            self.leave_if_failed();
        }
        text
    }

    /// A new string holding a value with no spec, as `print` writes it.
    fn plain_piece(&mut self, value: &str, kind: &Kind) -> Result<String, String> {
        // An optional held as an enum, as a `(Circle | str)?`, is what it holds, written as `print`
        // writes it, a string with no quotes, or `None`. The runtime's text of its block put a
        // string in quotes, as inside a list (#2833).
        if self.is_optional(kind) {
            let (number, fields) = self.case_of(kind, "Some")?;
            let (_, offset, held) = fields.first().cloned().ok_or("an optional with nothing in it")?;
            let held = held.ok_or("an optional of something the compiler can't build yet")?;
            let base = self.fields_at(value, kind);
            let (tag, none) = (self.temp(), self.temp());
            self.line(&format!("{tag} = load i64, ptr {base}"));
            self.line(&format!("{none} = icmp ne i64 {tag}, {number}"));
            return self.piece_or_none(&none, |emit| {
                let at = emit.offset(&base, offset);
                let inner = if held.in_memory() { at } else { emit.load_field(&held, &at, "") };
                emit.plain_piece(&inner, &held)
            });
        }
        let temp = self.temp();
        match kind {
            Kind::Int => {
                self.declare("declare ptr @fennec_int_text(i64) nounwind");
                self.line(&format!("{temp} = call ptr @fennec_int_text(i64 {value})"));
            }
            Kind::Float => {
                self.declare("declare ptr @fennec_float_text(double) nounwind");
                self.line(&format!("{temp} = call ptr @fennec_float_text(double {value})"));
            }
            Kind::U64 | Kind::F32 => return Ok(self.sized_text(value, kind)),
            Kind::Str => return Ok(self.owned_text_block(value)),
            Kind::Bool | Kind::Struct(_) | Kind::Enum(_) => return self.plain_text(value, kind),
            // A union of plain types is its value's text, written as `print` writes it.
            Kind::Boxed(_) if self.is_union(kind) => return self.plain_text(value, kind),
            Kind::List(_) | Kind::Boxed(_) | Kind::Bytes | Kind::Dict(..) | Kind::Cap => {
                return Ok(self.text_of_block(value, kind, |_| {}));
            }
            // A name narrowed to `None` is written so.
            Kind::Unit => {
                let none = self.literal("None");
                self.retain(&none);
                return Ok(none);
            }
            // An optional: `None` written so, and anything else as what it holds is written. Each
            // checked and stopped the build: "it formats a MaybeText" (#2824).
            Kind::MaybeText | Kind::Maybe(_) => {
                let (none, held) = match kind {
                    Kind::Maybe(held) => {
                        let none = self.temp();
                        self.line(&format!("{none} = icmp eq ptr {value}, null"));
                        (none, (**held).clone())
                    }
                    _ => (self.header_is_none(value), Kind::Str),
                };
                return self.piece_or_none(&none, |emit| emit.plain_piece(value, &held));
            }
            // Through a generic function's `T` alone: shown by its own type, it's refused.
            Kind::Closure(..) => return Ok(self.function_text()),
            other => return Err(format!("it formats a {other}, which the compiler can't build yet")),
        }
        Ok(temp)
    }

    /// What a local that holds a generator or a function shows, whether or not it may hold none.
    fn handle_text(&self, local: LocalId) -> Option<String> {
        let mut ty = &self.function.locals.get(local.0)?.ty;
        while let Type::Optional(held) = ty {
            ty = held;
        }
        match ty {
            Type::Iterator(..) => Some(format!("<{}>", fennec_syntax::rename::printed_type(&ty.to_string()))),
            Type::Arrow(..) => Some("<function>".to_owned()),
            _ => None,
        }
    }

    /// `handle_text` for a local that may hold no generator or function.
    fn maybe_handle(&self, local: LocalId) -> Option<String> {
        let maybe = matches!(self.function.locals.get(local.0)?.ty, Type::Optional(_));
        if maybe { self.handle_text(local) } else { None }
    }

    /// Whether what `maybe_handle` takes is `None`.
    fn handle_missing(&mut self, value: &Operand) -> Result<String, String> {
        let (value, kind) = self.operand(value)?;
        let none = self.temp();
        if self.is_optional(&kind) {
            let (some, _) = self.case_of(&kind, "Some")?;
            let (base, tag) = (self.fields_at(&value, &kind), self.temp());
            self.line(&format!("{tag} = load i64, ptr {base}"));
            self.line(&format!("{none} = icmp ne i64 {tag}, {some}"));
        } else {
            self.line(&format!("{none} = icmp eq ptr {value}, null"));
        }
        Ok(none)
    }

    /// What a function shows, as the runtime writes one inside a value.
    fn function_text(&mut self) -> String {
        let text = self.literal("<function>");
        self.retain(&text);
        text
    }

    /// A new string holding `None` when `none` is true, and otherwise what `held` writes, in the
    /// block it's written in.
    fn piece_or_none(
        &mut self,
        none: &str,
        held: impl FnOnce(&mut Self) -> Result<String, String>,
    ) -> Result<String, String> {
        let slot = self.temp_slot("null");
        let (missing, holds, joined) =
            (self.label("shown_none"), self.label("shown"), self.label("shown_done"));
        self.line(&format!("br i1 {none}, label %{missing}, label %{holds}"));
        self.start_block(&missing);
        let literal = self.literal("None");
        self.retain(&literal);
        self.line(&format!("store ptr {literal}, ptr {slot}"));
        self.line(&format!("br label %{joined}"));
        self.start_block(&holds);
        let text = held(self)?;
        self.line(&format!("store ptr {text}, ptr {slot}"));
        self.line(&format!("br label %{joined}"));
        self.start_block(&joined);
        let shown = self.temp();
        self.line(&format!("{shown} = load ptr, ptr {slot}"));
        Ok(shown)
    }

    /// A new string holding a value, by a spec if it has one.
    fn piece(&mut self, value: &Operand, spec: Option<&str>, span: Span) -> Result<String, String> {
        // A generator shows the type it's of, as `print` writes it, whatever its width.
        if let Operand::Local(local) = value
            && let maybe = self.maybe_handle(*local).is_some()
            && (maybe || *self.kind_of(*local)? == Kind::Gen)
        {
            let shown = self.handle_text(*local).unwrap_or_default();
            let text = self.literal(&shown);
            if maybe {
                let none = self.handle_missing(value)?;
                return self.piece_or_none(&none, |emit| {
                    emit.retain(&text);
                    Ok(text)
                });
            }
            self.retain(&text);
            return Ok(text);
        }
        let (value, kind) = self.operand(value)?;
        let temp = self.temp();
        let Some(spec) = spec else {
            return self.plain_piece(&value, &kind);
        };
        let spec = self.literal(spec);
        let (from, to) = self.place_in_source(span);
        match kind {
            Kind::U64 | Kind::F32 => {
                let (call, ty) = if kind == Kind::U64 { ("u64", "i64") } else { ("f32", "double") };
                self.declare(&format!("declare ptr @fennec_{call}_spec_text({ty}, ptr, i64, i64) nounwind"));
                self.line(&format!(
                    "{temp} = call ptr @fennec_{call}_spec_text({ty} {value}, ptr {spec}, i64 {from}, i64 {to})"
                ));
                // A spec it doesn't take yet fails it.
                self.leave_if_failed();
            }
            // Anything but a number takes a width alone, around what it shows as.
            _ => {
                let shown = self.plain_piece(&value, &kind)?;
                self.declare("declare ptr @fennec_str_spec_text(ptr, ptr) nounwind");
                self.line(&format!("{temp} = call ptr @fennec_str_spec_text(ptr {shown}, ptr {spec})"));
                self.release_quietly(&shown);
                return Ok(temp);
            }
        }
        self.leave_if_failed();
        Ok(temp)
    }

    /// An f-string, made in one go: each piece is read where it is,
    /// with no block made for it, the lengths are added up, and the text is written once, inline
    /// when it fits. A literal is constant bytes, a string its header's, and an int or a float
    /// a header of its own; only other values are written out as a string first.
    pub(crate) fn format(&mut self, dest: LocalId, parts: &[FormatPart], span: Span) -> Result<(), String> {
        // A string on its own is that string, with another owner.
        if let [FormatPart::Value { value, spec: None }] = parts
            && matches!(self.operand(value)?.1, Kind::Str)
        {
            let (text, _) = self.operand(value)?;
            self.retain_text(&text);
            return self.assign(dest, &text);
        }
        let pieces = self.format_pieces(parts, span)?;
        let value = self.built_from(&pieces);
        self.let_go_of_pieces(&pieces);
        self.assign(dest, &value)
    }

    /// An f-string's pieces, each read where it is, an empty literal left out. Making one can fail,
    /// which lets go of those before it.
    fn format_pieces(&mut self, parts: &[FormatPart], span: Span) -> Result<Vec<Piece>, String> {
        let mut pieces = Vec::with_capacity(parts.len());
        let held = self.held_pieces.len();
        for part in parts {
            match part {
                FormatPart::Text(text) if text.is_empty() => {}
                FormatPart::Text(text) => pieces.push(self.literal_piece(text)),
                FormatPart::Value { value, spec } => {
                    let piece = self.value_piece(value, spec.as_deref(), span)?;
                    self.held_pieces.extend(piece.owned.clone());
                    pieces.push(piece);
                }
            }
        }
        self.held_pieces.truncate(held);
        Ok(pieces)
    }

    /// Lets go of what was made for an f-string's pieces to be read from, once they're written.
    fn let_go_of_pieces(&mut self, pieces: &[Piece]) {
        for owned in pieces.iter().filter_map(|piece| piece.owned.as_ref()) {
            self.let_go_of_piece(owned);
        }
    }

    pub(crate) fn let_go_of_piece(&mut self, owned: &Owned) {
        match owned {
            Owned::Header(header) => self.release_text(header),
            Owned::Block(block) => self.release_quietly(block),
        }
    }

    /// `text += f"..."`, where the f-string is for nothing else: its pieces are read where they
    /// are and written on the end of the text's block, with no text made for the f-string. In
    /// place when the block is alone and has room for them all, and otherwise in a new block with
    /// room for twice as much, as the runtime grows a text, the old block's owner let go of as
    /// `+=` takes it over. A text held inline is built again with the pieces after it, with room to
    /// grow if they no longer fit in a header. `made`
    /// is the f-string's local, left empty, so letting go of it after the `+=` lets go of nothing.
    pub(crate) fn format_appended(
        &mut self,
        (dest, made): (LocalId, LocalId),
        parts: &[FormatPart],
        span: Span,
    ) -> Result<(), String> {
        let header = crate::headers::HEADER;
        let pieces = self.format_pieces(parts, span)?;
        let (text, _) = self.operand(&Operand::Local(dest))?;
        let (mut bytes, mut chars) = ("0".to_owned(), "0".to_owned());
        for piece in &pieces {
            let (more_bytes, more_chars) = (self.temp(), self.temp());
            self.line(&format!("{more_bytes} = add nuw nsw i64 {bytes}, {}", piece.size));
            self.line(&format!("{more_chars} = add nuw nsw i64 {chars}, {}", piece.chars));
            (bytes, chars) = (more_bytes, more_chars);
        }
        let in_block = self.header_in_block(&text);
        let (blocked, inline, done) =
            (self.label("format_onto"), self.label("format_joined"), self.label("format_appended"));
        self.line(&format!("br i1 {in_block}, label %{blocked}, label %{inline}"));
        self.start_block(&blocked);
        let (first, block) = (self.header_word(&text, 0), self.temp());
        self.line(&format!("{block} = inttoptr i64 {first} to ptr"));
        let at = |emit: &mut Self, base: &str, offset: i32| emit.offset(base, offset.unsigned_abs());
        let (length_at, chars_at, room_at) =
            (at(self, &block, TEXT_BYTES), at(self, &block, TEXT_CHARS), at(self, &block, TEXT_ROOM));
        let (length, old_chars, room, total, fits) =
            (self.temp(), self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{length} = load i64, ptr {length_at}"));
        self.line(&format!("{old_chars} = load i64, ptr {chars_at}"));
        self.text_room(&room, &room_at);
        self.line(&format!("{total} = add nuw i64 {length}, {bytes}"));
        self.line(&format!("{fits} = icmp ule i64 {total}, {room}"));
        let (alone, quick) = (self.alone(&block), self.temp());
        self.line(&format!("{quick} = and i1 {alone}, {fits}"));
        let (in_place, grow, written) =
            (self.label("format_in_place"), self.label("format_grow"), self.label("format_written"));
        self.line(&format!("br i1 {quick}, label %{in_place}, label %{grow}, !prof !8"));
        self.start_block(&in_place);
        let (start, to) = (self.offset(&block, crate::emit::TEXT_START), self.temp());
        self.line(&format!("{to} = getelementptr inbounds i8, ptr {start}, i64 {length}"));
        self.write_pieces(&to, &pieces, false);
        let in_place_end = self.current.clone();
        self.line(&format!("br label %{written}"));
        self.start_block(&grow);
        self.declare("declare ptr @fennec_str_with_room(i64) nounwind");
        self.declare("declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)");
        let (wider, grown) = (self.temp(), self.temp());
        self.line(&format!("{wider} = shl nuw i64 {total}, 1"));
        self.line(&format!("{grown} = call ptr @fennec_str_with_room(i64 {wider})"));
        let (grown_start, old_start) =
            (self.offset(&grown, crate::emit::TEXT_START), self.offset(&block, crate::emit::TEXT_START));
        self.line(&format!(
            "call void @llvm.memcpy.p0.p0.i64(ptr {grown_start}, ptr {old_start}, i64 {length}, i1 false)"
        ));
        let grown_to = self.temp();
        self.line(&format!("{grown_to} = getelementptr inbounds i8, ptr {grown_start}, i64 {length}"));
        // Written before the old block goes, as a piece may be read from it.
        self.write_pieces(&grown_to, &pieces, false);
        self.release_quietly(&block);
        let grow_end = self.current.clone();
        self.line(&format!("br label %{written}"));
        self.start_block(&written);
        let out = self.temp();
        self.line(&format!("{out} = phi ptr [ {block}, %{in_place_end} ], [ {grown}, %{grow_end} ]"));
        let (out_length_at, out_chars_at) = (at(self, &out, TEXT_BYTES), at(self, &out, TEXT_CHARS));
        let (all_chars, address) = (self.temp(), self.temp());
        self.line(&format!("store i64 {total}, ptr {out_length_at}"));
        self.line(&format!("{all_chars} = add nuw i64 {old_chars}, {chars}"));
        self.line(&format!("store i64 {all_chars}, ptr {out_chars_at}"));
        self.line(&format!("{address} = ptrtoint ptr {out} to i64"));
        let grown_header = self.header_of([&address, &total, "0"]);
        let slot = self.slot(dest);
        self.line(&format!("store {header} {grown_header}, ptr {slot}"));
        self.line(&format!("br label %{done}"));
        self.start_block(&inline);
        let start = self.header_piece(&text);
        let whole: Vec<Piece> = std::iter::once(start).chain(pieces.iter().cloned()).collect();
        let grown = self.built_with_room(&whole, Room::ToGrow);
        let slot = self.slot(dest);
        self.line(&format!("store {header} {grown}, ptr {slot}"));
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        self.let_go_of_pieces(&pieces);
        let made_slot = self.slot(made);
        self.line(&format!("store {header} zeroinitializer, ptr {made_slot}"));
        Ok(())
    }

    /// A text made of pieces one after another: inline when it fits in a header, and otherwise
    /// one block made at its size, each piece copied in once. Nothing given is let go of.
    fn built_from(&mut self, pieces: &[Piece]) -> String {
        self.built_with_room(pieces, Room::Exact)
    }

    /// [`Self::built_from`], with this much room in the block.
    fn built_with_room(&mut self, pieces: &[Piece], room: Room) -> String {
        let (mut bytes, mut chars) = ("0".to_owned(), "0".to_owned());
        for piece in pieces {
            let (more_bytes, more_chars) = (self.temp(), self.temp());
            self.line(&format!("{more_bytes} = add nuw nsw i64 {bytes}, {}", piece.size));
            self.line(&format!("{more_chars} = add nuw nsw i64 {chars}, {}", piece.chars));
            (bytes, chars) = (more_bytes, more_chars);
        }
        let (inline, block, done) =
            (self.label("format_inline"), self.label("format_block"), self.label("format_done"));
        let fits = self.temp();
        self.line(&format!("{fits} = icmp ule i64 {bytes}, 23"));
        self.line(&format!("br i1 {fits}, label %{inline}, label %{block}"));
        self.start_block(&inline);
        let out = self.place_for_text();
        self.line(&format!("store {} zeroinitializer, ptr {out}", crate::headers::HEADER));
        self.write_pieces(&out, pieces, true);
        let (tag, byte, tag_at, from_inline) = (self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{tag} = or i64 {bytes}, 128"));
        self.line(&format!("{byte} = trunc i64 {tag} to i8"));
        self.line(&format!("{tag_at} = getelementptr inbounds i8, ptr {out}, i64 23"));
        self.line(&format!("store i8 {byte}, ptr {tag_at}"));
        self.line(&format!("{from_inline} = load {}, ptr {out}", crate::headers::HEADER));
        let inline_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&block);
        self.declare("declare ptr @fennec_str_with_room(i64) nounwind");
        let made = self.temp();
        let held = match room {
            Room::Exact => bytes.clone(),
            Room::ToGrow => {
                let twice = self.temp();
                self.line(&format!("{twice} = shl nuw i64 {bytes}, 1"));
                twice
            }
        };
        self.line(&format!("{made} = call ptr @fennec_str_with_room(i64 {held})"));
        let start = self.offset(&made, TEXT.unsigned_abs());
        self.write_pieces(&start, pieces, false);
        let (bytes_at, chars_at) =
            (self.offset(&made, TEXT_BYTES.unsigned_abs()), self.offset(&made, TEXT_CHARS.unsigned_abs()));
        self.line(&format!("store i64 {bytes}, ptr {bytes_at}{HEADER_ACCESS}"));
        self.line(&format!("store i64 {chars}, ptr {chars_at}{HEADER_ACCESS}"));
        // More than 23 bytes come here, so the header is the block's address and length.
        let from_block = self.text_of_long_block(&made, &bytes);
        let block_end = self.current.clone();
        self.line(&format!("br label %{done}"));
        self.start_block(&done);
        let value = self.temp();
        self.line(&format!(
            "{value} = phi {} [ {from_inline}, %{inline_end} ], [ {from_block}, %{block_end} ]",
            crate::headers::HEADER
        ));
        value
    }

    /// `a + b` of texts that won't fit in a header together or aren't both inline: one block made
    /// at the size of both, each copied in once, with neither boxed first.
    pub(crate) fn joined_texts(&mut self, texts: &[&str], room: Room) -> String {
        let pieces: Vec<Piece> = texts.iter().map(|text| self.header_piece(text)).collect();
        self.built_with_room(&pieces, room)
    }

    /// A text's piece, read from its header or its block.
    fn header_piece(&mut self, text: &str) -> Piece {
        Piece {
            from: self.header_bytes(text),
            size: self.header_byte_length(text),
            chars: self.header_chars(text),
            owned: None,
        }
    }

    /// A literal's bytes, as a constant of the module's.
    fn literal_piece(&mut self, text: &str) -> Piece {
        let name = format!("@\"fs_{}\"", fennec_blake3::hash(text.as_bytes()).to_hex());
        let escaped = text.bytes().fold(String::new(), |mut escaped, byte| {
            let _ = write!(escaped, "\\{byte:02X}");
            escaped
        });
        let size = text.len();
        self.declare(&format!(
            "{name} = private unnamed_addr constant [{size} x i8] c\"{escaped}\", align 1"
        ));
        Piece { from: name, size: size.to_string(), chars: text.chars().count().to_string(), owned: None }
    }

    /// A value's text, read where it is: a string's header, an int's or a float's header made
    /// for it, or anything else written out as a string block.
    fn value_piece(&mut self, value: &Operand, spec: Option<&str>, span: Span) -> Result<Piece, String> {
        let (held, kind) = self.operand(value)?;
        let formatted = self.formatted_header(&held, &kind, spec)?;
        let made = match (&kind, spec) {
            (Kind::Str, None) => None,
            _ if formatted.is_some() => formatted,
            _ => {
                let block = self.piece(value, spec, span)?;
                let (size, chars) = (self.temp(), self.temp());
                let (bytes_at, chars_at) = (
                    self.offset(&block, TEXT_BYTES.unsigned_abs()),
                    self.offset(&block, TEXT_CHARS.unsigned_abs()),
                );
                self.line(&format!("{size} = load i64, ptr {bytes_at}{HEADER_ACCESS}"));
                self.line(&format!("{chars} = load i64, ptr {chars_at}{HEADER_ACCESS}"));
                let from = self.offset(&block, TEXT.unsigned_abs());
                return Ok(Piece { from, size, chars, owned: Some(Owned::Block(block)) });
            }
        };
        let text = made.clone().unwrap_or(held);
        let (from, size) = (self.header_bytes(&text), self.header_byte_length(&text));
        // An int's text is ASCII, so its characters are its bytes.
        let chars = if kind == Kind::Int && spec.is_none() { size.clone() } else { self.header_chars(&text) };
        Ok(Piece { from, size, chars, owned: made.map(Owned::Header) })
    }

    /// A number's text, or a string's in a format, as a header with an owner of its own. `None` for
    /// a string as it is, a value of another kind, and the few formats of a `u64` or an `f32` that
    /// the runtime makes a block for.
    fn formatted_header(
        &mut self,
        held: &str,
        kind: &Kind,
        spec: Option<&str>,
    ) -> Result<Option<String>, String> {
        use fennec_rt::embed::text::formats::{LEFT, MIDDLE, RIGHT, ZEROS};
        use fennec_syntax::format::{Side, width};
        let number = matches!(kind, Kind::Int | Kind::Float | Kind::U64 | Kind::F32);
        if !(number || *kind == Kind::Str && spec.is_some()) {
            return Ok(None);
        }
        let spec = spec.unwrap_or("");
        let (width, rest) = width(spec).map_or((None, spec), |(width, rest)| (Some(width), rest));
        let (commas, rest) = rest.strip_prefix(',').map_or((false, rest), |rest| (true, rest));
        let rest = rest.strip_suffix(['d', 'f']).unwrap_or(rest);
        let places = rest.strip_prefix('.').map(str::parse::<i64>).transpose();
        let places = places.map_err(|_| format!("the format `{spec}`, which the compiler can't build"))?;
        let shown = match (kind, places, commas) {
            (Kind::Str, None, false) => held.to_owned(),
            (Kind::Int, None, false) => self.int_header(held),
            (Kind::Int, None, true) => self.made_header("grouped_header", &format!("i64 {held}")),
            (Kind::Float, None, false) => self.made_header("float_header", &format!("double {held}")),
            (Kind::Float, None, true) => self.made_header("grouped_float_header", &format!("double {held}")),
            (Kind::U64, None, false) => self.made_header("u64_header", &format!("i64 {held}")),
            (Kind::F32, None, false) => self.made_header("f32_header", &format!("double {held}")),
            (Kind::Int | Kind::Float | Kind::F32, Some(places), _) => {
                let mut number = held.to_owned();
                if *kind == Kind::Int {
                    number = self.temp();
                    self.line(&format!("{number} = sitofp i64 {held} to double"));
                }
                let given = format!("double {number}, i64 {places}, i8 {}", i8::from(commas));
                self.made_header("fixed_header", &given)
            }
            _ => return Ok(None),
        };
        let Some(width) = width else { return Ok(Some(shown)) };
        let side = match width.side {
            _ if width.zeros => ZEROS,
            Some(Side::Left) => LEFT,
            Some(Side::Middle) => MIDDLE,
            None if *kind == Kind::Str => LEFT,
            Some(Side::Right) | None => RIGHT,
        };
        let [a, b, c] = [0, 1, 2].map(|at| self.header_word(&shown, at));
        let fill = u32::from(if width.zeros { '0' } else { width.fill });
        let at_least = width.at_least;
        let given = format!("i64 {a}, i64 {b}, i64 {c}, i64 {at_least}, i64 {fill}, i64 {side}");
        let padded = self.made_header("text_padded", &given);
        // What was filled out was made for that, but a string's own text.
        if *kind != Kind::Str {
            self.release_text(&shown);
        }
        Ok(Some(padded))
    }

    /// The header `fennec_{function}` makes given `args`, each with its type.
    fn made_header(&mut self, function: &str, args: &str) -> String {
        let header = crate::headers::HEADER;
        let types: Vec<&str> = args.split(", ").filter_map(|arg| arg.split(' ').next()).collect();
        self.declare(&format!(
            "declare void @fennec_{function}(ptr sret({header}) align 8, {}) nounwind",
            types.join(", ")
        ));
        let (place, made) = (self.place_for_text(), self.temp());
        self.line(&format!("call void @fennec_{function}(ptr sret({header}) align 8 {place}, {args})"));
        self.line(&format!("{made} = load {header}, ptr {place}"));
        made
    }

    /// Writes an f-string's pieces one after another from `start`: with a few moves each when
    /// they're going in a header, of 23 bytes at most, and with `memcpy` otherwise.
    fn write_pieces(&mut self, start: &str, pieces: &[Piece], small: bool) {
        self.declare("declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)");
        let mut at = "0".to_owned();
        for piece in pieces {
            let (to, after) = (self.temp(), self.temp());
            self.line(&format!("{to} = getelementptr inbounds i8, ptr {start}, i64 {at}"));
            if small {
                self.small_copy(&to, &piece.from, &piece.size);
            } else {
                self.line(&format!(
                    "call void @llvm.memcpy.p0.p0.i64(ptr {to}, ptr {}, i64 {}, i1 false)",
                    piece.from, piece.size
                ));
            }
            self.line(&format!("{after} = add nuw nsw i64 {at}, {}", piece.size));
            at = after;
        }
    }

    /// `strip` (0), `lstrip` (1) or `rstrip` (2) of a string. ASCII is looked at here: one with
    /// nothing to take off is shared, as is what's left when that's nothing or one byte, and the
    /// rest is copied once. Other text goes to the
    /// runtime, which knows every kind of space.
    pub(crate) fn strip_text(&mut self, text: &str, which: i64) -> String {
        self.declare("declare ptr @fennec_str_strip(ptr, i64) nounwind");
        self.declare("declare ptr @fennec_str_with_room(i64) nounwind");
        self.declare("declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)");
        let (front, back) = (space_test("%fb", "fw"), space_test("%bb", "bw"));
        self.retain_helper();
        self.module.add_helper(
            "fen_strip",
            format!(
                "define internal ptr @fen_strip(ptr %text, i64 %which, ptr %empty) #0 {{\nentry:\n  %bytes_at = getelementptr inbounds i8, ptr %text, i64 {TEXT_BYTES}\n  %n = load i64, ptr %bytes_at\n  %chars_at = getelementptr inbounds i8, ptr %text, i64 {TEXT_CHARS}\n  %chars = load i64, ptr %chars_at\n  %body = getelementptr inbounds i8, ptr %text, i64 {TEXT}\n  %ascii = icmp eq i64 %n, %chars\n  br i1 %ascii, label %front, label %slow\nfront:\n  %keep_front = icmp eq i64 %which, 2\n  br i1 %keep_front, label %ends, label %front_loop\nfront_loop:\n  %s = phi i64 [ 0, %front ], [ %s_next, %front_on ]\n  %s_in = icmp ult i64 %s, %n\n  br i1 %s_in, label %front_test, label %front_done\nfront_test:\n  %fp = getelementptr inbounds i8, ptr %body, i64 %s\n  %fb = load i8, ptr %fp\n{front}  br i1 %fw, label %front_on, label %front_done\nfront_on:\n  %s_next = add i64 %s, 1\n  br label %front_loop\nfront_done:\n  br label %ends\nends:\n  %start = phi i64 [ 0, %front ], [ %s, %front_done ]\n  %keep_back = icmp eq i64 %which, 1\n  br i1 %keep_back, label %scanned, label %back_loop\nback_loop:\n  %e = phi i64 [ %n, %ends ], [ %e_less, %back_on ]\n  %e_in = icmp ugt i64 %e, %start\n  br i1 %e_in, label %back_test, label %back_done\nback_test:\n  %e_less = sub i64 %e, 1\n  %bp = getelementptr inbounds i8, ptr %body, i64 %e_less\n  %bb = load i8, ptr %bp\n{back}  br i1 %bw, label %back_on, label %back_done\nback_on:\n  br label %back_loop\nback_done:\n  br label %scanned\nscanned:\n  %end = phi i64 [ %n, %ends ], [ %e, %back_done ]\n  %from_start = icmp eq i64 %start, 0\n  %to_end = icmp eq i64 %end, %n\n  %whole = and i1 %from_start, %to_end\n  br i1 %whole, label %share, label %copy\nshare:\n  call void @fen_retain(ptr %text)\n  ret ptr %text\ncopy:\n  %length = sub i64 %end, %start\n  %none_left = icmp eq i64 %length, 0\n  br i1 %none_left, label %nothing, label %some\nnothing:\n  call void @fen_retain(ptr %empty)\n  ret ptr %empty\nsome:\n  %one_left = icmp eq i64 %length, 1\n  br i1 %one_left, label %one, label %many\none:\n  %only_at = getelementptr inbounds i8, ptr %body, i64 %start\n  %only = load i8, ptr %only_at\n  %only_wide = zext i8 %only to i64\n  %table = load ptr, ptr @fennec_ascii, !invariant.load !1\n  %entry_at = getelementptr inbounds i64, ptr %table, i64 %only_wide\n  %shared = load ptr, ptr %entry_at\n  call void @fen_retain(ptr %shared)\n  ret ptr %shared\nmany:\n  %made = call ptr @fennec_str_with_room(i64 %length)\n  %to = getelementptr inbounds i8, ptr %made, i64 {TEXT}\n  %from = getelementptr inbounds i8, ptr %body, i64 %start\n  call void @llvm.memcpy.p0.p0.i64(ptr %to, ptr %from, i64 %length, i1 false)\n  %made_bytes = getelementptr inbounds i8, ptr %made, i64 {TEXT_BYTES}\n  store i64 %length, ptr %made_bytes\n  %made_chars = getelementptr inbounds i8, ptr %made, i64 {TEXT_CHARS}\n  store i64 %length, ptr %made_chars\n  ret ptr %made\nslow:\n  %stripped = call ptr @fennec_str_strip(ptr %text, i64 %which)\n  ret ptr %stripped\n}}\n\n"
            ),
        );
        // Nothing left is the one empty string, and one byte left the runtime's string of it.
        self.declare("@fennec_ascii = external dso_local global ptr");
        let empty = self.literal("");
        let stripped = self.temp();
        self.line(&format!("{stripped} = call ptr @fen_strip(ptr {text}, i64 {which}, ptr {empty})"));
        stripped
    }

    /// An f-string's parts, or `str(value)`, put straight on the end of the string pieces are
    /// joined into, rather than made a string of their own first.
    pub(crate) fn append_parts(
        &mut self,
        joined: LocalId,
        parts: &[FormatPart],
        span: Span,
    ) -> Result<(), String> {
        let (slot, text) = (self.slot(joined), self.temp());
        self.line(&format!("{text} = load ptr, ptr {slot}"));
        let grown = match self.append_together(&text, parts)? {
            None => self.append_each(text, parts, span)?,
            Some(together) => {
                let each = self.append_each(text.clone(), parts, span)?;
                let (each_end, done) = (self.current.clone(), self.label("together_done"));
                self.line(&format!("br label %{done}"));
                self.start_block(&together);
                self.line(&format!("br label %{done}"));
                self.start_block(&done);
                let grown = self.temp();
                self.line(&format!("{grown} = phi ptr [ {text}, %{together} ], [ {each}, %{each_end} ]"));
                grown
            }
        };
        self.line(&format!("store ptr {grown}, ptr {slot}"));
        Ok(())
    }

    /// Puts an f-string's parts on the end of `block` in one step, where there are a few and each is
    /// a short literal, a string or an int: the block is asked once whether it's alone and has room
    /// for them all, and its length and characters are written once. Added one at a time, each asks
    /// and writes again, and waits for the one before it.
    ///
    /// It gives back the label it goes to once they're on, and carries on where they couldn't be put
    /// on: a string is in a block of its own, or there's no room. `None` when the parts aren't such.
    fn append_together(&mut self, block: &str, parts: &[FormatPart]) -> Result<Option<String>, String> {
        let mut plain = (2..=8).contains(&parts.len());
        for part in parts {
            plain &= match part {
                FormatPart::Text(literal) => literal.len() <= 23,
                FormatPart::Value { value, spec } => {
                    spec.is_none() && matches!(self.operand_kind(value)?, Kind::Str | Kind::Int)
                }
            };
        }
        if !plain {
            return Ok(None);
        }
        // Each part's header and length. A literal's length and characters are added up here.
        let mut headers = Vec::with_capacity(parts.len());
        let (mut known, mut known_chars) = (0, 0);
        let mut strings = Vec::new();
        for part in parts {
            headers.push(match part {
                FormatPart::Text(literal) => {
                    known += literal.len();
                    known_chars += literal.chars().count();
                    (self.literal_header(literal), literal.len().to_string())
                }
                FormatPart::Value { value, .. } => {
                    let (held, kind) = self.operand(value)?;
                    let header = if kind == Kind::Int { self.int_header(&held) } else { held };
                    if kind != Kind::Int {
                        strings.push(header.clone());
                    }
                    let length = self.inline_length(&header);
                    (header, length)
                }
            });
        }
        let mut added = known.to_string();
        for (part, (_, length)) in parts.iter().zip(&headers) {
            if matches!(part, FormatPart::Value { .. }) {
                let more = self.temp();
                self.line(&format!("{more} = add nuw nsw i64 {added}, {length}"));
                added = more;
            }
        }
        let mut quick = self.alone(block);
        for string in &strings {
            let (in_block, still) = (self.header_in_block(string), self.temp());
            self.line(&format!("{still} = select i1 {in_block}, i1 false, i1 {quick}"));
            quick = still;
        }
        let at = |emit: &mut Self, offset: i32| emit.offset(block, offset.unsigned_abs());
        let (length_at, chars_at, room_at) =
            (at(self, TEXT_BYTES), at(self, TEXT_CHARS), at(self, TEXT_ROOM));
        let (length, room, total, past, fits, ready) =
            (self.temp(), self.temp(), self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{length} = load i64, ptr {length_at}{HEADER_ACCESS}"));
        self.text_room(&room, &room_at);
        self.line(&format!("{total} = add nuw nsw i64 {length}, {added}"));
        // Every header goes in whole, so there's room for one past the end.
        self.line(&format!("{past} = add nuw nsw i64 {total}, 24"));
        self.line(&format!("{fits} = icmp ule i64 {past}, {room}"));
        self.line(&format!("{ready} = and i1 {quick}, {fits}"));
        let (together, each) = (self.label("together"), self.label("one_at_a_time"));
        self.line(&format!("br i1 {ready}, label %{together}, label %{each}, !prof !8"));
        self.start_block(&together);
        let (start, mut to) = (at(self, TEXT), self.temp());
        self.line(&format!("{to} = getelementptr inbounds i8, ptr {start}, i64 {length}"));
        for (header, piece_length) in &headers {
            self.write_header(&to, header, piece_length.parse().ok());
            let next = self.temp();
            self.line(&format!("{next} = getelementptr inbounds i8, ptr {to}, i64 {piece_length}"));
            to = next;
        }
        self.line(&format!("store i64 {total}, ptr {length_at}{HEADER_ACCESS}"));
        // A string's characters are its bytes but those that go on from another.
        let (chars, mut more_chars) = (self.temp(), added);
        for string in &strings {
            more_chars = self.inline_chars(string, &more_chars);
        }
        self.line(&format!("{chars} = load i64, ptr {chars_at}{HEADER_ACCESS}"));
        let (all, all_chars) = (self.temp(), self.temp());
        self.line(&format!("{all} = add nuw nsw i64 {chars}, {more_chars}"));
        self.line(&format!("{all_chars} = sub nuw nsw i64 {all}, {}", known - known_chars));
        self.line(&format!("store i64 {all_chars}, ptr {chars_at}{HEADER_ACCESS}"));
        let end = self.label("together_end");
        self.line(&format!("br label %{end}"));
        self.start_block(&each);
        Ok(Some(end))
    }

    /// Writes an inline header's bytes at `to`, which has room for a whole header: only the words
    /// its text reaches when its length is known here. A header is zero after its text, and so is
    /// a block after its end, so it stays so.
    fn write_header(&mut self, to: &str, header: &str, length: Option<u32>) {
        for at in 0..length.map_or(3, |length| length.div_ceil(8)) {
            let mut word = self.header_word(header, at);
            if at == 2 {
                // Byte 23 is the header's own, not its text's.
                let cleared = self.temp();
                self.line(&format!("{cleared} = and i64 {word}, 72057594037927935"));
                word = cleared;
            }
            let word_at = self.temp();
            self.line(&format!("{word_at} = getelementptr inbounds i8, ptr {to}, i64 {}", at * 8));
            self.line(&format!("store i64 {word}, ptr {word_at}, align 1"));
        }
    }

    /// Puts an f-string's parts on the end of `text`, a string's block, one after another, and gives
    /// back the block they're in.
    fn append_each(&mut self, mut text: String, parts: &[FormatPart], span: Span) -> Result<String, String> {
        for part in parts {
            // A string's header goes straight on, with no block made for it, and so does a number's
            // text or one in a format, written as a header.
            if let FormatPart::Value { value, spec } = part {
                let (held, kind) = self.operand(value)?;
                let made = self.formatted_header(&held, &kind, spec.as_deref())?;
                if made.is_some() || (kind == Kind::Str && spec.is_none()) {
                    // An int's text is inline and ASCII, at most 20 digits and a sign, so its
                    // characters are its bytes. A float's can take 24, past what a header holds
                    // inline, and a format's more.
                    let header = made.clone().unwrap_or(held);
                    if kind == Kind::Int && spec.is_none() {
                        text = self.append_header_known(&text, &header, Known::Ascii);
                        continue;
                    }
                    text = self.append_piece(&text, &header);
                    if let Some(made) = made {
                        self.release_text(&made);
                    }
                    continue;
                }
            }
            // A literal's length and characters are known here. One that fits inline goes on as
            // a header made of constants, which LLVM sees through; a longer one is its block,
            // its counts written in rather than read.
            if let FormatPart::Text(literal) = part {
                text = if literal.len() <= 23 {
                    let header = self.literal_header(literal);
                    let known = match (literal.chars().count(), literal.is_ascii()) {
                        (1, _) => Known::Character,
                        (_, true) => Known::Ascii,
                        _ => Known::Nothing,
                    };
                    self.append_header_known(&text, &header, known)
                } else {
                    let block = self.literal(literal);
                    self.append_text_counted(&text, &block, Some((literal.len(), literal.chars().count())))
                };
                continue;
            }
            let (piece, owned) = match part {
                FormatPart::Text(literal) => (self.literal(literal), false),
                FormatPart::Value { value, spec } => (self.piece(value, spec.as_deref(), span)?, true),
            };
            text = self.append_text(&text, &piece);
            if owned {
                self.release_quietly(&piece);
            }
        }
        Ok(text)
    }

    /// Loads how many bytes a string's block has room for into `room`, from the words it says at
    /// `room_at`.
    pub(crate) fn text_room(&mut self, room: &str, room_at: &str) {
        let (words, wide) = (self.temp(), self.temp());
        self.line(&format!("{words} = load i32, ptr {room_at}{HEADER_ACCESS}"));
        self.line(&format!("{wide} = zext i32 {words} to i64"));
        self.line(&format!("{room} = shl nuw nsw i64 {wide}, 3"));
    }

    /// `text += more`, taking over `text`'s owner: in place when nothing else holds it and it
    /// has room, which needs no call, or by the runtime, which may make a bigger block.
    pub(crate) fn append_text(&mut self, text: &str, more: &str) -> String {
        self.append_text_counted(text, more, None)
    }

    /// [`Self::append_text`], with `counts`, when they're known here, `more`'s length in bytes
    /// and in characters, written in rather than read from its block.
    pub(crate) fn append_text_counted(
        &mut self,
        text: &str,
        more: &str,
        counts: Option<(usize, usize)>,
    ) -> String {
        self.declare("declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)");
        self.text_grown_helper();
        let header = HEADER_ACCESS;
        let at = |emit: &mut Self, block: &str, offset: i32| emit.offset(block, offset.unsigned_abs());
        let alone = self.alone(text);
        let (length_at, more_length_at, room_at) =
            (at(self, text, TEXT_BYTES), at(self, more, TEXT_BYTES), at(self, text, TEXT_ROOM));
        let (length, more_length, total, room, fits, quick) =
            (self.temp(), self.temp(), self.temp(), self.temp(), self.temp(), self.temp());
        self.line(&format!("{length} = load i64, ptr {length_at}{header}"));
        match counts {
            Some((bytes, _)) => self.line(&format!("{more_length} = add i64 0, {bytes}")),
            None => self.line(&format!("{more_length} = load i64, ptr {more_length_at}{header}")),
        }
        self.line(&format!("{total} = add i64 {length}, {more_length}"));
        self.text_room(&room, &room_at);
        self.line(&format!("{fits} = icmp ule i64 {total}, {room}"));
        self.line(&format!("{quick} = and i1 {alone}, {fits}"));
        let (in_place, grow, joined) = (self.label("in_place"), self.label("grow"), self.label("appended"));
        self.line(&format!("br i1 {quick}, label %{in_place}, label %{grow}, !prof !8"));
        self.start_block(&in_place);
        let (start, from) = (at(self, text, TEXT), at(self, more, TEXT));
        let to = self.temp();
        self.line(&format!("{to} = getelementptr inbounds i8, ptr {start}, i64 {length}"));
        self.line(&format!(
            "call void @llvm.memcpy.p0.p0.i64(ptr {to}, ptr {from}, i64 {more_length}, i1 false)"
        ));
        self.line(&format!("store i64 {total}, ptr {length_at}{header}"));
        let (chars_at, more_chars_at) = (at(self, text, TEXT_CHARS), at(self, more, TEXT_CHARS));
        let (chars, more_chars, all_chars) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{chars} = load i64, ptr {chars_at}{header}"));
        match counts {
            Some((_, characters)) => self.line(&format!("{more_chars} = add i64 0, {characters}")),
            None => self.line(&format!("{more_chars} = load i64, ptr {more_chars_at}{header}")),
        }
        self.line(&format!("{all_chars} = add i64 {chars}, {more_chars}"));
        self.line(&format!("store i64 {all_chars}, ptr {chars_at}{header}"));
        let quick_end = self.current.clone();
        self.line(&format!("br label %{joined}"));
        self.start_block(&grow);
        let grown = self.temp();
        self.line(&format!("{grown} = call ptr @fen_text_grown(ptr {text}, ptr {more})"));
        let slow_end = self.current.clone();
        self.line(&format!("br label %{joined}"));
        self.start_block(&joined);
        let result = self.temp();
        self.line(&format!("{result} = phi ptr [ {text}, %{quick_end} ], [ {grown}, %{slow_end} ]"));
        result
    }

    /// Defines `@fen_text_grown(text, more)`: `text + more` in a new block with room for twice as
    /// much, so building a text a piece at a time takes time in proportion to its length. It takes
    /// over the owner `text` had, which goes once both are copied: `text += text` reads the block it
    /// lets go of. A function of its own, as most `+=` find room.
    fn text_grown_helper(&mut self) {
        self.declare("declare ptr @fennec_str_with_room(i64) nounwind");
        self.owner_gone_helper();
        let free = self.plain_free_function().unwrap_or("@fennec_free_plain");
        self.module.add_helper(
            "fen_text_grown",
            format!(
                "define internal ptr @fen_text_grown(ptr %text, ptr %more) #0 noinline {{
entry:
  %length_at = getelementptr inbounds i8, ptr %text, i64 {TEXT_BYTES}
  %length = load i64, ptr %length_at
  %more_length_at = getelementptr inbounds i8, ptr %more, i64 {TEXT_BYTES}
  %more_length = load i64, ptr %more_length_at
  %chars_at = getelementptr inbounds i8, ptr %text, i64 {TEXT_CHARS}
  %chars = load i64, ptr %chars_at
  %more_chars_at = getelementptr inbounds i8, ptr %more, i64 {TEXT_CHARS}
  %more_chars = load i64, ptr %more_chars_at
  %total = add nuw i64 %length, %more_length
  %all_chars = add nuw i64 %chars, %more_chars
  %room = shl nuw i64 %total, 1
  %grown = call ptr @fennec_str_with_room(i64 %room)
  %to = getelementptr inbounds i8, ptr %grown, i64 {TEXT}
  %from = getelementptr inbounds i8, ptr %text, i64 {TEXT}
  call void @llvm.memcpy.p0.p0.i64(ptr %to, ptr %from, i64 %length, i1 false)
  %more_to = getelementptr inbounds i8, ptr %to, i64 %length
  %more_from = getelementptr inbounds i8, ptr %more, i64 {TEXT}
  call void @llvm.memcpy.p0.p0.i64(ptr %more_to, ptr %more_from, i64 %more_length, i1 false)
  %grown_length_at = getelementptr inbounds i8, ptr %grown, i64 {TEXT_BYTES}
  store i64 %total, ptr %grown_length_at
  %grown_chars_at = getelementptr inbounds i8, ptr %grown, i64 {TEXT_CHARS}
  store i64 %all_chars, ptr %grown_chars_at
  %gone = call i1 @fen_owner_gone(ptr %text)
  br i1 %gone, label %last, label %done
last:
  call void {free}(ptr %text)
  br label %done
done:
  ret ptr %grown
}}

"
            ),
        );
    }

    /// Where an ASCII byte is next in a header's text, from byte `at` on, or the text's length when
    /// it isn't there. Eight bytes are looked at together, a word of the text at a time: a word is
    /// all there, zero after the text's end, in a block as in a header. With the bytes' low seven
    /// bits compared, a byte that's the same leaves its top bit clear and no other does.
    fn byte_from(&mut self, text: &str, byte: u8, at: &str) -> String {
        self.declare("declare i64 @llvm.cttz.i64(i64, i1)");
        self.declare("declare i64 @llvm.umin.i64(i64, i64)");
        self.module.add_helper(
            "fen_byte_from",
            "define internal i64 @fen_byte_from(ptr %bytes, i64 %length, i64 %alike, i64 %at) #0 {
entry:
  %inside = icmp ult i64 %at, %length
  br i1 %inside, label %start, label %none
start:
  %first = and i64 %at, -8
  %into = and i64 %at, 7
  %shift = shl nuw nsw i64 %into, 3
  %past = shl nsw i64 -1, %shift
  br label %look
look:
  %word_at = phi i64 [ %first, %start ], [ %next, %further ]
  %counted = phi i64 [ %past, %start ], [ -1, %further ]
  %place = getelementptr inbounds i8, ptr %bytes, i64 %word_at
  %word = load i64, ptr %place, align 8
  %differs = xor i64 %word, %alike
  %low = and i64 %differs, 9187201950435737471
  %carried = add nuw i64 %low, 9187201950435737471
  %either = or i64 %carried, %differs
  %other = or i64 %either, 9187201950435737471
  %same = xor i64 %other, -1
  %found = and i64 %same, %counted
  %any = icmp ne i64 %found, 0
  br i1 %any, label %there, label %further
further:
  %next = add nuw nsw i64 %word_at, 8
  %more = icmp ult i64 %next, %length
  br i1 %more, label %look, label %none
there:
  %bits = call i64 @llvm.cttz.i64(i64 %found, i1 true)
  %which = lshr i64 %bits, 3
  %position = add nuw nsw i64 %word_at, %which
  %result = call i64 @llvm.umin.i64(i64 %position, i64 %length)
  ret i64 %result
none:
  ret i64 %length
}

"
            .to_owned(),
        );
        let (bytes, length) = (self.header_bytes(text), self.header_byte_length(text));
        let alike = u64::from_ne_bytes([byte; 8]);
        let found = self.temp();
        self.line(&format!(
            "{found} = call i64 @fen_byte_from(ptr {bytes}, i64 {length}, i64 {alike}, i64 {at})"
        ));
        found
    }

    /// Which of two strings comes first, as -1, 0 or 1.
    pub(crate) fn text_order(&mut self, a: &str, b: &str) -> String {
        self.declare("declare i64 @fennec_str_compare(ptr, ptr) nounwind");
        // Strings of up to a word compare as big-endian numbers, the bytes past their
        // ends masked off, then by length; longer ones go to the runtime.
        self.declare("declare i64 @llvm.bswap.i64(i64)");
        self.module.add_helper(
            "fen_compare_text",
            format!(
                "define internal i64 @fen_compare_text(ptr %a, ptr %b) #0 {{\nentry:\n  %a_at = getelementptr inbounds i8, ptr %a, i64 {TEXT_BYTES}\n  %b_at = getelementptr inbounds i8, ptr %b, i64 {TEXT_BYTES}\n  %an = load i64, ptr %a_at\n  %bn = load i64, ptr %b_at\n  %a_short = icmp ule i64 %an, 8\n  %b_short = icmp ule i64 %bn, 8\n  %both = and i1 %a_short, %b_short\n  br i1 %both, label %word, label %slow\nword:\n  %a_text = getelementptr inbounds i8, ptr %a, i64 {TEXT}\n  %b_text = getelementptr inbounds i8, ptr %b, i64 {TEXT}\n  %aw = load i64, ptr %a_text\n  %bw = load i64, ptr %b_text\n  %as = call i64 @llvm.bswap.i64(i64 %aw)\n  %bs = call i64 @llvm.bswap.i64(i64 %bw)\n  %a_bits = shl i64 %an, 3\n  %b_bits = shl i64 %bn, 3\n  %a_shift = sub i64 64, %a_bits\n  %b_shift = sub i64 64, %b_bits\n  %a_empty = icmp eq i64 %an, 0\n  %b_empty = icmp eq i64 %bn, 0\n  %a_keep = select i1 %a_empty, i64 0, i64 %a_shift\n  %b_keep = select i1 %b_empty, i64 0, i64 %b_shift\n  %a_ones = shl i64 -1, %a_keep\n  %b_ones = shl i64 -1, %b_keep\n  %a_mask = select i1 %a_empty, i64 0, i64 %a_ones\n  %b_mask = select i1 %b_empty, i64 0, i64 %b_ones\n  %ak = and i64 %as, %a_mask\n  %bk = and i64 %bs, %b_mask\n  %same = icmp eq i64 %ak, %bk\n  %lt = icmp ult i64 %ak, %bk\n  %gt = icmp ugt i64 %ak, %bk\n  %nlt = icmp ult i64 %an, %bn\n  %ngt = icmp ugt i64 %an, %bn\n  %less = select i1 %same, i1 %nlt, i1 %lt\n  %more = select i1 %same, i1 %ngt, i1 %gt\n  %low = select i1 %less, i64 -1, i64 0\n  %order = select i1 %more, i64 1, i64 %low\n  ret i64 %order\nslow:\n  %counted = call i64 @fennec_str_compare(ptr %a, ptr %b)\n  ret i64 %counted\n}}\n\n"
            ),
        );
        let ordering = self.temp();
        self.line(&format!("{ordering} = call i64 @fen_compare_text(ptr {a}, ptr {b})"));
        ordering
    }

    /// An operator on two strings.
    pub(crate) fn string_binary(&mut self, op: BinOp, (a, b): (&str, &str)) -> Result<String, String> {
        match op {
            BinOp::Add => {
                self.declare("declare ptr @fennec_str_concat(ptr, ptr) nounwind");
                let joined = self.temp();
                self.line(&format!("{joined} = call ptr @fennec_str_concat(ptr {a}, ptr {b})"));
                Ok(joined)
            }
            BinOp::Eq | BinOp::NotEq => Ok(self.same_text(op, (a, b))),
            BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq => {
                let cc = match op {
                    BinOp::Lt => "slt",
                    BinOp::LtEq => "sle",
                    BinOp::Gt => "sgt",
                    _ => "sge",
                };
                let (ordering, result) = (self.text_order(a, b), self.temp());
                self.line(&format!("{result} = icmp {cc} i64 {ordering}, 0"));
                Ok(result)
            }
            BinOp::In | BinOp::NotIn => {
                self.declare("declare i8 @fennec_str_contains(ptr, ptr) nounwind");
                let (found, bit) = (self.temp(), self.temp());
                self.line(&format!("{found} = call i8 @fennec_str_contains(ptr {b}, ptr {a})"));
                self.line(&format!("{bit} = trunc i8 {found} to i1"));
                if op == BinOp::In {
                    return Ok(bit);
                }
                let flipped = self.temp();
                self.line(&format!("{flipped} = xor i1 {bit}, true"));
                Ok(flipped)
            }
            other => {
                Err(format!("it uses `{}` on strings, which the compiler can't build yet", other.symbol()))
            }
        }
    }

    /// `==` on two strings: the same block, different lengths and short ones decide it here.
    pub(crate) fn same_text(&mut self, op: BinOp, (a, b): (&str, &str)) -> String {
        self.declare("declare i8 @fennec_box_equal(ptr, ptr) nounwind");
        self.module.add_helper(
            "fen_same_text",
            format!(
                "define internal i1 @fen_same_text(ptr %a, ptr %b) #0 {{\nentry:\n  %same = icmp eq ptr %a, %b\n  br i1 %same, label %yes, label %lengths\nlengths:\n  %a_at = getelementptr inbounds i8, ptr %a, i64 {TEXT_BYTES}\n  %b_at = getelementptr inbounds i8, ptr %b, i64 {TEXT_BYTES}\n  %a_bytes = load i64, ptr %a_at\n  %b_bytes = load i64, ptr %b_at\n  %alike = icmp eq i64 %a_bytes, %b_bytes\n  br i1 %alike, label %size, label %no\nsize:\n  %short = icmp ule i64 %a_bytes, 8\n  br i1 %short, label %word, label %slow\nword:\n  %a_text = getelementptr inbounds i8, ptr %a, i64 {TEXT}\n  %b_text = getelementptr inbounds i8, ptr %b, i64 {TEXT}\n  %a_word = load i64, ptr %a_text\n  %b_word = load i64, ptr %b_text\n  %equal_word = icmp eq i64 %a_word, %b_word\n  ret i1 %equal_word\nslow:\n  %equal = call i8 @fennec_box_equal(ptr %a, ptr %b)\n  %is = icmp ne i8 %equal, 0\n  ret i1 %is\nyes:\n  ret i1 true\nno:\n  ret i1 false\n}}\n\n"
            ),
        );
        let bit = self.temp();
        self.line(&format!("{bit} = call i1 @fen_same_text(ptr {a}, ptr {b})"));
        if op == BinOp::Eq {
            return bit;
        }
        let flipped = self.temp();
        self.line(&format!("{flipped} = xor i1 {bit}, true"));
        flipped
    }

    /// `==` on two blocks, as the runtime compares them.
    pub(crate) fn same_blocks(&mut self, op: BinOp, (a, b): (&str, &str)) -> String {
        self.declare("declare i8 @fennec_box_equal(ptr, ptr) nounwind");
        let (same, bit) = (self.temp(), self.temp());
        self.line(&format!("{same} = call i8 @fennec_box_equal(ptr {a}, ptr {b})"));
        self.line(&format!("{bit} = trunc i8 {same} to i1"));
        if op == BinOp::Eq {
            return bit;
        }
        let flipped = self.temp();
        self.line(&format!("{flipped} = xor i1 {bit}, true"));
        flipped
    }

    /// Leaves the function if the runtime has recorded a failure.
    /// Where this thread's failure flag is.
    pub(crate) fn failure_flag(&mut self) -> String {
        let (declared, symbol) = if self.module.threads && !self.on_workers() {
            ("@fennec_failed_main = external dso_local global ptr", "@fennec_failed_main")
        } else {
            (crate::parallel::failed_global(self.module.threads), "@fennec_failed")
        };
        self.declare(declared);
        let flag_at = self.temp();
        self.line(&format!("{flag_at} = load ptr, ptr {symbol}, !invariant.load !1"));
        flag_at
    }

    pub(crate) fn leave_if_failed(&mut self) {
        self.note_runtime_check();
        let flag_at = self.failure_flag();
        let (flag, failed) = (self.temp(), self.temp());
        self.line(&format!("{flag} = load i8, ptr {flag_at}"));
        self.line(&format!("{failed} = icmp ne i8 {flag}, 0"));
        self.leave_if(&failed);
    }

    /// An int's decimal text as a header, which its digits always fit inline.
    fn int_header(&mut self, value: &str) -> String {
        self.int_header_helper();
        let header = self.temp();
        self.line(&format!("{header} = call {} @fen_int_header(i64 {value})", crate::headers::HEADER));
        header
    }

    /// Defines `@fen_int_header(n)`, an int's decimal text as an inline header, as
    /// `fennec_int_header` makes it: no call, so LLVM can fold it into where it's used.
    ///
    /// One of eight digits or fewer is worked out in registers, all eight digits at once: the number
    /// is split into two fours, those into four twos and those into eight ones, each in a byte of one
    /// word, and the zeros before it are shifted off. Written to memory a pair at a time and read back
    /// as words, a processor has to wait for the writes to land before the read: a tenth of the
    /// time `json` takes to print.
    ///
    /// A longer one, in `@fen_long_int_header`, counts its digits from the highest bit set, then
    /// writes them from the last, two at a time from a table of the hundred pairs.
    fn int_header_helper(&mut self) {
        use crate::headers::HEADER;
        self.declare("declare i64 @llvm.ctlz.i64(i64, i1)");
        self.declare("declare i64 @llvm.cttz.i64(i64, i1)");
        self.module.add_helper(
            "fen_int_header",
            format!(
                "@fen_pow10 = private unnamed_addr constant [20 x i64] [i64 1, i64 10, i64 100, i64 1000, i64 10000, i64 100000, i64 1000000, i64 10000000, i64 100000000, i64 1000000000, i64 10000000000, i64 100000000000, i64 1000000000000, i64 10000000000000, i64 100000000000000, i64 1000000000000000, i64 10000000000000000, i64 100000000000000000, i64 1000000000000000000, i64 10000000000000000000]
@fen_digit_pairs = private unnamed_addr constant [200 x i8] c\"00010203040506070809101112131415161718192021222324252627282930313233343536373839404142434445464748495051525354555657585960616263646566676869707172737475767778798081828384858687888990919293949596979899\"

define internal {HEADER} @fen_int_header(i64 %n) #0 {{
entry:
  %negative = icmp slt i64 %n, 0
  %flipped = sub i64 0, %n
  %size = select i1 %negative, i64 %flipped, i64 %n
  %short = icmp ult i64 %size, 100000000
  br i1 %short, label %eight, label %long
eight:
  %high = udiv i64 %size, 10000
  %high_part = mul nuw nsw i64 %high, 10000
  %low = sub nuw nsw i64 %size, %high_part
  %low_lane = shl nuw nsw i64 %low, 32
  %fours = or disjoint i64 %high, %low_lane
  %fours_scaled = mul nuw nsw i64 %fours, 10486
  %fours_down = lshr i64 %fours_scaled, 20
  %hundreds = and i64 %fours_down, 545460846719
  %hundreds_part = mul nuw nsw i64 %hundreds, 100
  %under_hundred = sub nuw nsw i64 %fours, %hundreds_part
  %under_hundred_lane = shl nuw nsw i64 %under_hundred, 16
  %twos = or disjoint i64 %hundreds, %under_hundred_lane
  %twos_scaled = mul nuw nsw i64 %twos, 103
  %twos_down = lshr i64 %twos_scaled, 10
  %tens = and i64 %twos_down, 4222189076152335
  %tens_part = mul nuw nsw i64 %tens, 10
  %under_ten = sub nuw nsw i64 %twos, %tens_part
  %under_ten_lane = shl nuw nsw i64 %under_ten, 8
  %ones = or disjoint i64 %tens, %under_ten_lane
  %ends = or i64 %ones, 72057594037927936
  %zero_bits = call range(i64 0, 57) i64 @llvm.cttz.i64(i64 %ends, i1 true)
  %blank = and i64 %zero_bits, 56
  %padded = or i64 %ones, 3472328296227680304
  %digits_text = lshr i64 %padded, %blank
  %after_minus = shl i64 %digits_text, 8
  %with_minus = or disjoint i64 %after_minus, 45
  %past_first = lshr i64 %digits_text, 56
  %first = select i1 %negative, i64 %with_minus, i64 %digits_text
  %second = select i1 %negative, i64 %past_first, i64 0
  %blanks = lshr exact i64 %blank, 3
  %sign_length = zext i1 %negative to i64
  %most = add nuw nsw i64 %sign_length, 8
  %length = sub nuw nsw i64 %most, %blanks
  %length_byte = shl nuw nsw i64 %length, 56
  %third = or disjoint i64 %length_byte, -9223372036854775808
  %with_first = insertvalue {HEADER} poison, i64 %first, 0
  %with_second = insertvalue {HEADER} %with_first, i64 %second, 1
  %made = insertvalue {HEADER} %with_second, i64 %third, 2
  ret {HEADER} %made
long:
  %long_made = call {HEADER} @fen_long_int_header(i64 %n)
  ret {HEADER} %long_made
}}

define internal {HEADER} @fen_long_int_header(i64 %n) noinline #0 {{
entry:
  %out = alloca {HEADER}, align 8
  store {HEADER} zeroinitializer, ptr %out
  %negative = icmp slt i64 %n, 0
  %flipped = sub i64 0, %n
  %size = select i1 %negative, i64 %flipped, i64 %n
  %some = or i64 %size, 1
  %zeros = call i64 @llvm.ctlz.i64(i64 %some, i1 true)
  %bits = sub nuw nsw i64 64, %zeros
  %scaled = mul nuw nsw i64 %bits, 1233
  %guess = lshr i64 %scaled, 12
  %power_at = getelementptr inbounds [20 x i64], ptr @fen_pow10, i64 0, i64 %guess
  %power = load i64, ptr %power_at
  %below = icmp ult i64 %size, %power
  %less = zext i1 %below to i64
  %counted = sub i64 %guess, %less
  %digits_or_none = add i64 %counted, 1
  %no_digits = icmp eq i64 %digits_or_none, 0
  %digits = select i1 %no_digits, i64 1, i64 %digits_or_none
  %sign = zext i1 %negative to i64
  %length = add nuw nsw i64 %digits, %sign
  br i1 %negative, label %minus, label %pairs
minus:
  store i8 45, ptr %out
  br label %pairs
pairs:
  %left = phi i64 [ %size, %entry ], [ %size, %minus ], [ %rest, %pair ]
  %end = phi i64 [ %length, %entry ], [ %length, %minus ], [ %pair_at, %pair ]
  %more = icmp uge i64 %left, 100
  br i1 %more, label %pair, label %last
pair:
  %rest = udiv i64 %left, 100
  %hundreds = mul i64 %rest, 100
  %two = sub i64 %left, %hundreds
  %pair_at = sub i64 %end, 2
  %two_at = shl nuw nsw i64 %two, 1
  %from = getelementptr inbounds i8, ptr @fen_digit_pairs, i64 %two_at
  %both = load i16, ptr %from, align 1
  %to = getelementptr inbounds i8, ptr %out, i64 %pair_at
  store i16 %both, ptr %to, align 1
  br label %pairs
last:
  %tens = icmp uge i64 %left, 10
  br i1 %tens, label %last_two, label %last_one
last_two:
  %last_at = sub i64 %end, 2
  %last_pair_at = shl nuw nsw i64 %left, 1
  %last_from = getelementptr inbounds i8, ptr @fen_digit_pairs, i64 %last_pair_at
  %last_both = load i16, ptr %last_from, align 1
  %last_to = getelementptr inbounds i8, ptr %out, i64 %last_at
  store i16 %last_both, ptr %last_to, align 1
  br label %tagged
last_one:
  %one_at = sub i64 %end, 1
  %narrow = trunc i64 %left to i8
  %digit = add i8 %narrow, 48
  %one_to = getelementptr inbounds i8, ptr %out, i64 %one_at
  store i8 %digit, ptr %one_to
  br label %tagged
tagged:
  %tag = or i64 %length, 128
  %tag_byte = trunc i64 %tag to i8
  %tag_at = getelementptr inbounds i8, ptr %out, i64 23
  store i8 %tag_byte, ptr %tag_at
  %written = load {HEADER}, ptr %out
  ret {HEADER} %written
}}

"
            ),
        );
    }

    /// A new string with a `u64`'s or an `f32`'s text: unsigned, or the shortest that reads back
    /// as the same `f32`.
    fn sized_text(&mut self, value: &str, kind: &Kind) -> String {
        let (call, ty) = if *kind == Kind::U64 { ("u64", "i64") } else { ("f32", "double") };
        self.declare(&format!("declare ptr @fennec_{call}_text({ty}) nounwind"));
        let text = self.temp();
        self.line(&format!("{text} = call ptr @fennec_{call}_text({ty} {value})"));
        text
    }

    /// `str(value)`.
    pub(crate) fn text_of_value(&mut self, dest: LocalId, value: &Operand, span: Span) -> Result<(), String> {
        let (held, kind) = self.operand(value)?;
        let temp = self.temp();
        if kind == Kind::Int {
            let made = self.int_header(&held);
            return self.assign(dest, &made);
        }
        if matches!(kind, Kind::Float | Kind::U64 | Kind::F32) {
            let (call, ty) = match kind {
                Kind::U64 => ("u64", "i64"),
                Kind::F32 => ("f32", "double"),
                _ => ("float", "double"),
            };
            let header = crate::headers::HEADER;
            self.declare(&format!(
                "declare void @fennec_{call}_header(ptr sret({header}) align 8, {ty}) nounwind"
            ));
            let place = self.place_for_text();
            self.line(&format!(
                "call void @fennec_{call}_header(ptr sret({header}) align 8 {place}, {ty} {held})"
            ));
            self.line(&format!("{temp} = load {header}, ptr {place}"));
            return self.assign(dest, &temp);
        }
        match kind {
            Kind::Int => {
                self.declare("declare ptr @fennec_int_text(i64) nounwind");
                self.line(&format!("{temp} = call ptr @fennec_int_text(i64 {held})"));
            }
            Kind::Float => {
                self.declare("declare ptr @fennec_float_text(double) nounwind");
                self.line(&format!("{temp} = call ptr @fennec_float_text(double {held})"));
            }
            Kind::U64 | Kind::F32 => {
                let text = self.sized_text(&held, &kind);
                return self.assign(dest, &text);
            }
            Kind::Str => {
                self.retain_value(&held, &Kind::Str);
                return self.assign(dest, &held);
            }
            _ => {
                let text = self.piece(value, None, span)?;
                let text = self.text_value(&text);
                return self.assign(dest, &text);
            }
        }
        let temp = self.text_value(&temp);
        self.assign(dest, &temp)
    }

    /// No case of a `match` took the value. The runtime's message shows it where it can.
    pub(crate) fn no_match(&mut self, value: &Operand, span: Span) -> Result<(), String> {
        let (held, kind) = self.operand(value)?;
        let handle = self.temp();
        match kind {
            Kind::Int => {
                self.declare("declare i64 @fennec_int(i64) nounwind");
                self.line(&format!("{handle} = call i64 @fennec_int(i64 {held})"));
            }
            Kind::Float => {
                self.declare("declare i64 @fennec_float(double) nounwind");
                self.line(&format!("{handle} = call i64 @fennec_float(double {held})"));
            }
            Kind::Str => {
                self.declare("declare i64 @fennec_box_to_value(ptr) nounwind");
                self.on_blocks([&held], |emit, [block]| {
                    emit.line(&format!("{handle} = call i64 @fennec_box_to_value(ptr {block})"));
                });
            }
            Kind::List(_) | Kind::Boxed(_) => {
                self.declare("declare i64 @fennec_box_to_value(ptr) nounwind");
                self.line(&format!("{handle} = call i64 @fennec_box_to_value(ptr {held})"));
            }
            Kind::Bool => {
                self.declare("declare i64 @fennec_bool(i8) nounwind");
                let byte = self.temp();
                self.line(&format!("{byte} = zext i1 {held} to i8"));
                self.line(&format!("{handle} = call i64 @fennec_bool(i8 {byte})"));
            }
            // The checker has shown a `match` takes every value, so nothing's shown: what these are
            // made of was told apart, as an enum's cases or the parts of a tuple are.
            _ => {
                self.declare("declare void @fennec_no_case(i64, i64) #1");
                let (from, to) = self.place_in_source(span);
                self.line(&format!("call void @fennec_no_case(i64 {from}, i64 {to})"));
                self.next_check(span, None);
                let failed = self.failed_exit();
                self.line(&failed);
                return Ok(());
            }
        }
        self.declare("declare void @fennec_no_match(i64, i64, i64) #1");
        let (from, to) = self.place_in_source(span);
        self.line(&format!("call void @fennec_no_match(i64 {handle}, i64 {from}, i64 {to})"));
        // A match the checker saw covers everything, so this is never a check of the program's.
        self.next_check(span, None);
        let failed = self.failed_exit();
        self.line(&failed);
        Ok(())
    }

    /// A builtin on strings.
    pub(crate) fn text_builtin(
        &mut self,
        dest: Option<LocalId>,
        name: &str,
        args: &[Operand],
        span: Span,
    ) -> Result<(), String> {
        if let (Some(dest), Some(first)) = (dest, args.first()) {
            match name {
                "str.len" => {
                    let (text, _) = self.operand(first)?;
                    let length = self.header_chars(&text);
                    return self.assign(dest, &length);
                }
                "str.code" => {
                    let (text, _) = self.operand(first)?;
                    let known = self.known_text(first, &text, span);
                    return self.header_code(dest, &text, known, span);
                }
                _ => {}
            }
        }
        let mut made = Vec::new();
        let result = self.text_builtin_on(dest, name, args, span, &mut made);
        for (block, owned) in &made {
            self.let_go_text_block(block, owned);
        }
        result
    }

    /// The string a slice is of and the slice's two ends, when `operand` is a slice read where it
    /// is (`slice_ranges`): never made, its call reads that range of the string. `None` for any
    /// other operand.
    pub(crate) fn slice_range(&mut self, operand: &Operand) -> Result<Option<SliceRange>, String> {
        let Operand::Local(local) = operand else { return Ok(None) };
        let Some(range) = self.known.slice_ranges.get(&local.0).cloned() else { return Ok(None) };
        let [text, from, to] = self.slice_place(&range)?;
        let words = [0, 1, 2].map(|at| self.header_word(&text, at));
        Ok(Some(SliceRange { text, words, ends: [from, to] }))
    }

    /// A string operand as a block: with headers, one made for this call is kept in `made`, to
    /// be let go of after.
    fn block_operand(
        &mut self,
        operand: &Operand,
        made: &mut Vec<(String, String)>,
    ) -> Result<String, String> {
        let (value, kind) = self.operand(operand)?;
        if kind != Kind::Str {
            return Ok(value);
        }
        let (block, owned) = self.text_block(&value);
        made.push((block.clone(), owned));
        Ok(block)
    }

    fn text_builtin_on(
        &mut self,
        dest: Option<LocalId>,
        name: &str,
        args: &[Operand],
        span: Span,
        made: &mut Vec<(String, String)>,
    ) -> Result<(), String> {
        let first = args.first();
        match name {
            "str.len" => {
                let text = self.block_operand(first.ok_or("no argument")?, made)?;
                let (at, length) = (self.temp(), self.temp());
                self.line(&format!("{at} = getelementptr inbounds i8, ptr {text}, i64 {TEXT_CHARS}"));
                self.load_length(&length, &at);
                self.assign(dest.ok_or("no result")?, &length)
            }
            "str" => self.text_of_value(dest.ok_or("no result")?, first.ok_or("no argument")?, span),
            // The value as it shows inside another: text in quotes, and a failure as it is.
            "repr" => {
                let (value, kind) = self.operand(first.ok_or("no argument")?)?;
                let text = self.shown_text(&value, &kind)?;
                let text = self.text_value(&text);
                self.assign(dest.ok_or("no result")?, &text)
            }
            "str.code" => {
                // One byte of ASCII is its own code; anything else goes to the runtime, which
                // also fails for a string that isn't one character.
                let text = self.block_operand(first.ok_or("no argument")?, made)?;
                let bytes_at = self.offset(&text, TEXT_BYTES.unsigned_abs());
                let (bytes, one) = (self.temp(), self.temp());
                self.load_length(&bytes, &bytes_at);
                self.line(&format!("{one} = icmp eq i64 {bytes}, 1"));
                let (quick, slow, joined) = (self.label("byte"), self.label("code"), self.label("coded"));
                self.line(&format!("br i1 {one}, label %{quick}, label %{slow}, !prof !8"));
                self.start_block(&quick);
                let start = self.offset(&text, TEXT.unsigned_abs());
                let (byte, wide) = (self.temp(), self.temp());
                self.line(&format!("{byte} = load i8, ptr {start}"));
                self.line(&format!("{wide} = zext i8 {byte} to i64"));
                self.line(&format!("br label %{joined}"));
                self.start_block(&slow);
                self.declare("declare i64 @fennec_str_code(ptr, i64, i64) nounwind");
                let (from, to) = self.place_in_source(span);
                let counted = self.temp();
                self.line(&format!(
                    "{counted} = call i64 @fennec_str_code(ptr {text}, i64 {from}, i64 {to})"
                ));
                self.leave_if_failed();
                let slow_end = self.current.clone();
                self.line(&format!("br label %{joined}"));
                self.start_block(&joined);
                let code = self.temp();
                self.line(&format!("{code} = phi i64 [ {wide}, %{quick} ], [ {counted}, %{slow_end} ]"));
                self.assign(dest.ok_or("no result")?, &code)
            }
            "str.contains" => {
                let (text, part) = (first.ok_or("no argument")?, args.get(1).ok_or("no argument")?);
                let found = if let ((text, Kind::Str), (part, Kind::Str)) =
                    (self.operand(text)?, self.operand(part)?)
                {
                    self.headers_contain(&part, &text)
                } else {
                    let text = self.block_operand(text, made)?;
                    let part = self.block_operand(part, made)?;
                    self.string_binary(BinOp::In, (&part, &text))?
                };
                self.assign(dest.ok_or("no result")?, &found)
            }
            "str.join" => {
                let separator = self.block_operand(first.ok_or("no argument")?, made)?;
                let (list, kind) = self.operand(args.get(1).ok_or("no argument")?)?;
                // Pieces kept as the string they're joined into are that string.
                if kind == Kind::Str {
                    self.retain(&list);
                    return self.assign(dest.ok_or("no result")?, &list);
                }
                if kind == Kind::TextBlock {
                    let header = self.text_from_borrowed_block(&list);
                    return self.assign(dest.ok_or("no result")?, &header);
                }
                self.declare("declare ptr @fennec_str_join(ptr, ptr) nounwind");
                let temp = self.temp();
                self.line(&format!("{temp} = call ptr @fennec_str_join(ptr {separator}, ptr {list})"));
                let temp = self.text_value(&temp);
                self.assign(dest.ok_or("no result")?, &temp)
            }
            // `strip(chars)` and its sides, as `loop_builtin` takes the ones with no characters
            // given: the runtime's own code, giving the text itself back when nothing comes off.
            "str.strip" | "str.lstrip" | "str.rstrip" => {
                let which = match name {
                    "str.lstrip" => 1,
                    "str.rstrip" => 2,
                    _ => 0,
                };
                let text = self.block_operand(first.ok_or("no argument")?, made)?;
                let chars = self.block_operand(args.get(1).ok_or("no characters")?, made)?;
                self.declare("declare ptr @fennec_str_strip_chars(ptr, ptr, i64) nounwind");
                let stripped = self.temp();
                self.line(&format!(
                    "{stripped} = call ptr @fennec_str_strip_chars(ptr {text}, ptr {chars}, i64 {which})"
                ));
                let stripped = self.text_value(&stripped);
                self.assign(dest.ok_or("no result")?, &stripped)
            }
            // The runtime's own code: a new block owned once.
            "str.upper" | "str.lower" | "str.replace" => {
                let mut texts = Vec::with_capacity(args.len());
                for arg in args {
                    texts.push(format!("ptr {}", self.block_operand(arg, made)?));
                }
                let symbol = name.replace('.', "_");
                let params = vec!["ptr"; texts.len()].join(", ");
                self.declare(&format!("declare ptr @fennec_{symbol}({params}) nounwind"));
                let new = self.temp();
                self.line(&format!("{new} = call ptr @fennec_{symbol}({})", texts.join(", ")));
                let new = self.text_value(&new);
                self.assign(dest.ok_or("no result")?, &new)
            }
            "str.find" => {
                let at = self.temp();
                let range = self.slice_range(first.ok_or("no argument")?)?;
                if let Some(SliceRange { text, words: [t0, t1, t2], ends: [from, to] }) = range {
                    // A slice's range of a string in a block, read where it is; an inline string's,
                    // sliced natively as before, where a call costs more than the slice.
                    let (part, _) = self.operand(args.get(1).ok_or("no argument")?)?;
                    let [p0, p1, p2] = [0, 1, 2].map(|at| self.header_word(&part, at));
                    self.declare(
                        "declare i64 @fennec_str_find_range(i64, i64, i64, i64, i64, i64, i64, i64) nounwind",
                    );
                    self.declare(
                        "declare i64 @fennec_str_find_header(i64, i64, i64, i64, i64, i64) nounwind",
                    );
                    let in_block = self.header_in_block(&text);
                    let (long, short, joined) =
                        (self.label("find_range"), self.label("find_inline"), self.label("found_at"));
                    self.line(&format!("br i1 {in_block}, label %{long}, label %{short}"));
                    self.start_block(&long);
                    let long_at = self.temp();
                    self.line(&format!(
                        "{long_at} = call i64 @fennec_str_find_range(i64 {t0}, i64 {t1}, i64 {t2}, i64 {from}, i64 {to}, i64 {p0}, i64 {p1}, i64 {p2})"
                    ));
                    let long_end = self.current.clone();
                    self.line(&format!("br label %{joined}"));
                    self.start_block(&short);
                    let sliced = self.header_slice(&text, (&from, &to), span);
                    let [s0, s1, s2] = [0, 1, 2].map(|at| self.header_word(&sliced, at));
                    let short_at = self.temp();
                    self.line(&format!(
                        "{short_at} = call i64 @fennec_str_find_header(i64 {s0}, i64 {s1}, i64 {s2}, i64 {p0}, i64 {p1}, i64 {p2})"
                    ));
                    self.release_text(&sliced);
                    let short_end = self.current.clone();
                    self.line(&format!("br label %{joined}"));
                    self.start_block(&joined);
                    self.line(&format!(
                        "{at} = phi i64 [ {long_at}, %{long_end} ], [ {short_at}, %{short_end} ]"
                    ));
                } else {
                    // Both go as their headers' words, so neither is made a block first.
                    let (text, _) = self.operand(first.ok_or("no argument")?)?;
                    let (part, _) = self.operand(args.get(1).ok_or("no argument")?)?;
                    let [t0, t1, t2] = [0, 1, 2].map(|at| self.header_word(&text, at));
                    let [p0, p1, p2] = [0, 1, 2].map(|at| self.header_word(&part, at));
                    self.declare(
                        "declare i64 @fennec_str_find_header(i64, i64, i64, i64, i64, i64) nounwind",
                    );
                    self.line(&format!(
                        "{at} = call i64 @fennec_str_find_header(i64 {t0}, i64 {t1}, i64 {t2}, i64 {p0}, i64 {p1}, i64 {p2})"
                    ));
                }
                // -1 when it isn't there, which is `None`.
                let dest = dest.ok_or("no result")?;
                let kind = self.kind_of(dest)?.clone();
                let ((some, fields), (none, _)) =
                    (self.case_of(&kind, "Some")?, self.case_of(&kind, "None")?);
                let offset = fields.first().map(|(_, offset, _)| *offset).ok_or("no field in `Some`")?;
                let (found, number, value) = (self.temp(), self.temp(), self.temp());
                self.line(&format!("{found} = icmp sge i64 {at}, 0"));
                self.line(&format!("{number} = select i1 {found}, i64 {some}, i64 {none}"));
                self.line(&format!("{value} = select i1 {found}, i64 {at}, i64 0"));
                let (slot, memory) = (self.slot(dest), kind.memory(self.module.layouts));
                self.line(&format!("store {memory} zeroinitializer, ptr {slot}"));
                self.line(&format!("store i64 {number}, ptr {slot}"));
                let place = self.offset(&slot, offset);
                self.line(&format!("store i64 {value}, ptr {place}"));
                Ok(())
            }
            // Where the next separator starts from byte `at`, or the text's length when there's
            // none: where the part a loop over a `split` takes next ends. Both go as their
            // headers' words, only read, so neither is made a block first. A separator written as
            // one ASCII letter is one byte, looked for here.
            "str.split_at" => {
                let (text, _) = self.operand(first.ok_or("no argument")?)?;
                if let Some(Operand::Str(separator)) = args.get(1)
                    && let [byte @ 0..0x80] = separator.as_bytes()
                {
                    let (at, _) = self.operand(args.get(2).ok_or("no place")?)?;
                    let end = self.byte_from(&text, *byte, &at);
                    return self.assign(dest.ok_or("no result")?, &end);
                }
                let (separator, _) = self.operand(args.get(1).ok_or("no separator")?)?;
                let (at, _) = self.operand(args.get(2).ok_or("no place")?)?;
                let [t0, t1, t2] = [0, 1, 2].map(|word| self.header_word(&text, word));
                let [s0, s1, s2] = [0, 1, 2].map(|word| self.header_word(&separator, word));
                self.declare(
                    "declare i64 @fennec_str_split_at_header(i64, i64, i64, i64, i64, i64, i64) nounwind",
                );
                let end = self.temp();
                self.line(&format!(
                    "{end} = call i64 @fennec_str_split_at_header(i64 {t0}, i64 {t1}, i64 {t2}, i64 {s0}, i64 {s1}, i64 {s2}, i64 {at})"
                ));
                self.assign(dest.ok_or("no result")?, &end)
            }
            // With no separator, on runs of spaces. An empty one fails. Headers go to the runtime
            // as their words, so neither is made a block first; three zeros, which no header is,
            // say there's no separator.
            "str.split" => {
                let range = self.slice_range(first.ok_or("no argument")?)?;
                let [s0, s1, s2] = match args.get(1) {
                    Some(separator) => {
                        let (separator, _) = self.operand(separator)?;
                        [0, 1, 2].map(|at| self.header_word(&separator, at))
                    }
                    None => ["0".to_owned(), "0".to_owned(), "0".to_owned()],
                };
                self.declare(
                    "declare ptr @fennec_str_split_header(i64, i64, i64, i64, i64, i64, i64, i64) nounwind",
                );
                let (from, to) = self.place_in_source(span);
                let parts = self.temp();
                if let Some(SliceRange { text, words: [t0, t1, t2], ends: [start, end] }) = range {
                    // A slice's range of a string in a block, split where it is; an inline
                    // string's, sliced natively as before, where a call costs more than the slice.
                    self.declare(
                        "declare ptr @fennec_str_split_range(i64, i64, i64, i64, i64, i64, i64, i64, i64, i64) nounwind",
                    );
                    let in_block = self.header_in_block(&text);
                    let (long, short, joined) =
                        (self.label("split_range"), self.label("split_inline"), self.label("split_made"));
                    self.line(&format!("br i1 {in_block}, label %{long}, label %{short}"));
                    self.start_block(&long);
                    let long_parts = self.temp();
                    self.line(&format!(
                        "{long_parts} = call ptr @fennec_str_split_range(i64 {t0}, i64 {t1}, i64 {t2}, i64 {start}, i64 {end}, i64 {s0}, i64 {s1}, i64 {s2}, i64 {from}, i64 {to})"
                    ));
                    let long_end = self.current.clone();
                    self.line(&format!("br label %{joined}"));
                    self.start_block(&short);
                    let sliced = self.header_slice(&text, (&start, &end), span);
                    let [h0, h1, h2] = [0, 1, 2].map(|at| self.header_word(&sliced, at));
                    let short_parts = self.temp();
                    self.line(&format!(
                        "{short_parts} = call ptr @fennec_str_split_header(i64 {h0}, i64 {h1}, i64 {h2}, i64 {s0}, i64 {s1}, i64 {s2}, i64 {from}, i64 {to})"
                    ));
                    self.release_text(&sliced);
                    let short_end = self.current.clone();
                    self.line(&format!("br label %{joined}"));
                    self.start_block(&joined);
                    self.line(&format!(
                        "{parts} = phi ptr [ {long_parts}, %{long_end} ], [ {short_parts}, %{short_end} ]"
                    ));
                } else {
                    let (text, _) = self.operand(first.ok_or("no argument")?)?;
                    let [t0, t1, t2] = [0, 1, 2].map(|at| self.header_word(&text, at));
                    self.line(&format!(
                        "{parts} = call ptr @fennec_str_split_header(i64 {t0}, i64 {t1}, i64 {t2}, i64 {s0}, i64 {s1}, i64 {s2}, i64 {from}, i64 {to})"
                    ));
                }
                self.leave_if_failed();
                self.assign(dest.ok_or("no result")?, &parts)
            }
            other => Err(format!("it calls `{other}`, which the compiler can't build yet")),
        }
    }
}

/// One piece of an f-string, read where it is: where its bytes start, how many there are, how
/// many characters they make, and what was made for it to let go of once it's written.
#[derive(Clone)]
struct Piece {
    from: String,
    size: String,
    chars: String,
    owned: Option<Owned>,
}

/// What's known of a text while compiling.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Known {
    Nothing,
    /// It's inline and all ASCII, as an int's text is, so its characters are its bytes.
    Ascii,
    /// It's one character, so it's inline.
    Character,
}

/// How much room a text's block is made with.
#[derive(Clone, Copy)]
pub(crate) enum Room {
    /// What its bytes take.
    Exact,
    /// Twice that, for a text that's being added to.
    ToGrow,
}

/// What an f-string's piece made to be read from.
#[derive(Clone)]
pub(crate) enum Owned {
    Header(String),
    Block(String),
}

/// A slice read where it is (see `Emit::slice_range`): the string it's of, that string's header's
/// words, and the slice's two ends as slicing reads them.
pub(crate) struct SliceRange {
    text: String,
    words: [String; 3],
    ends: [String; 2],
}

#[cfg(test)]
mod tests {
    fn text_of(source: &str, function: &str) -> Result<String, String> {
        let mut module = fennec_syntax::parse(source).map_err(|err| format!("{err:?}"))?;
        let checked = fennec_check::check_and_resolve(&mut module).map_err(|err| format!("{err:?}"))?;
        let (units, _, _) = crate::emit(&fennec_ir::lower(&module, &checked))?;
        units
            .into_iter()
            .find(|unit| unit.function == function)
            .map(|unit| unit.text)
            .ok_or_else(|| format!("no unit for `{function}`"))
    }

    /// A function adding `text` to a list that's then joined, which goes straight on the end of the
    /// one string: what's made for it.
    fn joined(text: &str) -> Result<String, String> {
        let source = format!(
            "def joined(names: list[str], share: float) -> str:\n    mut parts: list[str] = []\n    for at, name in enumerate(names):\n        parts.append({text})\n        parts.append(str(share))\n    return \"\".join(parts)\n\ndef main(stdout: Stdout):\n    stdout.print(joined([\"x\", \"y\"], share=0.5))\n"
        );
        text_of(&source, "joined")
    }

    /// An f-string of a few short literals, strings and ints is put on the end of a longer text in
    /// one step. One with anything else in it, or a literal longer than a header holds, goes on a
    /// part at a time. Both print the same, so only what's made for them tells which it was.
    #[test]
    fn an_f_string_of_short_parts_goes_on_the_end_of_a_text_in_one_step() -> Result<(), String> {
        let (fits, long) = ("a".repeat(23), "a".repeat(24));
        for (text, together) in [
            ("f\"a{at}b{name}\"".to_owned(), true),
            (format!("f\"{fits}{{at}}\""), true),
            (format!("f\"{long}{{at}}\""), false),
            ("f\"a{at}b{share}\"".to_owned(), false),
            ("f\"a{at:,}b{name}\"".to_owned(), false),
        ] {
            let made = joined(&text)?;
            assert_eq!(made.contains("label %together"), together, "{text}: {made}");
        }
        Ok(())
    }

    /// A string or an int in an f-string is read as a header, with no block made for it.
    #[test]
    fn a_string_or_an_int_in_an_f_string_takes_no_block_of_its_own() -> Result<(), String> {
        let source = "def made(n: int, name: str) -> str:\n    return f\"{n} {name}\"\n\ndef main(stdout: Stdout):\n    stdout.print(made(1, name=\"z\"))\n";
        let made = text_of(source, "made")?;
        assert!(made.contains("@fen_int_header("), "{made}");
        for block in ["call ptr @fennec_text_block(", "call ptr @fennec_int_text("] {
            crate::absent::assert_absent(&made, block, &made);
        }
        Ok(())
    }
}
