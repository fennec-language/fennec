//! What `ThreadSanitizer` has to be told of a task's end. It keeps the functions each thread is in, on
//! a stack of its own with room for 65,536, adding one as it's called and taking it off as it
//! returns. The first function on a task's stack never returns: the task's end switches away from it.
//! So each task that ended left one there for good, and a thread that had run some tens of thousands
//! wrote past the end, which stopped the tests or broke what the sanitizer keeps beside it.

unsafe extern "C" {
    /// Takes the last function called off this thread's stack of them.
    safe fn __tsan_func_exit();
}

/// Takes a task that ended's first function off this thread's.
pub(crate) fn task_ended() {
    __tsan_func_exit();
}
