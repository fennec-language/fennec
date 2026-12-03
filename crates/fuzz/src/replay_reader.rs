//! The `replay-reader` target: a recording of one program, changed where the input says, is
//! replayed. Whatever it's changed to, the replay has to end within a time and a memory bound,
//! having replayed, or having said the recording is damaged or that it couldn't follow it, or
//! with the program failing on what it was given. It mustn't crash, panic or get stuck.
//!
//! The `replay` target records and replays programs, so every recording it replays is a real one.
//! Nothing else gives the reader hostile bytes, as each of std's readers is given them (Fable 5.2's
//! replay audit, R8). This target would have found that a recorded worker count was used as it
//! was (R1): a count in the billions stopped the replay as it made room for that many workers.

use std::path::PathBuf;
use std::sync::OnceLock;

/// The program recorded: what it's given comes from the clock, the system's randomness and the
/// environment, on `main` and in the ranges of a `parallel` call, so the recording holds entries
/// of several tasks, and the worker count the pool starts with.
pub(crate) const RECORDED: &str = "from std.random import Random

def piece(number: int, clock: Clock) -> int:
    clock.sleep(1ms)
    return number * number

def main(stdout: Stdout, clock: Clock, entropy: Entropy, env: Env):
    started = clock.now()
    mut dice = Random(seed=entropy.seed())
    stdout.print([dice.randint(1, high=6) for i in range(4)])
    squares = [piece(number, clock=clock) for number in parallel(range(8))]
    stdout.print(len(squares), env.get(\"HOME\") != None)
    stdout.print(clock.time(), clock.now() - started)
";

/// The program built from `RECORDED`, and a recording of it.
type Recorded = (PathBuf, Vec<u8>);

/// A recording of `RECORDED`, made once in each process, beside the program built from it. `None`
/// where nothing can be built here.
fn recorded() -> Result<Option<&'static Recorded>, String> {
    static RECORDING: OnceLock<Result<Option<Recorded>, String>> = OnceLock::new();
    RECORDING.get_or_init(record).as_ref().map(Option::as_ref).map_err(Clone::clone)
}

fn record() -> Result<Option<Recorded>, String> {
    let Some(executable) = crate::llvm::built_reader("replay-reader")? else { return Ok(None) };
    let work = work()?;
    let log = work.join("recorded.log");
    // What `fennec run --record` writes first, which a run records into.
    fennec_rt::replay::start_log(&log, b"native\0program.fen")
        .map_err(|err| format!("{}: {err}", log.display()))?;
    let (_, said, code) = crate::replay_rules::ran(&executable, &work, 4, "FENNEC_RECORD", &log)?;
    if code != Some(0) {
        return Err(format!("recording the program ended with {code:?}, saying:\n{said}"));
    }
    let recording = std::fs::read(&log).map_err(|err| format!("{}: {err}", log.display()))?;
    Ok(Some((executable, recording)))
}

fn work() -> Result<PathBuf, String> {
    let work = crate::llvm::work().join("replay-reader");
    std::fs::create_dir_all(&work).map_err(|err| format!("{}: {err}", work.display()))?;
    Ok(work)
}

/// The recording with `input` put in: its first two bytes say where, as a place in the recording,
/// its third how many of the recording's bytes it takes the place of, and the rest is what goes
/// there. An input of fewer than three bytes leaves the recording as it was.
fn changed(recording: &[u8], input: &[u8]) -> Vec<u8> {
    let [low, high, cut, put @ ..] = input else { return recording.to_vec() };
    let at = usize::from(u16::from_le_bytes([*low, *high])) % (recording.len() + 1);
    let end = at.saturating_add(usize::from(*cut)).min(recording.len());
    let (before, rest) = recording.split_at(at);
    let after = rest.get(end - at..).unwrap_or_default();
    [before, put, after].concat()
}

/// What a replay may end saying, after a line that says it failed: that the recording isn't one or
/// is damaged, or what the replay couldn't follow, or the program's own failure on what it was
/// given. Anything is all right but a crash, a panic, getting stuck or holding too much.
pub(crate) fn replay_reader(input: &[u8]) -> Result<(), String> {
    let Some((executable, recording)) = recorded()? else { return Ok(()) };
    let work = work()?;
    let log = work.join("changed.log");
    std::fs::write(&log, changed(recording, input)).map_err(|err| format!("{}: {err}", log.display()))?;
    let (_, said, code) = crate::replay_rules::ran(executable, &work, 4, "FENNEC_REPLAY", &log)?;
    if said.contains("panicked") {
        return Err(format!("the replay panicked, saying:\n{said}"));
    }
    match code {
        Some(0 | 1) => Ok(()),
        _ => Err(format!("the replay ended with {code:?}, saying:\n{said}")),
    }
}

#[cfg(test)]
mod tests {
    use super::changed;

    /// An input says where in the recording to put what, in place of how many of its bytes.
    #[test]
    fn an_input_puts_its_bytes_where_it_says() {
        let recording = b"0123456789";
        assert_eq!(changed(recording, b""), recording);
        assert_eq!(changed(recording, &[2, 0]), recording);
        assert_eq!(changed(recording, &[2, 0, 3, b'x']), b"01x56789");
        assert_eq!(changed(recording, &[2, 0, 0, b'x']), b"01x23456789");
        assert_eq!(changed(recording, &[10, 0, 200, b'x', b'y']), b"0123456789xy");
        assert_eq!(changed(recording, &[13, 0, 1]), b"013456789", "the place goes round");
        assert_eq!(changed(recording, &[8, 0, 255]), b"01234567");
    }
}
