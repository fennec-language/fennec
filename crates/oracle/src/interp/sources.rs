//! `with` over a source the program writes, and its `lend`. The source runs until it lends; the
//! caller's block runs there, in the caller's frame, with what was lent; then the source carries
//! on, after its `lend` if the block ended well, or in its `lend ... except:` block if it failed.

use std::sync::{Arc, Mutex, PoisonError};

use fennec_syntax::{Expr, ExprKind, Stmt, StmtKind, WithName};

use super::calls::Target;
use super::{Flow, Interp, Run, lost, unsupported};
use crate::value::Value;

/// A `with`'s block, and where the value it gives goes when its `with` is the last line of a
/// `match` case or another block that gives one.
#[derive(Clone)]
pub(crate) struct Block {
    body: &'static [Stmt],
    gives: Option<Arc<Mutex<Option<Value>>>>,
}

/// A `with` whose source is running: what its `lend` hands the caller's block, and how the
/// block ended.
pub(crate) struct Lending {
    /// The frame of the source's call, where its `lend` is.
    source_frame: usize,
    /// The frame of the `with`, where its block runs.
    caller_frame: usize,
    /// The handles the `with` opens, and the names each lends to.
    handles: Vec<(&'static Expr, &'static [WithName])>,
    /// Which handle this is.
    level: usize,
    body: Block,
    lent: bool,
    /// A `return`, `break` or `continue` the block ended with, which leaves the `with` once the
    /// source has finished.
    pending: Option<Flow>,
}

impl Interp {
    pub(crate) fn with(
        &mut self,
        value: &'static Expr,
        names: &'static [WithName],
        body: &'static [Stmt],
    ) -> Run<()> {
        self.with_over(value, names, Block { body, gives: None })
    }

    /// A `with` whose block's last line is its value, given once its source has finished.
    pub(crate) fn with_value(
        &mut self,
        value: &'static Expr,
        names: &'static [WithName],
        body: &'static [Stmt],
    ) -> Run<Value> {
        let given = Arc::new(Mutex::new(None));
        self.with_over(value, names, Block { body, gives: Some(Arc::clone(&given)) })?;
        let mut given = given.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(given.take().unwrap_or(Value::Unit))
    }

    /// Runs a `with`'s block, keeping what it gives where its `with` finds it.
    pub(crate) fn with_block(&mut self, block: &Block) -> Run<()> {
        let Some(gives) = &block.gives else { return self.block(block.body) };
        let value = self.block_value(block.body)?;
        *gives.lock().unwrap_or_else(PoisonError::into_inner) = Some(value);
        Ok(())
    }

    fn with_over(&mut self, value: &'static Expr, names: &'static [WithName], body: Block) -> Run<()> {
        let handles: Vec<(&'static Expr, &'static [WithName])> = match &value.kind {
            ExprKind::Tuple(items) if items.len() == names.len() && items.len() > 1 => {
                items.iter().zip(names.chunks(1)).collect()
            }
            _ => vec![(value, names)],
        };
        self.open(handles, 0, body)
    }

    fn open(
        &mut self,
        handles: Vec<(&'static Expr, &'static [WithName])>,
        level: usize,
        body: Block,
    ) -> Run<()> {
        let Some((handle, _)) = handles.get(level).copied() else {
            return unsupported("a `with` with no handle");
        };
        let call = match &handle.kind {
            ExprKind::Try { value, context: None } => value,
            _ => handle,
        };
        let ExprKind::Call { callee, args } = &call.kind else {
            return unsupported("a `with` over something that isn't a call");
        };
        if self.is_launch(call) {
            if handles.len() != 1 {
                return unsupported("a `with launch` beside other handles");
            }
            let names = handles.get(level).map_or(&[][..], |(_, names)| *names);
            return self.launch(call, names, &body);
        }
        let mark = self.write_backs.len();
        let (target, given) = self.prepare(call, callee, args)?;
        // A part read through a type's own `def []` would be held across the whole block, and
        // when it's written back isn't promised.
        if self.write_backs.len() > mark {
            self.settle_write_backs(mark, false, call.span)?;
            return unsupported("a `with` source given a `ref` through a type's own `def []=`");
        }
        if let Some(reach) = self.is_file_source(&target, call.span)? {
            let create = matches!(&target, Target::Method { name, .. } if name == "create");
            let handle = self.file_source(&reach, create, given, call.span)?;
            let names = handles.get(level).map_or(&[][..], |(_, names)| *names);
            return self.with_file(handle, names, call.span, |interp| {
                if level + 1 < handles.len() {
                    interp.open(handles, level + 1, body)
                } else {
                    interp.with_block(&body)
                }
            });
        }
        match &target {
            Target::Def { def, .. } if lends_in(&def.body) => {}
            Target::Def { def, .. } => {
                return unsupported(format!("a `with` over `{}`, which doesn't lend", def.name));
            }
            _ => return unsupported("a `with` over the standard library's sources"),
        }
        self.lends.push(Lending {
            source_frame: self.frames.len(),
            caller_frame: self.cur,
            handles,
            level,
            body,
            lent: false,
            pending: None,
        });
        let ran = self.invoke(target, given, call);
        let Some(lending) = self.lends.pop() else { return lost("a `with` lost its source") };
        match ran {
            Err(Flow::Abandoned) => {
                self.shared.refuse("a generator let go of inside a `with` block".into());
                Err(Flow::Abandoned)
            }
            Err(other) => Err(other),
            Ok(_) if !lending.lent => unsupported("a `with` source that ended without lending"),
            Ok(_) => lending.pending.map_or(Ok(()), Err),
        }
    }

    /// `lend value`: runs the caller's block with `value`, then carries on, or runs the cleanup
    /// in `otherwise` and passes the block's failure on.
    pub(crate) fn lend(&mut self, value: &'static Expr, otherwise: &'static [Stmt]) -> Run<()> {
        let here = self.cur;
        let Some(at) = self.lends.iter().rposition(|lending| lending.source_frame == here && !lending.lent)
        else {
            return unsupported("`lend` outside a `with`");
        };
        // A name lent is lent by name: the block's changes are what the source sees after, its
        // cleanup included, as compiled code's are.
        // One whose type is narrower than what's lent is copied, as it can't hold what the block may
        // give it.
        // Rests on: unpromised lend-source-sees-block-changes.
        let copied = self.program.lent_as_copies.contains(&(value.span.start, value.span.end));
        let place = match &value.kind {
            ExprKind::Name(_) if !copied => self.place_of(value)?,
            _ => None,
        };
        let lent = self.eval(value)?;
        let Some(lending) = self.lends.get_mut(at) else { return lost("a `with` lost its source") };
        lending.lent = true;
        let (caller, handles, level, body) =
            (lending.caller_frame, lending.handles.clone(), lending.level, lending.body.clone());
        let names = handles.get(level).map_or(&[][..], |(_, names)| *names);
        self.cur = caller;
        let mark = self.mark();
        let bound = match (names, place) {
            ([name], Some(place)) => self.bind_ref(&name.name, place),
            _ => self.lend_names(names, lent),
        };
        let ran = bound.and_then(|()| {
            if level + 1 < handles.len() {
                self.open(handles, level + 1, body)
            } else {
                self.with_block(&body)
            }
        });
        self.restore(mark);
        self.cur = here;
        match ran {
            Ok(()) => Ok(()),
            Err(flow @ (Flow::Return(_) | Flow::Break | Flow::Continue)) => {
                if let Some(lending) = self.lends.get_mut(at) {
                    lending.pending = Some(flow);
                }
                Ok(())
            }
            // The cleanup runs for the failed block. A failure out of it is noted on the block's,
            // or takes its place, as the statement it came from says (`Interp::cleanup_failed_at`).
            Err(Flow::Fail(mut error, at_span)) => {
                let outer = self.cleanup.replace(super::Cleanup { frame: self.cur, replaces: None });
                let cleaned = self.block(otherwise);
                let how = std::mem::replace(&mut self.cleanup, outer);
                match cleaned {
                    Err(Flow::Crash(message, crashed)) => return Err(Flow::Crash(message, crashed)),
                    Err(Flow::Unsupported(why)) => return Err(Flow::Unsupported(why)),
                    Err(Flow::Fail(failed, failed_at)) => {
                        if how.and_then(|how| how.replaces) == Some(true) {
                            return Err(Flow::Fail(failed, failed_at));
                        }
                        let note = self.display(&failed)?;
                        if let Value::Instance(instance) = &mut error {
                            instance.notes.push(note);
                        }
                    }
                    _ => {}
                }
                Err(Flow::Fail(error, at_span))
            }
            Err(Flow::Crash(message, crashed)) => {
                if let Err(Flow::Unsupported(why)) = self.block(otherwise) {
                    return Err(Flow::Unsupported(why));
                }
                Err(Flow::Crash(message, crashed))
            }
            Err(Flow::Abandoned) => {
                self.shared.refuse("a generator let go of inside a `with` block".into());
                Err(Flow::Abandoned)
            }
            Err(other) => Err(other),
        }
    }

    /// Gives a `with`'s names what's lent, as new names of the block's own: a name the function
    /// has already is hidden until the block ends, not written over. The caller lets them go
    /// when the block ends, from a [`Interp::mark`] made before.
    pub(crate) fn lend_names(&mut self, names: &'static [WithName], lent: Value) -> Run<()> {
        match names {
            [] => Ok(()),
            [name] => self.bind(&name.name, lent),
            several => match lent {
                Value::Tuple(parts) if parts.len() == several.len() => {
                    for (name, part) in several.iter().zip(parts) {
                        self.bind(&name.name, part)?;
                    }
                    Ok(())
                }
                _ => unsupported("a `with` taking apart what isn't a tuple"),
            },
        }
    }
}

/// Whether a function's body lends, which makes it a `with` source.
fn lends_in(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| match &stmt.kind {
        StmtKind::Lend { .. } => true,
        StmtKind::If { branches, otherwise } => {
            branches.iter().any(|(_, body)| lends_in(body)) || otherwise.as_deref().is_some_and(lends_in)
        }
        StmtKind::With { body, .. } | StmtKind::While { body, .. } | StmtKind::For { body, .. } => {
            lends_in(body)
        }
        _ => false,
    })
}
