//! `crewed{id}(stdout)`: a `shared Racked{id}` of its own, a bag with a list, a list of lists and
//! a dict, changed by launched tasks one after another. Each task takes every number it's sent
//! through two or three locks of the bag in turn. Each lock makes changes of its own:
//! - appends and pops;
//! - appends to one of the rows, a list item's list, and changes to a place in one;
//! - the dict's entries set, removed and popped;
//! - `add_twice`, a `ref self` method, with an argument worked out from the number sent or from the
//!   bag itself;
//! - a loop of a few turns of such changes.
//!
//! A change can crash partway through a lock: a place outside the list or a row, a key popped that
//! isn't there, or an overflow. It can fail there too, through `crew_kept{id}` and `?`. Either way
//! that lock's changes are put back, the earlier locks' stay, and the task ends. A `continue` can
//! leave a lock early instead, which keeps its changes and skips the number's later locks. Between
//! one lock's block and the next, and after the last, the task may crash or fail outside any lock,
//! which keeps every change made before it.
//!
//! After each task, `main` locks the bag at once, calls `add_twice` with an argument of its own
//! working out, and reads the bag. #2516's segfault came at just such a lock, after a task crashed
//! inside one following a `ref self` call with a computed argument in an earlier lock. It came
//! again where the earlier lock's body was a loop appending to a row: the lock's end, written
//! before the loop's body, took the row out again, and the crash in the next lock wrote it over the
//! bag as `None`. So each way a lock's block can end is followed by each way the task can, inside
//! the next lock and outside it.
//!
//! What each step prints is worked out here, from a model of the bag.

use std::fmt::Write as _;

/// The keys a bag's dict may hold.
const KEYS: [&str; 3] = ["a", "b", "c"];

/// The places a change may set in the list: past the end, or before its start, crashes.
const PLACES: [i64; 4] = [0, 1, -1, 3];

/// The rows a change may append to: past the last crashes.
const ROWS: [i64; 3] = [0, 1, -1];

/// The places in a row a change may set: past its end, or before its start, crashes.
const ROW_PLACES: [i64; 3] = [0, -1, 2];

/// Above this, `crew_kept{id}` fails rather than giving back what it's given.
const MOST_KEPT: i64 = 3;

/// Above this, a lock's `continue` leaves it.
const MOST_STAYED: i64 = 2;

/// How many items `crew_cut{id}` has: a place outside them crashes.
const CUT: i64 = 3;

/// An argument written into a lock's body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Arg {
    Literal(i64),
    /// `(number * by)`, from the number the task was sent.
    Times(i64),
    /// `(number + by)`.
    Plus(i64),
    /// `(len(held.items) * by)`, from the bag itself.
    Length(i64),
    /// `(len(held.items) - number)`, from both.
    LengthLess,
}

/// A change to the bag under `lock box as ref held:`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    /// `held.items.append(arg)`.
    Append(Arg),
    /// `_ = held.items.pop()`, which takes nothing from an empty list.
    Pop,
    /// `held.add_twice(arg)`, a `ref self` method appending it twice.
    AddTwice(Arg),
    /// `held.items[at] += arg`, which crashes for a place outside the list.
    Bump(i64, Arg),
    /// `held.counts[key] = arg`, its key by place in `KEYS`.
    SetCount(usize, Arg),
    /// `_ = held.counts.remove(key)`, which takes nothing for a key that isn't there.
    Remove(usize),
    /// `_ = held.counts.pop(key)`, which crashes for a key that isn't there.
    PopCount(usize),
    /// `held.rows[at].append(arg)`, which crashes for a row outside the list.
    AppendRow(i64, Arg),
    /// `held.rows[row][at] += arg`, which crashes for a row outside the list or a place outside
    /// the row.
    BumpRow(i64, i64, Arg),
    /// `held.items.append(crew_kept{id}(arg)?)`, which fails for more than `MOST_KEPT`.
    Kept(Arg),
    /// `if arg > MOST_STAYED: continue`. In a lock's own body it leaves the lock, keeping its
    /// changes, and skips the number's later locks; in a loop's turns, only the rest of a turn.
    Stay(Arg),
    /// `for turn in range(turns):` around changes of their own, none of them a loop.
    Turns(i64, Vec<Change>),
}

/// What a task does after a lock's block ends, outside any lock, before the next lock or the next
/// number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Gap {
    Nothing,
    /// `_ = crew_cut{id}(arg)`, which crashes for a place outside its items.
    Cut(Arg),
    /// `_ = crew_kept{id}(arg)?`, which fails for more than `MOST_KEPT`.
    Kept(Arg),
}

/// One `Crewed` statement.
#[derive(Clone, Debug)]
pub(crate) struct Crew {
    pub(crate) id: usize,
    /// The bag's list and dict to start with, each key by place in `KEYS`.
    pub(crate) items: Vec<i64>,
    pub(crate) rows: Vec<Vec<i64>>,
    pub(crate) counts: Vec<(usize, i64)>,
    /// Each lock a task takes for every number it's sent, in turn, and its changes.
    pub(crate) locks: Vec<Vec<Change>>,
    /// What follows each lock's block, by the lock's place: `Gap::Nothing` past the end.
    pub(crate) gaps: Vec<Gap>,
    /// The numbers each task is sent, the tasks one after another.
    pub(crate) tasks: Vec<Vec<i64>>,
    /// What `main` passes `add_twice` after each task: `(len(held.items) * by)`.
    pub(crate) by: i64,
}

impl Crew {
    fn gap(&self, at: usize) -> Gap {
        self.gaps.get(at).copied().unwrap_or(Gap::Nothing)
    }

    /// Whether a task can fail, through `crew_kept{id}`, and crash through `crew_cut{id}`.
    fn uses(&self) -> (bool, bool) {
        fn kept(changes: &[Change]) -> bool {
            changes.iter().any(|change| match change {
                Change::Kept(_) => true,
                Change::Turns(_, inner) => kept(inner),
                _ => false,
            })
        }
        let fails = self.locks.iter().any(|changes| kept(changes))
            || self.gaps.iter().any(|gap| matches!(gap, Gap::Kept(_)));
        (fails, self.gaps.iter().any(|gap| matches!(gap, Gap::Cut(_))))
    }
}

fn key(at: usize) -> &'static str {
    KEYS.get(at).copied().unwrap_or("a")
}

fn small(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(0)
}

fn picked_from(places: &[i64], choose: &mut impl FnMut(usize) -> usize) -> i64 {
    places.get(choose(places.len())).copied().unwrap_or(0)
}

/// An argument, a fifth each of every kind.
fn arg_picked(choose: &mut impl FnMut(usize) -> usize) -> Arg {
    match choose(5) {
        0 => Arg::Literal(small(choose(9)) - 3),
        1 => Arg::Times(small(choose(4))),
        2 => Arg::Plus(small(choose(5)) - 2),
        3 => Arg::Length(small(choose(3))),
        _ => Arg::LengthLess,
    }
}

/// An argument from the number alone, for outside a lock, where there's no bag to read.
fn number_arg_picked(choose: &mut impl FnMut(usize) -> usize) -> Arg {
    match choose(3) {
        0 => Arg::Literal(small(choose(9)) - 4),
        1 => Arg::Times(small(choose(3))),
        _ => Arg::Plus(small(choose(5)) - 2),
    }
}

/// A change, `add_twice` and a row's append twice as often as each other kind, and one in eight a
/// loop of one or two changes of the other kinds.
fn change_picked(choose: &mut impl FnMut(usize) -> usize) -> Change {
    if choose(8) == 0 {
        let turns = small(choose(4));
        return Change::Turns(turns, (0..=choose(2)).map(|_| plain_change_picked(choose)).collect());
    }
    plain_change_picked(choose)
}

fn plain_change_picked(choose: &mut impl FnMut(usize) -> usize) -> Change {
    match choose(10) {
        0 => {
            let at = picked_from(&ROWS, choose);
            return Change::AppendRow(at, arg_picked(choose));
        }
        1 => {
            let (row, at) = (picked_from(&ROWS, choose), picked_from(&ROW_PLACES, choose));
            return Change::BumpRow(row, at, arg_picked(choose));
        }
        2 => return Change::Kept(arg_picked(choose)),
        3 => return Change::Stay(arg_picked(choose)),
        _ => {}
    }
    match choose(8) {
        0 => Change::Append(arg_picked(choose)),
        1 => Change::Pop,
        2 | 3 => Change::AddTwice(arg_picked(choose)),
        4 => Change::Bump(picked_from(&PLACES, choose), arg_picked(choose)),
        5 => Change::SetCount(choose(KEYS.len()), arg_picked(choose)),
        6 => Change::Remove(choose(KEYS.len())),
        _ => Change::PopCount(choose(KEYS.len())),
    }
}

/// After a lock's block: a quarter each a crash or a failure that may happen, half nothing.
fn gap_picked(choose: &mut impl FnMut(usize) -> usize) -> Gap {
    match choose(4) {
        0 => Gap::Cut(number_arg_picked(choose)),
        1 => Gap::Kept(number_arg_picked(choose)),
        _ => Gap::Nothing,
    }
}

/// A `Crewed` statement: a bag of up to 3 items, 1 or 2 rows of up to 2 items and 3 keys, 2 or 3
/// locks of 1 to 3 changes each with what follows each, and 1 to 3 tasks sent 1 to 4 numbers each.
pub(crate) fn picked(id: usize, choose: &mut impl FnMut(usize) -> usize) -> Crew {
    let items = (0..choose(4)).map(|_| small(choose(10)) - 2).collect();
    let rows = (0..=choose(2)).map(|_| (0..choose(3)).map(|_| small(choose(10)) - 2).collect()).collect();
    let mut counts = Vec::new();
    for at in 0..KEYS.len() {
        if choose(3) != 0 {
            counts.push((at, small(choose(9))));
        }
    }
    let locks: Vec<Vec<Change>> =
        (0..2 + choose(2)).map(|_| (0..=choose(3)).map(|_| change_picked(choose)).collect()).collect();
    let gaps = locks.iter().map(|_| gap_picked(choose)).collect();
    let tasks = (0..=choose(3)).map(|_| (0..=choose(4)).map(|_| small(choose(8)) - 2).collect()).collect();
    Crew { id, items, rows, counts, locks, gaps, tasks, by: small(choose(3)) }
}

/// How a task ended early.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ended {
    Crashed,
    /// Failed with `Turned{id}`.
    Turned,
}

/// How a lock's changes ended, when nothing crashed or failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flow {
    /// Through the last change.
    On,
    /// By a `continue`, partway.
    Left,
}

/// The bag, as the model has it: its dict's entries in the order they went in.
#[derive(Clone)]
struct Bag {
    id: usize,
    items: Vec<i64>,
    rows: Vec<Vec<i64>>,
    counts: Vec<(&'static str, i64)>,
}

/// A place counted from the end when it's negative, and whether it's one of `length`'s.
fn place_in(at: i64, length: usize) -> Option<usize> {
    let length = i64::try_from(length).ok()?;
    let at = if at < 0 { at.checked_add(length)? } else { at };
    usize::try_from(at).ok().filter(|at| i64::try_from(*at).is_ok_and(|at| at < length))
}

impl Bag {
    fn counts_shown(&self) -> String {
        let counts: Vec<String> = self.counts.iter().map(|(key, n)| format!("\"{key}\": {n}")).collect();
        format!("{{{}}}", counts.join(", "))
    }

    fn shown(&self) -> String {
        let rows: Vec<String> = self.rows.iter().map(|row| ints_written(row)).collect();
        format!(
            "Racked{}(items={}, rows=[{}], counts={})",
            self.id,
            ints_written(&self.items),
            rows.join(", "),
            self.counts_shown()
        )
    }

    fn length(&self) -> Option<i64> {
        i64::try_from(self.items.len()).ok()
    }

    /// What `arg` comes to, with `number` what the task was sent, or a crash where it overflows.
    fn arg(&self, arg: Arg, number: i64) -> Result<i64, Ended> {
        match arg {
            Arg::Literal(n) => Some(n),
            Arg::Times(by) => number.checked_mul(by),
            Arg::Plus(by) => number.checked_add(by),
            Arg::Length(by) => self.length().and_then(|length| length.checked_mul(by)),
            Arg::LengthLess => self.length().and_then(|length| length.checked_sub(number)),
        }
        .ok_or(Ended::Crashed)
    }

    /// The bag after one lock's changes and how they ended, or how the task did where one crashes
    /// or fails, which puts them all back.
    fn changed(&self, changes: &[Change], number: i64) -> Result<(Bag, Flow), Ended> {
        let mut bag = self.clone();
        let flow = bag.change(changes, number)?;
        Ok((bag, flow))
    }

    /// Makes `changes` here, partway where one crashes, fails or leaves.
    fn change(&mut self, changes: &[Change], number: i64) -> Result<Flow, Ended> {
        let bag = self;
        let crashed = Ended::Crashed;
        for change in changes {
            match change {
                Change::Append(arg) => {
                    let value = bag.arg(*arg, number)?;
                    bag.items.push(value);
                }
                Change::Pop => {
                    bag.items.pop();
                }
                Change::AddTwice(arg) => {
                    let value = bag.arg(*arg, number)?;
                    bag.items.extend([value, value]);
                }
                Change::Bump(at, arg) => {
                    let value = bag.arg(*arg, number)?;
                    let at = place_in(*at, bag.items.len()).ok_or(crashed)?;
                    let item = bag.items.get_mut(at).ok_or(crashed)?;
                    *item = item.checked_add(value).ok_or(crashed)?;
                }
                Change::SetCount(at, arg) => {
                    let value = bag.arg(*arg, number)?;
                    match bag.counts.iter_mut().find(|(held, _)| *held == key(*at)) {
                        Some((_, n)) => *n = value,
                        None => bag.counts.push((key(*at), value)),
                    }
                }
                Change::Remove(at) => bag.counts.retain(|(held, _)| *held != key(*at)),
                Change::PopCount(at) => {
                    let place = bag.counts.iter().position(|(held, _)| *held == key(*at)).ok_or(crashed)?;
                    bag.counts.remove(place);
                }
                Change::AppendRow(at, arg) => {
                    let value = bag.arg(*arg, number)?;
                    let at = place_in(*at, bag.rows.len()).ok_or(crashed)?;
                    bag.rows.get_mut(at).ok_or(crashed)?.push(value);
                }
                Change::BumpRow(row, at, arg) => {
                    let value = bag.arg(*arg, number)?;
                    let row = place_in(*row, bag.rows.len()).ok_or(crashed)?;
                    let row = bag.rows.get_mut(row).ok_or(crashed)?;
                    let at = place_in(*at, row.len()).ok_or(crashed)?;
                    let item = row.get_mut(at).ok_or(crashed)?;
                    *item = item.checked_add(value).ok_or(crashed)?;
                }
                Change::Kept(arg) => {
                    let value = kept(bag.arg(*arg, number)?)?;
                    bag.items.push(value);
                }
                Change::Stay(arg) => {
                    if bag.arg(*arg, number)? > MOST_STAYED {
                        return Ok(Flow::Left);
                    }
                }
                Change::Turns(turns, inner) => {
                    for _ in 0..*turns {
                        // A `continue` in a turn goes on to the next turn.
                        bag.change(inner, number)?;
                    }
                }
            }
        }
        Ok(Flow::On)
    }

    /// What `gap` does after a lock's block: nothing rolls back.
    fn gap(&self, gap: Gap, number: i64) -> Result<(), Ended> {
        match gap {
            Gap::Nothing => Ok(()),
            Gap::Cut(arg) => {
                place_in(self.arg(arg, number)?, usize::try_from(CUT).unwrap_or(0)).ok_or(Ended::Crashed)?;
                Ok(())
            }
            Gap::Kept(arg) => kept(self.arg(arg, number)?).map(|_| ()),
        }
    }

    /// Runs a task sent `numbers` through every lock and what follows each, keeping what's done
    /// up to where it ends early, if it does.
    fn ran(&mut self, crew: &Crew, numbers: &[i64]) -> Option<Ended> {
        'numbers: for number in numbers {
            for (at, changes) in crew.locks.iter().enumerate() {
                let (changed, flow) = match self.changed(changes, *number) {
                    Ok(done) => done,
                    Err(ended) => return Some(ended),
                };
                *self = changed;
                if flow == Flow::Left {
                    continue 'numbers;
                }
                if let Err(ended) = self.gap(crew.gap(at), *number) {
                    return Some(ended);
                }
            }
        }
        None
    }
}

/// What `crew_kept{id}` gives back, or its failure.
fn kept(value: i64) -> Result<i64, Ended> {
    if value > MOST_KEPT { Err(Ended::Turned) } else { Ok(value) }
}

/// What `crewed{id}` prints.
pub(crate) fn printed(crew: &Crew) -> Vec<String> {
    let mut bag = Bag {
        id: crew.id,
        items: crew.items.clone(),
        rows: crew.rows.clone(),
        counts: crew.counts.iter().map(|(at, n)| (key(*at), *n)).collect(),
    };
    let mut lines = Vec::new();
    for numbers in &crew.tasks {
        // A crash or a failure in a lock puts back that lock's changes and ends the task, the
        // locks before it kept; outside a lock, it keeps them all.
        match bag.ran(crew, numbers) {
            Some(Ended::Crashed) => lines.push("crashed".to_owned()),
            Some(Ended::Turned) => lines.push("turned".to_owned()),
            None => {}
        }
        let added = bag.length().unwrap_or(0).saturating_mul(crew.by);
        bag.items.extend([added, added]);
        lines.push(format!("{} {}", bag.items.len(), bag.counts_shown()));
        lines.push(bag.shown());
    }
    lines
}

fn arg_written(arg: Arg) -> String {
    let signed = |by: i64| if by < 0 { format!("- {}", -by) } else { format!("+ {by}") };
    match arg {
        Arg::Literal(n) => n.to_string(),
        Arg::Times(by) => format!("(number * {by})"),
        Arg::Plus(by) => format!("(number {})", signed(by)),
        Arg::Length(by) => format!("(len(held.items) * {by})"),
        Arg::LengthLess => "(len(held.items) - number)".to_owned(),
    }
}

/// `change` as lines at `indent`, each ending its line, in crew `id`'s task.
fn change_written(id: usize, change: &Change, indent: &str) -> String {
    let line = match change {
        Change::Turns(turns, inner) => {
            let mut out = format!("{indent}for _ in range({turns}):\n");
            for change in inner {
                out.push_str(&change_written(id, change, &format!("{indent}    ")));
            }
            return out;
        }
        Change::Stay(arg) => {
            return format!("{indent}if {} > {MOST_STAYED}:\n{indent}    continue\n", arg_written(*arg));
        }
        Change::AppendRow(at, arg) => format!("held.rows[{at}].append({})", arg_written(*arg)),
        Change::BumpRow(row, at, arg) => format!("held.rows[{row}][{at}] += {}", arg_written(*arg)),
        Change::Kept(arg) => format!("held.items.append(crew_kept{id}({})?)", arg_written(*arg)),
        Change::Append(arg) => format!("held.items.append({})", arg_written(*arg)),
        Change::Pop => "_ = held.items.pop()".to_owned(),
        Change::AddTwice(arg) => format!("held.add_twice({})", arg_written(*arg)),
        Change::Bump(at, arg) => format!("held.items[{at}] += {}", arg_written(*arg)),
        Change::SetCount(at, arg) => format!("held.counts[\"{}\"] = {}", key(*at), arg_written(*arg)),
        Change::Remove(at) => format!("_ = held.counts.remove(\"{}\")", key(*at)),
        Change::PopCount(at) => format!("_ = held.counts.pop(\"{}\")", key(*at)),
    };
    format!("{indent}{line}\n")
}

/// `gap` as a line of crew `id`'s task, outside its locks.
fn gap_written(id: usize, gap: Gap) -> String {
    match gap {
        Gap::Nothing => String::new(),
        Gap::Cut(arg) => format!("        _ = crew_cut{id}({})\n", arg_written(arg)),
        Gap::Kept(arg) => format!("        _ = crew_kept{id}({})?\n", arg_written(arg)),
    }
}

fn ints_written(items: &[i64]) -> String {
    let items: Vec<String> = items.iter().map(i64::to_string).collect();
    format!("[{}]", items.join(", "))
}

/// The task's function, what sends to it, and `crewed{id}` itself.
pub(crate) fn written(crew: &Crew) -> String {
    let id = crew.id;
    let (fails, cuts) = crew.uses();
    let mut out = format!(
        "struct Racked{id}:\n    items: list[int]\n    rows: list[list[int]]\n    counts: dict[str, int]\n\n    \
         def add_twice(ref self, n: int):\n        self.items.append(n)\n        self.items.append(n)\n\n"
    );
    if fails {
        let _ = write!(
            out,
            "error Turned{id}:\n    code: int\n\ndef crew_kept{id}(value: int) -> int fails Turned{id}:\n    if value \
             > {MOST_KEPT}:\n        fail Turned{id}(code=value)\n    return value\n\n"
        );
    }
    if cuts {
        // `CUT` items.
        let _ = write!(
            out,
            "def crew_cut{id}(place: int) -> int:\n    parts = [1, 2, 3]\n    return parts[place]\n\n"
        );
    }
    let turned = if fails { format!(" | Turned{id}") } else { String::new() };
    let worker_fails = if fails { format!(" fails Turned{id}") } else { String::new() };
    // A worker that can fail passes it up through its arrow function.
    let passed = if fails { "?" } else { "" };
    let _ = writeln!(out, "def crew_worker{id}(inbox: Inbox[int], box: shared Racked{id}){worker_fails}:");
    out.push_str("    for number in inbox:\n");
    for (at, changes) in crew.locks.iter().enumerate() {
        out.push_str("        lock box as ref held:\n");
        for change in changes {
            out.push_str(&change_written(id, change, "            "));
        }
        out.push_str(&gap_written(id, crew.gap(at)));
    }
    let _ = write!(
        out,
        "\ndef crew_sent{id}(box: shared Racked{id}, items: list[int]) fails Crashed | Closed | TimedOut{turned}:\n    \
         with launch((inbox) => crew_worker{id}(inbox, box){passed})? as sends:\n        for item in items:\n            \
         sends.send(item)?\n\n"
    );
    let counts: Vec<String> = crew.counts.iter().map(|(at, n)| format!("\"{}\": {n}", key(*at))).collect();
    let rows: Vec<String> = crew.rows.iter().map(|row| ints_written(row)).collect();
    let _ = writeln!(
        out,
        "def crewed{id}(stdout: Stdout):\n    shared box = Racked{id}(items={}, rows=[{}], counts={{{}}})",
        ints_written(&crew.items),
        rows.join(", "),
        counts.join(", ")
    );
    let turned_case = if fails {
        format!("        case Turned{id}():\n            stdout.print(\"turned\")\n")
    } else {
        String::new()
    };
    for numbers in &crew.tasks {
        let _ = write!(
            out,
            "    crew_sent{id}(box, items={}) except why:\n        case Crashed():\n            stdout.print(\"crashed\")\n        \
             case Closed():\n            stdout.print(\"closed\")\n        case TimedOut():\n            \
             stdout.print(\"timeout\")\n{turned_case}    lock box as ref held:\n        held.add_twice((len(held.items) * {}))\n        \
             stdout.print(len(held.items), held.counts)\n    lock box as held:\n        stdout.print(held)\n",
            ints_written(numbers),
            crew.by
        );
    }
    out.push('\n');
    out
}
