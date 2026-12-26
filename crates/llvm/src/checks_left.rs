//! The checks a program's native code keeps: each place that can still stop the program with an
//! overflow, an index outside, a division by zero and the like. Emit notes each as it writes it,
//! so what's here is what the code has, with no LLVM needed: a repeated `xs[at]` that emit checks
//! once is here once. LLVM can drop more while optimizing, from what it learns; those are still
//! here, since nothing promises it will.
//!
//! A program emit can't write yet is worked out from the analysis emit uses instead, which can
//! say a check is kept where emit would have made it once.

use fennec_check::Type;
use fennec_ir::{Function, InstKind, LocalId, Operand, PlaceStep, Program};
use fennec_syntax::{BinOp, Span, UnaryOp};

use crate::analysis::{Analysis, builtin_fails, visit, whole};

/// A check the native code keeps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckLeft {
    /// The function it's in, by its name in the IR.
    pub function: String,
    pub span: Span,
    pub what: CheckKind,
}

/// What a check is for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CheckKind {
    /// An int `+`, `-`, `*`, `**` or negation that might overflow, or `//` or `%` by what might be
    /// -1 with the lowest int.
    Overflow,
    /// An index that might be outside its list, array or string.
    Bounds,
    /// A key that might not be in its dict, or an `Id` whose item might be gone.
    MissingKey,
    /// An integer `/`, `//` or `%` by what might be zero.
    DivideByZero,
    /// A float `/`, `//` or `%` by what might be zero, which `@hot` allows as it does an
    /// overflow check.
    FloatDivideByZero,
    /// A shift by what might be outside 0 to 63.
    ShiftRange,
    /// A builtin that can fail where it runs, by its name.
    Builtin(String),
}

/// Every check the native code keeps, function by function in the order they're written, each
/// once however many callers its function is copied into.
#[must_use]
pub fn checks_left(program: &Program) -> Vec<CheckLeft> {
    let noting = crate::Shared { noting_checks: true, ..crate::Shared::default() };
    // Only checks are wanted, and no unit is kept, so nothing is audited.
    let Ok((_, shared, _, _)) = crate::emit::emit_keeping(program, crate::Cpu::Usual, noting, (false, None))
    else {
        return checks_from_analysis(program);
    };
    let mut seen = std::collections::HashSet::new();
    shared
        .checks
        .into_iter()
        .filter(|check| {
            seen.insert((check.function.clone(), check.span.start, check.span.end, check.what.clone()))
        })
        .collect()
}

/// Whether what an instruction takes was found by a test just before it. `items.pop()`,
/// `items.pop(at)` and `ages.pop(name)` give `None` where there's nothing to take, so each is
/// lowered behind a test that there is, and what it runs then never misses.
pub(crate) fn tested_before(inst: &InstKind) -> bool {
    matches!(inst, InstKind::Builtin { name, .. } if matches!(name.as_str(), "list.pop" | "dict.pop"))
}

/// The checks the analysis emit uses says are kept, for a program emit can't write.
fn checks_from_analysis(program: &Program) -> Vec<CheckLeft> {
    let everything = whole(program);
    let mut found = Vec::new();
    for function in program.functions.iter().chain(&program.constants) {
        let Some(known) = everything.analyses.get(function.name.as_str()) else { continue };
        let mut add = |span: Span, what: CheckKind| {
            found.push(CheckLeft { function: function.name.clone(), span, what });
        };
        for inst in function.blocks.iter().flat_map(|block| &block.insts) {
            if tested_before(&inst.kind) {
                continue;
            }
            for what in checks_in(program, function, known, &inst.kind) {
                add(inst.span, what);
            }
        }
        for (span, what) in place_checks(function, known) {
            add(span, what);
        }
    }
    found
}

/// The checks one instruction keeps.
fn checks_in(program: &Program, function: &Function, known: &Analysis, inst: &InstKind) -> Vec<CheckKind> {
    match inst {
        InstKind::Binary { dest, op, lhs, rhs } => match (function.type_of(lhs), op) {
            (Some(Type::Int), BinOp::Add | BinOp::Sub | BinOp::Mul) if !known.is_safe(*dest) => {
                vec![CheckKind::Overflow]
            }
            (Some(Type::Int), BinOp::Pow) => vec![CheckKind::Overflow],
            (Some(Type::Int), BinOp::FloorDiv) => match rhs {
                Operand::Int(0) => vec![CheckKind::DivideByZero],
                Operand::Int(-1) => vec![CheckKind::Overflow],
                Operand::Int(_) => Vec::new(),
                _ => vec![CheckKind::DivideByZero, CheckKind::Overflow],
            },
            // `% -1` is 0 for every int, so only a divisor of 0 is checked.
            (Some(Type::Int), BinOp::Mod) => match rhs {
                Operand::Int(0) | Operand::Local(_) => vec![CheckKind::DivideByZero],
                _ => Vec::new(),
            },
            (Some(Type::Int), BinOp::Div) => match rhs {
                Operand::Int(0) => vec![CheckKind::DivideByZero],
                Operand::Int(_) => Vec::new(),
                _ => vec![CheckKind::DivideByZero],
            },
            (Some(Type::Int), BinOp::ShiftLeft | BinOp::ShiftRight) => match rhs {
                Operand::Int(0..64) => Vec::new(),
                _ => vec![CheckKind::ShiftRange],
            },
            (Some(Type::Float), BinOp::Div | BinOp::FloorDiv | BinOp::Mod) if !known.is_nonzero(rhs) => {
                vec![CheckKind::FloatDivideByZero]
            }
            _ => Vec::new(),
        },
        InstKind::Unary { dest, op: UnaryOp::Neg, value }
            if function.type_of(value) == Some(Type::Int) && !known.is_safe(*dest) =>
        {
            vec![CheckKind::Overflow]
        }
        InstKind::Builtin { name, args, .. } if builtin_fails(function, name, args) => {
            vec![CheckKind::Builtin(name.clone())]
        }
        InstKind::GetIndex { object, index, .. } => {
            let inside = matches!(object, Operand::Local(list) if known.inside(*list, index));
            index_check(function.type_of(object).as_ref(), index, inside)
        }
        InstKind::SetIndex { object, path, index, .. } => {
            let ty = function.type_of(&Operand::Local(*object)).and_then(|ty| along(program, ty, path));
            let inside = path.is_empty() && known.inside(*object, index);
            match ty {
                // Setting a dict's key adds it if it's missing.
                Some(Type::Dict(..)) => Vec::new(),
                ty => index_check(ty.as_ref(), index, inside),
            }
        }
        _ => Vec::new(),
    }
}

/// What reading `object[index]` of this type checks.
fn index_check(ty: Option<&Type>, index: &Operand, inside: bool) -> Vec<CheckKind> {
    match ty {
        Some(Type::Dict(..) | Type::Table(_)) => vec![CheckKind::MissingKey],
        // A tuple's index is always written out, and checked by the checker.
        Some(Type::Tuple(_)) => Vec::new(),
        Some(Type::Array(_, count)) => {
            let count = i64::try_from(*count).unwrap_or(i64::MAX);
            match index {
                Operand::Int(at) if (-count..count).contains(at) => Vec::new(),
                _ => vec![CheckKind::Bounds],
            }
        }
        _ if inside => Vec::new(),
        _ => vec![CheckKind::Bounds],
    }
}

/// The type of what's at a field path from a value of type `ty`.
fn along(program: &Program, ty: Type, path: &[String]) -> Option<Type> {
    path.iter().try_fold(ty, |ty, name| {
        let Type::Named(owner) = ty else { return None };
        let def = program.structs.iter().find(|def| def.name == owner)?;
        def.fields.iter().find(|(field, _)| field == name).map(|(_, field)| field.clone())
    })
}

/// The index checks on the way to each place a call changes, taken out for it, as `walk_place`
/// makes them: an index before any field, known to be inside the root's list, has none. Each is
/// placed where the place is first used.
fn place_checks(function: &Function, known: &Analysis) -> Vec<(Span, CheckKind)> {
    let mut found = Vec::new();
    for place in &function.places {
        if known.place_taken(function, place.value).is_none() {
            continue;
        }
        let mut fields = 0;
        let mut checks = 0;
        for step in &place.steps {
            match step {
                PlaceStep::Field(_) | PlaceStep::Inside | PlaceStep::Member(_) => fields += 1,
                PlaceStep::Item(index) => {
                    checks += usize::from(fields > 0 || !known.inside(place.root, index));
                }
            }
        }
        let span = first_use(function, place.value);
        found.extend(std::iter::repeat_n((span, CheckKind::Bounds), checks));
    }
    found
}

/// Where a local is first read or written.
fn first_use(function: &Function, local: LocalId) -> Span {
    for inst in function.blocks.iter().flat_map(|block| &block.insts) {
        let used = std::cell::Cell::new(false);
        visit(
            &inst.kind,
            |read| used.set(used.get() || *read == Operand::Local(local)),
            |write| used.set(used.get() || write == local),
        );
        if used.get() {
            return inst.span;
        }
    }
    Span::default()
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::{CheckKind, checks_left};

    fn lowered(body: &str) -> Result<fennec_ir::Program, String> {
        let mut module = fennec_syntax::parse(body).map_err(|err| format!("{err:?}"))?;
        let checked = fennec_check::check_and_resolve(&mut module).map_err(|err| format!("{err:?}"))?;
        Ok(fennec_ir::lower(&module, &checked))
    }

    /// The checks `go` keeps, by kind, with the source each is on.
    fn kept(body: &str) -> Result<Vec<(CheckKind, String)>, String> {
        kept_in(body, "go")
    }

    /// The checks a function keeps, by kind, with the source each is on.
    fn kept_in(body: &str, function: &str) -> Result<Vec<(CheckKind, String)>, String> {
        let program = lowered(body)?;
        let on = |start: u32, end: u32| body.get(start as usize..end as usize).unwrap_or_default().to_owned();
        Ok(checks_left(&program)
            .into_iter()
            .filter(|check| check.function == function)
            .map(|check| (check.what, on(check.span.start, check.span.end)))
            .collect())
    }

    /// A read whose index counts between two items of a list nothing changes, as a counting sort's
    /// buckets are read, has those items checked once on the way in: where every item is from 0
    /// to the read list's length the read takes no check, and otherwise it's checked as before. A
    /// list the function can change, through `ref`, isn't checked once, and keeps every check.
    #[test]
    fn a_read_between_two_items_of_a_list_checked_once_keeps_no_check() -> Result<(), String> {
        let body = "def go(xs: list[float], cells: list[int], starts: list[int], order: list[int]) -> int:\n    mut touched = 0\n    for ball in range(len(xs)):\n        cell = cells[ball]\n        for near in range(cell, cell + 3):\n            for at in range(starts[near], starts[near + 1]):\n                other = order[at]\n                if other <= ball: continue\n                if xs[other] > xs[ball]:\n                    touched += 1\n    return touched\n";
        let (units, _, _) = crate::emit(&lowered(body)?)?;
        let text = &units.iter().find(|unit| unit.function == "go").ok_or("`go` isn't emitted")?.text;
        assert_eq!(text.matches("call i64 @llvm.umax.i64(").count(), 1, "{text}");
        // The loop over the bucket is written twice, and its way in picks by the check.
        let picks = text
            .lines()
            .filter(|line| {
                line.rsplit_once(", label %bb").is_some_and(|(first, second)| {
                    first
                        .rsplit_once("label %bb")
                        .is_some_and(|(_, copy)| copy.strip_suffix('v') == second.split(',').next())
                })
            })
            .count();
        assert_eq!(picks, 1, "{text}");
        let copied = text.lines().filter(|line| line.starts_with("bb") && line.ends_with("v:")).count();
        assert!(copied > 0, "{text}");
        // The second copy is the first, renamed, with only the way the read leaning on the check
        // takes turned: `br i1 true` to no check, where the first has `br i1 false` to its check.
        // Its blocks are the IR's and the emitter's own within them, as many as the first's.
        let compared = same_copies(text);
        assert!(compared.as_ref().is_ok_and(|blocks| *blocks > copied), "{compared:?}\n{text}");
        assert_eq!(text.matches("br i1 true, label %ranged").count(), 1, "{text}");
        // Each of these leaves the read with nothing to check once: the bucket list can change;
        // the count starts at a number that may be below 0, or ends at an item of another list; or
        // the read list's length can change.
        let ref_order =
            "def go(xs: list[float], cells: list[int], starts: list[int], ref order: list[int]) -> int:";
        let unchecked = [
            body.replace("starts: list[int]", "ref starts: list[int]")
                .replace("    mut touched = 0\n", "    mut touched = 0\n    starts[0] = 0\n"),
            body.replace("range(starts[near], starts[near + 1])", "range(near - 3, starts[near + 1])"),
            body.replace("range(starts[near], starts[near + 1])", "range(starts[near], cells[near + 1])"),
            body.replace(
                "def go(xs: list[float], cells: list[int], starts: list[int], order: list[int]) -> int:",
                ref_order,
            )
            .replace("    return touched", "    order.append(1)\n    return touched"),
        ];
        for changed in unchecked {
            let (units, _, _) = crate::emit(&lowered(&changed)?)?;
            let text = &units.iter().find(|unit| unit.function == "go").ok_or("`go` isn't emitted")?.text;
            assert_eq!(text.matches("@llvm.umax.i64(").count(), 0, "{changed}\n{text}");
        }
        Ok(())
    }

    /// A bucket loop inside a `while`, as a worklist goes round buckets, is entered again and again,
    /// and the check of its list is made only the first time: its block tests a flag saying it's
    /// been made, and walks the list only when it hasn't. The list can't change in the function,
    /// so what the first check found holds. Made each time, a list of 60 buckets walked for each
    /// bucket ran four times the instructions of checking each read (Fable's `p4`).
    #[test]
    fn a_bucket_loop_entered_again_checks_its_list_once_a_call() -> Result<(), String> {
        let body = "def go(starts: list[int], order: list[int], rounds: int) -> int:\n    mut total = 0\n    mut cell = 0\n    mut round = 0\n    while round < rounds:\n        for at in range(starts[cell], starts[cell + 1]):\n            total += order[at]\n        cell += 1\n        if cell == len(starts) - 1:\n            cell = 0\n            round += 1\n    return total\n";
        let (units, _, _) = crate::emit(&lowered(body)?)?;
        let text = &units.iter().find(|unit| unit.function == "go").ok_or("`go` isn't emitted")?.text;
        assert_eq!(text.matches("call i64 @llvm.umax.i64(").count(), 1, "{text}");
        // The walk is only on the way the mark sends a call that hasn't made the check yet.
        let (before, after) = text.split_once("call i64 @llvm.umax.i64(").ok_or("no walk")?;
        let tried = before.rfind("range_try").ok_or("no test of the mark before the walk")?;
        let marked = before.get(..tried).unwrap_or_default();
        assert!(marked.contains(", label %range_kept"), "{text}");
        assert!(after.contains("store i1 %"), "{text}");
        Ok(())
    }

    /// A bucket loop left by `break`, inside another loop, is written twice too: its blocks are
    /// found back from its own jumps back to its start, so the `break`'s way round the outer loop
    /// to the block going into it doesn't make that block one of its own.
    #[test]
    fn a_bucket_loop_left_by_a_break_inside_another_is_written_twice() -> Result<(), String> {
        let body = "def go(starts: list[int], order: list[int], wanted: int) -> int:\n    mut total = 0\n    for cell in range(len(starts) - 1):\n        for at in range(starts[cell], starts[cell + 1]):\n            if order[at] == wanted:\n                total += order[at] * 100\n                break\n            total += order[at]\n    return total\n";
        let (units, _, _) = crate::emit(&lowered(body)?)?;
        let text = &units.iter().find(|unit| unit.function == "go").ok_or("`go` isn't emitted")?.text;
        assert_eq!(text.matches("call i64 @llvm.umax.i64(").count(), 1, "{text}");
        // `order[at]` read twice is placed once: one read leans on the check, in the second copy.
        assert_eq!(text.matches("br i1 true, label %ranged").count(), 1, "{text}");
        let compared = same_copies(text);
        assert!(compared.as_ref().is_ok_and(|blocks| *blocks > 0), "{compared:?}\n{text}");
        Ok(())
    }

    /// Compares the two copies of each loop written twice in a function's LLVM text: every block of
    /// the second, its names' `v` taken off and its `checked once` branch turned back, has to be the
    /// first's block of the same name, but for the note on a loop's own back jump. Gives back how
    /// many blocks the second copy has, or the first that differs.
    fn same_copies(text: &str) -> Result<usize, String> {
        let mut blocks: std::collections::BTreeMap<String, Vec<String>> = std::collections::BTreeMap::new();
        let mut current = String::new();
        for line in text.lines() {
            // The function's end, after which come the module's notes.
            if line == "}" {
                current.clear();
                continue;
            }
            if let Some(label) = line.strip_suffix(':')
                && !line.starts_with(' ')
            {
                label.clone_into(&mut current);
                continue;
            }
            let line = line.split_once(", !llvm.loop !").map_or(line, |(head, _)| head);
            blocks.entry(current.clone()).or_default().push(line.to_owned());
        }
        let second: Vec<String> = blocks
            .keys()
            .filter(|label| label.ends_with('v') && blocks.contains_key(label.trim_end_matches('v')))
            .cloned()
            .collect();
        // The names the second copy defines: its labels and its values, each ending in `v`.
        let mut defined: std::collections::HashSet<String> = second.iter().cloned().collect();
        for label in &second {
            for line in blocks.get(label).into_iter().flatten() {
                if let Some((name, _)) =
                    line.trim_start().strip_prefix('%').and_then(|rest| rest.split_once(" = "))
                {
                    defined.insert(name.to_owned());
                }
            }
        }
        for label in &second {
            let first = blocks.get(label.trim_end_matches('v')).ok_or(label.clone())?;
            let back: Vec<String> = blocks
                .get(label)
                .into_iter()
                .flatten()
                .map(|line| {
                    let mut written = String::new();
                    let mut rest = line.as_str();
                    while let Some((before, after)) = rest.split_once('%') {
                        written.push_str(before);
                        written.push('%');
                        let end = after
                            .find(|found: char| !(found.is_ascii_alphanumeric() || "_.$-".contains(found)))
                            .unwrap_or(after.len());
                        let (name, tail) = after.split_at(end);
                        written.push_str(if defined.contains(name) {
                            name.trim_end_matches('v')
                        } else {
                            name
                        });
                        rest = tail;
                    }
                    written.push_str(rest);
                    if written.ends_with(crate::emit::CHECKED_ONCE) {
                        written = written.replacen("br i1 true,", "br i1 false,", 1);
                    }
                    written
                })
                .collect();
            if &back != first {
                return Err(format!("{label}: {back:?} against {first:?}"));
            }
        }
        Ok(second.len())
    }

    /// The overflow checks emit writes for `+`, `-` and `*` are the ones reported, for programs with
    /// no other kind of overflow check.
    #[test]
    fn the_overflow_checks_reported_are_the_ones_emitted() -> Result<(), String> {
        for body in [
            "def go(xs: list[int]) -> int:\n    mut total = 0\n    for i in range(len(xs)):\n        total += xs[i] * 3 - i\n    return total\n",
            "def go(n: int) -> int:\n    mut total = 0\n    for i in range(n):\n        total += i * i\n    return total + n - 1\n",
            "def go(a: int, b: int) -> int:\n    if a > 0 and a < 100 and b > 0 and b < 100:\n        return a * b + a - b\n    return a + b\n",
        ] {
            let program = lowered(body)?;
            let reported = checks_left(&program)
                .iter()
                .filter(|check| check.function == "go" && check.what == CheckKind::Overflow)
                .count();
            let (units, _, _) = crate::emit(&program)?;
            let text = &units.iter().find(|unit| unit.function == "go").ok_or("`go` isn't emitted")?.text;
            let emitted = ["sadd", "ssub", "smul", "umul"]
                .iter()
                .map(|op| text.matches(&format!("call {{ i64, i1 }} @llvm.{op}.with.overflow.i64(")).count())
                .sum::<usize>();
            assert_eq!(reported, emitted, "{body}\n{text}");
        }
        Ok(())
    }

    /// The index checks emit writes for lists are the ones reported, for loops over their items and
    /// over their positions, and an index from anywhere.
    #[test]
    fn the_index_checks_reported_are_the_ones_emitted() -> Result<(), String> {
        for body in [
            "def go(xs: list[float]) -> float:\n    mut subtotal = 0.0\n    for x in xs:\n        subtotal += x\n    return subtotal\n",
            "struct Unit:\n    hp: int\n\ndef go(ref units: list[Unit]):\n    for ref unit in units:\n        unit.hp -= 1\n",
            "def go(xs: list[int], at: int) -> int:\n    mut total = xs[at]\n    for i in range(len(xs)):\n        total += xs[i] - xs[-1]\n    return total\n",
            "def go(xs: list[int], at: int) -> int:\n    return xs[at] + xs[at] * 2\n",
        ] {
            let program = lowered(body)?;
            let reported = checks_left(&program)
                .iter()
                .filter(|check| check.function == "go" && check.what == CheckKind::Bounds)
                .count();
            let (units, _, _) = crate::emit(&program)?;
            let text = &units.iter().find(|unit| unit.function == "go").ok_or("`go` isn't emitted")?.text;
            let emitted = text.matches("call void @fennec_out_of_range(").count();
            assert_eq!(reported, emitted, "{body}\n{text}");
        }
        Ok(())
    }

    #[test]
    fn a_loop_over_a_list_s_positions_keeps_only_its_sum_s_check() -> Result<(), String> {
        let found = kept(
            "def go(xs: list[int]) -> int:\n    mut total = 0\n    for i in range(len(xs)):\n        total += xs[i]\n    return total\n",
        )?;
        assert_eq!(found, [(CheckKind::Overflow, "total += xs[i]".to_owned())]);
        Ok(())
    }

    /// A `for` over a list reads each item at its own count, which is short of the list's length
    /// while the body runs: no item it reads or writes back keeps a check, from a parameter, a
    /// field or a `for ref`.
    #[test]
    fn a_loop_over_a_list_s_items_keeps_no_index_check() -> Result<(), String> {
        for body in [
            "def go(xs: list[float]) -> float:\n    mut subtotal = 0.0\n    for x in xs:\n        subtotal += x\n    return subtotal\n",
            "struct Unit:\n    hp: int\n\ndef go(ref units: list[Unit]):\n    for ref unit in units:\n        unit.hp -= 1\n",
            "struct World:\n    xs: list[float]\n\ndef go(world: World) -> float:\n    mut subtotal = 0.0\n    for x in world.xs:\n        subtotal += x\n    return subtotal\n",
            "def go(xs: list[float]) -> float:\n    mut best = 0.0\n    for x in xs:\n        if x > 9.0:\n            break\n        best = x\n    return best\n",
        ] {
            let found = kept(body)?;
            assert!(!found.iter().any(|(what, _)| *what == CheckKind::Bounds), "{body}{found:?}");
        }
        Ok(())
    }

    /// A loop taking a list 4 items a turn, `while at + 4 <= n:`, reads `items[at]` to
    /// `items[at + 3]` with no check, and `at + 1` to `at + 3` can't overflow: the guard says
    /// they're in range. A read past what the guard covers, `items[at + 4]`, keeps its check.
    #[test]
    fn a_guard_taking_k_items_a_turn_covers_their_reads() -> Result<(), String> {
        let covered = "def go(items: list[float]) -> float:\n    n = len(items)\n    mut a = 0.0\n    mut b = 0.0\n    mut at = 0\n    while at + 4 <= n:\n        a += items[at] + items[at + 1]\n        b += items[at + 2] + items[at + 3]\n        at += 4\n    return a + b\n";
        let found = kept(covered)?;
        assert!(!found.iter().any(|(what, _)| *what == CheckKind::Bounds), "{found:?}");
        let overflows = found.iter().filter(|(what, _)| *what == CheckKind::Overflow).count();
        // `at + 4` in the guard, and `at += 4`.
        assert_eq!(overflows, 2, "{found:?}");
        let past = covered.replace("items[at + 3]", "items[at + 4]");
        let found = kept(&past)?;
        assert_eq!(found.iter().filter(|(what, _)| *what == CheckKind::Bounds).count(), 1, "{found:?}");
        Ok(())
    }

    /// An index read twice is checked once, until something could change the list or the index.
    #[test]
    fn an_index_read_twice_keeps_one_check() -> Result<(), String> {
        let found = kept("def go(xs: list[int], at: int) -> int:\n    return xs[at] + xs[at] * 2\n")?;
        let bounds = found.iter().filter(|(what, _)| *what == CheckKind::Bounds).count();
        assert_eq!(bounds, 1, "{found:?}");
        Ok(())
    }

    /// A `match` the checker saw cover every case isn't a check, and nor is a call's failing,
    /// which is its function's; what a builtin checks where it runs is.
    #[test]
    fn a_match_is_no_check_but_a_builtin_s_is() -> Result<(), String> {
        let found = kept(
            "enum Shape:\n    Round\n    Square\n\ndef half(x: int) -> int:\n    return x // 2\n\ndef go(x: float, n: int, shape: Shape) -> int:\n    match shape:\n        case .Round:\n            return int(x) | half(n)\n        case .Square:\n            return n\n",
        )?;
        assert_eq!(found, [(CheckKind::Builtin("int".to_owned()), "int(x)".to_owned())]);
        Ok(())
    }

    /// The overflow checks `go` keeps, as the source each is on.
    fn overflows(body: &str) -> Result<Vec<String>, String> {
        Ok(kept(body)?
            .into_iter()
            .filter(|(what, _)| *what == CheckKind::Overflow)
            .map(|(_, on)| on)
            .collect())
    }

    /// A local written more than once holds what every write gives: a seed kept below a modulus
    /// can't overflow the product that steps it.
    #[test]
    fn a_seed_kept_below_its_modulus_steps_without_a_check() -> Result<(), String> {
        let found = overflows(
            "def go(n: int) -> int:\n    mut seed = 42\n    mut total = 0\n    for _ in range(n):\n        seed = (seed * 3877 + 29573) % 139968\n        total += seed\n    return total\n",
        )?;
        assert_eq!(found, ["total += seed"], "{found:?}");
        Ok(())
    }

    /// One write that could be anything leaves the local's other writes checked too.
    #[test]
    fn a_seed_also_written_from_anything_keeps_its_checks() -> Result<(), String> {
        let found = overflows(
            "def go(n: int, start: int) -> int:\n    mut seed = start\n    for _ in range(n):\n        seed = (seed * 3877 + 29573) % 139968\n    return seed\n",
        )?;
        assert!(found.iter().any(|on| on.contains("seed * 3877")), "{found:?}");
        Ok(())
    }

    /// `x += 1` where `x < y` holds can't pass the highest int, whatever `y` is, and `y -= 1`
    /// where `y > x` holds can't pass the lowest: in a `while`, and through `and`.
    #[test]
    fn a_step_under_a_comparison_keeps_no_check() -> Result<(), String> {
        for body in [
            "def go(n: int) -> int:\n    mut low = 0\n    mut high = n\n    while low < high:\n        low += 1\n        high -= 1\n    return low\n",
            "def go(limit: int, x: float) -> int:\n    mut count = 0\n    while count < limit and x * float(count) <= 4.0:\n        count += 1\n    return count\n",
        ] {
            assert_eq!(overflows(body)?, Vec::<String>::new(), "{body}");
        }
        Ok(())
    }

    /// What doesn't follow from the comparison keeps its check: a step past it, a step by more,
    /// a step where the comparison was changed after, and a second write the comparison doesn't
    /// cover, which keeps the first one's check too, since both go by the same local.
    #[test]
    fn a_step_the_comparison_doesn_t_bound_keeps_its_check() -> Result<(), String> {
        for body in [
            "def go(n: int) -> int:\n    mut x = 0\n    while x < n:\n        x += 2\n    return x\n",
            "def go(n: int) -> int:\n    mut x = 0\n    while x <= n:\n        x += 1\n    return x\n",
            "def go(n: int, m: int) -> int:\n    mut x = 0\n    while x < n:\n        x = m\n        x += 1\n    return x\n",
            "def go(n: int, m: int) -> int:\n    mut x = m\n    if x < n:\n        x += 1\n    x += 1\n    return x\n",
        ] {
            assert!(!overflows(body)?.is_empty(), "{body}");
        }
        Ok(())
    }

    #[test]
    fn divisions_and_shifts_keep_what_a_constant_doesn_t_settle() -> Result<(), String> {
        let found = kept(
            "def go(a: int, b: int, f: float) -> float:\n    c = a // 2 + a % 7 + (a << 3)\n    d = a // b\n    e = a << b\n    return float(c + d + e) / f + f / 2.0\n",
        )?;
        let has = |what: CheckKind, on: &str| found.contains(&(what, on.to_owned()));
        assert!(has(CheckKind::DivideByZero, "a // b"), "{found:?}");
        assert!(has(CheckKind::Overflow, "a // b"), "{found:?}");
        assert!(has(CheckKind::ShiftRange, "a << b"), "{found:?}");
        assert!(has(CheckKind::FloatDivideByZero, "float(c + d + e) / f"), "{found:?}");
        let settled = ["a // 2", "a % 7", "a << 3", "f / 2.0"];
        assert!(!found.iter().any(|(_, on)| settled.contains(&on.as_str())), "{found:?}");
        assert_eq!(found.iter().filter(|(what, _)| *what == CheckKind::ShiftRange).count(), 1, "{found:?}");
        Ok(())
    }

    #[test]
    fn an_index_from_anywhere_and_a_key_keep_their_checks() -> Result<(), String> {
        let found = kept(
            "def go(xs: list[int], at: int, names: dict[str, int], fixed: array[int, 4]) -> int:\n    return xs[at] + names[\"a\"] + fixed[2] + fixed[at]\n",
        )?;
        let has = |what: CheckKind, on: &str| found.contains(&(what, on.to_owned()));
        assert!(has(CheckKind::Bounds, "xs[at]"), "{found:?}");
        assert!(has(CheckKind::MissingKey, "names[\"a\"]"), "{found:?}");
        assert!(has(CheckKind::Bounds, "fixed[at]"), "{found:?}");
        assert!(!found.iter().any(|(_, on)| on == "fixed[2]"), "{found:?}");
        Ok(())
    }

    /// A helper given positions in a list, and a count stepped once a turn of a loop over one,
    /// keeps only its product's check: its sums can't overflow, and what it divides by can't be
    /// 0. The step of the count needs no check either.
    const HELPER: &str = "def go(i: int, j: int) -> float:\n    return 1.0 / float((i + j) * (i + j + 1) // 2 + i + 1)\n\ndef row(v: list[float], i: int) -> float:\n    mut total = 0.0\n    mut j = 0\n    for x in v:\n        total += go(i, j=j) * x\n        j += 1\n    return total\n\ndef main(stdout: Stdout):\n    v = [1.0, 2.0]\n    stdout.print([row(v, i) for i in range(len(v))])\n    return\n";

    #[test]
    fn a_helper_given_positions_keeps_only_its_products_check() -> Result<(), String> {
        let found = kept(HELPER)?;
        assert_eq!(found, [(CheckKind::Overflow, "(i + j) * (i + j + 1)".to_owned())]);
        let row = kept_in(HELPER, "row")?;
        assert!(!row.iter().any(|(what, _)| *what == CheckKind::Overflow), "{row:?}");
        Ok(())
    }

    /// What a helper is given is only known where every call is seen: one something else may
    /// call, through a closure here, or given what isn't known, keeps its checks.
    #[test]
    fn a_helper_called_other_ways_keeps_its_checks() -> Result<(), String> {
        let whole = kept(HELPER)?.len();
        let through = HELPER
            .replace("    v = [1.0, 2.0]\n", "    v = [1.0, 2.0]\n    f = go\n    stdout.print(f(-5, 3))\n");
        assert!(kept(&through)?.len() > whole, "{:?}", kept(&through)?);
        let given = HELPER.replace(
            "    v = [1.0, 2.0]\n",
            "    v = [1.0, 2.0]\n    stdout.print(go(len(v) - 9223372036854775807, j=0))\n",
        );
        assert!(kept(&given)?.len() > whole, "{:?}", kept(&given)?);
        Ok(())
    }

    /// A count stepped once a turn stays within the loop's turns. One stepped twice a turn, in a
    /// loop of its own inside, or one whose loop runs again in an outer loop, isn't known.
    #[test]
    fn a_count_stepped_once_a_turn_needs_no_check() -> Result<(), String> {
        let once =
            "def go(v: list[int]) -> int:\n    mut j = 0\n    for x in v:\n        j += 1\n    return j\n";
        assert_eq!(kept(once)?, []);
        let twice = "def go(v: list[int]) -> int:\n    mut j = 0\n    for x in v:\n        for y in v:\n            j += 1\n    return j\n";
        assert_eq!(kept(twice)?.len(), 1, "{:?}", kept(twice)?);
        let again = "def go(v: list[int]) -> int:\n    mut j = 0\n    while len(v) > 0:\n        for x in v:\n            j += 1\n    return j\n";
        assert_eq!(kept(again)?.len(), 1, "{:?}", kept(again)?);
        let set = "def go(v: list[int], k: int) -> int:\n    mut j = 0\n    for x in v:\n        j += 1\n        if x > 3:\n            j = k\n    return j\n";
        assert_eq!(kept(set)?.len(), 1, "{:?}", kept(set)?);
        Ok(())
    }
}
