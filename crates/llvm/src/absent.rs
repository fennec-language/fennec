//! A test's check that emitted text never names a runtime function or global, made only once the
//! name is known to be real. A name misspelt, or left behind by a rename, isn't in any text, so a
//! test forbidding it would pass whatever was emitted.

/// Every function the runtime library exports: the symbols its `export!` list names, and its own
/// `extern "C"` functions. Read from its source, as `fennec-llvm` doesn't link the library.
fn runtime_exports() -> Vec<&'static str> {
    include_str!("../../runtime/src/lib.rs")
        .lines()
        .filter_map(|line| {
            let line = line.trim_start();
            let line = line.strip_prefix("pub extern \"C\" fn ").unwrap_or(line);
            let name = line.get(..line.find('(')?)?;
            (name.starts_with("fennec_") && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
                .then_some(name)
        })
        .collect()
}

/// Whether `name` is something the runtime exports, or a global a compiled program defines for
/// itself, as its stack limit and failure flag.
fn known(name: &str) -> bool {
    let defined = format!("@{name} = dso_local");
    runtime_exports().contains(&name)
        || [include_str!("entry.rs"), crate::parallel::MAIN_THREAD_GLOBALS]
            .iter()
            .any(|source| source.contains(&defined))
}

/// The runtime name in `pattern`: from its `fennec_` to the end of the name.
fn named_in(pattern: &str) -> &str {
    let from = pattern.find("fennec_").unwrap_or(pattern.len());
    let rest = pattern.get(from..).unwrap_or_default();
    let end = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(rest.len());
    rest.get(..end).unwrap_or_default()
}

/// Asserts `text` holds no `pattern`, which names a runtime function or global, as
/// `"@fennec_free("`, after checking that name is a real one; `shown` is said if it's there.
#[track_caller]
pub(crate) fn assert_absent(text: &str, pattern: &str, shown: &str) {
    let name = named_in(pattern);
    assert!(
        known(name),
        "`{pattern}` names `{name}`, which the runtime doesn't export and no program defines, so it can't be in any text"
    );
    assert!(!text.contains(pattern), "{shown}");
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_real_name_can_be_forbidden() {
        assert!(super::known("fennec_free") && super::known("fennec_parallel_for"));
        assert!(super::known("fennec_aot_run"), "an `extern \"C\"` function of the runtime's own");
        assert!(super::known("fennec_stack_limit_main") && super::known("fennec_failed"));
        assert!(!super::known("fennec_capability_call") && !super::known("fennec_list_copy"));
        assert!(!super::known("fennec_rt"));
        assert_eq!(super::named_in("call void @fennec_free(ptr"), "fennec_free");
        assert_eq!(super::named_in("@fennec_stack_limit,"), "fennec_stack_limit");
        super::assert_absent("call void @fennec_free_plain(ptr %x)", "@fennec_free(", "");
        let forbidden = std::panic::catch_unwind(|| super::assert_absent("", "fennec_list_copy", ""));
        assert!(forbidden.is_err(), "a name nothing has passed");
    }
}
