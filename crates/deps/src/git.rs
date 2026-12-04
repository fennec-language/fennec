//! Fetching one commit of a kit from git, without running anything of it.
//!
//! The commit goes into a bare repository of its own, made with no templates and with hooks
//! pointed at an empty folder, and its files are read out of git's objects. Nothing is checked
//! out, so no filter, hook or attribute of the repository ever runs. Only `kit.toml` and what's
//! under `src` are taken, and a link or a submodule there is refused.
//!
//! What's taken is bounded while it's fetched. First comes the commit and its folders, with no
//! file's bytes, from a host that allows it, as GitHub and GitLab do. Then only the files of
//! `kit.toml` and `src` come. A fetch is stopped once it has taken more than a kit may, or when
//! nothing has come for a minute. So a repository with 20 GB beside `src`, or a host that never
//! answers, can't take the machine's disk or hold a command forever.
//!
//! What's read is bounded before any of it is read: git says each file's size, and a kit whose
//! files come to more than the store takes is refused, so a dependency with a file of 20 GB can't
//! take the machine's memory. A name that a Mac or Windows would keep as another is refused too:
//! two that differ only by case, or a module's outside ASCII, which a Mac may keep spelled
//! another way, as Fennec's names are ASCII. git holds them as they are, so the same pin would
//! build different code there. Any other file keeps its name as it is, and the store refuses a
//! kit whose names this machine doesn't keep as they are.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::Files;

/// How much a fetch may take, and for how long.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bounds {
    /// How many bytes a kit's files may come to, and what a fetch may hold before they're counted.
    pub most: u64,
    /// How long a fetch may go with nothing more coming.
    pub stall: Duration,
}

/// The files of the kit at `folder` in the repository at `url`, as of `commit`. `work` is a
/// scratch folder of the caller's, which this removes when it's done.
pub(crate) fn fetch(
    url: &str,
    commit: &str,
    folder: Option<&str>,
    work: &Path,
    bounds: Bounds,
) -> Result<Files, String> {
    let fetched = fetch_into(url, commit, folder, work, bounds);
    let _ = std::fs::remove_dir_all(work);
    fetched
}

fn fetch_into(
    url: &str,
    commit: &str,
    folder: Option<&str>,
    work: &Path,
    bounds: Bounds,
) -> Result<Files, String> {
    let most = bounds.most;
    // Paths as `git` takes them, which on Windows isn't the verbatim form `canonicalize` gives.
    let work = crate::plain(work);
    let plain_url = crate::plain_text(url);
    let url = plain_url.as_deref().unwrap_or(url);
    let repository = work.join("repository");
    std::fs::create_dir_all(work.join("no-hooks"))
        .map_err(|err| format!("couldn't make {}: {err}", work.display()))?;
    let git = Git { repository: repository.clone(), hooks: work.join("no-hooks") };
    git.run_bare(&["init", "--quiet", "--bare", "--template="], &repository)?;
    // The commit and its folders, with no file's bytes: those of `kit.toml` and `src` are asked
    // for once they're known. A host that doesn't allow that sends them all, which `most` bounds.
    // Most hosts let a client ask for one commit by its hash. One that doesn't, like a plain
    // folder, gives its branches and tags, among which the commit should be.
    let by_hash = ["fetch", "--quiet", "--no-tags", "--filter=blob:none", "--depth", "1", "--", url, commit];
    match git.fetch_bounded(&by_hash, None, url, bounds) {
        Ok(()) => {}
        Err(Stopped::Failed(_)) => {
            let among_branches = [
                "fetch",
                "--quiet",
                "--no-tags",
                "--filter=blob:none",
                "--",
                url,
                "+refs/heads/*:refs/fetched/heads/*",
                "+refs/tags/*:refs/fetched/tags/*",
            ];
            git.fetch_bounded(&among_branches, None, url, bounds)
                .map_err(|stopped| format!("couldn't fetch {url}: {}", stopped.said()))?;
        }
        Err(stopped) => return Err(stopped.said()),
    }
    if git.run(&["cat-file", "-e", &format!("{commit}^{{commit}}")]).is_err() {
        return Err(format!("{url} has no commit {commit}"));
    }
    // An annotated tag's own hash reaches its commit too, as `git ls-remote` prints it for the
    // tag. But a tag can be deleted or made again, and then a pin to it is out of reach.
    let named = git.run(&["rev-parse", "--verify", "--quiet", &format!("{commit}^{{commit}}")])?;
    let named = String::from_utf8_lossy(&named).trim().to_owned();
    if named != commit {
        return Err(format!(
            "{commit} in {url} is a tag's own hash, not its commit's: a tag can be deleted or made again, which leaves a pin to it out of reach, so write the commit it names, `commit = \"{named}\"`"
        ));
    }
    let prefix = folder.map(|folder| format!("{folder}/")).unwrap_or_default();
    // Without `-l`: a file's size is in its bytes, which may not be here yet.
    let listing = git.run(&["ls-tree", "-r", "-z", "--full-tree", commit])?;
    let mut wanted = Vec::new();
    for item in listing.split(|byte| *byte == 0).filter(|item| !item.is_empty()) {
        let item = String::from_utf8_lossy(item);
        let Some((about, path)) = item.split_once('\t') else { continue };
        let Some(inside) = path.strip_prefix(&prefix) else { continue };
        if inside != "kit.toml" && !inside.starts_with("src/") {
            continue;
        }
        let mut words = about.split_whitespace();
        let (Some(mode), Some(kind), Some(object)) = (words.next(), words.next(), words.next()) else {
            return Err(format!("git listed `{item}`, which isn't a file"));
        };
        match (mode, kind) {
            ("100644" | "100755", "blob") => {
                wanted.push((inside.to_owned(), object.to_owned()));
            }
            ("120000", _) => {
                return Err(format!("{url} has a link at {path}, and a kit's files can't be links"));
            }
            _ => return Err(format!("{url} has a submodule at {path}, and a kit can't have one")),
        }
    }
    if !wanted.iter().any(|(path, _)| path == "kit.toml") {
        let at = folder.map_or_else(|| "at its top".to_owned(), |folder| format!("in `{folder}`"));
        return Err(format!("{url} at {commit} has no kit.toml {at}, so there's no kit there"));
    }
    if let Some(path) =
        wanted.iter().map(|(path, _)| path.as_str()).find(|path| crate::module_outside_ascii(path))
    {
        return Err(format!(
            "{url} has a module at {path}: a module's file and folders are named in ASCII, as Fennec's names are, and a Mac may keep a name outside it spelled another way"
        ));
    }
    if let Some((one, other)) = crate::same_but_for_case(wanted.iter().map(|(path, _)| path.as_str())) {
        return Err(format!(
            "{url} has both {one} and {other}, which differ only by case: a Mac or Windows keeps one of them, so the kit would build differently there"
        ));
    }
    let objects: Vec<&str> = wanted.iter().map(|(_, object)| object.as_str()).collect();
    // The files' bytes a host that allows it didn't send with the folders.
    let missing: String = git
        .sizes(&objects)?
        .iter()
        .zip(&objects)
        .filter(|(size, _)| size.is_none())
        .flat_map(|(_, object)| [*object, "\n"])
        .collect();
    if !missing.is_empty() {
        let files = [
            "-c",
            "fetch.negotiationAlgorithm=noop",
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-write-fetch-head",
            "--recurse-submodules=no",
            "--filter=blob:none",
            "--stdin",
            "--",
            url,
        ];
        let held = size_of(&repository);
        let bounds = Bounds { most: most.saturating_add(held), ..bounds };
        git.fetch_bounded(&files, Some(missing), url, bounds)
            .map_err(|stopped| format!("couldn't fetch {url}'s files: {}", stopped.said()))?;
    }
    // Each file's size, so none is read before what they come to is known.
    let mut total: u64 = 0;
    for (size, (path, _)) in git.sizes(&objects)?.into_iter().zip(&wanted) {
        let size = size.ok_or_else(|| format!("{url} didn't send {path}"))?;
        total = total.saturating_add(size);
        if total > most {
            return Err(format!(
                "{url} at {commit} has more under `src` than a kit may, {most} bytes, so none of it is read"
            ));
        }
    }
    let contents = git.read_objects(&objects)?;
    Ok(wanted.into_iter().map(|(path, _)| path).zip(contents).collect())
}

/// `git`, run on one bare repository with nothing of the repository's or the user's that could
/// run a program: no hooks, no file-system monitor, no `ext::` transport, and no prompt waiting
/// for a password.
struct Git {
    repository: PathBuf,
    hooks: PathBuf,
}

impl Git {
    fn command(&self) -> Command {
        let mut command = Command::new("git");
        command
            .arg("-c")
            .arg(format!("core.hooksPath={}", self.hooks.display()))
            .args(["-c", "core.fsmonitor=false", "-c", "protocol.ext.allow=never"])
            // Only the kinds of address a dependency may have, so no other transport's helper runs.
            .args(["-c", "protocol.allow=never", "-c", "protocol.https.allow=always"])
            .args(["-c", "protocol.ssh.allow=always", "-c", "protocol.file.allow=always"])
            .env("GIT_TERMINAL_PROMPT", "0")
            // A file's bytes are fetched only when asked for, under the bounds of `fetch_bounded`.
            .env("GIT_NO_LAZY_FETCH", "1")
            .stdin(Stdio::null());
        command
    }

    fn run_bare(&self, args: &[&str], folder: &Path) -> Result<Vec<u8>, String> {
        let mut command = self.command();
        command.args(args).arg(folder);
        finished(&mut command, args)
    }

    fn run(&self, args: &[&str]) -> Result<Vec<u8>, String> {
        let mut command = self.command();
        command.arg("--git-dir").arg(&self.repository).args(args);
        finished(&mut command, args)
    }

    /// Runs `git fetch` with `args`, given `input`, and stops it once this repository holds more
    /// than `bounds.most` bytes or has grown by nothing for `bounds.stall`.
    fn fetch_bounded(
        &self,
        args: &[&str],
        input: Option<String>,
        url: &str,
        bounds: Bounds,
    ) -> Result<(), Stopped> {
        let mut command = self.command();
        command
            .arg("--git-dir")
            .arg(&self.repository)
            // What comes is kept as one pack, a file growing as it comes, so it's measured cheaply.
            .args(["-c", "transfer.unpackLimit=1", "-c", "fetch.unpackLimit=1"])
            // So a host that stops sending mid-way stops git's helper too, as well as git.
            .args(["-c", "http.lowSpeedLimit=1", "-c"])
            .arg(format!("http.lowSpeedTime={}", bounds.stall.as_secs().max(1)))
            .args(args)
            .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|err| Stopped::Failed(format!("couldn't run git, which fetching a kit needs: {err}")))?;
        if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
            // Left to finish on its own: a git that's stopped closes the pipe.
            std::thread::spawn(move || stdin.write_all(input.as_bytes()));
        }
        // Read on a thread of its own. Each helper git starts holds the pipe too, so it ends only
        // once git and every helper have ended.
        let (said_to, said) = std::sync::mpsc::channel();
        if let Some(mut stderr) = child.stderr.take() {
            std::thread::spawn(move || {
                let mut text = Vec::new();
                let _ = stderr.read_to_end(&mut text);
                let _ = said_to.send(text);
            });
        }
        let mut held = 0;
        let mut grew = Instant::now();
        let stopped = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => {}
                Err(err) => break Err(Stopped::Failed(err.to_string())),
            }
            let now = size_of(&self.repository);
            if now > bounds.most {
                break Err(too_much(url, bounds));
            }
            if now > held {
                held = now;
                grew = Instant::now();
            } else if grew.elapsed() > bounds.stall {
                break Err(Stopped::Bounded(format!(
                    "{url} sent nothing for {} s, so the fetch was stopped",
                    bounds.stall.as_secs_f64()
                )));
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        match stopped {
            // One that ended between two looks is held to the same bound.
            Ok(status) if status.success() && size_of(&self.repository) > bounds.most => {
                Err(too_much(url, bounds))
            }
            Ok(status) if status.success() => Ok(()),
            Ok(_) => {
                let text = said.recv().unwrap_or_default();
                Err(Stopped::Failed(format!("`git fetch` failed: {}", String::from_utf8_lossy(&text).trim())))
            }
            Err(stopped) => {
                let _ = child.kill();
                let _ = child.wait();
                // A helper git started, as `index-pack` writing the pack, ends on its own once git
                // has gone, but it can still be writing for a moment. Waiting for it keeps it from
                // writing into the folder after the caller removes it. One stuck on a host that
                // sends nothing is ended by `http.lowSpeedTime`, so this waits a stall at most; past
                // that, the next fetch's sweep takes away what's left.
                let _ = said.recv_timeout(bounds.stall + Duration::from_secs(1));
                Err(stopped)
            }
        }
    }

    /// Each object's size, in the order asked, or None for one that isn't here.
    fn sizes(&self, objects: &[&str]) -> Result<Vec<Option<u64>>, String> {
        let asked: String = objects.iter().flat_map(|object| [*object, "\n"]).collect();
        let mut command = self.command();
        command.arg("--git-dir").arg(&self.repository).args(["cat-file", "--batch-check"]);
        let answer = given(&mut command, asked, "cat-file")?;
        let answer = String::from_utf8_lossy(&answer);
        let mut sizes = Vec::with_capacity(objects.len());
        let mut lines = answer.lines();
        for object in objects {
            let line = lines.next().ok_or("git's answer ended early")?;
            sizes.push(match line.split(' ').collect::<Vec<_>>().as_slice() {
                [had, "blob", size] if had == object => {
                    Some(size.parse().map_err(|_| format!("git said `{line}`"))?)
                }
                [had, "missing"] if had == object => None,
                _ => return Err(format!("git said `{line}` for {object}")),
            });
        }
        Ok(sizes)
    }

    /// Each object's bytes, in the order asked, through one `git cat-file --batch`.
    fn read_objects(&self, objects: &[&str]) -> Result<Vec<Vec<u8>>, String> {
        let mut command = self.command();
        command
            .arg("--git-dir")
            .arg(&self.repository)
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|err| format!("couldn't run git: {err}"))?;
        let asked: String = objects.iter().flat_map(|object| [*object, "\n"]).collect();
        let mut input = child.stdin.take().ok_or("git took no input")?;
        // Written from a thread of its own, so git's answers never fill the pipe while it waits.
        let writer = std::thread::spawn(move || input.write_all(asked.as_bytes()));
        let mut output = Vec::new();
        child
            .stdout
            .take()
            .ok_or("git gave no output")?
            .read_to_end(&mut output)
            .map_err(|err| err.to_string())?;
        let status = child.wait().map_err(|err| err.to_string())?;
        let wrote = writer.join().map_err(|_| "writing to git failed")?;
        if !status.success() || wrote.is_err() {
            return Err("git couldn't read the kit's files".to_owned());
        }
        let mut rest = output.as_slice();
        let mut contents = Vec::with_capacity(objects.len());
        for object in objects {
            let end = rest.iter().position(|byte| *byte == b'\n').ok_or("git's answer ended early")?;
            let header = String::from_utf8_lossy(rest.get(..end).unwrap_or_default()).into_owned();
            let size: usize = match header.split(' ').collect::<Vec<_>>().as_slice() {
                [had, "blob", size] if had == object => {
                    size.parse().map_err(|_| format!("git said `{header}`"))?
                }
                _ => return Err(format!("git said `{header}` for {object}")),
            };
            let bytes = rest.get(end + 1..end + 1 + size).ok_or("git's answer ended early")?;
            contents.push(bytes.to_vec());
            rest = rest.get(end + 2 + size..).unwrap_or_default();
        }
        Ok(contents)
    }
}

/// Why a fetch was stopped: git failed, or it was stopped at a bound.
enum Stopped {
    Failed(String),
    Bounded(String),
}

impl Stopped {
    fn said(self) -> String {
        match self {
            Stopped::Failed(said) | Stopped::Bounded(said) => said,
        }
    }
}

fn too_much(url: &str, bounds: Bounds) -> Stopped {
    Stopped::Bounded(format!(
        "{url} sent more than a kit may take, {} bytes, before its files could be counted: its host may not let a fetch take only `kit.toml` and `src`",
        bounds.most
    ))
}

/// What `command` writes given `input`, which is written from a thread of its own, so its answer
/// never fills the pipe while it waits.
fn given(command: &mut Command, input: String, what: &str) -> Result<Vec<u8>, String> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| format!("couldn't run git: {err}"))?;
    let mut stdin = child.stdin.take().ok_or("git took no input")?;
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let mut output = Vec::new();
    child
        .stdout
        .take()
        .ok_or("git gave no output")?
        .read_to_end(&mut output)
        .map_err(|err| err.to_string())?;
    let status = child.wait().map_err(|err| err.to_string())?;
    let wrote = writer.join().map_err(|_| "writing to git failed")?;
    if !status.success() || wrote.is_err() {
        return Err(format!("`git {what}` failed"));
    }
    Ok(output)
}

/// How many bytes the files under `folder` come to.
fn size_of(folder: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(folder) else { return 0 };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => size_of(&entry.path()),
            Ok(kind) if kind.is_file() => entry.metadata().map_or(0, |about| about.len()),
            _ => 0,
        })
        .sum()
}

fn finished(command: &mut Command, args: &[&str]) -> Result<Vec<u8>, String> {
    let output =
        command.output().map_err(|err| format!("couldn't run git, which fetching a kit needs: {err}"))?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        let said = String::from_utf8_lossy(&output.stderr);
        Err(format!("`git {}` failed: {}", args.first().unwrap_or(&""), said.trim()))
    }
}
