//! Generators, as the IR builds them: a block holding where it stopped, its item and the locals
//! it keeps, and a function that runs it on to its next item, whose address is in the block.
//! Every generator's block starts the same way, so a loop reads one without knowing which it is.

use fennec_check::Type;
use fennec_ir::{GeneratorDef, InstKind, LocalId, Operand, slot};
use fennec_rt::embed::layout::{FIELDS, GEN_FAILURE, GEN_ITEM, GEN_PC, GEN_RESUME, GEN_STARTED};
use fennec_syntax::Span;

use crate::emit::{Emit, symbol};
use crate::kinds::Kind;

/// Where a word of the header is, from the block's start.
fn header(offset: i32) -> u32 {
    offset.unsigned_abs()
}

impl<'p> Emit<'_, '_, 'p> {
    /// The generator this function runs or closes, when `generator` is that one: its block
    /// comes first. Any other generator it reads is only known by its header.
    fn own_generator(&self, generator: &Operand) -> Option<&'p GeneratorDef> {
        if *generator != Operand::Local(LocalId(0)) {
            return None;
        }
        let def = self.module.generator(&self.function.name)?;
        (def.resume == self.function.name || def.abandon.as_deref() == Some(self.function.name.as_str()))
            .then_some(def)
    }

    /// How a slot is held, and where it is from the block's start. The header's slots are the
    /// same in every generator; the locals it keeps are only known to its own functions.
    fn slot_place(
        &self,
        def: Option<&GeneratorDef>,
        generator: &Operand,
        number: usize,
    ) -> Result<(Kind, u32), String> {
        match number {
            slot::PC => return Ok((Kind::Int, header(GEN_PC))),
            slot::STARTED => return Ok((Kind::Bool, header(GEN_STARTED))),
            // What it failed with is a block of its own, as a slot is one word in every generator.
            slot::FAILURE => return Ok((Kind::Int, header(GEN_FAILURE))),
            slot::ITEM => {
                let item = if let Some(def) = def {
                    def.item.clone()
                } else {
                    let Operand::Local(local) = generator else {
                        return Err("a generator that isn't a local".to_owned());
                    };
                    match self.function.locals.get(local.0).map(|local| &local.ty) {
                        Some(Type::Iterator(item, _)) => (**item).clone(),
                        _ => return Err("a generator whose items aren't known".to_owned()),
                    }
                };
                return Ok((self.module.kind(&item)?, header(GEN_ITEM)));
            }
            _ => {}
        }
        let def = def.ok_or("it reads a generator's locals from outside it")?;
        let at = number - slot::LOCALS;
        let ty = def.slots.get(at).ok_or("no such slot")?;
        let id = self.module.layouts.id(&def.name).ok_or("a generator with no layout")?;
        let layout = self.module.layouts.get(id).ok_or("a generator with no layout")?;
        let name = format!("\0slot{at}");
        let field = layout.fields.iter().find(|field| field.name == name).ok_or("no such slot")?;
        Ok((self.module.kind(ty)?, field.offset + header(FIELDS)))
    }

    pub(crate) fn make_generator(
        &mut self,
        dest: LocalId,
        generator: &str,
        args: &[(usize, Operand)],
    ) -> Result<(), String> {
        let def = self.module.generator(generator).ok_or("no such generator")?;
        // A closure outside the runtime's table can't be in a block of its.
        if !self.module.reads.runtime_closures() && def.slots.iter().any(|ty| matches!(ty, Type::Arrow(..))) {
            return Err("it keeps a closure in a generator, which the compiler can't build yet".to_owned());
        }
        let id = self.module.layouts.id(&def.name).ok_or("a generator with no layout")?;
        let resume = self.module.function_named(&def.resume)?;
        self.module.declare_call(resume)?;
        let block = self.new_block(id)?;
        let at = self.offset(&block, header(GEN_RESUME));
        self.line(&format!("store ptr {}, ptr {at}", symbol(&def.resume)));
        for (number, value) in args {
            let (kind, offset) = self.slot_place(Some(def), value, *number)?;
            let at = self.offset(&block, offset);
            self.fill(&kind, value, &at, "")?;
        }
        self.assign(dest, &block)
    }

    pub(crate) fn get_slot(
        &mut self,
        dest: LocalId,
        generator: &Operand,
        number: usize,
    ) -> Result<(), String> {
        let (kind, offset) = self.slot_place(self.own_generator(generator), generator, number)?;
        let (block, _) = self.operand(generator)?;
        let at = self.offset(&block, offset);
        if number == slot::FAILURE {
            return self.read_failure(dest, &at);
        }
        if number >= slot::LOCALS {
            return self.take_kept(dest, &kind, &at);
        }
        self.read_into(dest, &kind, &at, "")
    }

    /// Takes a local a generator kept across a `yield` out of its slot, as it goes on: every one
    /// that's needed again is kept again at the next. Read with an owner more, a list had two while
    /// the generator ran, so the first change to it after each `yield` copied it all.
    fn take_kept(&mut self, dest: LocalId, kind: &Kind, at: &str) -> Result<(), String> {
        let as_held = self.kind_of(dest)? == kind;
        // The workers of a `parallel` stream read its list and its function from here until it ends.
        let streams =
            self.function.blocks.iter().flat_map(|block| &block.insts).any(
                |inst| matches!(&inst.kind, InstKind::Builtin { name, .. } if name == "parallel.stream"),
            );
        if !as_held || streams || self.known.is_borrowed(dest) || self.known.is_taken(dest) {
            return self.read_into(dest, kind, at, "");
        }
        if kind.in_memory() {
            if self.inline_parts(kind).is_empty() {
                return self.read_into(dest, kind, at, "");
            }
            self.assign_memory_owned(dest, at)?;
        } else if kind.counted() {
            let value = self.load_field(kind, at, "");
            self.assign(dest, &value)?;
        } else {
            return self.read_into(dest, kind, at, "");
        }
        let zero = self.zero_line(kind, at);
        self.line(&zero);
        Ok(())
    }

    /// Lets go of a generator made for a loop as the loop ends, which closes what it's holding if
    /// it stopped partway.
    pub(crate) fn let_go_of_generator(&mut self, generator: LocalId) {
        let (slot, held) = (self.slot(generator), self.temp());
        self.line(&format!("{held} = load ptr, ptr {slot}"));
        self.line(&format!("store ptr null, ptr {slot}"));
        self.release(&held);
    }

    /// What a generator failed with, from the block its slot holds the address of.
    fn read_failure(&mut self, dest: LocalId, at: &str) -> Result<(), String> {
        let kind = self.kind_of(dest)?.clone();
        let block = self.temp();
        self.line(&format!("{block} = load ptr, ptr {at}"));
        if kind.in_memory() {
            let fields = self.offset(&block, crate::lists::FIELDS_OFFSET);
            return self.read_into(dest, &kind, &fields, "");
        }
        self.retain_value(&block, &kind);
        self.assign(dest, &block)
    }

    /// Puts what a generator failed with in a block its slot holds the address of. It stays there
    /// for whatever asks, however many times, and is let go of with the generator: the slot is one
    /// of its owners, which the generator's layout says.
    fn write_failure(&mut self, value: &Operand, at: &str) -> Result<(), String> {
        let (value, kind) = self.operand(value)?;
        let block = match kind {
            Kind::Struct(id) | Kind::Enum(id) => {
                let block = self.new_block(id)?;
                let fields = self.offset(&block, crate::lists::FIELDS_OFFSET);
                self.store_field(&kind, &value, &fields, "");
                self.retain_inline(&kind, &fields);
                block
            }
            _ if kind.counted() => {
                self.retain_value(&value, &kind);
                value
            }
            other => {
                return Err(format!("a generator fails with a {other}, which the compiler can't build yet"));
            }
        };
        self.line(&format!("store ptr {block}, ptr {at}"));
        Ok(())
    }

    /// Ends this generator, from the function that runs it on, with `failure`, a block it owns: the
    /// slot takes it, as `write_failure` leaves it, and no item comes.
    pub(crate) fn end_generator_failed(&mut self, failure: &str) -> Result<(), String> {
        let (generator, _) = self.operand(&Operand::Local(LocalId(0)))?;
        let at = self.offset(&generator, header(GEN_FAILURE));
        self.line(&format!("store ptr {failure}, ptr {at}"));
        let at = self.offset(&generator, header(GEN_PC));
        self.line(&format!("store i64 {}, ptr {at}", slot::FAILED));
        self.line("ret i1 false");
        Ok(())
    }

    /// The slot gets an owner of the value, and lets go of what it held.
    pub(crate) fn set_slot(
        &mut self,
        generator: &Operand,
        number: usize,
        value: &Operand,
    ) -> Result<(), String> {
        let (kind, offset) = self.slot_place(self.own_generator(generator), generator, number)?;
        if number == slot::FAILURE {
            let (block, _) = self.operand(generator)?;
            let at = self.offset(&block, offset);
            return self.write_failure(value, &at);
        }
        let (value, fresh) = self.value_for(value, &kind)?;
        let (block, _) = self.operand(generator)?;
        let at = self.offset(&block, offset);
        if kind.counted() {
            if !fresh {
                self.retain_value(&value, &kind);
            }
            let (old, text) = (self.temp(), self.text_of(&kind));
            self.line(&format!("{old} = load {text}, ptr {at}"));
            self.line(&format!("store {text} {value}, ptr {at}"));
            self.release_kind(&old, &kind);
        } else {
            // A slot owns what it holds, as a field does, and reading it takes an owner more: so
            // what an inline value held before goes, and what it holds now gets an owner of the
            // slot's. Without it the local it came from, let go of as the generator stops at its
            // `yield`, took the slot's owner too, and a struct's text yielded was freed under it.
            self.release_inline(&kind, &at);
            self.store_field(&kind, &value, &at, "");
            // A value made for this already has its owner here (#2833).
            if !fresh {
                self.retain_inline(&kind, &at);
            }
        }
        Ok(())
    }

    /// Runs a generator on to its next item: directly when the IR knows which it is, or through
    /// its block. Either way the flag comes back, as every generator's function takes it.
    pub(crate) fn resume(
        &mut self,
        dest: LocalId,
        generator: &Operand,
        known: Option<&str>,
        span: Span,
    ) -> Result<(), String> {
        let (block, _) = self.operand(generator)?;
        let target = if let Some(name) = known {
            let callee = self.module.function_named(name)?;
            self.module.declare_call(callee)?;
            symbol(name)
        } else {
            let at = self.offset(&block, header(GEN_RESUME));
            // A generator's resume function never changes while it lives.
            let code = self.temp();
            self.line(&format!("{code} = load ptr, ptr {at}, !invariant.load !1"));
            code
        };
        self.check_stack(span);
        let (more, held, failed) = (self.temp(), self.temp(), self.temp());
        self.line(&format!("{more} = call swiftcc i1 {target}(ptr {block}, ptr swifterror %err)"));
        self.line(&format!("{held} = load ptr, ptr %err"));
        self.line(&format!("{failed} = icmp ne ptr {held}, null"));
        self.leave_traced(&failed, span);
        self.assign(dest, &more)
    }

    /// Ends the program with a message the IR wrote: an `assert`, a `where` rule, or a generator
    /// used twice.
    pub(crate) fn stop(&mut self, message: &str, span: Span) {
        let text = self.literal(message);
        self.stop_with(&text, span);
    }

    /// Ends the program with a string's text.
    pub(crate) fn stop_with(&mut self, text: &str, span: Span) {
        self.stop_then(text, span, "");
    }

    /// Ends the program with a string's text, letting go of what `let_go` does once the runtime
    /// has taken the text, as the failure's set.
    pub(crate) fn stop_letting_go(&mut self, text: &str, span: Span, let_go: impl FnOnce(&mut Self)) {
        self.declare("declare void @fennec_stop(ptr, i64, i64) #1");
        let label = self.label("stop");
        let (place, args) = self.span_values(&label, span);
        for line in place.lines() {
            self.line(line.trim_start());
        }
        self.line(&format!("call void @fennec_stop(ptr {text}, {args})"));
        let_go(self);
        // Stopping is what the program says to do, not a check.
        self.next_check(span, None);
        let failed = self.failed_exit();
        self.line(&failed);
    }

    /// Ends the program with a string made for the message, letting go of it once the runtime has
    /// copied its text: a stop in a launched task ends only that task, and the program goes on, so
    /// the string would outlive it (#2170). A literal's block is never freed, so letting go of one
    /// here is nothing.
    pub(crate) fn stop_owned(&mut self, text: &str, span: Span) {
        self.stop_letting_go(text, span, |emit| emit.release_quietly(text));
    }

    /// Ends the program with a string's text, doing `then` once the failure's set.
    pub(crate) fn stop_then(&mut self, text: &str, span: Span, then: &str) {
        self.declare("declare void @fennec_stop(ptr, i64, i64) #1");
        let label = self.label("stop");
        let (place, args) = self.span_values(&label, span);
        for line in place.lines() {
            self.line(line.trim_start());
        }
        self.line(&format!("call void @fennec_stop(ptr {text}, {args})"));
        if !then.is_empty() {
            self.line(then);
        }
        // Stopping is what the program says to do, not a check.
        self.next_check(span, None);
        let failed = self.failed_exit();
        self.line(&failed);
    }

    /// What `expect` says before the error, giving its reason, and whether it was made here, to be
    /// let go of: one written out is part of a text the program holds from the start.
    fn expected_because(&mut self, reason: &Operand) -> Result<(String, bool), String> {
        const BEFORE: &str = "this was expected to succeed (";
        const AFTER: &str = "), but it failed: ";
        if let Operand::Str(reason) = reason {
            return Ok((self.literal(&format!("{BEFORE}{reason}{AFTER}")), false));
        }
        let (header, _) = self.operand(reason)?;
        let given = self.owned_text_block(&header);
        let (before, after) = (self.literal(BEFORE), self.literal(AFTER));
        let (opened, whole) = (self.temp(), self.temp());
        self.line(&format!("{opened} = call ptr @fennec_str_concat(ptr {before}, ptr {given})"));
        self.line(&format!("{whole} = call ptr @fennec_str_concat(ptr {opened}, ptr {after})"));
        self.release_quietly(&opened);
        self.release_quietly(&given);
        Ok((whole, true))
    }

    /// `result.expect(reason)`: what it holds, or the end of the program, saying why.
    pub(crate) fn expect(
        &mut self,
        dest: Option<LocalId>,
        args: &[Operand],
        span: Span,
    ) -> Result<(), String> {
        let [result, reason] = args else {
            return Err("it calls `expect` without a reason".to_owned());
        };
        let (base, kind) = self.operand(result)?;
        let (number, fields) = self.case_of(&kind, "Err")?;
        let (_, offset, held) = fields.into_iter().find(|(name, ..)| name == "error").ok_or("no error")?;
        let held = held.ok_or("an error the compiler can't build yet")?;
        if !matches!(
            held,
            Kind::Boxed(_) | Kind::Str | Kind::List(_) | Kind::Dict(..) | Kind::Struct(_) | Kind::Enum(_)
        ) {
            return Err(format!(
                "it expects a result whose error is a {held}, which the compiler can't build yet"
            ));
        }
        let fields_at = self.fields_at(&base, &kind);
        let (tag, failed) = (self.temp(), self.temp());
        self.line(&format!("{tag} = load i64, ptr {fields_at}"));
        self.line(&format!("{failed} = icmp eq i64 {tag}, {number}"));
        let (bad, ok) = (self.label("unexpected"), self.label("expected"));
        self.line(&format!("br i1 {failed}, label %{bad}, label %{ok}, !prof !0"));
        self.start_block(&bad);
        self.declare("declare ptr @fennec_str_concat(ptr, ptr) nounwind");
        let at = self.offset(&fields_at, offset);
        let (error, message) = (self.temp(), self.temp());
        // Whether the error's block was made here, to be let go of as it stops.
        let mut made = false;
        // An error in place goes across as a block made of it.
        if let Kind::Struct(id) | Kind::Enum(id) = held {
            let block = self.new_block(id)?;
            let fields = self.offset(&block, crate::lists::FIELDS_OFFSET);
            self.store_field(&held, &at, &fields, "");
            self.retain_inline(&held, &fields);
            self.line(&format!("{error} = getelementptr inbounds i8, ptr {block}, i64 0"));
            made = true;
        } else if held == Kind::Str {
            let header = self.temp();
            self.line(&format!("{header} = load {}, ptr {at}", crate::headers::HEADER));
            let block = self.owned_text_block(&header);
            self.line(&format!("{error} = getelementptr inbounds i8, ptr {block}, i64 0"));
            made = true;
        } else {
            self.line(&format!("{error} = load ptr, ptr {at}"));
        }
        let text = self.text_of_block(&error, &held, |emit| {
            if made {
                emit.release_block(&error, &held);
            }
        });
        let (prefix, prefix_made) = self.expected_because(reason)?;
        self.line(&format!("{message} = call ptr @fennec_str_concat(ptr {prefix}, ptr {text})"));
        // Its notes go under it, a line each.
        let message = self.with_notes_under(&message, &at, &held)?;
        // The runtime copies the message, so what was made for it is let go of before leaving: a
        // stop in a launched task ends only that task, and the program goes on (#2170).
        self.stop_letting_go(&message, span, |emit| {
            emit.release_quietly(&message);
            emit.release_quietly(&text);
            if prefix_made {
                emit.release_quietly(&prefix);
            }
        });
        self.start_block(&ok);
        match dest {
            Some(dest) => self.get_case_field(dest, result, "Ok", "value"),
            None => Ok(()),
        }
    }
}
