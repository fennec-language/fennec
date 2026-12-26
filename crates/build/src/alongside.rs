//! Work done on another thread, or on this one where the system won't start another.

use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{Builder, Scope, ScopedJoinHandle};

/// Work begun with `alongside`.
pub struct Alongside<'scope, T>(Doing<'scope, T>);

enum Doing<'scope, T> {
    Thread(ScopedJoinHandle<'scope, Option<T>>),
    Done(T),
}

/// Does `work` on a thread of `scope`'s beside this one. Where the system won't start another, as
/// in a container at its limit, it's done here and now, so the caller's work takes longer rather
/// than stopping: `Scope::spawn` panics there, which stopped every build.
///
/// So `work` mustn't wait for anything the caller does after.
pub fn alongside<'scope, T: Send + 'scope>(
    scope: &'scope Scope<'scope, '_>,
    work: impl FnOnce() -> T + Send + 'scope,
) -> Alongside<'scope, T> {
    begun(scope, Builder::new(), work)
}

/// `alongside`, on a thread `builder` makes.
fn begun<'scope, T: Send + 'scope>(
    scope: &'scope Scope<'scope, '_>,
    builder: Builder,
    work: impl FnOnce() -> T + Send + 'scope,
) -> Alongside<'scope, T> {
    // A thread that can't start drops what it was given, so the work is kept where both can take it.
    let kept = Arc::new(Mutex::new(Some(work)));
    let taken = Arc::clone(&kept);
    match builder.spawn_scoped(scope, move || Some(take(&taken)?())) {
        Ok(thread) => Alongside(Doing::Thread(thread)),
        Err(why) => match take(&kept) {
            Some(work) => Alongside(Doing::Done(work())),
            None => unreachable!("a thread that didn't start took its work: {why}"),
        },
    }
}

/// The work, for whichever thread asks first.
fn take<W>(kept: &Mutex<Option<W>>) -> Option<W> {
    kept.lock().unwrap_or_else(PoisonError::into_inner).take()
}

impl<T> Alongside<'_, T> {
    /// What the work gave, once it's done, or its panic. One in work done here has gone on already.
    pub fn join(self) -> std::thread::Result<T> {
        match self.0 {
            Doing::Done(gave) => Ok(gave),
            Doing::Thread(thread) => {
                Ok(thread.join()?.unwrap_or_else(|| unreachable!("only its thread takes its work")))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::thread::{Builder, current};

    use super::{alongside, begun};

    #[test]
    fn work_is_done_on_another_thread() {
        let here = current().id();
        std::thread::scope(|scope| {
            let there = alongside(scope, || current().id());
            assert_ne!(there.join().unwrap(), here);
        });
    }

    /// No system gives a thread a stack this big, so it isn't started, and the work is done here.
    #[test]
    fn work_whose_thread_cant_start_is_done_here() {
        let (here, name) = (current().id(), "fox".to_owned());
        std::thread::scope(|scope| {
            let done = begun(scope, Builder::new().stack_size(1 << 60), move || (current().id(), name));
            assert_eq!(done.join().unwrap(), (here, "fox".to_owned()));
        });
    }
}
