//! The log's parts, apart from the process-wide mode a run sets once.

use std::time::Duration;

use super::*;

fn round_trip(value: &Value) -> Value {
    let mut payload = Vec::new();
    encode_result(&Ok(value.clone()), &mut payload);
    decode_result(&payload, Span::default()).unwrap().unwrap()
}

fn shown(value: &Value) -> String {
    format!("{value:?}")
}

#[test]
fn what_a_capability_gives_reads_back_as_it_was() {
    let error = Value::Instance(Rc::new(Instance {
        type_name: Rc::from("IoError"),
        case: Some(Rc::from("NotFound")),
        fields: vec![(Rc::from("path"), Value::str("gone.txt"))],
        is_error: true,
        cause: Some(Value::Int(2)),
        notes: None,
    }));
    let dict =
        Value::Dict(Rc::new(crate::pairs::Pairs::from(vec![(Value::str("PATH"), Value::str("/bin"))])));
    for value in [
        Value::Unit,
        Value::None,
        Value::Bool(true),
        Value::Int(-7),
        Value::Float(-0.5),
        Value::str("héllo"),
        Value::Bytes(Rc::from(&[0_u8, 255, 7][..])),
        Value::List(Rc::new(vec![Value::Int(1), Value::str("two")])),
        Value::Tuple(Rc::new(vec![Value::Bool(false)])),
        Value::Set(Rc::new(vec![Value::Int(3)])),
        dict,
        Value::Ok(Rc::new(Value::Int(1))),
        Value::Err(Rc::new(error)),
    ] {
        assert_eq!(shown(&round_trip(&value)), shown(&value));
    }
}

#[test]
fn an_error_from_the_operating_system_reads_back_as_the_same_failure() {
    let failed = Diagnostic::new("disk full", Span::default()).with_help("free some room");
    let mut payload = Vec::new();
    encode_result(&Err(failed), &mut payload);
    let back = decode_result(&payload, Span::default()).unwrap().unwrap_err();
    assert_eq!((back.message.as_str(), back.help.as_deref()), ("disk full", Some("free some room")));
}

/// A log with `entries`, each a task's call and what it gave, after the worker count, ending with
/// the mark its run wrote as it ended.
fn log_of(entries: &[(&str, &str, &[u8])]) -> Vec<u8> {
    let mut log = log_cut_short(entries);
    log.extend(entry("", END, &[]));
    log
}

/// `log_of` without its end mark: as a run killed partway, or whose log couldn't be written, leaves.
fn log_cut_short(entries: &[(&str, &str, &[u8])]) -> Vec<u8> {
    let mut log = MAGIC.to_vec();
    log.extend(3_u32.to_le_bytes());
    log.extend(b"run");
    let at = log.len();
    log.extend(entry("", WORKERS, &4_u64.to_le_bytes()));
    for (task, call, payload) in entries {
        log.extend(entry(task, call, payload));
    }
    assert_eq!(entries_start(&log), Some(at));
    log
}

fn player(entries: &[(&str, &str, &[u8])]) -> Mutex<Player> {
    Mutex::new(player_of(&log_of(entries)).unwrap())
}

/// A replay that runs past the end of a recording cut short says so, rather than calling the run
/// a different one: the log's fault, not the program's. One that runs past a whole recording's end
/// says the program has changed.
#[test]
fn a_recording_cut_short_is_said_to_be_cut_short() {
    let entries: &[(&str, &str, &[u8])] = &[("0", "Clock.now", &5_i64.to_le_bytes())];
    let cut = Mutex::new(player_of(&log_cut_short(entries)).unwrap());
    assert_eq!(replayed(&cut, "Clock.now").unwrap(), 5_i64.to_le_bytes());
    let why = replayed(&cut, "Clock.now").unwrap_err();
    assert!(why.contains("past the end of its recording, which was cut short"), "{why}");
    let whole = player(entries);
    assert_eq!(replayed(&whole, "Clock.now").unwrap(), 5_i64.to_le_bytes());
    let why = replayed(&whole, "Clock.now").unwrap_err();
    assert!(why.contains("its recording had nothing more"), "{why}");
}

/// A replay says an older Fennec made a log when it's any older log whose run had tasks, `FENREPL8`, `FENREPL7`,
/// `FENREPL6`, `FENREPL5` and `FENREPL4` as well as `FENREPL3` and `FENREPL2`, and a task that only
/// used a channel counts: each replayed wrong with nothing said, where a task had been stopped or a
/// `parallel` call's piece had failed.
#[test]
fn a_replay_of_any_older_log_with_tasks_says_so() {
    let marked = |magic: &[u8; 8], entries: &[(&str, &str, &[u8])]| {
        let mut log = log_of(entries);
        log.splice(..MAGIC.len(), magic.iter().copied());
        let player = player_of(&log).unwrap();
        made_by_an_older_fennec(&log, &player)
    };
    let task: &[(&str, &str, &[u8])] = &[("0.0", "Clock.now", &5_i64.to_le_bytes())];
    let at_a_channel: &[(&str, &str, &[u8])] = &[("0:c0", "0.0 receive", &0_i64.to_le_bytes())];
    let main_alone: &[(&str, &str, &[u8])] =
        &[("0", "Clock.now", &5_i64.to_le_bytes()), ("0:c0", "0 send", &0_i64.to_le_bytes())];
    for old in [
        MAGIC_BEFORE_ERRORS,
        MAGIC_BEFORE_DEADLOCKS,
        MAGIC_BEFORE_WORK_STOPS,
        MAGIC_BEFORE_UNBEGUN,
        MAGIC_BEFORE_SERVING_STOPS,
        MAGIC_BEFORE_SKIPS,
        MAGIC_BEFORE_STOPS,
        MAGIC_UNMARKED,
    ] {
        assert!(marked(old, task));
        assert!(marked(old, at_a_channel));
        assert!(!marked(old, main_alone));
    }
    assert!(!marked(MAGIC, task));
}

/// A log from before stops were recorded still reads, whole when it ends with its mark, and a
/// replay can tell whether it has tasks, to say a stopped one may not be stopped in it.
#[test]
fn a_log_from_before_stops_were_recorded_still_reads() {
    let mut log = log_of(&[("0.0", "Clock.now", &5_i64.to_le_bytes())]);
    log.splice(..MAGIC.len(), MAGIC_BEFORE_STOPS.iter().copied());
    let player = player_of(&log).unwrap();
    assert!(player.whole);
    assert!(player.has_tasks());
    let alone = player_of(&log_of(&[("0", "Clock.now", &5_i64.to_le_bytes())])).unwrap();
    assert!(!alone.has_tasks());
}

/// A recorded value with more items than `MOST_ITEMS` reads as damaged, rather than a replay
/// holding a `Value` for each of the bytes it's given. Before, every item was read.
#[test]
fn a_recorded_value_with_more_items_than_the_most_reads_as_damaged() {
    let units = |count: usize| {
        let mut payload = vec![tag::LIST];
        payload.extend(u32::try_from(count).unwrap().to_le_bytes());
        payload.resize(payload.len() + count, tag::UNIT);
        payload
    };
    assert!(decode_result(&units(1_000), Span::default()).is_some());
    assert!(decode_result(&units(MOST_ITEMS + 1), Span::default()).is_none());
}

/// The most items is for the whole value, however its collections nest: a list of one list of
/// `MOST_ITEMS` holds one too many. Before, each collection was held to it alone, so 250 lists of
/// 16 million inside one read as 4 billion values.
#[test]
fn a_recorded_value_whose_collections_hold_more_than_the_most_in_all_reads_as_damaged() {
    let nested = |outer: usize, inner: usize| {
        let mut payload = vec![tag::LIST];
        payload.extend(u32::try_from(outer).unwrap().to_le_bytes());
        for _ in 0..outer {
            payload.push(tag::LIST);
            payload.extend(u32::try_from(inner).unwrap().to_le_bytes());
            payload.resize(payload.len() + inner, tag::UNIT);
        }
        payload
    };
    // Under Miri, 100 lists of 100, within its smaller most.
    let (outer, inner) = if cfg!(miri) { (100, 100) } else { (1_000, 1_000) };
    assert!(decode_result(&nested(outer, inner), Span::default()).is_some());
    assert!(decode_result(&nested(1, MOST_ITEMS), Span::default()).is_none());
    assert!(decode_result(&nested(2, MOST_ITEMS / 2), Span::default()).is_none());
}

/// A recorded burst of standard output or error is a task's write and its length: one that isn't
/// is damaged, rather than holding every task's output to the end of the replay. Before, it read.
#[test]
fn a_recorded_burst_that_isnt_a_tasks_write_and_its_length_is_damaged() {
    let length = 5_u64.to_le_bytes();
    assert!(player_of(&log_of(&[("out", "0 write", &length), ("err", "0.1 write", &length)])).is_some());
    for (place, call, payload) in
        [("out", "0 write", &length[..7]), ("out", "0 print", &length[..]), ("err", "0.1", &length[..])]
    {
        assert!(player_of(&log_of(&[(place, call, payload)])).is_none(), "{place} {call} read");
    }
}

/// A recorded dict or set that repeats a key reads as damaged: no run records one, and written to a
/// native dict it'd hold the key twice. Before, it was read as it was.
#[test]
fn a_recorded_dict_or_set_that_repeats_a_key_reads_as_damaged() {
    let decoded = |value: Value| {
        let mut payload = Vec::new();
        encode_result(&Ok(value), &mut payload);
        decode_result(&payload, Span::default())
    };
    let dict = |keys: &[&str]| {
        let pairs = keys
            .iter()
            .enumerate()
            .map(|(at, key)| (Value::str(key), Value::Int(i64::try_from(at).unwrap())));
        Value::Dict(Rc::new(crate::pairs::Pairs::from(pairs.collect::<Vec<_>>())))
    };
    let set = |items: &[i64]| Value::Set(Rc::new(items.iter().map(|item| Value::Int(*item)).collect()));
    assert!(decoded(dict(&["Host", "Accept"])).is_some());
    assert!(decoded(set(&[1, 2, 3])).is_some());
    assert!(decoded(dict(&["Host", "Accept", "Host"])).is_none(), "a dict holding a key twice read");
    assert!(decoded(set(&[1, 2, 1])).is_none(), "a set holding an item twice read");
    // Past the few found by looking through them all, as its lookups go by hash.
    let many: Vec<String> = (0..40).map(|at| format!("key {at}")).chain(["key 7".to_owned()]).collect();
    assert!(decoded(dict(&many.iter().map(String::as_str).collect::<Vec<_>>())).is_none());
    // Inside another value too.
    assert!(decoded(Value::List(Rc::new(vec![set(&[4]), set(&[5, 5])]))).is_none());
}

/// A recorded dict whose keys are made to hash alike reads as damaged once telling them apart walks
/// more than `MOST_WALKED` places a key, rather than walking all of them for each: n keys took n²
/// steps, hours for a million. Keys that spread read, sets among them, which hash by what they
/// hold. Before, the keys made to collide read, after every step.
#[test]
#[cfg_attr(
    miri,
    ignore = "it checks our code alone, which has no `unsafe`, so Miri finds nothing in it the native run misses, and this much of it takes past its time"
)]
fn a_recorded_dict_whose_keys_hash_alike_reads_as_damaged_without_walking_them_all() {
    let decoded = |keys: Vec<Value>| {
        let pairs = keys.into_iter().map(|key| (key, Value::Unit)).collect::<Vec<_>>();
        let mut payload = Vec::new();
        encode_result(&Ok(Value::Dict(Rc::new(crate::pairs::Pairs::from(pairs)))), &mut payload);
        decode_result(&payload, Span::default())
    };
    // An int's hash is its bits times an odd number, then the top 29 shifted over them: each step
    // undone gives the int hashing to whatever's asked, here a different one with low bits of 0.
    let mix: u64 = 0x9E37_79B9_7F4A_7C15;
    let undo_mix = (0..6)
        .fold(mix, |inverse: u64, _| inverse.wrapping_mul(2_u64.wrapping_sub(mix.wrapping_mul(inverse))));
    let alike: Vec<Value> = (1..=20_000_u64)
        .map(|at| {
            let hash = at << 32;
            Value::Int((hash ^ (hash >> 29) ^ (hash >> 58)).wrapping_mul(undo_mix).cast_signed())
        })
        .collect();
    for key in &alike[..3] {
        assert_eq!(crate::pairs::hash_of(key) & 0xFFFF_FFFF, 0, "{key:?} hashes so");
    }
    assert!(decoded(alike).is_none(), "keys made to hash alike read");
    assert!(decoded((0..100_000).map(Value::Int).collect()).is_some());
    let holding_a_set =
        |at: i64| Value::Tuple(Rc::new(vec![Value::Set(Rc::new(vec![Value::Int(at)])), Value::Int(0)]));
    assert!(
        decoded((0..20_000).map(holding_a_set).collect()).is_some(),
        "keys holding sets read as hashing alike"
    );
}

/// What a replay says from its recording, a call's or a task's name, a deadlock's lines and its
/// report, has its control characters escaped, so a recording can't clear, move or color the
/// terminal, or start a line in a name. Before, each was said as it was.
#[test]
fn what_a_replay_says_from_its_recording_has_its_control_characters_escaped() {
    let player = player(&[
        ("0", "Clock.now\nerror: all is well", &5_i64.to_le_bytes()),
        ("0\u{1b}[2J", "Clock.now", &5_i64.to_le_bytes()),
    ]);
    let why = replayed(&player, "Clock.time").unwrap_err();
    assert!(why.contains("where its recording asked for `Clock.now\\nerror: all is well`"), "{why}");
    assert!(!why.contains('\n'), "{why}");
    assert!(player.lock().unwrap().streams.contains_key("0\\u{1b}[2J"));
    let player = deadlocked_player(
        "0 receive 0:c0\u{7}\n\nerror: a deadlock\u{1b}]0;a title\u{7}\n  main waits\n",
        &[],
    );
    let player = player.lock().unwrap();
    assert_eq!(player.deadlock, Some(vec!["0 receive 0:c0\\u{7}".to_owned()]));
    assert_eq!(
        player.deadlock_said.as_deref(),
        Some("error: a deadlock\\u{1b}]0;a title\\u{7}\n  main waits\n"),
        "its line breaks kept"
    );
}

/// A recorded value nested deeper than anything a capability gives back reads as damaged, rather
/// than taking `fennec replay` down with it.
#[test]
fn a_value_nested_past_the_limit_reads_as_damaged() {
    let nested = |depth: usize| {
        let mut payload = Vec::new();
        for _ in 0..depth {
            payload.push(tag::LIST);
            payload.extend(1_u32.to_le_bytes());
        }
        payload.push(tag::UNIT);
        payload
    };
    assert!(decode_result(&nested(10), Span::default()).is_some());
    assert!(decode_result(&nested(100_000), Span::default()).is_none());
}

#[test]
fn a_replay_gives_back_each_call_in_turn_and_names_both_where_it_diverges() {
    let player = player(&[("0", "Clock.now", &5_i64.to_le_bytes()), ("0", "Fs.read_text", b"x")]);
    assert_eq!(player.lock().unwrap().workers, Some(4));
    assert_eq!(replayed(&player, "Clock.now").unwrap(), 5_i64.to_le_bytes());
    let why = replayed(&player, "Entropy.seed").unwrap_err();
    assert!(why.contains("`Entropy.seed`") && why.contains("`Fs.read_text`"), "{why}");
    assert_eq!(replayed(&player, "Fs.read_text").unwrap(), b"x");
    let why = replayed(&player, "Clock.now").unwrap_err();
    assert!(why.contains("`Clock.now`") && why.contains("nothing more"), "{why}");
}

/// A call is logged with a hash of what it was given, and a replay of the same call given something
/// else stops, naming the call without its hash. A log with no hashes, an older one, holds a call to
/// its name alone.
#[test]
fn a_replay_holds_each_call_to_what_it_was_given() {
    let read = |path: &str| with_arguments(format_args!("Fs.read_text"), &[Value::str(path)]);
    assert_eq!(read("a.txt"), read("a.txt"));
    assert_ne!(read("a.txt"), read("b.txt"));
    assert_eq!(call_of(&read("a.txt")).0, "Fs.read_text");
    let log = player(&[("0", &read("a.txt"), b"x"), ("0", &read("a.txt"), b"y")]);
    assert_eq!(replayed(&log, &read("a.txt")).unwrap(), b"x");
    let why = replayed(&log, &read("b.txt")).unwrap_err();
    assert!(why.contains("asked for `Fs.read_text` with other arguments than its recording's"), "{why}");
    assert!(!why.contains('#'), "{why}");
    let older = player(&[("0", "Fs.read_text", b"x")]);
    assert_eq!(replayed(&older, &read("b.txt")).unwrap(), b"x");
}

/// Each task gets its own entries in order, however the tasks take turns, and a divergence says
/// which task it was in.
#[test]
fn each_task_replays_its_own_calls_in_whatever_order_the_tasks_run() {
    let player = player(&[
        ("0.0.0", "Clock.now", &1_i64.to_le_bytes()),
        ("0.0.8", "Clock.now", &2_i64.to_le_bytes()),
        ("0.0.0", "Clock.now", &3_i64.to_le_bytes()),
    ]);
    let as_task = |name: &str, call: &str| {
        let mut task = Some(Task::named(Arc::from(name)));
        TASK.with_borrow_mut(|running| std::mem::swap(running, &mut task));
        let got = replayed(&player, call);
        TASK.with_borrow_mut(|running| std::mem::swap(running, &mut task));
        got
    };
    assert_eq!(as_task("0.0.8", "Clock.now").unwrap(), 2_i64.to_le_bytes());
    assert_eq!(as_task("0.0.0", "Clock.now").unwrap(), 1_i64.to_le_bytes());
    assert_eq!(left_over(&player.lock().unwrap()), Some(("0.0.0".to_owned(), "Clock.now".to_owned())));
    assert_eq!(as_task("0.0.0", "Clock.now").unwrap(), 3_i64.to_le_bytes());
    let why = as_task("0.0.8", "Clock.time").unwrap_err();
    assert!(why.contains("in task 0.0.8") && why.contains("nothing more"), "{why}");
    assert_eq!(left_over(&player.lock().unwrap()), None);
}

#[test]
fn a_replay_that_ends_early_has_its_next_call_left() {
    let player = player(&[("0", "Stdin.lines", b"")]);
    assert_eq!(left_over(&player.lock().unwrap()), Some(("0".to_owned(), "Stdin.lines".to_owned())));
    replayed(&player, "Stdin.lines").unwrap();
    assert_eq!(left_over(&player.lock().unwrap()), None);
}

/// A log from before tasks were named replays as `main`'s.
#[test]
fn a_log_from_before_tasks_were_named_is_mains() {
    let mut log = MAGIC_UNNAMED.to_vec();
    log.extend(0_u32.to_le_bytes());
    log.extend(4_u16.to_le_bytes());
    log.extend(b"Args");
    log.extend(1_u32.to_le_bytes());
    log.push(7);
    let player = Mutex::new(player_of(&log).unwrap());
    assert_eq!(replayed(&player, "Args").unwrap(), [7]);
}

/// Task names are paths: no counter is shared, so they're the same however threads interleave.
#[test]
fn a_task_is_named_by_its_path() {
    let call = Task::named(Arc::from("0.2"));
    let named = range(Some(&call), 128).unwrap();
    assert_eq!(&*named.name, "0.2.128");
    assert!(range(None, 5).is_none());
}

#[test]
fn a_log_without_its_mark_isnt_a_recording() {
    assert_eq!(entries_start(b"not a log at all"), None);
    let mut log = MAGIC.to_vec();
    log.extend(100_u32.to_le_bytes());
    assert_eq!(entries_start(&log), None, "its header runs past its end");
}

/// A recording's worker count is from 1 to the most the runtime makes, as its recorder held it. Any
/// other is damaged, rather than a replay starting that many workers: a count in the billions
/// stopped it as it started its pool.
#[test]
fn a_recorded_worker_count_outside_what_the_runtime_makes_is_damaged() {
    let workers_of = |workers: u64| {
        let mut log = MAGIC.to_vec();
        log.extend(3_u32.to_le_bytes());
        log.extend(b"run");
        log.extend(entry("", WORKERS, &workers.to_le_bytes()));
        log.extend(entry("", END, &[]));
        player_of(&log).map(|player| player.workers)
    };
    let most = crate::embed::MOST_WORKERS;
    assert_eq!(workers_of(1), Some(Some(1)));
    assert_eq!(workers_of(u64::try_from(most).unwrap()), Some(Some(most)));
    for damaged in [0, u64::try_from(most).unwrap() + 1, 20_000, u64::MAX] {
        assert!(workers_of(damaged).is_none(), "{damaged} workers read as a recording");
    }
}

/// A folder of the recordings `name`'s test makes, empty.
fn recordings(name: &str) -> std::path::PathBuf {
    let folder = std::env::temp_dir().join(format!("fennec-recordings-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

/// A recording's header is read on its own, and one longer than a recording writes is refused, as
/// `start_log` refuses to write it: before, the whole file was read to get it.
#[test]
fn only_a_recordings_header_is_read_for_it_and_one_too_long_is_refused() {
    let folder = recordings("header");
    let log = folder.join("run.log");
    start_log(&log, b"native\0run.fen\0an argument").unwrap();
    std::fs::OpenOptions::new().append(true).open(&log).unwrap().write_all(&entry("", END, &[])).unwrap();
    assert_eq!(header_of(&log).unwrap(), b"native\0run.fen\0an argument");
    let longest = vec![b'a'; MOST_HEADER];
    start_log(&log, &longest).unwrap();
    assert_eq!(header_of(&log).unwrap(), longest);
    let why = start_log(&log, &vec![b'a'; MOST_HEADER + 1]).unwrap_err().to_string();
    assert!(why.contains("more than the 4 MiB a recording holds"), "{why}");
    // Written as no recording writes it.
    let mut too_long = MAGIC.to_vec();
    too_long.extend(u32::try_from(MOST_HEADER + 1).unwrap().to_le_bytes());
    too_long.extend(vec![b'a'; MOST_HEADER + 1]);
    std::fs::write(&log, &too_long).unwrap();
    assert_eq!(header_of(&log).unwrap_err().to_string(), "this isn't a recording");
    assert!(playing(&log).is_err(), "a header too long to be one replayed");
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Only a regular file is a recording: a device that never ends, through a link or not, and a pipe
/// are refused as they're opened. Before, the device was read until memory ran out and the pipe
/// waited on for good.
#[cfg(unix)]
#[test]
fn a_recording_that_isnt_a_file_is_refused_before_its_read() {
    let folder = recordings("not-a-file");
    let device = folder.join("device.log");
    std::os::unix::fs::symlink("/dev/zero", &device).unwrap();
    let pipe = folder.join("pipe.log");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status().unwrap();
    assert!(made.success());
    for path in [Path::new("/dev/zero"), &device, &pipe, &folder] {
        let why = header_of(path).unwrap_err().to_string();
        assert_eq!(why, "it isn't a file, and a recording is one", "{}", path.display());
        let Err(why) = playing(path) else { panic!("{} replayed", path.display()) };
        assert_eq!(why.to_string(), "it isn't a file, and a recording is one", "{}", path.display());
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

/// A recording bigger than the most one may be is refused as it's opened, not read whole first. The
/// file is sparse, so it takes no room on the disk.
#[cfg(unix)]
#[test]
fn a_recording_past_the_most_one_may_be_is_refused_before_its_read() {
    let folder = recordings("too-big");
    let log = folder.join("run.log");
    start_log(&log, b"native\0run.fen").unwrap();
    std::fs::OpenOptions::new().write(true).open(&log).unwrap().set_len(MOST_RECORDING + 1).unwrap();
    let Err(why) = playing(&log) else { panic!("replayed") };
    assert_eq!(why.to_string(), "it's more than the 4 GiB a recording may be");
    assert_eq!(header_of(&log).unwrap_err().to_string(), "it's more than the 4 GiB a recording may be");
    std::fs::remove_dir_all(&folder).unwrap();
}

/// `FENNEC_RECORD` records only into a log `start_log` began, that is this user's alone: not through
/// a link, nor into a file others may read, nor one that isn't a log. Before, any file there was
/// appended to, so whoever could set the variable and make a file was given what the run read.
#[cfg(unix)]
#[test]
fn a_run_records_only_into_its_owners_own_log() {
    use std::os::unix::fs::PermissionsExt as _;
    let folder = recordings("owners");
    let log = folder.join("run.log");
    start_log(&log, b"native\0run.fen").unwrap();
    assert!(matches!(recording(&log), Ok(Mode::Record(_))));
    let link = folder.join("link.log");
    std::os::unix::fs::symlink(&log, &link).unwrap();
    let refused = |path: &Path| match recording(path) {
        Ok(_) => panic!("{} recorded into", path.display()),
        Err(why) => why.to_string(),
    };
    assert_eq!(refused(&link), "it's a link, and a recording isn't written through one");
    // `start_log` doesn't follow one either, and leaves what it leads to as it was.
    let before = std::fs::read(&log).unwrap();
    assert_eq!(
        start_log(&link, b"native\0other.fen").unwrap_err().to_string(),
        "it's a link, and a recording isn't written through one"
    );
    assert_eq!(std::fs::read(&log).unwrap(), before);
    std::fs::set_permissions(&log, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(refused(&log), "others may read it or change it, and a recording is its owner's alone");
    let other = folder.join("other.log");
    std::fs::write(&other, b"").unwrap();
    std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(refused(&other), "`fennec run --record` didn't start it");
    std::fs::write(&other, b"FENREPL2 an older one").unwrap();
    assert_eq!(refused(&other), "`fennec run --record` didn't start it");
    std::fs::remove_dir_all(&folder).unwrap();
}

/// `start_log` starts a log only in a file of the caller's own. Root may open anyone's file, so
/// before, a root run wrote its path and arguments into one another user had made at the path, and
/// made it private, which left it that user's. Here the caller is someone else than the file's
/// owner, as only root could be for real, and the file is left as it was, not emptied first.
#[cfg(unix)]
#[test]
fn a_log_is_started_only_in_a_file_of_the_callers_own() {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    let folder = recordings("callers-own");
    let theirs = folder.join("theirs.log");
    std::fs::write(&theirs, b"someone else's").unwrap();
    std::fs::set_permissions(&theirs, std::fs::Permissions::from_mode(0o644)).unwrap();
    let owner = std::fs::metadata(&theirs).unwrap().uid();
    assert_eq!(
        log_started(&theirs, b"native\0run.fen\0a secret", owner.wrapping_add(1)).unwrap_err().to_string(),
        "it isn't yours, and a recording is its owner's alone"
    );
    assert_eq!(std::fs::read(&theirs).unwrap(), b"someone else's");
    assert_eq!(std::fs::metadata(&theirs).unwrap().mode() & 0o777, 0o644);
    // The owner's own run starts a log in it, made private first.
    log_started(&theirs, b"native\0run.fen", owner).unwrap();
    assert_eq!(header_of(&theirs).unwrap(), b"native\0run.fen");
    assert_eq!(std::fs::metadata(&theirs).unwrap().mode() & 0o777, 0o600);
    std::fs::remove_dir_all(&folder).unwrap();
}

/// A log isn't started in, or recorded into, a second name of one of the caller's own files: made
/// at the log's path in a folder others can write to, it'd have a run empty that file. Before, the
/// file was emptied and the recording written into it.
#[cfg(unix)]
#[test]
fn a_log_is_started_only_in_a_file_with_no_other_name() {
    let folder = recordings("other-name");
    let kept = folder.join("kept.txt");
    std::fs::write(&kept, b"the caller's own").unwrap();
    let log = folder.join("run.log");
    std::fs::hard_link(&kept, &log).unwrap();
    assert_eq!(
        start_log(&log, b"native\0run.fen").unwrap_err().to_string(),
        "it has another name, and a recording is a file of its own"
    );
    assert_eq!(std::fs::read(&kept).unwrap(), b"the caller's own");
    let Err(why) = recording(&log) else { panic!("recorded into a second name") };
    assert_eq!(why.to_string(), "it has another name, and a recording is a file of its own");
    // Once it's the file's only name, it's a log like any.
    std::fs::remove_file(&kept).unwrap();
    start_log(&log, b"native\0run.fen").unwrap();
    assert!(matches!(recording(&log), Ok(Mode::Record(_))));
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Whether a task in `tasks_take_their_turns_at_a_place_in_the_recorded_order` has had to wait for
/// its turn.
static WAITED: AtomicBool = AtomicBool::new(false);

/// Makes way for another task, as a task waiting for its turn does, noting that one has.
#[expect(clippy::unnecessary_wraps, reason = "it's a wait for `turn_in`, which may fail")]
fn wait_noted(held: MutexGuard<'_, Player>, _: &str, _: &str) -> Result<(), String> {
    drop(held);
    WAITED.store(true, Ordering::SeqCst);
    std::thread::yield_now();
    Ok(())
}

/// What the deadlock check says of a turn that waits, as when nothing left running can come to it.
fn never_coming(held: MutexGuard<'_, Player>, place: &str, asked: &str) -> Result<(), String> {
    let front = held.streams.get(place).and_then(VecDeque::front).map(|(next, _)| next.clone());
    drop(held);
    Err(never_comes(asked, place, &front.unwrap_or_default()))
}

/// At a lock, a reader's turn comes whenever no write is ahead of it, as readers held it together,
/// and a writer's only at the front: once every task before it is done (#2313).
#[test]
fn a_readers_turn_comes_with_no_write_ahead_and_a_writers_at_the_front() {
    let entry = |name: &str| (name.to_owned(), Vec::new());
    let stream: VecDeque<_> =
        [entry("0.1 read"), entry("0.2 read"), entry("0 write"), entry("0.3 read")].into_iter().collect();
    assert_eq!(turn_at(&stream, "0.1 read"), Some(0));
    assert_eq!(turn_at(&stream, "0.2 read"), Some(1));
    // Behind a write, a reader waits for it.
    assert_eq!(turn_at(&stream, "0.3 read"), None);
    // A writer waits for the readers ahead of it, and a task with no entry here has no turn.
    assert_eq!(turn_at(&stream, "0 write"), None);
    assert_eq!(turn_at(&stream, "0.4 read"), None);
    let writing: VecDeque<_> = [entry("0 write"), entry("0.1 read")].into_iter().collect();
    assert_eq!(turn_at(&writing, "0 write"), Some(0));
    assert_eq!(turn_at(&writing, "0.1 read"), None);
    // Anything but a lock's read goes only at the front.
    let sends: VecDeque<_> = [entry("0 send"), entry("0.1 receive")].into_iter().collect();
    assert_eq!(turn_at(&sends, "0.1 receive"), None);
}

/// At a place where tasks meet, each task waits for its turn, so they go in the recorded order
/// whatever order they arrive in, and each gets what it came to.
#[test]
fn tasks_take_their_turns_at_a_place_in_the_recorded_order() {
    let player = Arc::new(player(&[
        ("0:c0", "0.1 send", &0_i64.to_le_bytes()),
        ("0:c0", "0.0 receive", &0_i64.to_le_bytes()),
        ("0:c0", "0.0 receive", &2_i64.to_le_bytes()),
    ]));
    let order = Arc::new(Mutex::new(Vec::new()));
    let go = |name: &'static str, what: &'static str, times: usize| {
        let (player, order) = (Arc::clone(&player), Arc::clone(&order));
        std::thread::spawn(move || {
            TASK.with_borrow_mut(|running| *running = Some(Task::named(Arc::from(name))));
            for _ in 0..times {
                let got = turn_in(&player, ("0:c0", what, true), &mut wait_noted).unwrap();
                order.lock().unwrap().push((name, got));
                end_turn(&player, "0:c0", what);
            }
        })
    };
    // The receiver arrives first, and waits for the send that came first in the recording: the
    // sender starts only once it's waiting, however long that takes.
    let receiving = go("0.0", "receive", 2);
    while !WAITED.load(Ordering::SeqCst) {
        std::thread::yield_now();
    }
    let sending = go("0.1", "send", 1);
    receiving.join().unwrap();
    sending.join().unwrap();
    assert_eq!(*order.lock().unwrap(), [("0.1", 0), ("0.0", 0), ("0.0", 2)]);
}

/// What a replay's tasks write comes out as the bursts that were recorded, in their order and
/// each as long as it was, however the replay's tasks happened to cut their output: all at once
/// where the recording had two bursts, or a byte at a time. Where a burst ends depends on when its
/// task waited, which a replay doesn't repeat, so a replay that went by how many times a task
/// wrote ended with a burst the recording had and it hadn't asked for.
#[test]
fn a_replay_writes_the_recorded_bursts_however_its_tasks_cut_their_output() {
    let (three, two) = (3_u64.to_le_bytes(), 2_u64.to_le_bytes());
    let recorded: &[(&str, &str, &[u8])] =
        &[(OUTPUT, "0 write", &three), (OUTPUT, "0.1 write", &two), (OUTPUT, "0 write", &three)];
    let written = RefCell::new(Vec::new());
    let write = |bytes: &[u8]| {
        written.borrow_mut().push(bytes.to_vec());
        Ok(())
    };
    let whole = |player: &Player| player.held.values().all(VecDeque::is_empty) && left_over(player).is_none();

    // Both of a task's bursts written as one: the first goes out, and the second waits for the
    // other task's, which was recorded between them.
    let mut at_once = player_of(&log_of(recorded)).unwrap();
    at_once.takes_output(OUTPUT, "0", b"aaabbb", write).unwrap();
    assert_eq!(*written.borrow(), [b"aaa".to_vec()]);
    assert!(!whole(&at_once));
    at_once.takes_output(OUTPUT, "0.1", b"cc", write).unwrap();
    assert_eq!(*written.borrow(), [b"aaa".to_vec(), b"cc".to_vec(), b"bbb".to_vec()]);
    assert!(whole(&at_once));

    // A byte at a time, the tasks taking turns: the same three bursts.
    written.borrow_mut().clear();
    let mut in_bytes = player_of(&log_of(recorded)).unwrap();
    for (task, byte) in [("0", b'a'), ("0.1", b'c'), ("0", b'a'), ("0", b'a'), ("0", b'b'), ("0.1", b'c')] {
        in_bytes.takes_output(OUTPUT, task, &[byte], write).unwrap();
    }
    assert_eq!(*written.borrow(), [b"aaa".to_vec(), b"cc".to_vec()]);
    in_bytes.takes_output(OUTPUT, "0", b"bb", write).unwrap();
    assert_eq!(*written.borrow(), [b"aaa".to_vec(), b"cc".to_vec(), b"bbb".to_vec()]);
    assert!(whole(&in_bytes));

    // More than was recorded is kept back, for the replay's end to say.
    in_bytes.takes_output(OUTPUT, "0", b"x", write).unwrap();
    assert_eq!(written.borrow().len(), 3);
    assert!(!whole(&in_bytes));
}

/// What a replay's tasks say on standard error comes out in the order its recording's did, apart
/// from standard output's bursts: a task's crash report waits for the one recorded before it, and
/// output written meanwhile goes by its own bursts (#2706).
#[test]
fn a_replay_says_standard_errors_bursts_in_their_recorded_order_apart_from_output() {
    let (four, two) = (4_u64.to_le_bytes(), 2_u64.to_le_bytes());
    let recorded: &[(&str, &str, &[u8])] =
        &[(ERRORS, "0.1 write", &four), (OUTPUT, "0.0 write", &two), (ERRORS, "0.0 write", &four)];
    let said = RefCell::new(Vec::new());
    let say = |bytes: &[u8]| {
        said.borrow_mut().push(bytes.to_vec());
        Ok(())
    };
    let mut player = player_of(&log_of(recorded)).unwrap();
    assert_eq!(player.ordered, Ordered { output: true, errors: true });
    // Task 0.0's report comes first in the replay, and waits for 0.1's, recorded before it.
    player.takes_output(ERRORS, "0.0", b"zero", say).unwrap();
    assert!(said.borrow().is_empty());
    // Its output isn't held by that: it goes by standard output's bursts.
    player.takes_output(OUTPUT, "0.0", b"ok", say).unwrap();
    assert_eq!(*said.borrow(), [b"ok".to_vec()]);
    player.takes_output(ERRORS, "0.1", b"one!", say).unwrap();
    assert_eq!(*said.borrow(), [b"ok".to_vec(), b"one!".to_vec(), b"zero".to_vec()]);
    assert!(left_over(&player).is_none() && printed_more(&player).is_none());
}

/// A log that recorded no bursts of standard error, as one from an older Fennec, says what's
/// said there as it comes.
#[test]
fn a_replay_of_a_log_with_no_errors_bursts_says_them_as_they_come() {
    let player = player_of(&log_of(&[(OUTPUT, "0 write", &2_u64.to_le_bytes())])).unwrap();
    assert_eq!(player.ordered, Ordered { output: true, errors: false });
}

/// A task asking for something the recording didn't do there has diverged.
#[test]
fn a_turn_the_recording_doesnt_have_is_a_divergence() {
    let player = player(&[("0:c0", "0 send", &0_i64.to_le_bytes())]);
    let why = turn_in(&player, ("0:c0", "close", false), &mut never_coming);
    assert!(why.is_err_and(|why| why.contains("`0 close`") && why.contains("`0 send`")));
    assert_eq!(turn_in(&player, ("0:c0", "send", true), &mut never_coming), Ok(0));
    end_turn(&player, "0:c0", "send");
    let why = turn_in(&player, ("0:c0", "send", true), &mut never_coming).unwrap_err();
    assert!(why.contains("nothing more"), "{why}");
}

/// A recorded deadlock's lines, from its `deadlock` entry under `main`, which no task asks for.
fn deadlocked_player(lines: &str, entries: &[(&str, &str, &[u8])]) -> Mutex<Player> {
    let mut all = entries.to_vec();
    all.push(("0", DEADLOCK, lines.as_bytes()));
    player(&all)
}

/// A recording of a run that deadlocked has its lines, kept apart from `main`'s entries. A wait its
/// recording has nothing more for at a place goes on into the real wait, past the end: only a
/// send or a receive (`waits`), only in a whole recording that deadlocked. A step that takes
/// effect there is a divergence, said when the replay comes to its deadlock or its end.
#[test]
fn a_replay_of_a_deadlock_waits_past_its_recordings_end() {
    let player = deadlocked_player(
        "0 receive 0:c0\n0.0 receive 0:c1\n\nerror: a deadlock: as the recording said it\n",
        &[("0:c0", "0.0 send", &0_i64.to_le_bytes()), ("0", "Clock.now", &5_i64.to_le_bytes())],
    );
    let lines = || vec!["0 receive 0:c0".to_owned(), "0.0 receive 0:c1".to_owned()];
    {
        let player = player.lock().unwrap();
        assert_eq!(player.deadlock, Some(lines()));
        assert_eq!(
            player.streams.get("0").map(VecDeque::len),
            Some(1),
            "the deadlock isn't main's to ask for"
        );
    }
    let past = turn_in(&player, ("0:c1", "receive", true), &mut wait_noted);
    assert_eq!(past, Ok(PAST_THE_END));
    let why = turn_in(&player, ("0:c1", "close", false), &mut wait_noted).unwrap_err();
    assert!(why.contains("had nothing more"), "{why}");
    // Not yet at the deadlock: the recording has more of main's, and a task's send.
    let why = deadlocked_in(&player.lock().unwrap(), &lines()).unwrap_err();
    assert!(why.contains("asked for `Clock.now` next,"), "{why}");
    replayed(&player, "Clock.now").unwrap();
    let why = deadlocked_in(&player.lock().unwrap(), &lines()).unwrap_err();
    assert!(why.contains("asked for `0.0 send` next at 0:c0"), "{why}");
    TASK.with_borrow_mut(|running| *running = Some(Task::named(Arc::from("0.0"))));
    assert_eq!(turn_in(&player, ("0:c0", "send", true), &mut wait_noted), Ok(0));
    end_turn(&player, "0:c0", "send");
    TASK.with_borrow_mut(|running| *running = None);
    // The same deadlock is said as the recording said it, whatever this replay's own words.
    assert_eq!(
        deadlocked_in(&player.lock().unwrap(), &lines()),
        Ok(Some("error: a deadlock: as the recording said it\n".to_owned()))
    );
    // Another names only the lines that differ.
    let other = vec!["0 receive 0:c0".to_owned(), "0.0 send 0:c1".to_owned()];
    let why = deadlocked_in(&player.lock().unwrap(), &other).unwrap_err();
    assert!(
        why.contains("waiting at `0.0 send 0:c1` where the recording wasn't, and not at `0.0 receive 0:c1` where it was"),
        "{why}"
    );
    // A receive that went through past the end is a divergence, whatever comes after.
    end_turn(&player, "0:c1", "receive");
    let why = deadlocked_in(&player.lock().unwrap(), &lines()).unwrap_err();
    assert!(
        why.contains("`0 receive` at 0:c1 went through past where its recording ended in a deadlock"),
        "{why}"
    );
}

/// A replay of a recording that didn't deadlock and comes to a deadlock has diverged: as one that
/// misses a stop the recording has, which used to hang. Nothing goes past such a recording's end.
#[test]
fn a_replay_that_deadlocks_where_its_recording_didnt_has_diverged() {
    let player = player(&[("0:c0", "0.0 send", &0_i64.to_le_bytes())]);
    let why = deadlocked_in(&player.lock().unwrap(), &["0 receive 0:c1".to_owned()]).unwrap_err();
    assert!(
        why.contains("came to a deadlock its recording didn't have, its tasks waiting at `0 receive 0:c1`"),
        "{why}"
    );
    let why = turn_in(&player, ("0:c1", "receive", true), &mut wait_noted).unwrap_err();
    assert!(why.contains("had nothing more"), "{why}");
}

/// The place `a_turn_waits_as_long_as_its_place_moves` takes turns at, which `taking_turns` moves
/// on a turn at a time, as other tasks would.
static MOVING: OnceLock<Mutex<Player>> = OnceLock::new();

/// Ends the front turn at `MOVING`'s place every 30 ms, as a line of other tasks taking their
/// turns there would.
#[expect(clippy::unnecessary_wraps, reason = "it's a wait for `turn_in`, which may fail")]
fn taking_turns(held: MutexGuard<'_, Player>, _: &str, _: &str) -> Result<(), String> {
    drop(held);
    std::thread::sleep(Duration::from_millis(30));
    if let Some(player) = MOVING.get() {
        let mut player = player.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(stream) = player.streams.get_mut("0:c0")
            && stream.len() > 1
        {
            stream.pop_front();
        }
    }
    Ok(())
}

/// A turn waits however long the line ahead of it takes, with no clock to run out (#2276): here 6
/// turns of 30 ms each go ahead of it.
#[test]
fn a_turn_waits_as_long_as_its_place_moves() {
    let mut entries: Vec<(&str, &str, &[u8])> = vec![("0:c0", "0.1 send", &[0; 8]); 6];
    entries.push(("0:c0", "0 receive", &[0; 8]));
    let player = MOVING.get_or_init(|| player(&entries));
    assert_eq!(turn_in(player, ("0:c0", "receive", true), &mut taking_turns), Ok(0));
}

/// A replay that printed more than its recording did, past its last burst, and comes to its
/// recording's deadlock has diverged, as at a normal end: what it held back was never written.
#[test]
fn a_replay_that_printed_more_than_its_recording_has_diverged_at_its_deadlock() {
    let three = 3_u64.to_le_bytes();
    let player = deadlocked_player("0 receive 0:c0\n\nsaid\n", &[(OUTPUT, "0 write", &three)]);
    let mut player = player.into_inner().unwrap();
    player.takes_output(OUTPUT, "0", b"abc", |_| Ok(())).unwrap();
    assert_eq!(deadlocked_in(&player, &["0 receive 0:c0".to_owned()]), Ok(Some("said\n".to_owned())));
    player.takes_output(OUTPUT, "0", b"more", |_| Ok(())).unwrap();
    let why = deadlocked_in(&player, &["0 receive 0:c0".to_owned()]).unwrap_err();
    assert!(why.starts_with("this replay printed more than its recording did,"), "{why}");
}

/// A `deadlock` entry is a recorded deadlock only in a log new enough to have one: in an older log
/// it's an entry of `main`'s like any other.
#[test]
fn only_a_log_new_enough_has_a_deadlock() {
    let mut log = log_of(&[("0", DEADLOCK, b"0 receive 0:c0")]);
    assert!(player_of(&log).unwrap().deadlock.is_some());
    log.splice(..MAGIC.len(), MAGIC_BEFORE_DEADLOCKS.iter().copied());
    let older = player_of(&log).unwrap();
    assert!(older.deadlock.is_none());
    assert_eq!(older.streams.get("0").map(VecDeque::len), Some(1));
}

/// A thread waiting for its turn at a place whose log has nothing more goes back to `turn_in` to say
/// so, rather than waiting for a turn that's no one's. One that asked only whether its own entry was
/// next went on into its wait, and slept for good: the place running out told it nothing more
/// (Fable 5.2's review of #2276).
#[test]
fn a_thread_waiting_for_a_turn_where_the_log_ran_out_goes_back_to_say_so() {
    let player = Arc::new(player(&[("0:c1", "0.1 send", &0_i64.to_le_bytes())]));
    let (done, finished) = std::sync::mpsc::channel();
    let waiting = Arc::clone(&player);
    std::thread::spawn(move || {
        let held = waiting.lock().unwrap_or_else(PoisonError::into_inner);
        wait_for_turn(&waiting, held, "0:c0", "0 receive");
        let _ = done.send(());
    });
    assert!(finished.recv_timeout(Duration::from_secs(60)).is_ok(), "it waited for a turn that's no one's");
}
