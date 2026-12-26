//! Places through a type's own `def []`, as `docs/decisions.md` sets them out. The `ref` form,
//! `def [](ref self, at: int)`, which the parser names `[]mut`, returns a place inside the value,
//! which indexing, `for ref` and a change go straight into. Through the plain form, `def [](self, key)` beside a
//! `def []=(ref self, key, value)`, a change reads the part with `[]`, changes that copy, and
//! writes it back with `[]=` once the change is done: once for `shelf[0].x += 1.0`, and once for
//! a call that changes it, like `shelf[0].shift(0.5)`.

use fennec_check::Type;
use fennec_syntax::{Arg, Expr, ExprKind, FnDef, Span, StmtKind};

use super::calls::{ArgVal, Receiver};
use super::expr::reads_only;
use super::methods::changed_in_place;
use super::{Binding, Flow, Interp, Place, Run, Step, unsupported};
use crate::value::Value;

/// A part read through a type's own `def []` to be changed, held in a hidden local until it's
/// written back through the type's `def []=`.
pub(crate) struct WriteBack {
    /// Where the value whose part it is lies.
    owner: Place,
    /// The type of that value.
    ty: String,
    /// The key the part was read at.
    key: Value,
    /// The hidden local the part is held in while it's changed.
    part: Place,
}

impl WriteBack {
    /// The frame and name of the value whose part it is.
    pub(crate) fn root(&self) -> (usize, String) {
        (self.owner.frame, self.owner.name.clone())
    }
}

/// Whether a method takes `self` as a `ref`.
pub(crate) fn takes_ref_self(def: &FnDef) -> bool {
    def.params.first().is_some_and(|param| param.is_self && param.is_mut)
}

impl Interp {
    /// The place `place[at]` names. Into a list, a tuple, a dict or a `Table` it's one step
    /// more. Through a type's `ref` `def []` it's the place that returns. Through the plain
    /// form it's no place to read, so `None`, and the value is read by calling `[]`; to change,
    /// with `changing`, it's a hidden local holding the part, written back when the change is
    /// done (`settle_write_backs`).
    pub(crate) fn indexed_place(
        &mut self,
        place: Place,
        at: Value,
        changing: bool,
        span: Span,
    ) -> Run<Option<Place>> {
        let own = self.peek_place(&place, span, |held| match held {
            Value::Instance(instance) => Some(instance.ty.clone()),
            _ => None,
        })?;
        let Some(ty) = own else { return Ok(Some(place.then(Step::At(at)))) };
        // A position is an int: a type may have the `ref` form for those beside a plain `def []`
        // for another kind of key, as `Grid` has for `(x, y)`.
        if matches!(at, Value::Int(_))
            && let Some(position) = self.program.method(&ty, "[]mut")
        {
            return self.own_position(place, position, at, span).map(Some);
        }
        let Some(getter) = self.program.method(&ty, "[]") else {
            return unsupported(format!("indexing a {ty}, which has no `def []`"));
        };
        if !changing {
            return Ok(None);
        }
        if self.program.method(&ty, "[]=").is_none() {
            return unsupported(format!("changing part of a {ty}, which has no `def []=`"));
        }
        let given = vec![ArgVal::Value(None, at.clone())];
        let part = self.call_def(getter, None, Some(Receiver::Place(place.clone())), given, span)?;
        self.parts_read += 1;
        let name = format!("\0part{}", self.parts_read);
        self.bind(&name, part)?;
        let held = Place { frame: self.cur, name, slot: None, path: Vec::new(), lent: 0 };
        self.write_backs.push(WriteBack { owner: place, ty, key: at, part: held.clone() });
        Ok(Some(held))
    }

    /// The place an expression that's only read names, or `None` for one read by working it out:
    /// one through a type's plain `def []`, which a read calls even beside the `ref` form, and one
    /// with a position that does more than read, which would be worked out twice.
    pub(crate) fn place_read(&mut self, expr: &'static Expr) -> Run<Option<Place>> {
        match &expr.kind {
            ExprKind::Attr { object, name, optional: false } => {
                Ok(self.place_read(object)?.map(|place| place.then(Step::Field(name.clone()))))
            }
            ExprKind::Index { object, index } => {
                if !reads_only(index) {
                    return Ok(None);
                }
                let Some(place) = self.place_read(object)? else { return Ok(None) };
                let own = self.peek_place(&place, expr.span, |held| match held {
                    Value::Instance(instance) => Some(instance.ty.clone()),
                    _ => None,
                })?;
                if own.is_some_and(|ty| self.program.method(&ty, "[]").is_some()) {
                    return Ok(None);
                }
                let at = self.eval(index)?;
                self.indexed_place(place, at, false, expr.span)
            }
            _ => self.place_of(expr),
        }
    }

    /// The place a type's `ref` `def []` returns for `at`: its body runs with `self` standing for
    /// `owner`, and its last line, which has to return a place, is read as one.
    fn own_position(&mut self, owner: Place, getter: &'static FnDef, at: Value, span: Span) -> Run<Place> {
        let Some((last, before)) = getter.body.split_last() else {
            return unsupported("a `ref` `def []` with nothing in it");
        };
        let StmtKind::Return(Some(returned)) = &last.kind else {
            return unsupported("a `ref` `def []` that doesn't end by returning a place");
        };
        let [_, param] = getter.params.as_slice() else {
            return unsupported("a `ref` `def []` that doesn't take one key");
        };
        let vars = vec![("self".to_owned(), Binding::Ref(owner)), (param.name.clone(), Binding::Value(at))];
        let previous = self.push_frame(vars, None)?;
        let ran = (|| {
            self.stmts(before)?;
            self.place_of(returned)
        })();
        self.pop_frame(previous);
        match ran {
            Ok(Some(place)) => Ok(place),
            Ok(None) => unsupported("a `ref` `def []` whose last line isn't a place"),
            Err(Flow::Return(_)) => unsupported("a `ref` `def []` that returns before its last line"),
            Err(other) => {
                let _ = span;
                Err(other)
            }
        }
    }

    /// The places of a value a `for ref` goes over through its type's own positions: from 0 up
    /// to its `len()`, each place its `ref` `def []` gives, but those its `is_live` says are
    /// empty.
    pub(crate) fn own_positions(&mut self, place: &Place, ty: &str, span: Span) -> Run<Vec<Value>> {
        if self.program.method(ty, "[]mut").is_none() {
            return unsupported(format!("`for ref` over a {ty}, which has no `ref` form of `def []`"));
        }
        let value = self.read_place(place, span)?;
        let count = self.length(value, span)?;
        Ok((0..count).map(Value::Int).collect())
    }

    /// Whether position `at` of the value at `place` holds an item: its type's `is_live`, where
    /// it has one, says so.
    pub(crate) fn live_at(&mut self, place: &Place, ty: &str, at: &Value, span: Span) -> Run<bool> {
        let Some(live) = self.program.method(ty, "is_live") else { return Ok(true) };
        let given = vec![ArgVal::Value(None, at.clone())];
        match self.call_def(live, None, Some(Receiver::Place(place.clone())), given, span)? {
            Value::Bool(live) => Ok(live),
            other => unsupported(format!("an `is_live` that gives a {}", other.kind())),
        }
    }

    /// The place an expression names, to be changed: as `place_of`, but through a type's plain
    /// `def []` it's a part read to be changed and written back.
    pub(crate) fn place_for_change(&mut self, expr: &'static Expr) -> Run<Option<Place>> {
        use fennec_syntax::ExprKind;
        match &expr.kind {
            ExprKind::Attr { object, name, optional: false } => {
                Ok(self.place_for_change(object)?.map(|place| place.then(Step::Field(name.clone()))))
            }
            ExprKind::Index { object, index } => {
                let Some(place) = self.place_for_change(object)? else { return Ok(None) };
                let at = self.eval(index)?;
                self.indexed_place(place, at, true, expr.span)
            }
            ExprKind::Call { callee, args } => match &callee.kind {
                ExprKind::Attr { object, name, optional: false } if name == "setdefault" => {
                    self.put_first(object, args, expr.span)
                }
                _ => self.place_of(expr),
            },
            _ => self.place_of(expr),
        }
    }

    /// The place `groups.setdefault(key, [])` names in a line that changes it: the dict's value for
    /// that key, put there now when there's none. `None` for another type's method of that name.
    fn put_first(&mut self, dict: &'static Expr, args: &'static [Arg], span: Span) -> Run<Option<Place>> {
        let [key, default] = args else { return Ok(None) };
        if !matches!(self.program.type_at(dict.span), Some(Type::Dict(..))) {
            return Ok(None);
        }
        let Some(place) = self.place_for_change(dict)? else { return Ok(None) };
        let key = self.eval(&key.value)?;
        let mut given = vec![key.clone(), self.eval(&default.value)?];
        let put = |held: &mut Value| Ok(changed_in_place(held, "setdefault", &mut given, &[], span));
        match self.change_place(&place, span, false, put)? {
            Some(done) => done.map(|_| Some(place.then(Step::At(key)))),
            None => unsupported("`setdefault` on what isn't a dict"),
        }
    }

    /// Reads the parts read since `mark` again, the oldest first, so one inside another is read from
    /// it as it is now.
    pub(crate) fn read_parts_again(&mut self, mark: usize, span: Span) -> Run<()> {
        for at in mark..self.write_backs.len() {
            let Some(back) = self.write_backs.get(at) else { break };
            let (owner, key, part) = (back.owner.clone(), back.key.clone(), back.part.clone());
            let Some(getter) = self.program.method(&back.ty, "[]") else { continue };
            let given = vec![ArgVal::Value(None, key)];
            let read = self.call_def(getter, None, Some(Receiver::Place(owner)), given, span)?;
            self.write_place(&part, read, span)?;
        }
        Ok(())
    }

    /// Ends the parts read since `mark`, the newest first, so one inside another is written into
    /// it before it's written back itself. With `write`, each goes back through its type's
    /// `def []=`; without, the change didn't happen, and nothing's written. Should a write back
    /// stop, the parts after it are let go of unwritten, and what stopped it is passed on.
    pub(crate) fn settle_write_backs(&mut self, mark: usize, write: bool, span: Span) -> Run<()> {
        let mut settled = Ok(());
        while self.write_backs.len() > mark {
            let Some(back) = self.write_backs.pop() else { break };
            let part = self.read_place(&back.part, span);
            if let Some(frame) = self.frames.get_mut(back.part.frame) {
                frame.vars.retain(|(name, _)| *name != back.part.name);
            }
            if !write || settled.is_err() {
                continue;
            }
            settled = part.and_then(|part| {
                let Some(setter) = self.program.method(&back.ty, "[]=") else {
                    return unsupported(format!("changing part of a {}, which has no `def []=`", back.ty));
                };
                let given = vec![ArgVal::Value(None, back.key), ArgVal::Value(None, part)];
                self.call_def(setter, None, Some(Receiver::Place(back.owner)), given, span).map(|_| ())
            });
        }
        settled
    }
}

impl Interp {
    /// What a change through places read since `mark` came to: each part is written back when
    /// it went through, and when it failed partway too, with what it changed before the failure,
    /// since only `lock ... as ref` rolls back (`docs/language.md`). Anything else that stopped
    /// it, a crash or a refusal, is passed on with nothing written.
    pub(crate) fn settled<R>(&mut self, mark: usize, changed: Run<R>, span: Span) -> Run<R> {
        match changed {
            Ok(done) => {
                self.settle_write_backs(mark, true, span)?;
                Ok(done)
            }
            Err(failed @ Flow::Fail(..)) => {
                self.settle_write_backs(mark, true, span)?;
                Err(failed)
            }
            Err(other) => {
                self.settle_write_backs(mark, false, span)?;
                Err(other)
            }
        }
    }
}
